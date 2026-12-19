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
//! live, in `expensive` with `SMTH_TICK=1`).
//!
//! With a GPU renderer a render costs a few ms whatever its size (GTK waits for the GPU
//! to finish it), so many children that need a texture at once (cards starting to move
//! together, or crossing a zoom step together) made one frame long. So the textures are
//! rendered after the frame, as many as fit before the next one, all in one render: one
//! texture, each child drawn from its part of it; for the scale each will be at in the
//! next frame, and the next zoom a few frames before the scale gets there. A child with
//! no texture for its zoom yet is drawn from the one at the zoom next to it, or live.
//! Inside a frame a texture is rendered only for new content (but not in a layout change:
//! new content that comes with a new size, or in a frame where another child does, is
//! drawn live in that frame, where the children that start moving are drawn live too),
//! and for a child that waited a few frames (with the others that want one, as the
//! frame's budget allows, but not those not drawn yet in that frame whose drawing is no
//! longer the one of their last frame).
//!
//! With the Cairo renderer a texture costs about as much as drawing the child live, or
//! more (a card's shadows are blurred whole for any part of it), and rendered inside a
//! frame it made that frame late. So the child is drawn live, and its texture rendered
//! after the frame, in bands of rows, only as far as the time before the next frame
//! allows (each band's cost guessed from what earlier ones cost, on the high side); the
//! rest after the next frame. It is rendered at the zoom the scale will be at when it is
//! done, and the next zoom ahead of time while one is drawn. A drawing that changed before
//! its texture was used is only rendered once it held still for a frame after that.
//! Where frames leave no time and come late (many cards at once with every core busy), a
//! child that waited as many of them as on the GPU is rendered inside a frame, as there:
//! one longer frame, and the frames after it are drawn from the texture, cheap, and leave
//! time for the next zoom. (Frames on time that leave no time don't count: a render made
//! one of them late, and more frames were dropped than drawing live.)
//! Not in a layout change (its frame is long already), only a drawing that held still
//! since the last frame, and within the frame's budget; each child renders its own in its
//! turn (no batch: a Cairo render has no fixed cost to share), drawn as between frames.
//!
//! Drawn live with Cairo (there, near scale 1 while it settles, or only moved), a card's
//! blurred shadows cost the most: off the pixel grid pixman draws each side of a shadow
//! at a cost of about its length times its area. So they are drawn from images instead,
//! rendered once at a whole number of device pixels per pixel, kept for all children of
//! the same size and style, and as close to the exact shadow as GSK's own drawing (see
//! [`lighten`]). Text drawn live is still drawn at every new scale.
//!
//! When the child settles it is drawn live again, as sharp as at rest. As with a layer
//! on other platforms (a view's hardware layer on Android, a layer's contents in Core
//! Animation), the text in flight is the texture scaled, not hinted again at each size;
//! the difference is a fraction of a pixel's antialiasing.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};

use gtk::{cairo, gdk, glib, graphene, gsk, prelude::*};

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
/// How many frames ahead the next zoom is rendered (Cairo): when the scale, going on as
/// in the last frame, leaves the texture's step within this many frames.
const AHEAD_FRAMES: f64 = 3.0;
/// The most frames a texture is rendered between: one not done by then is dropped (the
/// scale went past it, or the child landed), and the child is drawn live for
/// [`REST_FRAMES`] before another is started.
const MAX_FRAMES: u32 = 8;
const REST_FRAMES: u32 = 32;
/// Time kept free before the next frame when rendering between frames, in µs.
pub(crate) const SPARE_US: i64 = 2000;
/// A render's cost on top of its pixels, in µs.
const FIXED_US: f64 = 150.0;
/// The least cost per pixel a band is planned with, in µs.
const MIN_PER_PIXEL_US: f64 = 0.005;
/// The cost per pixel guessed before the first render was timed, in µs.
const FIRST_GUESS_US: f64 = 0.05;
/// After this many textures in a row rendered ahead for a drawing that changed before it
/// was drawn, a drawing is only rendered once it held still for a frame.
const WASTED_LIMIT: u32 = 2;

/// The zoom a texture is rendered at to be drawn `scale` times as large: the smallest
/// power of [`STEP`] at least as large.
fn zoom_for(scale: f64) -> Option<f64> {
    if !scale.is_finite() || scale <= 0.0 || scale > MAX_ZOOM {
        return None;
    }
    let k = (scale.ln() / STEP.ln() - 1e-6).ceil();
    Some(zoom_at(k as i32))
}

/// The zoom of level `k`: [`STEP`] to the power `k`. Every zoom is made here from its
/// level, so two zooms of the same level are equal to the last bit and `==` between them
/// holds (`STEP.powf(k)` and a step by multiplying, `zoom * STEP`, differ in the last bit:
/// 0.5625 against 0.5625000000000001).
fn zoom_at(k: i32) -> f64 {
    STEP.powf(k as f64)
}

/// The zoom one level above `zoom` (`up`) or below it.
fn next_zoom(zoom: f64, up: bool) -> f64 {
    let k = (zoom.ln() / STEP.ln()).round() as i32;
    zoom_at(if up { k + 1 } else { k - 1 })
}

/// Whether a texture at `zoom` can be drawn `scale` times as large: within its step, with
/// a little room both ways so that a spring settling around a step doesn't render it again
/// in every frame (and so that two steps next to each other overlap).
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
    /// Drawn in a frame yet.
    used: bool,
}

#[derive(Default)]
struct State {
    /// The textures of the drawing shown: the one drawn, and one at the next zoom
    /// rendered ahead.
    kept: Vec<Kept>,
    /// The drawing seen in the last frame.
    last: Option<gsk::RenderNode>,
    /// Frames left in which no texture is rendered: one took too long.
    resting: u32,
    /// The scale it was drawn at in the last frame, and how much it changed then.
    last_scale: Option<f64>,
    last_step: f64,
    /// Textures rendered ahead in a row for a drawing that changed before it was drawn.
    wasted: u32,
    /// What a band of this child's texture costs whatever its rows, per pixel of the
    /// whole texture (µs, Cairo): the nodes that are drawn whole for any part of them,
    /// such as a card's shadows.
    whole_us: Option<f64>,
    /// What it was drawn from in its last frame, while scaled and seen (GPU).
    seen: Option<Seen>,
    /// In the list of children a GPU batch and [`layout_change`] look at.
    listed: bool,
    /// Frames drawn without a texture of its own zoom (Cairo: late ones, see [`late`]).
    waiting: u32,
    /// The frame clock's frame it was last drawn without one in (Cairo: a frame drawn
    /// again for a check counts once).
    waited_in: Option<i64>,
    /// Its drawing in its last frame was the one of the frame before.
    held: bool,
    /// The size it was laid out at in its last frame.
    size: Option<(i32, i32)>,
    /// The frame clock's frame its new drawing was last drawn live in for a layout change
    /// (it came with a new size, or another child's did; with Cairo any drawing in a
    /// layout change): left out of the renders inside that frame.
    live_in: Option<i64>,
    /// The frame clock's frame its drawing last came with a new size in.
    resized_in: Option<i64>,
    /// The drawing last drawn live with its blurred shadows from images (Cairo): its key,
    /// the zoom of the images, and that drawing (`None`: no shadow to draw so).
    lite: Option<(gsk::RenderNode, u32, Option<gsk::RenderNode>)>,
}

/// A child's drawing in its last frame, for a GPU batch made in another child's turn and
/// for [`layout_change`].
struct Seen {
    widget: glib::WeakRef<gtk::Widget>,
    /// The child (its parent draws it).
    child: glib::WeakRef<gtk::Widget>,
    key: gsk::RenderNode,
    node: gsk::RenderNode,
    covers: graphene::Rect,
    /// The frame clock's frame it was drawn in.
    frame: i64,
}

/// What [`ScaledCache::image`] and [`ScaledCache::live`] need of the widget that draws
/// the children (the same for all of them in a frame): see [`frame_of`].
pub(crate) struct Frame {
    renderer: Option<gsk::Renderer>,
    cairo: bool,
    /// The surface's scale.
    device: f64,
    /// The frame clock's frame (0 without one).
    frame: i64,
}

/// [`Frame`] for `widget` in the frame it draws now: once a frame, for all its children.
pub(crate) fn frame_of(widget: &gtk::Widget) -> Frame {
    let native = widget.native();
    let renderer = native.as_ref().and_then(|n| n.renderer());
    Frame {
        cairo: renderer.as_ref().is_some_and(|r| r.is::<gsk::CairoRenderer>()),
        renderer,
        device: native.and_then(|n| n.surface()).map_or(1.0, |s| s.scale()),
        frame: widget.frame_clock().map_or(0, |c| c.frame_counter()),
    }
}

/// One child's texture while it is drawn scaled (see the module).
#[derive(Default)]
pub(crate) struct ScaledCache {
    /// Shared with the renders waiting for a moment between frames (they hold it weakly:
    /// [`ScaledCache::clear`] drops them).
    state: Rc<RefCell<State>>,
}

/// What [`ScaledCache::image`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Use {
    /// Drawn from the texture kept.
    Kept,
    /// A texture rendered now.
    Rendered,
    /// Drawn for the first time from a texture rendered ahead (between frames with Cairo,
    /// in an earlier frame with a GPU renderer).
    Ahead,
    /// Drawn from a texture at the zoom next to the one wanted (GPU): no time left in this
    /// frame to render that one.
    Near,
    /// Drawn live.
    Live,
}

impl ScaledCache {
    /// Forget the texture (the child settled or went), and the renders waiting for it.
    pub(crate) fn clear(&mut self) {
        let (whole_us, lite) = {
            let mut st = self.state.borrow_mut();
            (st.whole_us, st.lite.take())
        };
        *self = ScaledCache::default();
        let mut st = self.state.borrow_mut();
        st.whole_us = whole_us;
        st.lite = lite;
    }

    /// What to draw for a child drawn live while it moves, scaled `scale` times (as drawn
    /// on the surface) though within a hair of 1 (a spring settling): with the Cairo
    /// renderer its drawing with its blurred shadows from images (see [`lighten`]: off the
    /// pixel grid GSK draws them the slow way even unscaled); `None`: draw it as it is.
    /// `frame`: the drawing widget's (see [`frame_of`]).
    pub(crate) fn live(&mut self, frame: &Frame, key: &gsk::RenderNode, node: &gsk::RenderNode, scale: (f64, f64)) -> Option<gsk::RenderNode> {
        if !ON.load(Ordering::Relaxed) || !frame.cairo {
            return None;
        }
        lighten(&mut self.state.borrow_mut(), key, node, scale.0.max(scale.1), frame.device)
    }

    /// The texture to draw instead of `node` (the child's drawing this frame, in its
    /// coordinates; `key` is GTK's node inside it, the same while the child doesn't draw
    /// anew), drawn `scale` times as large on the surface (in logical pixels): the one
    /// kept, or a new one. `child` is the widget drawn (`key` is its node; its size is the
    /// one it is laid out at). `seen` is what can be seen of the child on its way (its
    /// coordinates); the texture covers that.
    /// `None`: draw it live.
    ///
    /// With a GPU renderer textures are rendered after the frame in batches (see
    /// [`gpu_between_frames`]), and inside it for new content or after waiting (see
    /// [`gpu_batch`]). With the Cairo renderer a texture costs about as much as drawing
    /// the child live, so the child is drawn live, and its texture rendered after the
    /// frame, if it fits in the time left before the next one (see [`run_ahead`]); the
    /// next zoom is rendered there too before the scale gets to it. Inside a frame only
    /// for a child that waited [`WAIT_FRAMES`] late frames (see [`cairo_in_frame`]).
    /// `frame` is `widget`'s in this frame (see [`frame_of`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn image(
        &mut self,
        widget: &gtk::Widget,
        frame: &Frame,
        child: &gtk::Widget,
        key: &gsk::RenderNode,
        node: &gsk::RenderNode,
        scale: (f64, f64),
        seen: Option<graphene::Rect>,
    ) -> (Option<gsk::RenderNode>, Use) {
        if !ON.load(Ordering::Relaxed) {
            return (None, Use::Live);
        }
        let mut st = self.state.borrow_mut();
        let held = st.last.as_ref().is_some_and(|l| l.as_ptr() == key.as_ptr());
        let size = (child.width(), child.height());
        // A new drawing at another size: the child was laid out anew.
        let resized = !held && st.size.replace(size).is_some_and(|l| l != size);
        st.last = Some(key.clone());
        st.held = held;
        let s = scale.0.max(scale.1);
        let step = st.last_scale.replace(s).map_or(0.0, |l| s - l);
        st.last_step = step;
        // (Its widgets, kept while they are the same: a weak reference made anew in every
        // frame costs GObject's lock twice.)
        let last_seen = st.seen.take();
        if unscaled(scale) {
            st.kept.clear();
            drop(st);
            return (self.live(frame, key, node, scale), Use::Live);
        }
        // Textures of an older drawing go; one rendered ahead and never drawn was wasted.
        let unused = st.kept.iter().filter(|k| k.key.as_ptr() != key.as_ptr() && !k.used).count();
        if unused > 0 {
            st.wasted += 1;
            UNUSED.with(|u| u.set(u.get() + unused as u64));
        }
        let changed = st.kept.iter().any(|k| k.key.as_ptr() != key.as_ptr());
        st.kept.retain(|k| k.key.as_ptr() == key.as_ptr());
        let bounds = node.bounds();
        let need = match seen {
            Some(seen) => match bounds.intersection(&seen) {
                Some(r) => r,
                None => return (None, Use::Live),
            },
            None => bounds,
        };
        let Some(renderer) = frame.renderer.clone() else { return (None, Use::Live) };
        let cairo = frame.cairo;
        // On the GPU, a margin around what is seen now, so that a long child moving in
        // view isn't rendered again every few frames.
        let margin = need.width().max(need.height()) * 0.25;
        let wanted = graphene::Rect::new(need.x() - margin, need.y() - margin, need.width() + 2.0 * margin, need.height() + 2.0 * margin);
        let covers = bounds.intersection(&wanted).unwrap_or(need);
        // New content drawn live in its frame (GPU): it came with a new size, or in a frame
        // where another child is laid out at a new size (a layout change). With Cairo
        // nothing is rendered inside a layout change.
        let device = frame.device;
        let frame = frame.frame;
        let relaid = resized || ((changed || cairo) && layout_change(widget, frame));
        if resized {
            st.resized_in = Some(frame);
        }
        if relaid {
            st.live_in = Some(frame);
        }
        // For [`layout_change`], and on the GPU for the renders between frames and the
        // batches (see [`gpu_batch`]).
        let (widget_ref, child_ref) = match last_seen {
            Some(l) if l.widget.upgrade().as_ref() == Some(widget) && l.child.upgrade().as_ref() == Some(child) => (l.widget, l.child),
            _ => (widget.downgrade(), child.downgrade()),
        };
        st.seen = Some(Seen { widget: widget_ref, child: child_ref, key: key.clone(), node: node.clone(), covers, frame });
        if !std::mem::replace(&mut st.listed, true) {
            list(&self.state);
        }
        if !cairo {
            gpu_schedule();
        }
        let usable = |k: &Kept| fits(k.zoom, s) && k.covers.contains_rect(&need);
        // The texture drawn last if it still does, else another one that does.
        let found = st.kept.iter().position(|k| k.used && usable(k)).or_else(|| st.kept.iter().position(usable));
        if let Some(i) = found {
            st.wasted = 0;
            st.waiting = 0;
            let first = !st.kept[i].used;
            st.kept[i].used = true;
            let zoom = st.kept[i].zoom;
            let image = st.kept[i].image.clone();
            // Only this one and the next zoom the way the scale goes.
            let next = next_zoom(zoom, step > 0.0);
            st.kept.retain(|k| k.zoom == zoom || k.zoom == next);
            if cairo
                && step != 0.0
                && !fits(zoom, s + step * AHEAD_FRAMES)
                && next <= MAX_ZOOM * 1.0001
                && !st.kept.iter().any(|k| k.zoom == next)
            {
                let lite = lighten(&mut st, key, node, s, device);
                drop(st);
                queue(&self.state, widget, key, lite.as_ref().unwrap_or(node), next, covers, need);
            }
            return (Some(image), if first { Use::Ahead } else { Use::Kept });
        }
        if cairo {
            let lite = lighten(&mut st, key, node, s, device);
            let node = lite.as_ref().unwrap_or(node);
            // After waiting [`WAIT_FRAMES`] late frames (see [`late`]: no time between
            // them for it, and drawing it live makes them miss refreshes, as with every
            // core busy), inside this frame, as on the GPU: one longer frame, and the
            // next ones drawn from the texture are cheap. (Frames on time with no time
            // between them don't count: a render there made a frame on time late, and
            // dropped more frames than drawing live.) Only for a drawing that held still since the last frame (one that
            // changes in every frame would only be drawn once from it), with what the
            // frame's budget leaves, and not in a layout change (its frame is long
            // already: the children that start moving are drawn live in it).
            if held
                && !relaid
                && st.waiting >= WAIT_FRAMES
                && let Some(zoom) = zoom_for(s)
            {
                drop(st);
                if let Some((image, covers)) = cairo_in_frame(&self.state, widget, key, node, zoom, covers, need) {
                    let mut st = self.state.borrow_mut();
                    st.waiting = 0;
                    st.kept.retain(|k| k.zoom != zoom);
                    st.kept.push(Kept { key: key.clone(), image: image.clone(), zoom, covers, used: true });
                    return (Some(image), Use::Rendered);
                }
                st = self.state.borrow_mut();
            }
            if st.waited_in.replace(frame) != Some(frame) && late(widget) {
                st.waiting += 1;
            }
            // Drawn live in this frame (its blurred shadows from images: see [`lighten`]);
            // rendered after it. A drawing that changes in every frame would waste that
            // render: after a few, only once it held still.
            if held || st.wasted < WASTED_LIMIT {
                // At the zoom for where the scale will be once the render is done.
                let area = device_box(widget, zoom_for(s).unwrap_or(1.0), covers).map_or(0.0, |(_, _, w, h, _)| w as f64 * h as f64);
                let frames = frames_to_render(area, st.whole_us);
                // Not for a while after a render that wasn't done in time.
                if st.resting > 0 {
                    st.resting -= 1;
                    return (lite, Use::Live);
                }
                let zoom = zoom_for(s + step * frames).or_else(|| zoom_for(s));
                drop(st);
                if let Some(zoom) = zoom {
                    queue(&self.state, widget, key, node, zoom, covers, need);
                }
            }
            return (lite, Use::Live);
        }
        // GPU: rendered between frames (see [`gpu_between_frames`]), as a render inside a
        // frame makes it longer by the time GTK waits for the GPU. Inside the frame only
        // for new content (shown from a texture in the frame it comes; live, as shown,
        // in a frame after one where children waited) and for a child that waited
        // [`WAIT_FRAMES`] for one, with what the frame's budget leaves. New content in a
        // layout change (it comes with a new size: the child laid out anew while it moves;
        // or another child's does in its frame, and it was drawn anew at its own size) is
        // drawn live in its frame, its texture rendered after it: that is a frame where
        // the children that start moving are drawn live anyway, and a render inside it
        // (2–9 ms there) only made it longer.
        let Some(zoom) = zoom_for(s) else { return (None, Use::Live) };
        if (changed && !relaid && gpu_calm(widget)) || st.waiting >= WAIT_FRAMES {
            let item = Item { key: key.clone(), node: node.clone(), zoom, covers };
            drop(st);
            if let Some(image) = gpu_batch(&self.state, widget, &renderer, item) {
                let mut st = self.state.borrow_mut();
                st.waiting = 0;
                st.kept.retain(|k| k.zoom != zoom);
                st.kept.push(Kept { key: key.clone(), image: image.clone(), zoom, covers, used: true });
                return (Some(image), Use::Rendered);
            }
            st = self.state.borrow_mut();
        }
        // Until then a texture of this drawing at the zoom next to it, if there is one (a
        // step too large or too small for a frame or two, while it moves), else live.
        st.waiting += 1;
        let near = |k: &Kept| k.covers.contains_rect(&need) && s <= k.zoom * STEP * 1.02 && s >= k.zoom / (STEP * STEP) * 0.98;
        if let Some(k) = st.kept.iter_mut().filter(|k| near(k)).min_by(|a, b| (a.zoom - s).abs().total_cmp(&(b.zoom - s).abs())) {
            k.used = true;
            gpu_count_put_off(widget);
            return (Some(k.image.clone()), Use::Near);
        }
        gpu_count_put_off(widget);
        (None, Use::Live)
    }
}

/// Whether a scaled child's blurred shadows are drawn from images with Cairo (see
/// [`lighten`]); off only for measuring.
static SHADOWS: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_shadows(on: bool) {
    SHADOWS.store(on, Ordering::Relaxed);
}

/// See [`set_shadows`].
pub(crate) fn shadows_on() -> bool {
    SHADOWS.load(Ordering::Relaxed)
}

thread_local! {
    /// Runs of blurred shadows rendered into images, and frames a child was drawn with
    /// its shadows from them (Cairo).
    static SHADOW_COUNTS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// Runs of blurred shadows of scaled children rendered into images, and the times a child
/// was drawn with its shadows from them, since the start (Cairo, this thread).
pub(crate) fn shadow_counts() -> (u64, u64) {
    SHADOW_COUNTS.with(Cell::get)
}

/// What tells two outset shadows apart: the outline (bounds and corners), the colour, the
/// offset, the spread and the blur.
type ShadowKey = [f32; 20];

fn shadow_key(n: &gsk::OutsetShadowNode) -> ShadowKey {
    let o = n.outline();
    let (b, c, k) = (o.bounds(), o.corner(), n.color());
    [
        b.x(), b.y(), b.width(), b.height(),
        c[0].width(), c[0].height(), c[1].width(), c[1].height(), c[2].width(), c[2].height(), c[3].width(), c[3].height(),
        k.red(), k.green(), k.blue(), k.alpha(),
        n.dx(), n.dy(), n.spread(), n.blur_radius(),
    ]
}

/// A run of blurred shadows drawn into images at a zoom (Cairo).
struct ShadowImage {
    key: Vec<ShadowKey>,
    zoom: u32,
    image: gsk::RenderNode,
    /// Its pixels' bytes.
    bytes: usize,
    /// When it was last asked for (a count of the times any was).
    used: u64,
}

/// The shadow images kept, shared by all scaled children of this thread: children of the
/// same size and style share them, and a child that moves again finds them.
#[derive(Default)]
struct ShadowImages {
    images: Vec<ShadowImage>,
    clock: u64,
}

/// At most this many shadow images are kept, of at most this many bytes in all (the least
/// recently used go first).
const SHADOW_IMAGES: usize = 256;
const SHADOW_BYTES: usize = 32 << 20;

thread_local! {
    static SHADOW_IMAGES_KEPT: RefCell<ShadowImages> = RefCell::default();
}

/// `node` (the drawing of `key`) with its blurred outset shadows drawn from images, for a
/// child drawn `scale` times as large on a surface of scale `device`, with the Cairo
/// renderer; `None` when it has none.
///
/// GSK draws a blurred outset shadow with Cairo as four corners and four sides, each side
/// a mask one pixel thick repeated along it. Under a transform that scales (a child drawn
/// scaled) that mask is placed off the pixel grid, and pixman then fetches every pixel of
/// it with a loop that steps back over the mask's length one repeat at a time: a side
/// costs about its length times its area (in `tiles-prototype` half of the frame's
/// rendering, in `expensive` a third). On the pixel grid the same shadow is drawn the
/// fast way. So each run of the child's blurred shadows next to each other is drawn once
/// at a whole number of device pixels per pixel (1 up to its scale, the next whole number
/// above it), kept, and drawn from that image scaled: four strips around the outline (no
/// shadow is drawn inside it), each filled by pixel centres so the strips neither overlap
/// nor leave a gap. A blurred shadow scaled differs from one blurred at its scale by a
/// fraction of its blur; shadows not blurred (a 1 px outline) stay live.
fn lighten(st: &mut State, key: &gsk::RenderNode, node: &gsk::RenderNode, scale: f64, device: f64) -> Option<gsk::RenderNode> {
    if !SHADOWS.load(Ordering::Relaxed) {
        return None;
    }
    let pixels = scale * device;
    let zoom = (pixels - 1e-3).ceil().clamp(1.0, 2.0 * MAX_ZOOM * device.max(1.0)) as u32;
    if let Some((k, z, lite)) = &st.lite
        && k.as_ptr() == key.as_ptr()
        && *z == zoom
    {
        let lite = lite.clone();
        if lite.is_some() {
            SHADOW_COUNTS.with(|c| c.set((c.get().0, c.get().1 + 1)));
        }
        return lite;
    }
    let lite = replace_shadows(node, zoom, pixels);
    st.lite = Some((key.clone(), zoom, lite.clone()));
    if lite.is_some() {
        SHADOW_COUNTS.with(|c| c.set((c.get().0, c.get().1 + 1)));
    }
    lite
}

/// A blurred outset shadow GSK draws side by side (see [`lighten`]).
fn blurred(node: &gsk::RenderNode) -> Option<&gsk::OutsetShadowNode> {
    let n = node.downcast_ref::<gsk::OutsetShadowNode>()?;
    // (GSK blurs by half the radius, and not at all up to 1.)
    (n.blur_radius() / 2.0 > 1.0 && n.color().alpha() > 0.0).then_some(n)
}

/// `node` with each run of blurred shadows next to each other drawn from an image at
/// `zoom` device pixels per pixel (drawn at `pixels`); `None` when nothing changed. Only
/// looks through nodes that don't scale (containers, moves, clips, opacity).
fn replace_shadows(node: &gsk::RenderNode, zoom: u32, pixels: f64) -> Option<gsk::RenderNode> {
    match node.node_type() {
        gsk::RenderNodeType::ContainerNode => {
            let n = node.downcast_ref::<gsk::ContainerNode>()?;
            let children: Vec<gsk::RenderNode> = (0..n.n_children()).map(|k| n.child(k)).collect();
            // (Made at the first child that changed, with the ones before it.)
            let mut out: Option<Vec<gsk::RenderNode>> = None;
            let mut i = 0;
            while i < children.len() {
                let (new, run) = if let Some(first) = blurred(&children[i]) {
                    // (One outline for a run: it is clipped to outside that.)
                    let outline = &shadow_key(first)[..12];
                    let run = children[i..].iter().take_while(|c| blurred(c).is_some_and(|n| &shadow_key(n)[..12] == outline)).count();
                    (shadow_image(&children[i..i + run], zoom, pixels), run)
                } else {
                    (replace_shadows(&children[i], zoom, pixels), 1)
                };
                match (new, out.as_mut()) {
                    (Some(new), _) => out.get_or_insert_with(|| children[..i].to_vec()).push(new),
                    (None, Some(out)) => out.extend_from_slice(&children[i..i + run]),
                    (None, None) => {}
                }
                i += run;
            }
            out.map(|out| gsk::ContainerNode::new(&out).upcast())
        }
        gsk::RenderNodeType::OutsetShadowNode => {
            blurred(node)?;
            shadow_image(std::slice::from_ref(node), zoom, pixels)
        }
        gsk::RenderNodeType::TransformNode => {
            let n = node.downcast_ref::<gsk::TransformNode>()?;
            let t = n.transform();
            if !matches!(t.category(), gsk::TransformCategory::Identity | gsk::TransformCategory::_2dTranslate) {
                return None;
            }
            Some(gsk::TransformNode::new(replace_shadows(&n.child(), zoom, pixels)?, Some(&t)).upcast())
        }
        gsk::RenderNodeType::ClipNode => {
            let n = node.downcast_ref::<gsk::ClipNode>()?;
            Some(gsk::ClipNode::new(replace_shadows(&n.child(), zoom, pixels)?, &n.clip()).upcast())
        }
        gsk::RenderNodeType::RoundedClipNode => {
            let n = node.downcast_ref::<gsk::RoundedClipNode>()?;
            Some(gsk::RoundedClipNode::new(replace_shadows(&n.child(), zoom, pixels)?, &n.clip()).upcast())
        }
        gsk::RenderNodeType::OpacityNode => {
            let n = node.downcast_ref::<gsk::OpacityNode>()?;
            Some(gsk::OpacityNode::new(replace_shadows(&n.child(), zoom, pixels)?, n.opacity()).upcast())
        }
        gsk::RenderNodeType::DebugNode => {
            let n = node.downcast_ref::<gsk::DebugNode>()?;
            Some(gsk::DebugNode::new(replace_shadows(&n.child(), zoom, pixels)?, n.message()).upcast())
        }
        _ => None,
    }
}

/// Drawings already looked through by [`shadows_on_grid`]: GTK's node (by its address,
/// held so the address stays its own), the surface's scale and where it was on the
/// device pixels (the fraction of a pixel, in 1/1024), what to draw instead (`None`:
/// itself), and the frame it was last asked for in.
#[derive(Default)]
struct GridMemo {
    frame: u64,
    entries: std::collections::HashMap<GridKey, GridEntry>,
}

/// A node's address, the surface's scale, and its place between device pixels.
type GridKey = (usize, u32, i32, i32);
/// The node, what to draw instead, and the frame it was last asked for in.
type GridEntry = (gsk::RenderNode, Option<gsk::RenderNode>, u64);

thread_local! {
    static GRID_MEMO: RefCell<GridMemo> = RefCell::default();
}

/// `node` (drawn unscaled on a surface of scale `device`, its origin `offset` device
/// pixels from the surface's) with each run of blurred outset shadows that falls on
/// whole device pixels drawn from an image of GSK's own drawing of it, rendered once at
/// the surface's scale and kept (see [`shadow_image`]); `None` when nothing changed.
/// For a drawing the layer draws whole under a container transform's scrim, with the
/// Cairo renderer: GSK draws each blurred shadow there in nine parts through a clip of
/// its rounded outline, in every frame, and a page of cards' shadows was two thirds of
/// a frame's rendering in `mail`. On whole device pixels the image's pixels are put down
/// one for one (no filter), so this is GSK's own drawing of the shadow, put down after
/// it was drawn. Shadows between device pixels are left as they are.
///
/// `frame` is the frame clock's frame: what was looked through in this frame or the one
/// before is found again by GTK's node (a widget that doesn't draw anew keeps its node),
/// so a page that doesn't change costs a lookup a frame; older entries go.
pub(crate) fn shadows_on_grid(node: &gsk::RenderNode, device: f64, offset: (f64, f64), frame: i64) -> Option<gsk::RenderNode> {
    if !SHADOWS.load(Ordering::Relaxed) || device < 1.0 || device.fract() != 0.0 || device > 4.0 {
        return None;
    }
    GRID_MEMO.with(|m| {
        let mut m = m.borrow_mut();
        let frame = frame.max(0) as u64;
        if frame != m.frame {
            m.frame = frame;
            m.entries.retain(|_, e| e.2 + 1 >= frame);
        }
        on_grid(&mut m, node, device, offset)
    })
}

/// Let go of the drawings [`shadows_on_grid`] keeps (nothing is drawn so any more).
pub(crate) fn forget_on_grid() {
    GRID_MEMO.with(|m| m.borrow_mut().entries.clear());
}

/// One step of [`shadows_on_grid`]: `node` at `offset` device pixels.
fn on_grid(memo: &mut GridMemo, node: &gsk::RenderNode, device: f64, offset: (f64, f64)) -> Option<gsk::RenderNode> {
    let phase = |v: f64| ((v - v.floor()) * 1024.0).round() as i32 % 1024;
    let key = (node.as_ptr() as usize, device as u32, phase(offset.0), phase(offset.1));
    let frame = memo.frame;
    if let Some(e) = memo.entries.get_mut(&key) {
        e.2 = frame;
        return e.1.clone();
    }
    let out = on_grid_new(memo, node, device, offset);
    // (Leaves are looked at again: cheaper than keeping them.)
    if matches!(node.node_type(), gsk::RenderNodeType::ContainerNode | gsk::RenderNodeType::TransformNode) {
        memo.entries.insert(key, (node.clone(), out.clone(), frame));
    }
    out
}

fn on_grid_new(memo: &mut GridMemo, node: &gsk::RenderNode, device: f64, offset: (f64, f64)) -> Option<gsk::RenderNode> {
    let whole = |v: f64| (v - v.round()).abs() < 1e-3;
    match node.node_type() {
        gsk::RenderNodeType::ContainerNode => {
            let n = node.downcast_ref::<gsk::ContainerNode>()?;
            // (Made at the first child that changed, with the ones before it.)
            let mut out: Option<Vec<gsk::RenderNode>> = None;
            for k in 0..n.n_children() {
                let child = n.child(k);
                // (One image a shadow, each put down over what is drawn before it as GSK
                // does: a run in one image would round its shadows together.)
                let new = if blurred(&child).is_some() && whole(offset.0) && whole(offset.1) {
                    shadow_image(std::slice::from_ref(&child), device as u32, device)
                } else {
                    on_grid(memo, &child, device, offset)
                };
                match (new, out.as_mut()) {
                    (Some(new), _) => out
                        .get_or_insert_with(|| {
                            let mut out = Vec::with_capacity(n.n_children() as usize);
                            out.extend((0..k).map(|i| n.child(i)));
                            out
                        })
                        .push(new),
                    (None, Some(out)) => out.push(child),
                    (None, None) => {}
                }
            }
            out.map(|out| gsk::ContainerNode::new(&out).upcast())
        }
        gsk::RenderNodeType::OutsetShadowNode => {
            blurred(node)?;
            (whole(offset.0) && whole(offset.1)).then_some(())?;
            shadow_image(std::slice::from_ref(node), device as u32, device)
        }
        gsk::RenderNodeType::TransformNode => {
            let n = node.downcast_ref::<gsk::TransformNode>()?;
            let t = n.transform();
            let (dx, dy) = match t.category() {
                gsk::TransformCategory::Identity => (0.0, 0.0),
                gsk::TransformCategory::_2dTranslate => {
                    let (dx, dy) = t.to_translate();
                    (dx as f64, dy as f64)
                }
                _ => return None,
            };
            let at = (offset.0 + dx * device, offset.1 + dy * device);
            Some(gsk::TransformNode::new(on_grid(memo, &n.child(), device, at)?, Some(&t)).upcast())
        }
        gsk::RenderNodeType::ClipNode => {
            let n = node.downcast_ref::<gsk::ClipNode>()?;
            Some(gsk::ClipNode::new(on_grid(memo, &n.child(), device, offset)?, &n.clip()).upcast())
        }
        gsk::RenderNodeType::RoundedClipNode => {
            let n = node.downcast_ref::<gsk::RoundedClipNode>()?;
            Some(gsk::RoundedClipNode::new(on_grid(memo, &n.child(), device, offset)?, &n.clip()).upcast())
        }
        gsk::RenderNodeType::OpacityNode => {
            let n = node.downcast_ref::<gsk::OpacityNode>()?;
            Some(gsk::OpacityNode::new(on_grid(memo, &n.child(), device, offset)?, n.opacity()).upcast())
        }
        gsk::RenderNodeType::DebugNode => {
            let n = node.downcast_ref::<gsk::DebugNode>()?;
            Some(gsk::DebugNode::new(on_grid(memo, &n.child(), device, offset)?, n.message()).upcast())
        }
        _ => None,
    }
}

/// The empty pixels kept around each strip of a shadow's image, so that drawing it scaled
/// blends the pixels next to the strip's edge, not transparent ones.
const STRIP_PAD: i32 = 2;

/// `run` (blurred outset shadows next to each other) drawn at `zoom` device pixels per
/// pixel into strips around their outline, as a node to draw instead (see [`lighten`]);
/// from `cache` when it has it.
fn shadow_image(run: &[gsk::RenderNode], zoom: u32, pixels: f64) -> Option<gsk::RenderNode> {
    let shadows: Vec<&gsk::OutsetShadowNode> = run.iter().filter_map(blurred).collect();
    let key: Vec<ShadowKey> = shadows.iter().map(|n| shadow_key(n)).collect();
    let found = SHADOW_IMAGES_KEPT.with(|k| {
        let mut k = k.borrow_mut();
        k.clock += 1;
        let clock = k.clock;
        let found = k.images.iter_mut().find(|c| c.zoom == zoom && c.key == key)?;
        found.used = clock;
        Some(found.image.clone())
    });
    if found.is_some() {
        return found;
    }
    let z = zoom as f32;
    let bounds = run.iter().skip(1).fold(run[0].bounds(), |b, n| b.union(&n.bounds()));
    let (x0, y0) = ((bounds.x() * z).floor() as i32, (bounds.y() * z).floor() as i32);
    let (x1, y1) = (((bounds.x() + bounds.width()) * z).ceil() as i32, ((bounds.y() + bounds.height()) * z).ceil() as i32);
    if x1 <= x0 || y1 <= y0 || x1 - x0 > 16384 || y1 - y0 > 16384 {
        return None;
    }
    // Inside the outline nothing is drawn (GSK clips the shadow to outside it, and a run
    // has one outline): pieces around it, in device pixels. The corners as far in as the
    // rounded corners go, the sides between them only to the outline, each a device
    // pixel further in for the outline's antialiasing.
    let o = shadows[0].outline();
    let (b, c) = (o.bounds(), o.corner());
    let edge = (1.0 / pixels.max(1e-3)) as f32;
    let rx = c.iter().map(|s| s.width()).fold(0.0f32, f32::max) + edge;
    let ry = c.iter().map(|s| s.height()).fold(0.0f32, f32::max) + edge;
    let inward = |v: f32, lo: bool| -> i32 { (if lo { (v * z).ceil() } else { (v * z).floor() }) as i32 };
    let (cx0, cx1) = (inward(b.x() + rx, true).clamp(x0, x1), inward(b.x() + b.width() - rx, false).clamp(x0, x1));
    let (cy0, cy1) = (inward(b.y() + ry, true).clamp(y0, y1), inward(b.y() + b.height() - ry, false).clamp(y0, y1));
    let (ex0, ex1) = (inward(b.x() + edge, true).clamp(x0, x1), inward(b.x() + b.width() - edge, false).clamp(x0, x1));
    let (ey0, ey1) = (inward(b.y() + edge, true).clamp(y0, y1), inward(b.y() + b.height() - edge, false).clamp(y0, y1));
    let strips: Vec<(i32, i32, i32, i32)> = if cx0 < cx1 && cy0 < cy1 && ex0 <= cx0 && cx1 <= ex1 && ey0 <= cy0 && cy1 <= ey1 {
        vec![
            // The corners.
            (x0, y0, cx0, cy0),
            (cx1, y0, x1, cy0),
            (x0, cy1, cx0, y1),
            (cx1, cy1, x1, y1),
            // The sides.
            (cx0, y0, cx1, ey0),
            (cx0, ey1, cx1, y1),
            (x0, cy0, ex0, cy1),
            (ex1, cy0, x1, cy1),
        ]
    } else {
        vec![(x0, y0, x1, y1)]
    };
    let mut parts: Vec<gsk::RenderNode> = Vec::with_capacity(8);
    let mut bytes = 0;
    for (sx0, sy0, sx1, sy1) in strips.into_iter().filter(|(a, b, c, d)| c > a && d > b) {
        let (px0, py0) = ((sx0 - STRIP_PAD).max(x0), (sy0 - STRIP_PAD).max(y0));
        let (px1, py1) = ((sx1 + STRIP_PAD).min(x1), (sy1 + STRIP_PAD).min(y1));
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, px1 - px0, py1 - py0).ok()?;
        bytes += (px1 - px0) as usize * (py1 - py0) as usize * 4;
        surface.set_device_scale(z as f64, z as f64);
        surface.set_device_offset(-px0 as f64, -py0 as f64);
        {
            let cr = cairo::Context::new(&surface).ok()?;
            for n in run {
                n.draw(&cr);
            }
        }
        surface.flush();
        let rect = graphene::Rect::new(sx0 as f32 / z, sy0 as f32 / z, (sx1 - sx0) as f32 / z, (sy1 - sy0) as f32 / z);
        // (A Cairo node drawn off the pixel grid loses the pixels along its bounds: they
        // are a device pixel wider than what it fills.)
        let margin = (1.5 / pixels.max(1e-3)) as f32;
        let part = gsk::CairoNode::new(&graphene::Rect::new(rect.x() - margin, rect.y() - margin, rect.width() + 2.0 * margin, rect.height() + 2.0 * margin));
        let cr = part.draw_context();
        // Filled by pixel centres: next to each other, the pieces cover each pixel once,
        // and pixman draws a box of a scaled image its fast way.
        cr.set_antialias(cairo::Antialias::None);
        cr.set_source_surface(&surface, 0.0, 0.0).ok()?;
        cr.rectangle(rect.x() as f64, rect.y() as f64, rect.width() as f64, rect.height() as f64);
        cr.fill().ok()?;
        drop(cr);
        parts.push(part.upcast());
    }
    let image: gsk::RenderNode = match parts.len() {
        0 => return None,
        1 => parts.pop()?,
        _ => gsk::ContainerNode::new(&parts).upcast(),
    };
    SHADOW_COUNTS.with(|c| c.set((c.get().0 + 1, c.get().1)));
    SHADOW_IMAGES_KEPT.with(|k| {
        let mut k = k.borrow_mut();
        let used = k.clock;
        k.images.push(ShadowImage { key, zoom, image: image.clone(), bytes, used });
        // The least recently used go while there are too many.
        while k.images.len() > SHADOW_IMAGES || k.images.iter().map(|i| i.bytes).sum::<usize>() > SHADOW_BYTES {
            let Some(oldest) = k.images.iter().enumerate().min_by_key(|(_, i)| i.used).map(|(n, _)| n) else { break };
            if k.images.len() == 1 {
                break;
            }
            k.images.swap_remove(oldest);
        }
    });
    Some(image)
}

/// What a frame may spend on rendering textures inside it, in µs (one render always
/// fits; either renderer): the children that would take more go on waiting.
const GPU_BUDGET_US: f64 = 4000.0;
/// Frames a child is drawn without a texture at its zoom (from the zoom next to it, or
/// live) before one is rendered inside a frame (either renderer).
const WAIT_FRAMES: u32 = 8;
/// The fixed cost of a GPU render guessed before one was timed, and the least cost per
/// pixel planned with, µs.
const GPU_FIRST_FIXED_US: f64 = 3000.0;
const GPU_MIN_PER_PIXEL_US: f64 = 0.001;
/// The most the guess of a GPU render's cost is raised above its line, µs.
const MAX_MARGIN_US: f64 = 5000.0;

/// A GPU render's cost in µs against its pixels: a straight line fitted to the renders
/// timed (the older ones counting less), and a margin above it, a high mark of how far
/// renders went over the line that comes down slowly (a render that costs more than
/// guessed makes the frame late, one that costs less only waits).
#[derive(Clone, Copy, Default)]
struct Fit {
    /// Decayed sums: weight, pixels, µs, pixels², pixels × µs.
    n: f64,
    x: f64,
    y: f64,
    xx: f64,
    xy: f64,
    margin: f64,
}

impl Fit {
    /// The fixed cost and the cost per pixel.
    fn line(&self) -> (f64, f64) {
        if self.n == 0.0 {
            return (GPU_FIRST_FIXED_US, GPU_MIN_PER_PIXEL_US);
        }
        let (mx, my) = (self.x / self.n, self.y / self.n);
        let var = self.xx / self.n - mx * mx;
        let slope = if var > 1.0 { ((self.xy / self.n - mx * my) / var).max(GPU_MIN_PER_PIXEL_US) } else { GPU_MIN_PER_PIXEL_US };
        ((my - slope * mx).max(0.0), slope)
    }

    fn guess(&self, px: f64) -> f64 {
        let (fixed, per_pixel) = self.line();
        fixed + per_pixel * px + self.margin
    }

    /// A render was put off for lack of time: the guess comes down by a tenth (a render
    /// that cost much more than the next ones, such as the first, would otherwise keep
    /// every render off, and none would be timed to correct it).
    fn put_off(&mut self) {
        self.margin *= 0.9;
        self.y *= 0.9;
        self.xy *= 0.9;
    }

    fn learn(&mut self, px: f64, us: f64) {
        let (fixed, per_pixel) = self.line();
        let over = if self.n == 0.0 { 0.0 } else { us - (fixed + per_pixel * px) };
        self.margin = (self.margin * 0.9).max(over.min(MAX_MARGIN_US));
        let d = 0.95;
        self.n = self.n * d + 1.0;
        self.x = self.x * d + px;
        self.y = self.y * d + us;
        self.xx = self.xx * d + px * px;
        self.xy = self.xy * d + px * us;
    }
}
/// The side of a batch's texture, in pixels, and the empty pixels around each child in it
/// (so that a texture drawn smaller or larger than its pixels doesn't blend in its
/// neighbour's edge).
const ATLAS_SIDE: f32 = 4096.0;
const ATLAS_GAP: f32 = 2.0;

/// A frame of a frame clock, the clock held weakly: a window's clock made after another
/// one went may get its address, and counts its frames from 0 again, so a clock's
/// address and a frame's number don't tell a frame of the old clock from one of the new.
#[derive(Default)]
struct ClockFrame {
    clock: glib::WeakRef<gdk::FrameClock>,
    frame: i64,
}

impl ClockFrame {
    fn new(clock: &gdk::FrameClock, frame: i64) -> Self {
        ClockFrame { clock: clock.downgrade(), frame }
    }

    /// The frames after this one of `clock` up to `frame` (`None`: another clock's).
    fn to(&self, clock: &gdk::FrameClock, frame: i64) -> Option<i64> {
        self.clock.upgrade().is_some_and(|c| c == *clock).then(|| frame - self.frame)
    }
}

#[derive(Default)]
struct Gpu {
    /// The frame and the µs spent on renders in it.
    frame: RefCell<ClockFrame>,
    spent: Cell<f64>,
    /// What a render costs, from the ones timed.
    fit: Cell<Fit>,
    /// The scaled children drawn from textures, either renderer (dropped as they go).
    states: RefCell<Vec<Weak<RefCell<State>>>>,
    /// Renders (batches), textures rendered, and the times a child was drawn another way
    /// for lack of time in its frame.
    counts: Cell<(u64, u64, u64)>,
    /// The budget, changed only by tests.
    budget: Cell<Option<f64>>,
    scheduled: Cell<bool>,
    /// The frame children last waited for a texture in, how many did, and how many did in
    /// the frame before it (of that frame's clock).
    waits: RefCell<(ClockFrame, u32, u32)>,
    /// The last frame asked whether it is a layout change, and the answer (see
    /// [`layout_change`]).
    layout: RefCell<(ClockFrame, bool)>,
    /// The last frame asked whether it came late, its frame time and the answer (see
    /// [`late`]).
    beat: RefCell<(ClockFrame, i64, bool)>,
}

thread_local! {
    /// Textures dropped without being drawn: their child drew anew first (this thread).
    static UNUSED: Cell<u64> = const { Cell::new(0) };
}

/// Textures rendered and dropped without being drawn, as their child drew anew before
/// (this thread).
pub(crate) fn unused_count() -> u64 {
    UNUSED.with(Cell::get)
}

/// Whether `frame` of `widget`'s frame clock is a layout change for the scaled children
/// (either renderer): one of them (drawn in the last frame or this one) is laid out at
/// a new size in it, whether it was drawn in it yet or not (the layout is done before
/// the drawing). Asked once a frame (the layout doesn't change while it is drawn).
fn layout_change(widget: &gtk::Widget, frame: i64) -> bool {
    let Some(clock) = widget.frame_clock() else { return false };
    GPU.with(|g| {
        {
            let (asked, answer) = &*g.layout.borrow();
            if asked.to(&clock, frame) == Some(0) {
                return *answer;
            }
        }
        g.states.borrow_mut().retain(|w| w.strong_count() > 0);
        let answer = g.states.borrow().iter().filter_map(Weak::upgrade).any(|other| {
            // (The child asking is borrowed: it knows its own size.)
            let Ok(o) = other.try_borrow() else { return false };
            let Some(seen) = o.seen.as_ref() else { return false };
            if !seen.widget.upgrade().and_then(|w| w.frame_clock()).is_some_and(|c| c == clock) {
                return false;
            }
            match frame - seen.frame {
                // Drawn in this frame already: whether it came with a new size.
                0 => o.resized_in == Some(frame),
                // Not yet: whether it is laid out at another size than in its last frame.
                1 => seen.child.upgrade().is_some_and(|c| Some((c.width(), c.height())) != o.size),
                _ => false,
            }
        });
        *g.layout.borrow_mut() = (ClockFrame::new(&clock, frame), answer);
        answer
    })
}

/// Whether the frame being drawn on `widget`'s frame clock came late: its frame time a
/// refresh and a half or more after the one of the frame before (Cairo, for the wait
/// before a render inside a frame: where frames miss refreshes anyway, one longer frame
/// costs no more of them than drawing live, and the frames after it drawn from textures
/// catch up). Not late without the frame before (its time not seen). Asked once a frame.
fn late(widget: &gtk::Widget) -> bool {
    let Some(clock) = widget.frame_clock() else { return false };
    let (frame, time) = (clock.frame_counter(), clock.frame_time());
    GPU.with(|g| {
        let mut beat = g.beat.borrow_mut();
        let to = beat.0.to(&clock, frame);
        if to == Some(0) {
            return beat.2;
        }
        let (interval, _) = clock.refresh_info(time);
        let interval = if interval > 0 { interval } else { 16_667 };
        let late = to == Some(1) && time - beat.1 >= interval * 3 / 2;
        *beat = (ClockFrame::new(&clock, frame), time, late);
        late
    })
}

thread_local! {
    static GPU: Gpu = Gpu::default();
}

/// Put `state` in the list of scaled children (see [`Gpu::states`]), and let go of the
/// children gone (a child that settles and moves again is listed again: with Cairo
/// nothing else would let go of them).
fn list(state: &Rc<RefCell<State>>) {
    GPU.with(|g| {
        let mut states = g.states.borrow_mut();
        states.retain(|w| w.strong_count() > 0);
        states.push(Rc::downgrade(state));
    });
}

/// GPU renders (each a batch of children's textures), textures rendered, and the times a
/// child was drawn from a texture at another zoom or live for lack of time in its frame
/// (this thread).
pub(crate) fn gpu_counts() -> (u64, u64, u64) {
    GPU.with(|g| g.counts.get())
}

/// Set the budget for textures rendered inside a frame (µs; `None`: the default; either
/// renderer). Tests.
pub(crate) fn set_gpu_budget(us: Option<f64>) {
    GPU.with(|g| g.budget.set(us));
}

fn gpu_count_put_off(widget: &gtk::Widget) {
    GPU.with(|g| {
        let (r, t, p) = g.counts.get();
        g.counts.set((r, t, p + 1));
        let Some(clock) = widget.frame_clock() else { return };
        let frame = clock.frame_counter();
        let mut waits = g.waits.borrow_mut();
        let (f, now, _) = &mut *waits;
        match f.to(&clock, frame) {
            Some(0) => *now += 1,
            to => *waits = (ClockFrame::new(&clock, frame), 1, if to == Some(1) { *now } else { 0 }),
        }
    });
}

/// Whether no child waited for a texture in the frame before this one (GPU): a frame
/// after one where children were drawn live or from another zoom is likely as heavy, and
/// a render inside it would make it longer still.
fn gpu_calm(widget: &gtk::Widget) -> bool {
    let Some(clock) = widget.frame_clock() else { return true };
    GPU.with(|g| {
        let (f, now, last) = &*g.waits.borrow();
        match f.to(&clock, clock.frame_counter()) {
            Some(0) => *last == 0,
            Some(1) => *now == 0,
            _ => true,
        }
    })
}

/// A texture to render: a child's drawing at a zoom over what it covers.
struct Item {
    key: gsk::RenderNode,
    node: gsk::RenderNode,
    zoom: f64,
    covers: graphene::Rect,
}

/// The textures the GPU children want (but `except`'s), drawn with `renderer`: for the
/// scale each will be at in its next frame when it has none for it (`false` first), and
/// the next zoom when its scale gets there within [`AHEAD_FRAMES`] (`true`); with their
/// pixels. Only children drawn in the last frame or this one; inside a frame (`except`
/// given), not those whose new drawing is drawn live in it for a layout change, nor those
/// not drawn yet in it that drew anew since their last frame.
fn wanted(g: &Gpu, except: Option<&Rc<RefCell<State>>>, renderer: &gsk::Renderer) -> Vec<(bool, f64, Weak<RefCell<State>>, Item)> {
    let mut out = Vec::new();
    g.states.borrow_mut().retain(|w| w.strong_count() > 0);
    // (Not borrowed while looking: [`current`] may draw a child, and children of its.)
    let states: Vec<_> = g.states.borrow().iter().filter_map(Weak::upgrade).collect();
    for other in states {
        if except.is_some_and(|e| Rc::ptr_eq(&other, e)) {
            continue;
        }
        let Ok(o) = other.try_borrow() else { continue };
        let Some(seen) = o.seen.as_ref() else { continue };
        // A drawing that changes in every frame would waste it (as with Cairo).
        if !o.held && o.wasted >= WASTED_LIMIT {
            continue;
        }
        let Some(w) = seen.widget.upgrade() else { continue };
        let Some(clock) = w.frame_clock() else { continue };
        if seen.frame < clock.frame_counter() - 1 || w.native().and_then(|n| n.renderer()).is_none_or(|r| r != *renderer) {
            continue;
        }
        // Inside a frame, not one whose new drawing is drawn live in it for a layout change
        // (rendered after it).
        if except.is_some() && o.live_in == Some(clock.frame_counter()) {
            continue;
        }
        let key = &seen.key;
        // Where its scale will be in the next frame it is drawn in.
        let s1 = o.last_scale.unwrap_or(1.0) + o.last_step;
        if unscaled((s1, s1)) {
            continue;
        }
        let has = |z: f64| o.kept.iter().any(|k| k.key.as_ptr() == key.as_ptr() && k.zoom == z && k.covers.contains_rect(&seen.covers));
        let fitting = o.kept.iter().find(|k| k.key.as_ptr() == key.as_ptr() && fits(k.zoom, s1));
        let (soon, zoom) = match fitting {
            None => (false, zoom_for(s1)),
            Some(k) if o.last_step != 0.0 && !fits(k.zoom, s1 + o.last_step * AHEAD_FRAMES) => {
                let next = next_zoom(k.zoom, o.last_step > 0.0);
                (true, (next <= MAX_ZOOM * 1.0001).then_some(next))
            }
            Some(_) => continue,
        };
        let Some(zoom) = zoom.filter(|z| !has(*z)) else { continue };
        let Some((_, _, bw, bh, _)) = device_box(&w, zoom, seen.covers) else { continue };
        // Inside a frame, not one not drawn yet in it whose drawing is no longer the one of
        // its last frame (it drew anew, as a layout change may make it: rendered for
        // nothing).
        if except.is_some() && seen.frame < clock.frame_counter() && !current(seen) {
            continue;
        }
        out.push((soon, bw as f64 * bh as f64, Rc::downgrade(&other), Item { key: key.clone(), node: seen.node.clone(), zoom, covers: seen.covers }));
    }
    out.sort_by_key(|o| o.0);
    out
}

/// Whether `seen` (a child's drawing in its last frame) is still the child's drawing: GTK
/// keeps a widget's node until it draws anew, and its parent's `snapshot_child` (which
/// draws it now if it has to: it is drawn later in this frame anyway) gives that node
/// under the child's transform.
fn current(seen: &Seen) -> bool {
    let Some(child) = seen.child.upgrade() else { return false };
    let Some(parent) = child.parent() else { return false };
    let snapshot = gtk::Snapshot::new();
    parent.snapshot_child(&child, &snapshot);
    let Some(mut node) = snapshot.to_node() else { return false };
    loop {
        if node.as_ptr() == seen.key.as_ptr() {
            return true;
        }
        node = if let Some(t) = node.downcast_ref::<gsk::TransformNode>() {
            t.child()
        } else if let Some(c) = node.downcast_ref::<gsk::ContainerNode>()
            && c.n_children() == 1
        {
            c.child(0)
        } else {
            return false;
        };
    }
}

/// Render `first` (the child of `state`, drawn now) inside the frame with a GPU renderer,
/// if it fits in what is left of this frame's budget (the first render of a frame always
/// does), and with it the other children's textures [`wanted`] as far as the budget
/// allows: a render costs a few ms whatever its size (GTK waits for the GPU to finish
/// it), so one render holds them all. Returns `first`'s.
fn gpu_batch(state: &Rc<RefCell<State>>, widget: &gtk::Widget, renderer: &gsk::Renderer, first: Item) -> Option<gsk::RenderNode> {
    let clock = widget.frame_clock()?;
    GPU.with(|g| {
        let (spent, budget) = frame_budget(g, &clock);
        let fit = g.fit.get();
        let (_, _, w, h, _) = device_box(widget, first.zoom, first.covers)?;
        let mut px = w as f64 * h as f64;
        if spent > 0.0 && spent + fit.guess(px) > budget {
            return None;
        }
        let mut items = vec![(None, first)];
        for (_, more, owner, item) in wanted(g, Some(state), renderer) {
            if spent + fit.guess(px + more) <= budget {
                px += more;
                items.push((Some(owner), item));
            }
        }
        let took = render_batch(g, widget, renderer, items)?;
        g.spent.set(spent + took.1.max(1.0));
        took.0
    })
}

/// What was spent on renders inside the frame being drawn on `clock` so far, and what it
/// may spend (µs; either renderer).
fn frame_budget(g: &Gpu, clock: &gdk::FrameClock) -> (f64, f64) {
    let frame = clock.frame_counter();
    if g.frame.borrow().to(clock, frame) != Some(0) {
        *g.frame.borrow_mut() = ClockFrame::new(clock, frame);
        g.spent.set(0.0);
    }
    (g.spent.get(), g.budget.get().unwrap_or(GPU_BUDGET_US))
}

/// Schedule [`gpu_between_frames`] after the frame being drawn.
fn gpu_schedule() {
    GPU.with(|g| {
        if !g.scheduled.replace(true) {
            glib::idle_add_local_full(glib::Priority::DEFAULT_IDLE, || {
                gpu_between_frames();
                glib::ControlFlow::Break
            });
        }
    });
}

/// After a frame, with a GPU renderer: render the textures [`wanted`] in one batch, as
/// many as fit before the next frame (its predicted start, less [`SPARE_US`]) by what
/// renders cost so far. What doesn't fit waits for the next time between frames, or
/// for the frame (see [`WAIT_FRAMES`]).
fn gpu_between_frames() {
    GPU.with(|g| {
        g.scheduled.set(false);
        // (A GPU child's: the Cairo children are listed too, for [`layout_change`].)
        let Some(first) = g.states.borrow().iter().filter_map(Weak::upgrade).find_map(|s| {
            let st = s.try_borrow().ok()?;
            let w = st.seen.as_ref()?.widget.upgrade()?;
            w.native()?.renderer().is_some_and(|r| !r.is::<gsk::CairoRenderer>()).then_some(w)
        }) else {
            return;
        };
        let Some(renderer) = first.native().and_then(|n| n.renderer()) else { return };
        let Some(clock) = first.frame_clock() else { return };
        let all = wanted(g, None, &renderer);
        if all.is_empty() {
            return;
        }
        let slack = (next_frame_start(&clock) - glib::monotonic_time() - SPARE_US) as f64;
        let fit = g.fit.get();
        let mut px = 0.0;
        let mut items = Vec::new();
        for (_, more, owner, item) in all {
            if fit.guess(px + more) <= slack {
                px += more;
                items.push((Some(owner), item));
            }
        }
        if items.is_empty() {
            // Not even one: a guess kept high by a slow render comes down as renders are
            // put off too, or nothing would be rendered to learn from again.
            let mut fit = g.fit.get();
            fit.put_off();
            g.fit.set(fit);
            let (r, t, p) = g.counts.get();
            g.counts.set((r, t, p + 1));
            return;
        }
        render_batch(g, &first, &renderer, items);
    })
}

/// Render `items` in one texture with `renderer` (each in its part of it, a shelf at a
/// time), give each other child its texture, and learn from the time it took. Returns the
/// texture of the item with no owner (the child drawn now) and the time, µs.
fn render_batch(g: &Gpu, widget: &gtk::Widget, renderer: &gsk::Renderer, items: Vec<(Option<Weak<RefCell<State>>>, Item)>) -> Option<(Option<gsk::RenderNode>, f64)> {
    // Shelves of a texture ATLAS_SIDE wide, in the order asked (the first always in).
    let mut placed = Vec::new();
    let (mut x, mut y, mut shelf, mut width) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for (owner, item) in items {
        let Some((x0, y0, w, h, z)) = device_box(widget, item.zoom, item.covers) else { continue };
        if x > 0.0 && x + w > ATLAS_SIDE {
            (x, y, shelf) = (0.0, y + shelf + ATLAS_GAP, 0.0);
        }
        if y + h > ATLAS_SIDE {
            continue;
        }
        placed.push((owner, item, (x0, y0, w, h, z), (x, y)));
        x += w + ATLAS_GAP;
        width = width.max(x - ATLAS_GAP);
        shelf = shelf.max(h);
    }
    if placed.is_empty() {
        return None;
    }
    let height = y + shelf;
    let snapshot = gtk::Snapshot::new();
    for (_, item, (x0, y0, w, h, z), (ax, ay)) in &placed {
        snapshot.save();
        snapshot.push_clip(&graphene::Rect::new(*ax, *ay, *w, *h));
        snapshot.translate(&graphene::Point::new(ax - x0, ay - y0));
        snapshot.scale(*z, *z);
        snapshot.append_node(&item.node);
        snapshot.pop();
        snapshot.restore();
    }
    let start = glib::monotonic_time();
    let texture = renderer.render_texture(snapshot.to_node()?, Some(&graphene::Rect::new(0.0, 0.0, width, height)));
    let took = (glib::monotonic_time() - start) as f64;
    let pixels: f64 = placed.iter().map(|(_, _, (_, _, w, h, _), _)| (*w * *h) as f64).sum();
    let mut fit = g.fit.get();
    fit.learn(pixels, took);
    g.fit.set(fit);
    let (r, t, p) = g.counts.get();
    g.counts.set((r + 1, t + placed.len() as u64, p));
    let mut result = None;
    for (owner, item, (x0, y0, w, h, z), (ax, ay)) in placed {
        let bounds = graphene::Rect::new(x0 / z, y0 / z, w / z, h / z);
        let image: gsk::RenderNode = if width == w && height == h {
            gsk::TextureNode::new(&texture, &bounds).upcast()
        } else {
            // The whole texture, placed so that this child's part of it is at its box.
            let all = graphene::Rect::new((x0 - ax) / z, (y0 - ay) / z, width / z, height / z);
            gsk::ClipNode::new(gsk::TextureNode::new(&texture, &all), &bounds).upcast()
        };
        match owner {
            None => result = Some(image),
            Some(o) => {
                if let Some(o) = o.upgrade() {
                    let mut o = o.borrow_mut();
                    o.kept.retain(|k| k.zoom != item.zoom);
                    o.kept.push(Kept { key: item.key, image, zoom: item.zoom, covers: item.covers, used: false });
                }
            }
        }
    }
    Some((result, took))
}

/// A texture to render after the frame (Cairo), a band of rows at a time.
struct Job {
    state: Weak<RefCell<State>>,
    widget: glib::WeakRef<gtk::Widget>,
    key: gsk::RenderNode,
    node: gsk::RenderNode,
    zoom: f64,
    covers: graphene::Rect,
    /// When the frame after the last one that asked is expected to start (µs).
    frame: i64,
    /// The texture so far.
    partial: Option<Partial>,
    /// The times between frames it was worked on or put off in.
    gaps: u32,
}

#[derive(Default)]
struct Ahead {
    jobs: RefCell<Vec<Job>>,
    scheduled: Cell<bool>,
    sweep: Cell<bool>,
    /// Measured cost of a render per pixel, µs (0: none timed yet).
    per_pixel: Cell<f64>,
    /// The cost of a band whatever its rows per pixel of the whole texture, as measured
    /// for the children so far (µs; 0: none yet): the guess for a child not timed yet.
    whole: Cell<f64>,
    /// The time there was between frames, µs (0: not seen yet).
    slack: Cell<f64>,
    /// Textures rendered between frames, the µs spent on them, and the times a render
    /// was put off to after the next frame for lack of time.
    counts: Cell<(u64, u64, u64)>,
}

thread_local! {
    static AHEAD: Ahead = Ahead::default();
}

/// Textures rendered between frames, the time spent on them (µs) and the times a render
/// was put off to after the next frame for lack of time, since the start (this thread).
pub(crate) fn ahead_counts() -> (u64, u64, u64) {
    AHEAD.with(|a| a.counts.get())
}

/// The fewest rows rendered at once.
const MIN_ROWS: i32 = 8;

/// How far, in device pixels, a band's nodes are looked for past it: a text node's glyphs,
/// hinted, reach a pixel or two past its bounds (see [`cull`]).
const REACH_ROWS: f32 = 8.0;

/// The most rows a band between frames has (0: as many as the time allows); tests.
static BAND_ROWS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// Whether a texture drawn in several bands is checked against the one drawn in one; tests.
static CHECK_BANDS: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Textures checked, those that weren't the same bytes, and the checked ones finished
    /// inside a frame (see [`set_check_bands`]).
    static BAND_CHECKS: Cell<(u64, u64, u64)> = const { Cell::new((0, 0, 0)) };
}

pub(crate) fn set_band_rows(rows: Option<i32>) {
    BAND_ROWS.store(rows.unwrap_or(0).max(0), Ordering::Relaxed);
}

/// Check every texture drawn in several bands against the same texture drawn in one, as
/// it is finished (counted in [`band_checks`]); tests.
pub(crate) fn set_check_bands(on: bool) {
    CHECK_BANDS.store(on, Ordering::Relaxed);
}

pub(crate) fn band_checks() -> (u64, u64, u64) {
    BAND_CHECKS.with(Cell::get)
}

thread_local! {
    /// Where the last texture checked that wasn't the same bytes differed.
    static BAND_DIFFERENCE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Where the last texture checked (see [`set_check_bands`]) that wasn't the same bytes
/// differed.
pub(crate) fn band_difference() -> Option<String> {
    BAND_DIFFERENCE.with(|d| d.borrow().clone())
}

/// Ask for a texture of `node` at `zoom` covering `covers` (with `need` in it) after this
/// frame; a render of the same drawing and zoom on its way goes on if it covers `need`.
fn queue(state: &Rc<RefCell<State>>, widget: &gtk::Widget, key: &gsk::RenderNode, node: &gsk::RenderNode, zoom: f64, covers: graphene::Rect, need: graphene::Rect) {
    let Some(clock) = widget.frame_clock() else { return };
    let frame = next_frame_start(&clock);
    let weak = Rc::downgrade(state);
    AHEAD.with(|a| {
        let mut jobs = a.jobs.borrow_mut();
        let same = |j: &Job| j.state.ptr_eq(&weak) && j.zoom == zoom;
        if let Some(j) = jobs.iter_mut().find(|j| same(j) && j.key.as_ptr() == key.as_ptr() && j.covers.contains_rect(&need)) {
            j.frame = frame;
        } else {
            jobs.retain(|j| !same(j));
            jobs.push(Job {
                state: weak,
                widget: widget.downgrade(),
                key: key.clone(),
                node: node.clone(),
                zoom,
                covers,
                frame,
                partial: None,
                gaps: 0,
            });
        }
        drop(jobs);
        schedule(a);
    });
}

/// Run [`run_ahead`] after the frame being drawn (below the frame clock's priority).
fn schedule(a: &Ahead) {
    if !a.scheduled.replace(true) {
        glib::idle_add_local_full(glib::Priority::DEFAULT_IDLE, || {
            run_ahead();
            glib::ControlFlow::Break
        });
    }
}

/// Drop renders left waiting whose child went or drew anew, when no frame asked again
/// for a while (the animation ended).
fn sweep_later(a: &Ahead) {
    if !a.sweep.replace(true) {
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), || {
            AHEAD.with(|a| {
                a.sweep.set(false);
                a.jobs.borrow_mut().retain(|j| {
                    j.state.upgrade().is_some_and(|s| s.borrow().last.as_ref().is_some_and(|l| l.as_ptr() == j.key.as_ptr()))
                });
                if !a.jobs.borrow().is_empty() {
                    sweep_later(a);
                }
            });
        });
    }
}

/// About how many frames a texture of `area` pixels takes to render between frames, from
/// what renders and the time between frames cost so far (1 to [`MAX_FRAMES`]; 1 before
/// anything was measured).
fn frames_to_render(area: f64, whole_us: Option<f64>) -> f64 {
    AHEAD.with(|a| {
        // Nothing measured yet: one frame (the time before the next decides).
        let (per_pixel, slack) = (a.per_pixel.get(), a.slack.get());
        if per_pixel == 0.0 || slack == 0.0 {
            return 1.0;
        }
        let whole = whole_us.unwrap_or(a.whole.get());
        let slack = slack.max(1000.0);
        // A band per frame, each with the whole-texture part.
        let rows_cost = per_pixel * area * 1.5;
        let bands = (rows_cost / slack).ceil().max(1.0);
        ((rows_cost + bands * whole * area * 1.5) / slack).ceil().clamp(1.0, MAX_FRAMES as f64)
    })
}

/// When the frame after the one being drawn is expected to start (µs, monotonic): a
/// refresh before this one's predicted time on screen (measured in the headless shell:
/// the next frame's drawing starts 14–16 ms before it, light frames or heavy). Without
/// a prediction, the frame time: the next frame may start any time after it.
pub(crate) fn next_frame_start(clock: &gdk::FrameClock) -> i64 {
    let time = clock.frame_time();
    let (interval, _) = clock.refresh_info(time);
    let interval = if interval > 0 { interval } else { 16_667 };
    match clock.current_timings().map(|t| t.predicted_presentation_time()) {
        Some(p) if p > 0 => p - interval,
        _ => time,
    }
}

/// Render the waiting textures, a band of rows at a time, as far as the time before the
/// next frame allows (each band timed, to learn what a pixel costs); what is left goes
/// on after the next frame.
fn run_ahead() {
    AHEAD.with(|a| {
        a.scheduled.set(false);
        let mut jobs = a.jobs.take().into_iter();
        let mut first = true;
        let mut left = Vec::new();
        while let Some(mut job) = jobs.next() {
            let Some(state) = job.state.upgrade() else { continue };
            {
                let st = state.borrow();
                // The drawing changed since, a texture is there already, or the scale
                // went past the zoom and away from it.
                let s = st.last_scale.unwrap_or(1.0);
                let left_behind = (job.zoom * 1.02 < s && st.last_step > 0.0) || (job.zoom / STEP * 0.98 > s && st.last_step < 0.0);
                if st.last.as_ref().is_none_or(|l| l.as_ptr() != job.key.as_ptr())
                    || left_behind
                    || st.kept.iter().any(|k| k.key.as_ptr() == job.key.as_ptr() && k.zoom == job.zoom && k.covers.contains_rect(&job.covers))
                {
                    continue;
                }
            }
            job.gaps += 1;
            if job.gaps > MAX_FRAMES {
                state.borrow_mut().resting = REST_FRAMES;
                continue;
            }
            let Some(widget) = job.widget.upgrade() else { continue };
            let Some((x0, y0, w, h, z)) = device_box(&widget, job.zoom, job.covers) else { continue };
            let (w, h) = (w as i32, h as i32);
            if job.partial.is_none() {
                let Some(partial) = Partial::new((x0, y0, w as f32, h as f32, z)) else { continue };
                job.partial = Some(partial);
            }
            let mut partial = job.partial.take().expect("made above");
            let mut out_of_time = false;
            while partial.done < h {
                let done = partial.done;
                let now = glib::monotonic_time();
                let until = job.frame;
                if std::mem::take(&mut first) {
                    let slack = (until - now - SPARE_US).max(0) as f64;
                    a.slack.set(match a.slack.get() {
                        0.0 => slack,
                        l => l * 0.8 + slack * 0.2,
                    });
                }
                let per_pixel = match a.per_pixel.get() {
                    0.0 => FIRST_GUESS_US,
                    p => p.max(MIN_PER_PIXEL_US),
                };
                let area = w as f64 * h as f64;
                let known = state.borrow().whole_us;
                let whole = known.unwrap_or(a.whole.get());
                let time = (until - now - SPARE_US) as f64 - FIXED_US - whole * area * 1.5;
                let fits = ((time / (per_pixel * w as f64 * 1.5)).floor() as i32).min(h - done);
                let most = BAND_ROWS.load(Ordering::Relaxed);
                let rows = if most > 0 { fits.min(most.max(MIN_ROWS)) } else { fits };
                if rows < MIN_ROWS.min(h - done) {
                    out_of_time = true;
                    break;
                }
                // Not to end inside a part GSK draws from the clip's extents, a band may
                // have to go on past these rows (see [`Partial`]): then it waits for a
                // time between frames that has room for it.
                if partial.end(&job.node, rows) > done + fits {
                    out_of_time = true;
                    break;
                }
                let drawn = partial.draw(&job.node, rows);
                let took = glib::monotonic_time() - now;
                let Some(rows) = drawn else { break };
                // What the rows cost, and what the rest did: learn the second for this
                // child, the first for all.
                let px = rows as f64 * w as f64;
                let measured = (took as f64 - FIXED_US - per_pixel * px).max(0.0) / area;
                // High marks that come down slowly: a render that costs more than
                // guessed makes the next frame late, one that costs less only waits.
                let whole = known.map_or(measured, |f| (f * 0.8).max(measured));
                state.borrow_mut().whole_us = Some(whole);
                a.whole.set((a.whole.get() * 0.95).max(whole));
                if known.is_some() {
                    let rate = (took as f64 - FIXED_US - whole * area).max(0.0) / px;
                    a.per_pixel.set((a.per_pixel.get() * 0.9).max(rate));
                }
                let (renders, us, put_off) = a.counts.get();
                a.counts.set((renders, us + took as u64, put_off));
            }
            if out_of_time {
                let (renders, us, put_off) = a.counts.get();
                a.counts.set((renders, us, put_off + 1));
                // The guesses come down a little when a render is put off, as on the GPU:
                // a band that cost much more than the next ones (the first glyphs drawn,
                // the thread put aside) would otherwise keep every render off, and none
                // would be timed to bring them down again.
                a.whole.set(a.whole.get() * 0.9);
                let mut st = state.borrow_mut();
                st.whole_us = st.whole_us.map(|w| w * 0.9);
                drop(st);
                job.partial = Some(partial);
                left.push(job);
                // No time for any other either.
                left.extend(jobs.by_ref());
                break;
            }
            if partial.done < h {
                continue;
            }
            partial.check(&job.node, false);
            let Some(image) = partial.finished() else { continue };
            let (renders, us, put_off) = a.counts.get();
            a.counts.set((renders + 1, us, put_off));
            let mut st = state.borrow_mut();
            st.kept.retain(|k| k.zoom != job.zoom);
            st.kept.push(Kept { key: job.key, image, zoom: job.zoom, covers: job.covers, used: false });
        }
        if !left.is_empty() {
            let mut jobs = a.jobs.borrow_mut();
            left.append(&mut jobs);
            *jobs = left;
            drop(jobs);
            // Again after the next frame, which asks again (this frame clock's beat may
            // not be the next frame's: no guess from the clock alone).
            sweep_later(a);
        }
    });
}

/// A surface for a texture (Cairo) of the box `(x0, y0, w, h, z)` (see [`device_box`]),
/// drawn on in the child's coordinates.
///
/// Cairo draws the first thing on a surface it knows is clear as a copy rather than over
/// it (a level apart where a clip's edge is between pixels). GSK draws a frame on a
/// surface that isn't (GDK clears its damage with a fill), so the texture's surface is
/// marked as drawn on from the start: every band, the first or not, is then drawn as
/// GSK draws it in a frame.
fn new_surface((x0, y0, w, h, z): (f32, f32, f32, f32, f32)) -> Option<cairo::ImageSurface> {
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).ok()?;
    surface.set_device_scale(z as f64, z as f64);
    surface.set_device_offset(-x0 as f64, -y0 as f64);
    surface.mark_dirty();
    Some(surface)
}

/// A texture (Cairo) drawn a band of rows at a time, from the top: GSK's drawing of the
/// child at its zoom, the same bytes whatever the bands.
///
/// GSK draws some nodes from the extents of the clip it is given, not only through it: a
/// blurred shadow is blurred on a surface the size of the clip (and its blur's reach), so
/// a band's clip cut the blur's source short near the band's edges (up to 76 of 255 apart
/// from the texture drawn in one band, in bands of a row), and cairo replays a Cairo node
/// (a shadow drawn from images, a drawing area) into an image the size of the clip, a
/// level or more apart at a band's edges, and text through a clip is drawn otherwise. So
/// a band clips only the nodes GSK draws the same whatever the clip, and draws the
/// others that cross its edges whole (see [`cull`]: a line of text is drawn in each band
/// it crosses), on a surface like the texture's from which only its rows are copied. A
/// blurred outset shadow, costly to draw whole in every band it crosses, is clipped too,
/// and no band ends inside the rows where it is blurred from the clip's extents (see
/// [`clip_zones`]): a band that would is cut short before them, or, starting at them,
/// goes on to their end.
struct Partial {
    /// The texture so far.
    surface: cairo::ImageSurface,
    /// Its box (see [`device_box`]).
    area: (f32, f32, f32, f32, f32),
    /// The rows of it drawn.
    done: i32,
    /// The rows no band ends inside, in order and apart (found at the first band).
    zones: Option<Vec<(i32, i32)>>,
    /// The bands drawn.
    bands: u32,
    /// A surface like the texture's, for a band with nodes drawn whole (made when one is
    /// first).
    scratch: Option<cairo::ImageSurface>,
}

impl Partial {
    fn new(area: (f32, f32, f32, f32, f32)) -> Option<Self> {
        Some(Partial { surface: new_surface(area)?, area, done: 0, zones: None, bands: 0, scratch: None })
    }

    /// Where a band of `rows` rows of `node`'s texture from the rows drawn ends: there,
    /// or before or after so as not to end inside a part GSK draws from the clip's extents.
    fn end(&mut self, node: &gsk::RenderNode, rows: i32) -> i32 {
        let (_, y0, _, h, z) = self.area;
        let from = self.done;
        let zones = self.zones.get_or_insert_with(|| {
            let mut zones = Vec::new();
            clip_zones(node, &gsk::Transform::new(), (y0, z), &mut zones);
            zones.sort_unstable();
            let mut merged: Vec<(i32, i32)> = Vec::with_capacity(zones.len());
            for (lo, hi) in zones {
                match merged.last_mut() {
                    Some(last) if lo < last.1 => last.1 = last.1.max(hi),
                    _ => merged.push((lo, hi)),
                }
            }
            merged
        });
        let mut to = from.saturating_add(rows.max(1)).min(h as i32);
        // (The texture's last row ends a band whatever reaches past it.)
        if let Some(&(lo, hi)) = zones.iter().find(|(lo, hi)| *lo < to && to < *hi && to < h as i32) {
            to = if lo > from { lo } else { hi.min(h as i32) };
        }
        to
    }

    /// Draw the next `rows` rows of `node`'s texture, or fewer or more (see [`Partial::end`]):
    /// `node` culled to the band (see [`cull`]). The rows drawn; `None` if Cairo couldn't
    /// draw.
    fn draw(&mut self, node: &gsk::RenderNode, rows: i32) -> Option<i32> {
        let (x0, y0, w, h, z) = self.area;
        if self.done == 0 && rows >= h as i32 {
            // One band over the whole texture (a render inside a frame, or a small one):
            // GSK's drawing as it is, on the new surface (marked dirty, as GDK's is: see
            // [`new_surface`]); nothing to cull, no band rows to copy.
            node.draw(&cairo::Context::new(&self.surface).ok()?);
            self.done = h as i32;
            self.bands += 1;
            return Some(self.done);
        }
        let (from, to) = (self.done, self.end(node, rows));
        let band = graphene::Rect::new(x0 / z, (y0 + from as f32) / z, w / z, (to - from) as f32 / z);
        // (Ink past a node's bounds: text, hinted, reaches a pixel or two past them.)
        let m = REACH_ROWS / z;
        let reach = graphene::Rect::new(band.x() - m, band.y() - m, band.width() + 2.0 * m, band.height() + 2.0 * m);
        let mut whole = false;
        if let Some(part) = cull(node, &band, &reach, &mut whole) {
            if !whole {
                // (Each node inside the band, or clipped to it.)
                part.draw(&cairo::Context::new(&self.surface).ok()?);
            } else {
                // Some drawn whole: on a surface like the texture, the band's rows copied.
                if self.scratch.is_none() {
                    self.scratch = new_surface(self.area);
                }
                let scratch = self.scratch.as_mut()?;
                {
                    let cr = cairo::Context::new(&*scratch).ok()?;
                    // (What an earlier band left in these rows goes.)
                    cr.save().ok()?;
                    cr.rectangle(band.x() as f64, band.y() as f64, band.width() as f64, band.height() as f64);
                    cr.clip();
                    cr.set_operator(cairo::Operator::Clear);
                    cr.paint().ok()?;
                    cr.restore().ok()?;
                    part.draw(&cr);
                }
                scratch.flush();
                self.surface.flush();
                let stride = self.surface.stride() as usize;
                let (Ok(src), Ok(mut dst)) = (scratch.data(), self.surface.data()) else { return None };
                let (a, b) = (from as usize * stride, to as usize * stride);
                dst[a..b].copy_from_slice(&src[a..b]);
            }
        }
        self.done = to;
        self.bands += 1;
        Some(to - from)
    }

    /// With [`set_check_bands`] on, a texture drawn whole in several bands (`resumed`: the
    /// last one inside a frame) checked against `node` drawn in one (tests).
    fn check(&mut self, node: &gsk::RenderNode, resumed: bool) {
        if !CHECK_BANDS.load(Ordering::Relaxed) || self.bands < 2 {
            return;
        }
        let Some(mut one) = Partial::new(self.area) else { return };
        if one.draw(node, i32::MAX).is_none() {
            return;
        }
        self.surface.flush();
        one.surface.flush();
        let stride = self.surface.stride() as usize;
        let (x0, y0, w, h, z) = self.area;
        let same = match (self.surface.data(), one.surface.data()) {
            (Ok(a), Ok(b)) => {
                let differ: Vec<(usize, u8, u8)> = a.iter().zip(b.iter()).enumerate().filter(|(_, (x, y))| x != y).map(|(i, (x, y))| (i, *x, *y)).collect();
                if let Some(&(i, _, _)) = differ.first() {
                    let max = differ.iter().map(|d| d.1.abs_diff(d.2)).max().unwrap_or(0);
                    let rows: std::collections::BTreeSet<usize> = differ.iter().map(|d| d.0 / stride).collect();
                    let text = format!(
                        "{} bytes up to {max} apart, first at row {} column {}, rows {rows:?}; box {x0},{y0} {w}×{h} at {z}, {} bands, zones {:?}",
                        differ.len(),
                        i / stride,
                        (i % stride) / 4,
                        self.bands,
                        self.zones
                    );
                    BAND_DIFFERENCE.with(|d| *d.borrow_mut() = Some(text));
                }
                differ.is_empty()
            }
            _ => false,
        };
        BAND_CHECKS.with(|c| {
            let (checked, differed, in_frame) = c.get();
            c.set((checked + 1, differed + u64::from(!same), in_frame + u64::from(resumed)));
        });
    }

    /// The texture drawn whole as a node in the child's coordinates over its box.
    fn finished(&self) -> Option<gsk::RenderNode> {
        let (x0, y0, w, h, z) = self.area;
        self.surface.flush();
        let image = gsk::CairoNode::new(&graphene::Rect::new(x0 / z, y0 / z, w / z, h / z));
        let cr = image.draw_context();
        if cr.set_source_surface(&self.surface, 0.0, 0.0).is_err() || cr.paint().is_err() {
            return None;
        }
        drop(cr);
        Some(image.upcast())
    }
}

/// GSK's reach of a blur of `radius` (`gsk_cairo_blur_compute_pixels`), in the units it is
/// drawn in.
fn blur_reach(radius: f32) -> f32 {
    // (3 √(2π) / 4: three box blurs for a Gaussian, and their whole kernel.)
    (radius * 1.879_971_2 * 1.5 + 0.5).floor()
}

/// The rows (of a texture whose box starts at row `y0` at scale `z`, see [`device_box`])
/// of `node` (under `t`, in the child's coordinates) that no band of an outset shadow may
/// end inside, into `out`: a band's clip that holds them whole draws them as in a texture
/// drawn in one band (see [`Partial`]). They are its rows along its top and bottom
/// sides, with its rounded corners and its blur's reach: GSK blurs its top and bottom
/// sides across the rows on a surface the size of the clip (`gsk_cairo_shadow_draw_side`;
/// its left and right sides are blurred along one row, the same in any row, and its
/// middle isn't blurred), and a band's edge through its rounded outline (which GSK clips
/// it to) drew pixels there a level apart. (Leaving the corners out of a blurred one
/// left a pixel a level apart at scale 2, for next to no time saved.) Looks into the
/// nodes [`cull`] looks into (the others are drawn whole).
fn clip_zones(node: &gsk::RenderNode, t: &gsk::Transform, (y0, z): (f32, f32), out: &mut Vec<(i32, i32)>) {
    use gsk::RenderNodeType as T;
    let child = match node.node_type() {
        T::ContainerNode => {
            let n = node.downcast_ref::<gsk::ContainerNode>().expect("its type");
            for k in 0..n.n_children() {
                clip_zones(&n.child(k), t, (y0, z), out);
            }
            return;
        }
        T::TransformNode => {
            let n = node.downcast_ref::<gsk::TransformNode>().expect("its type");
            let t = t.clone().transform(Some(&n.transform()));
            clip_zones(&n.child(), &t, (y0, z), out);
            return;
        }
        T::ClipNode => node.downcast_ref::<gsk::ClipNode>().expect("its type").child(),
        T::RoundedClipNode => node.downcast_ref::<gsk::RoundedClipNode>().expect("its type").child(),
        T::OpacityNode => node.downcast_ref::<gsk::OpacityNode>().expect("its type").child(),
        T::DebugNode => node.downcast_ref::<gsk::DebugNode>().expect("its type").child(),
        T::OutsetShadowNode => {
            let n = node.downcast_ref::<gsk::OutsetShadowNode>().expect("its type");
            let outline = n.outline();
            let (o, c, s) = (outline.bounds(), outline.corner(), n.spread());
            // (Not blurred up to 1.)
            let r = if n.blur_radius() / 2.0 > 1.0 { blur_reach(n.blur_radius() / 2.0) } else { 0.0 };
            let (top, bottom) = (o.y() + n.dy() - s, o.y() + o.height() + n.dy() + s);
            let rounded_top = c[0].height().max(c[1].height()) + s.max(0.0);
            let rounded_bottom = c[2].height().max(c[3].height()) + s.max(0.0);
            let b = node.bounds();
            for zone in [
                graphene::Rect::new(b.x(), top - r - 1.0, b.width(), rounded_top + 2.0 * r + 2.0),
                graphene::Rect::new(b.x(), bottom - rounded_bottom - r - 1.0, b.width(), rounded_bottom + 2.0 * r + 2.0),
            ] {
                let b = t.transform_bounds(&zone);
                // (A row more each way for the clip's extents, rounded out to whole rows.)
                out.push(((b.y() * z - y0).floor() as i32 - 1, ((b.y() + b.height()) * z - y0).ceil() as i32 + 1));
            }
            return;
        }
        _ => return,
    };
    clip_zones(&child, t, (y0, z), out);
}

thread_local! {
    /// Textures rendered inside a frame with Cairo, and the µs spent on them.
    static IN_FRAME: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// With the Cairo renderer: textures rendered inside a frame after waiting, and the time
/// spent on them (µs), since the start (this thread).
pub(crate) fn in_frame_counts() -> (u64, u64) {
    IN_FRAME.with(Cell::get)
}

/// Render a texture of `node` (`state`'s child, drawn now from its drawing `key`) at `zoom`
/// over `covers` (with `need` in it) inside the frame with Cairo, the child having waited
/// [`WAIT_FRAMES`] late frames for one (see [`late`]): if it fits in what is left of the
/// frame's budget (the first render of a frame always does; shared with the GPU path's,
/// see [`gpu_batch`]). A render of the same drawing at that zoom begun between frames goes
/// on from the rows it has.
/// Returns the texture and what it covers.
///
/// It is drawn as between frames (see [`run_ahead`]: the same surface and drawing, the
/// rows left in one band), so the texture is the same. Unlike the GPU path, no other
/// child's texture comes with it: a Cairo render has no fixed cost to share, and each
/// child that waited renders its own in its turn, from its drawing of this frame (so
/// never from a stale one).
fn cairo_in_frame(
    state: &Rc<RefCell<State>>,
    widget: &gtk::Widget,
    key: &gsk::RenderNode,
    node: &gsk::RenderNode,
    zoom: f64,
    covers: graphene::Rect,
    need: graphene::Rect,
) -> Option<(gsk::RenderNode, graphene::Rect)> {
    let clock = widget.frame_clock()?;
    let (spent, budget) = GPU.with(|g| frame_budget(g, &clock));
    let weak = Rc::downgrade(state);
    let begun = |j: &Job| j.state.ptr_eq(&weak) && j.zoom == zoom && j.key.as_ptr() == key.as_ptr() && j.covers.contains_rect(&need) && j.partial.is_some();
    let (covers, done) = AHEAD.with(|a| {
        a.jobs.borrow().iter().find(|j| begun(j)).map_or((covers, 0), |j| (j.covers, j.partial.as_ref().map_or(0, |p| p.done)))
    });
    let (x0, y0, w, h, z) = device_box(widget, zoom, covers)?;
    // Its cost guessed as between frames (see [`run_ahead`]).
    let guess = AHEAD.with(|a| {
        let per_pixel = match a.per_pixel.get() {
            0.0 => FIRST_GUESS_US,
            p => p.max(MIN_PER_PIXEL_US),
        };
        let whole = state.borrow().whole_us.unwrap_or(a.whole.get());
        FIXED_US + (per_pixel * (h as f64 - done as f64) * w as f64 + whole * w as f64 * h as f64) * 1.5
    });
    if spent > 0.0 && spent + guess > budget {
        return None;
    }
    // A render begun goes on from the drawing it began with (the same child's drawing,
    // its blurred shadows maybe from images at another zoom: see [`lighten`]).
    let begun = AHEAD.with(|a| {
        let mut jobs = a.jobs.borrow_mut();
        let i = jobs.iter().position(begun)?;
        let job = jobs.remove(i);
        Some((job.node, job.partial?))
    });
    let start = glib::monotonic_time();
    let (node, mut partial) = match begun {
        Some((node, p)) => (node, p),
        None => (node.clone(), Partial::new((x0, y0, w, h, z))?),
    };
    let rows = h as i32 - partial.done;
    let resumed = partial.done > 0;
    let image = partial.draw(&node, rows).and_then(|_| {
        partial.check(&node, resumed);
        partial.finished()
    });
    let took = (glib::monotonic_time() - start) as f64;
    GPU.with(|g| g.spent.set(spent + took.max(1.0)));
    let image = image?;
    IN_FRAME.with(|c| {
        let (renders, us) = c.get();
        c.set((renders + 1, us + took as u64));
    });
    Some((image, covers))
}

/// What of `node` can be seen in `r` (its coordinates): the nodes outside left out, so
/// that drawing a band of it doesn't load and draw every glyph of the rest (the Cairo
/// renderer draws a text node whole, clipped or not). A colour or an outset shadow inside
/// `r` is kept as it is; one across its edge is clipped to it, as GSK draws them the same
/// whatever the clip (an outset shadow's bands keep their edges out of its rounded corners
/// and blur: see [`clip_zones`]). Any other node is kept whole if it reaches `reach` (`r`
/// with a margin) and `whole` set: its ink may pass its bounds (GSK bounds text by its
/// glyphs unhinted, cairo draws them hinted), so it has to be drawn on a surface of its
/// own, and clipped, these were drawn apart from the texture drawn in one band: text
/// (cairo draws a run of glyphs through a clip otherwise, up to 127 of 255 apart at the
/// glyphs' edges), a Cairo node (cairo replays its recording into an image the size of
/// the clip: a shadow drawn from images, a drawing area), and nodes GSK draws from the
/// clip's extents (a blur, a shadow of text, an inset shadow, a picture scaled with a
/// filter, a repeat); a border, a gradient and nodes not known here are kept whole too.
fn cull(node: &gsk::RenderNode, r: &graphene::Rect, reach: &graphene::Rect, whole: &mut bool) -> Option<gsk::RenderNode> {
    let bounds = node.bounds();
    bounds.intersection(reach)?;
    if r.contains_rect(&bounds) {
        if !clip_safe(node) {
            *whole = true;
        }
        return Some(node.clone());
    }
    use gsk::RenderNodeType as T;
    match node.node_type() {
        T::ContainerNode => {
            let n = node.downcast_ref::<gsk::ContainerNode>()?;
            let mut kept: Vec<gsk::RenderNode> = (0..n.n_children()).filter_map(|k| cull(&n.child(k), r, reach, whole)).collect();
            if kept.is_empty() {
                return None;
            }
            // The part keeps the bounds of the whole, with a clear colour over them that
            // draws nothing: GSK clips some nodes to their bounds (an opacity's group,
            // rounded out to whole units), so that clip is the one of the texture drawn
            // in one band.
            if kept.len() < n.n_children() as usize {
                kept.push(gsk::ColorNode::new(&gtk::gdk::RGBA::TRANSPARENT, &bounds).upcast());
            }
            match kept.len() {
                1 => kept.pop(),
                _ => Some(gsk::ContainerNode::new(&kept).upcast()),
            }
        }
        T::TransformNode => {
            let n = node.downcast_ref::<gsk::TransformNode>()?;
            let t = n.transform();
            let Some(inverse) = affine_inverse(&t) else {
                *whole = true;
                return Some(node.clone());
            };
            let child = cull(&n.child(), &inverse.transform_bounds(r), &inverse.transform_bounds(reach), whole)?;
            Some(gsk::TransformNode::new(child, Some(&t)).upcast())
        }
        T::ClipNode => {
            let n = node.downcast_ref::<gsk::ClipNode>()?;
            Some(gsk::ClipNode::new(cull(&n.child(), r, reach, whole)?, &n.clip()).upcast())
        }
        T::RoundedClipNode => {
            let n = node.downcast_ref::<gsk::RoundedClipNode>()?;
            Some(gsk::RoundedClipNode::new(cull(&n.child(), r, reach, whole)?, &n.clip()).upcast())
        }
        T::OpacityNode => {
            let n = node.downcast_ref::<gsk::OpacityNode>()?;
            Some(gsk::OpacityNode::new(cull(&n.child(), r, reach, whole)?, n.opacity()).upcast())
        }
        T::DebugNode => cull(&node.downcast_ref::<gsk::DebugNode>()?.child(), r, reach, whole),
        T::ColorNode | T::OutsetShadowNode => {
            bounds.intersection(r)?;
            Some(gsk::ClipNode::new(node, r).upcast())
        }
        _ => {
            *whole = true;
            Some(node.clone())
        }
    }
}

/// The inverse of `t` if it is affine.
fn affine_inverse(t: &gsk::Transform) -> Option<gsk::Transform> {
    use gsk::TransformCategory as C;
    matches!(t.category(), C::Identity | C::_2dTranslate | C::_2dAffine).then(|| t.clone().invert().ok()).flatten()
}

/// Whether every node of `node` draws inside its bounds whatever the clip (see [`cull`]).
fn clip_safe(node: &gsk::RenderNode) -> bool {
    use gsk::RenderNodeType as T;
    match node.node_type() {
        T::ColorNode | T::OutsetShadowNode => true,
        T::ContainerNode => node.downcast_ref::<gsk::ContainerNode>().is_some_and(|n| (0..n.n_children()).all(|k| clip_safe(&n.child(k)))),
        T::TransformNode => node.downcast_ref::<gsk::TransformNode>().is_some_and(|n| affine_inverse(&n.transform()).is_some() && clip_safe(&n.child())),
        T::ClipNode => node.downcast_ref::<gsk::ClipNode>().is_some_and(|n| clip_safe(&n.child())),
        T::RoundedClipNode => node.downcast_ref::<gsk::RoundedClipNode>().is_some_and(|n| clip_safe(&n.child())),
        T::OpacityNode => node.downcast_ref::<gsk::OpacityNode>().is_some_and(|n| clip_safe(&n.child())),
        T::DebugNode => node.downcast_ref::<gsk::DebugNode>().is_some_and(|n| clip_safe(&n.child())),
        _ => false,
    }
}

/// The box a texture of `covers` at `zoom` covers on the device pixel grid: its origin,
/// its size in pixels and the scale.
fn device_box(widget: &gtk::Widget, zoom: f64, covers: graphene::Rect) -> Option<(f32, f32, f32, f32, f32)> {
    let native = widget.native()?;
    let z = (native.surface().map_or(1.0, |s| s.scale()) * zoom) as f32;
    let (x0, y0) = ((covers.x() * z).floor(), (covers.y() * z).floor());
    let (x1, y1) = (((covers.x() + covers.width()) * z).ceil(), ((covers.y() + covers.height()) * z).ceil());
    let (w, h) = (x1 - x0, y1 - y0);
    (w >= 1.0 && h >= 1.0 && w <= MAX_SIDE && h <= MAX_SIDE).then_some((x0, y0, w, h, z))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_band_leaves_out_what_is_outside_it() {
        let colour = gtk::gdk::RGBA::new(0.0, 0.0, 1.0, 1.0);
        let top: gsk::RenderNode = gsk::ColorNode::new(&colour, &graphene::Rect::new(0.0, 0.0, 100.0, 20.0)).upcast();
        let low: gsk::RenderNode = gsk::ColorNode::new(&colour, &graphene::Rect::new(0.0, 50.0, 100.0, 20.0)).upcast();
        let moved: gsk::RenderNode = gsk::TransformNode::new(&low, Some(&gsk::Transform::new().translate(&graphene::Point::new(0.0, 100.0)))).upcast();
        let shadowed: gsk::RenderNode = gsk::OpacityNode::new(gsk::ContainerNode::new(&[top.clone(), low.clone()]), 0.5).upcast();
        let all: gsk::RenderNode = gsk::ContainerNode::new(&[shadowed, moved]).upcast();
        // The colours drawn (not clear), moved and at their opacity: (top, height, opacity).
        fn drawn(n: &gsk::RenderNode, dy: f32, alpha: f32, out: &mut Vec<(f32, f32, f32)>) {
            if let Some(c) = n.downcast_ref::<gsk::ColorNode>() {
                if c.color().alpha() > 0.0 {
                    out.push((n.bounds().y() + dy, n.bounds().height(), alpha));
                }
            } else if let Some(c) = n.downcast_ref::<gsk::ContainerNode>() {
                (0..c.n_children()).for_each(|k| drawn(&c.child(k), dy, alpha, out));
            } else if let Some(o) = n.downcast_ref::<gsk::OpacityNode>() {
                drawn(&o.child(), dy, alpha * o.opacity(), out);
            } else if let Some(t) = n.downcast_ref::<gsk::TransformNode>() {
                drawn(&t.child(), dy + t.transform().to_translate().1, alpha, out);
            } else if let Some(c) = n.downcast_ref::<gsk::ClipNode>() {
                // (Clipped to the band.)
                drawn(&c.child(), dy, alpha, out);
            }
        }
        let parts = |r: graphene::Rect| {
            let mut whole = false;
            let part = cull(&all, &r, &r, &mut whole).unwrap();
            assert!(!whole, "colours clipped, none drawn whole");
            // (The bounds of the whole kept: GSK clips some nodes to theirs.)
            assert_eq!(part.bounds(), all.bounds());
            let mut out = vec![];
            drawn(&part, 0.0, 1.0, &mut out);
            out
        };
        // The top band: the first colour only, still at half opacity.
        assert_eq!(parts(graphene::Rect::new(0.0, 0.0, 100.0, 30.0)), [(0.0, 20.0, 0.5)]);
        // A band over the moved one (150..170 once moved): only it, still moved.
        assert_eq!(parts(graphene::Rect::new(0.0, 140.0, 100.0, 40.0)), [(150.0, 20.0, 1.0)]);
        // Nothing there, and everything in a band over all of it.
        assert!(cull(&all, &graphene::Rect::new(0.0, 80.0, 100.0, 10.0), &graphene::Rect::new(0.0, 80.0, 100.0, 10.0), &mut false).is_none());
        assert_eq!(cull(&all, &graphene::Rect::new(0.0, 0.0, 100.0, 200.0), &graphene::Rect::new(0.0, 0.0, 100.0, 200.0), &mut false).unwrap().as_ptr(), all.as_ptr());
    }

    /// A texture rendered inside a frame from nothing (its rows in one band) has the same
    /// bytes as GSK's own drawing of the child at that zoom, with its blurred shadows.
    #[test]
    fn a_texture_in_one_band_is_gsks_drawing() {
        let _turn = crate::software::GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        for (name, node) in clip_read_nodes() {
            let bounds = node.bounds();
            for z in [STEP.powi(-2), 1.0, STEP, STEP.powi(3)].into_iter().flat_map(|zoom| [zoom as f32, 2.0 * zoom as f32]) {
                let (x0, y0) = ((bounds.x() * z).floor(), (bounds.y() * z).floor());
                let (w, h) = (((bounds.x() + bounds.width()) * z).ceil() - x0, ((bounds.y() + bounds.height()) * z).ceil() - y0);
                let bytes = |mut surface: cairo::ImageSurface| {
                    surface.flush();
                    surface.data().unwrap().to_vec()
                };
                let mut partial = Partial::new((x0, y0, w, h, z)).unwrap();
                assert_eq!(partial.draw(&node, h as i32), Some(h as i32));
                let texture = partial.surface;
                // As GSK draws a frame: on GDK's surface, drawn on in frames before and
                // cleared with a fill where it is drawn again, which cairo doesn't take
                // as clear.
                let gsk_drawn = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).unwrap();
                gsk_drawn.set_device_scale(z as f64, z as f64);
                gsk_drawn.set_device_offset(-x0 as f64, -y0 as f64);
                gsk_drawn.mark_dirty();
                node.draw(&cairo::Context::new(&gsk_drawn).unwrap());
                let (texture, gsk_drawn) = (bytes(texture), bytes(gsk_drawn));
                assert!(texture.iter().any(|b| *b != 0), "drawn");
                assert!(texture == gsk_drawn, "{name}, scale {z:.3}: the same bytes as GSK's drawing");
            }
        }
    }

    /// `node`'s texture at scale `z` (see [`device_box`]), drawn in bands of the heights
    /// `bands` gives in turn (the last one again to the end), as bytes.
    fn in_bands(node: &gsk::RenderNode, z: f32, bands: &[i32]) -> Vec<u8> {
        let bounds = node.bounds();
        let (x0, y0) = ((bounds.x() * z).floor(), (bounds.y() * z).floor());
        let (w, h) = (((bounds.x() + bounds.width()) * z).ceil() - x0, ((bounds.y() + bounds.height()) * z).ceil() - y0);
        let mut partial = Partial::new((x0, y0, w, h, z)).unwrap();
        let mut k = 0;
        while partial.done < h as i32 {
            assert!(partial.draw(node, bands[k.min(bands.len() - 1)]).is_some());
            k += 1;
        }
        let mut surface = partial.surface;
        surface.flush();
        surface.data().unwrap().to_vec()
    }

    /// Nodes GSK draws from its clip's extents (see [`clip_reach`]): cards with blurred
    /// shadows (libadwaita's, a large one, a small card whose rounded corners run into
    /// each other), and a blurred inset shadow, a blur and a text-like shadow, under a
    /// clip and an opacity.
    fn clip_read_nodes() -> Vec<(&'static str, gsk::RenderNode)> {
        let small = {
            let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(0.0, 0.0, 30.0, 22.0), 10.0);
            let shadow: gsk::RenderNode = gsk::OutsetShadowNode::new(&outline, &gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 0.4), 1.0, 3.0, 2.0, 14.0).upcast();
            gsk::TransformNode::new(shadow, Some(&gsk::Transform::new().translate(&graphene::Point::new(20.0, 25.0)))).upcast()
        };
        let others = {
            let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(10.0, 10.0, 150.0, 90.0), 8.0);
            let inset: gsk::RenderNode = gsk::InsetShadowNode::new(&outline, &gtk::gdk::RGBA::new(0.1, 0.0, 0.3, 0.6), 0.0, 4.0, 1.0, 12.0).upcast();
            let colour = |r: f32, y: f32| -> gsk::RenderNode { gsk::ColorNode::new(&gtk::gdk::RGBA::new(r, 0.4, 0.2, 1.0), &graphene::Rect::new(30.0, y, 90.0, 12.0)).upcast() };
            let blur: gsk::RenderNode = gsk::BlurNode::new(gsk::ContainerNode::new(&[colour(0.9, 30.0), colour(0.1, 55.0)]), 9.0).upcast();
            let shadowed: gsk::RenderNode = gsk::ShadowNode::new(
                colour(0.5, 75.0),
                &[gsk::Shadow::new(gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 0.5), 2.0, 3.0, 6.0)],
            )
            .upcast();
            let wrap = |n: gsk::RenderNode| -> gsk::RenderNode {
                let all: gsk::RenderNode = gsk::ContainerNode::new(&[n, card(120.0, 60.0, false)]).upcast();
                let clipped: gsk::RenderNode = gsk::ClipNode::new(all, &graphene::Rect::new(0.0, 0.0, 200.0, 125.0)).upcast();
                gsk::OpacityNode::new(clipped, 0.8).upcast()
            };
            vec![("inset shadow", wrap(inset)), ("blur", wrap(blur)), ("text shadow", wrap(shadowed))]
        };
        let mut all = vec![("card", card(210.0, 130.0, false)), ("large shadow", card(210.0, 130.0, true)), ("small card", small), ("text", text(false)), ("hinted text", text(true))];
        all.extend([("card lite", card(210.0, 130.0, false)), ("large shadow lite", card(210.0, 130.0, true))]);
        all.extend(others);
        all
    }

    /// A texture drawn between frames in bands of any height (and a render begun in bands
    /// and finished in one, as inside a frame) has the same bytes as one drawn in one band,
    /// which is GSK's drawing (see [`a_texture_in_one_band_is_gsks_drawing`]).
    #[test]
    fn a_texture_in_bands_is_the_one_drawn_in_one() {
        let _turn = crate::software::GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        for (name, node) in clip_read_nodes() {
            for device in [1.0f32, 2.0] {
                for zoom in [STEP.powi(-2), 1.0, STEP, STEP.powi(3), 1.78 / 2.0] {
                    let z = device * zoom as f32;
                    // The shadows drawn from images, as for a child drawn live at a scale
                    // a little under the zoom (see [`lighten`]).
                    let node = if name.ends_with("lite") { replace_shadows(&node, (z as f64 * 0.9 - 1e-3).ceil().max(1.0) as u32, z as f64 * 0.9).unwrap() } else { node.clone() };
                    let one = in_bands(&node, z, &[i32::MAX]);
                    assert!(one.iter().any(|b| *b != 0), "drawn");
                    let resumed: Vec<i32> = [8; 7].into_iter().chain([i32::MAX]).collect();
                    // (Bands of 1, 5 and 13 rows only for the cards and text: the others are
                    // drawn whole in every band that crosses them, and take long so.)
                    let small: &[&[i32]] = if name.contains("card") || name.starts_with("large") || name.ends_with("text") { &[&[1], &[5], &[13]] } else { &[] };
                    for bands in small.iter().copied().chain([&[8][..], &[37], &[3, 11, 2, 29], &resumed]) {
                        let many = in_bands(&node, z, bands);
                        let max = one.iter().zip(&many).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap_or(0);
                        let differ = one.iter().zip(&many).filter(|(x, y)| x != y).count();
                        assert!(max == 0, "{name}, device {device}, zoom {zoom:.3}, bands {bands:?}: max {max}, {differ} bytes differ");
                    }
                }
            }
        }
    }

    /// Boxes of a part of `node`'s bounds (as a texture of what is seen of a child), in
    /// device pixels at `z`: the whole, its top and bottom half, and a middle part.
    fn parts_of(node: &gsk::RenderNode, z: f32) -> Vec<(f32, f32, f32, f32, f32)> {
        let b = node.bounds();
        let (x0, y0) = ((b.x() * z).floor(), (b.y() * z).floor());
        let (w, h) = (((b.x() + b.width()) * z).ceil() - x0, ((b.y() + b.height()) * z).ceil() - y0);
        let half = (h / 2.0).floor();
        let (qx, qy) = ((w / 4.0).floor(), (h / 4.0).floor());
        vec![(x0, y0, w, h, z), (x0, y0, w, half, z), (x0, y0 + half, w, h - half, z), (x0 + qx, y0 + qy, w - 2.0 * qx, h - 2.0 * qy, z)]
    }

    /// A texture's box drawn in bands of `bands` rows (the last again to the end).
    fn box_in_bands(node: &gsk::RenderNode, area: (f32, f32, f32, f32, f32), bands: &[i32]) -> Vec<u8> {
        let mut partial = Partial::new(area).unwrap();
        let mut k = 0;
        while partial.done < area.3 as i32 {
            assert!(partial.draw(node, bands[k.min(bands.len() - 1)]).is_some());
            k += 1;
        }
        let mut surface = partial.surface;
        surface.flush();
        surface.data().unwrap().to_vec()
    }

    /// A texture of a part of a child (what is seen of it) drawn in one band, which is
    /// GSK's drawing of the child into the part's box as it is, has the same bytes as
    /// the part drawn in bands (culled to each, see [`Partial::draw`]).
    #[test]
    fn a_part_in_one_band_is_the_part_in_bands() {
        let _turn = crate::software::GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        for (name, node) in clip_read_nodes() {
            for z in [1.0f32, STEP as f32, 2.0 * STEP.powi(3) as f32] {
                let node = if name.ends_with("lite") { replace_shadows(&node, (z as f64 * 0.9 - 1e-3).ceil().max(1.0) as u32, z as f64 * 0.9).unwrap() } else { node.clone() };
                for (k, area) in parts_of(&node, z).into_iter().enumerate() {
                    let one = box_in_bands(&node, area, &[i32::MAX]);
                    assert!(one.iter().any(|b| *b != 0), "drawn");
                    for bands in [&[8][..], &[37], &[3, 11, 2, 29]] {
                        let many = box_in_bands(&node, area, bands);
                        let differ = one.iter().zip(&many).filter(|(x, y)| x != y).count();
                        assert!(differ == 0, "{name}, zoom {z:.3}, part {k}, bands {bands:?}: {differ} bytes differ");
                    }
                }
            }
        }
    }

    /// What a texture drawn in one band costs (`cargo test --release -p gtk-smth --lib --
    /// --ignored one_band_cost --nocapture`).
    #[test]
    #[ignore]
    fn one_band_cost() {
        let _turn = crate::software::GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        for (name, node) in clip_read_nodes() {
            for z in [1.0f32, STEP as f32, 2.0, 3.0] {
                let node = if name.ends_with("lite") { replace_shadows(&node, (z as f64 - 1e-3).ceil().max(1.0) as u32, z as f64).unwrap() } else { node.clone() };
                let area = parts_of(&node, z)[0];
                let mut best = f64::MAX;
                for _ in 0..30 {
                    let t = std::time::Instant::now();
                    std::hint::black_box(box_in_bands(&node, area, &[i32::MAX]));
                    best = best.min(t.elapsed().as_secs_f64() * 1e6);
                }
                eprintln!("one_band_cost {name:20} z {z:.2}: {best:8.1} µs");
            }
        }
    }

    #[link(name = "pangocairo-1.0")]
    unsafe extern "C" {
        fn pango_cairo_context_set_font_options(context: *mut gtk::pango::ffi::PangoContext, options: *const cairo::ffi::cairo_font_options_t);
        fn pango_cairo_font_map_get_default() -> *mut gtk::pango::ffi::PangoFontMap;
    }

    /// Lines of text on a white card, as labels draw them.
    /// Text on white; `hinted`: with GTK's font options (hinted metrics), whose glyphs
    /// reach past the text node's bounds.
    fn text(hinted: bool) -> gsk::RenderNode {
        use gtk::glib::translate::{from_glib_none, ToGlibPtr};
        let map: gtk::pango::FontMap = unsafe { from_glib_none(pango_cairo_font_map_get_default()) };
        let context = map.create_context();
        if hinted {
            let mut options = cairo::FontOptions::new().unwrap();
            options.set_hint_metrics(cairo::HintMetrics::On);
            options.set_hint_style(cairo::HintStyle::Slight);
            options.set_antialias(cairo::Antialias::Gray);
            unsafe { pango_cairo_context_set_font_options(context.to_glib_none().0, options.to_raw_none()) };
        }
        let layout = gtk::pango::Layout::new(&context);
        layout.set_width(180 * gtk::pango::SCALE);
        layout.set_text("Card 3\nLine 0 of card 3: some words that wrap inside the card as text does, gjpqy ÅÉ.\nLine 1 of card 3: more words.");
        let mut nodes: Vec<gsk::RenderNode> = vec![gsk::ColorNode::new(&gtk::gdk::RGBA::WHITE, &graphene::Rect::new(0.0, 0.0, 200.0, 120.0)).upcast()];
        let mut iter = layout.iter();
        loop {
            if let Some(run) = iter.run_readonly() {
                let (x, y) = (iter.run_extents().1.x() as f32 / gtk::pango::SCALE as f32, iter.baseline() as f32 / gtk::pango::SCALE as f32);
                let font = run.item().analysis().font();
                if let Some(t) = gsk::TextNode::new(&font, &run.glyph_string(), &gtk::gdk::RGBA::new(0.1, 0.1, 0.12, 1.0), &graphene::Point::new(10.3 + x, 7.6 + y)) {
                    nodes.push(t.upcast());
                }
            }
            if !iter.next_run() {
                break;
            }
        }
        gsk::ContainerNode::new(&nodes).upcast()
    }

    /// A card's drawing with its shadows: libadwaita's card (a 1 px outline, two blurred
    /// shadows), and a large blurred shadow as on a dragged tile.
    fn card(w: f32, h: f32, big: bool) -> gsk::RenderNode {
        let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(0.0, 0.0, w, h), 12.0);
        let shadow = |dy: f32, blur: f32, spread: f32, alpha: f32| -> gsk::RenderNode {
            gsk::OutsetShadowNode::new(&outline, &gtk::gdk::RGBA::new(0.0, 0.0, 0.02, alpha), 0.0, dy, spread, blur).upcast()
        };
        let mut nodes = vec![];
        if big {
            nodes.push(shadow(10.0, 28.0, 0.0, 0.28));
        }
        nodes.extend([shadow(2.0, 6.0, 2.0, 0.03), shadow(1.0, 3.0, 1.0, 0.07), shadow(0.0, 0.0, 1.0, 0.03)]);
        let background: gsk::RenderNode = gsk::ColorNode::new(&gtk::gdk::RGBA::new(1.0, 1.0, 1.0, 1.0), outline.bounds()).upcast();
        nodes.push(gsk::RoundedClipNode::new(&background, &outline).upcast());
        let moved: gsk::RenderNode = gsk::TransformNode::new(gsk::ContainerNode::new(&nodes), Some(&gsk::Transform::new().translate(&graphene::Point::new(30.0, 40.0)))).upcast();
        gsk::ContainerNode::new(&[moved]).upcast()
    }

    /// `node` drawn `scale` times as large at `(dx, dy)` over a grey page with Cairo, as
    /// bytes.
    fn pixels(node: &gsk::RenderNode, scale: f32, dx: f32, dy: f32) -> Vec<u8> {
        let page: gsk::RenderNode = gsk::ColorNode::new(&gtk::gdk::RGBA::new(0.92, 0.92, 0.93, 1.0), &graphene::Rect::new(0.0, 0.0, 900.0, 700.0)).upcast();
        let t = gsk::Transform::new().translate(&graphene::Point::new(dx, dy)).scale(scale, scale);
        let all: gsk::RenderNode = gsk::ContainerNode::new(&[page, gsk::TransformNode::new(node, Some(&t)).upcast()]).upcast();
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 900, 700).unwrap();
        {
            let cr = cairo::Context::new(&surface).unwrap();
            all.draw(&cr);
        }
        surface.flush();
        surface.data().unwrap().to_vec()
    }

    /// The scales checked, and the offsets (off the pixel grid) each is drawn at.
    const SCALES: [f32; 10] = [0.3, 0.55, 0.74, 0.8, 0.97, 1.0, 1.03, 1.4, 1.9, 2.6];

    fn lite_at(node: &gsk::RenderNode, scale: f32) -> gsk::RenderNode {
        let zoom = (scale as f64 - 1e-3).ceil().max(1.0) as u32;
        replace_shadows(node, zoom, scale as f64).expect("shadows replaced")
    }

    #[test]
    fn shadows_from_images_look_as_drawn_live() {
        let _turn = crate::software::GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        for big in [false, true] {
            let node = card(210.0, 130.0, big);
            for (k, scale) in SCALES.into_iter().enumerate() {
                let (dx, dy) = (17.0 + 0.37 * k as f32, 23.0 + 0.61 * k as f32);
                let rendered = shadow_counts().0;
                let lite = lite_at(&node, scale);
                // One image: the run of blurred shadows (the 1 px outline stays live), or
                // none when this scale's zoom was rendered before.
                assert!(shadow_counts().0 - rendered <= 1);
                let (a, b) = (pixels(&node, scale, dx, dy), pixels(&lite, scale, dx, dy));
                let diff: Vec<i32> = a.iter().zip(&b).map(|(x, y)| (*x as i32 - *y as i32).abs()).collect();
                let max = diff.iter().max().copied().unwrap_or(0);
                let mean = diff.iter().map(|d| *d as f64).sum::<f64>() / diff.len() as f64;
                // libadwaita's card within 5 of 255 at a pixel or two of its outline, a
                // large shadow within 12; next to nothing on average.
                assert!(max <= if big { 12 } else { 5 } && mean < 0.05, "big {big} scale {scale}: max {max}, mean {mean}");
                // Again: from the image kept, not drawn again.
                let rendered = shadow_counts().0;
                lite_at(&node, scale);
                assert_eq!(shadow_counts().0, rendered);
            }
        }
    }

    /// The shadows alone drawn scaled live and from images, against the same shadows drawn
    /// on the pixel grid 8 times as large and averaged over each pixel: as close as live.
    #[test]
    fn shadows_from_images_as_close_to_exact_as_live() {
        let _turn = crate::software::GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        const R: i32 = 8;
        for big in [false, true] {
            let outline = gsk::RoundedRect::from_rect(graphene::Rect::new(0.0, 0.0, 210.0, 130.0), 12.0);
            let shadow = |dy: f32, blur: f32, spread: f32, alpha: f32| -> gsk::RenderNode {
                gsk::OutsetShadowNode::new(&outline, &gtk::gdk::RGBA::new(0.0, 0.0, 0.0, alpha), 0.0, dy, spread, blur).upcast()
            };
            let mut nodes = vec![];
            if big {
                nodes.push(shadow(10.0, 28.0, 0.0, 0.28));
            }
            nodes.extend([shadow(2.0, 6.0, 2.0, 0.03), shadow(1.0, 3.0, 1.0, 0.07)]);
            let node: gsk::RenderNode = gsk::ContainerNode::new(&nodes).upcast();
            let draw = |n: &gsk::RenderNode, w: i32, h: i32, scale: f64, dx: f64, dy: f64| {
                let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).unwrap();
                {
                    let cr = cairo::Context::new(&surface).unwrap();
                    cr.translate(dx, dy);
                    cr.scale(scale, scale);
                    cr.translate(40.0, 40.0);
                    n.draw(&cr);
                }
                surface.flush();
                surface.data().unwrap().to_vec()
            };
            let (rw, rh) = (300 * R, 220 * R);
            let exact = draw(&node, rw, rh, R as f64, 0.0, 0.0);
            let alpha = |x: f64, y: f64| -> f64 {
                let (x, y) = ((x * R as f64) as i32, (y * R as f64) as i32);
                if x < 0 || y < 0 || x >= rw || y >= rh { 0.0 } else { exact[((y * rw + x) * 4 + 3) as usize] as f64 }
            };
            for (k, scale) in SCALES.into_iter().enumerate() {
                let (scale, dx, dy) = (scale as f64, 17.0 + 0.37 * k as f64, 23.0 + 0.61 * k as f64);
                let lite = lite_at(&node, scale as f32);
                let (live, ours) = (draw(&node, 900, 700, scale, dx, dy), draw(&lite, 900, 700, scale, dx, dy));
                let (mut live_sum, mut ours_sum, mut ours_max, mut n) = (0.0, 0.0, 0.0f64, 0);
                for py in dy as i32..((220.0 * scale + dy) as i32).min(699) {
                    for px in dx as i32..((300.0 * scale + dx) as i32).min(899) {
                        let i = ((py * 900 + px) * 4 + 3) as usize;
                        // The exact shadow over this pixel: 4 × 4 samples of it.
                        let mut sum = 0.0;
                        for s in 0..16 {
                            let x = (px as f64 + ((s % 4) as f64 + 0.5) / 4.0 - dx) / scale;
                            let y = (py as f64 + ((s / 4) as f64 + 0.5) / 4.0 - dy) / scale;
                            sum += alpha(x, y);
                        }
                        let r = sum / 16.0;
                        if r < 0.5 && live[i] == 0 && ours[i] == 0 {
                            continue;
                        }
                        live_sum += (live[i] as f64 - r).abs();
                        ours_sum += (ours[i] as f64 - r).abs();
                        ours_max = ours_max.max((ours[i] as f64 - r).abs());
                        n += 1;
                    }
                }
                let (live_mean, ours_mean) = (live_sum / n as f64, ours_sum / n as f64);
                // As close on average (within half of a level), and no pixel far off (the
                // largest are on the outline's antialiased edge, under the card's own).
                assert!(ours_mean <= live_mean + 0.5 && ours_max <= 16.0, "big {big} scale {scale}: live {live_mean:.3}, ours {ours_mean:.3}, max {ours_max:.1}");
            }
        }
    }

    /// A shadow image is kept by its zoom and asked for again at any scale that zoom
    /// serves, though where its strips end inside the outline and its pieces' bounds are
    /// worked out from the scale it was made at. Drawn at a scale far below that one (a
    /// child shrinking from near the top of a zoom), it loses no pixel at its edges: it
    /// is within a level of one made at that scale, and as close to GSK's live drawing.
    #[test]
    fn a_shadow_image_kept_draws_as_one_made_at_its_scale() {
        let _turn = crate::software::GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        let forget = || SHADOW_IMAGES_KEPT.with(|k| k.borrow_mut().images.clear());
        let diff = |a: &[u8], b: &[u8]| -> (i32, i64) {
            a.iter().zip(b).fold((0, 0), |(max, sum), (x, y)| {
                let d = (*x as i32 - *y as i32).abs();
                (max.max(d), sum + d as i64)
            })
        };
        for big in [false, true] {
            let node = card(210.0, 130.0, big);
            // (made at, drawn at): near the top of zooms 1 to 4, drawn near their bottom.
            for (made, at) in [(0.99f32, 0.3f32), (0.99, 0.55), (1.99, 1.01), (1.99, 1.3), (2.98, 2.03), (3.99, 3.01)] {
                let zoom = (made as f64 - 1e-3).ceil() as u32;
                assert_eq!(zoom, (at as f64 - 1e-3).ceil().max(1.0) as u32);
                forget();
                let fresh = replace_shadows(&node, zoom, at as f64).unwrap();
                forget();
                replace_shadows(&node, zoom, made as f64).unwrap();
                let rendered = shadow_counts().0;
                let kept = replace_shadows(&node, zoom, at as f64).unwrap();
                assert_eq!(shadow_counts().0, rendered, "found again");
                for (k, (dx, dy)) in [(17.0f32, 23.0f32), (17.37, 23.61), (18.5, 24.25)].into_iter().enumerate() {
                    let (live, a, b) = (pixels(&node, at, dx, dy), pixels(&fresh, at, dx, dy), pixels(&kept, at, dx, dy));
                    let ((max, _), (fresh_max, fresh_sum), (kept_max, kept_sum)) = (diff(&a, &b), diff(&live, &a), diff(&live, &b));
                    // (Measured: at most 1, on a few dozen bytes where pieces meet; a pixel
                    // lost at a piece's edge would be the shadow's whole value there.)
                    assert!(
                        max <= 1 && kept_max <= fresh_max && kept_sum <= fresh_sum + fresh_sum / 100,
                        "big {big}, made at {made}, drawn at {at}, offset {k}: {max} from one made there; from live {kept_max} (sum {kept_sum}) against {fresh_max} ({fresh_sum})"
                    );
                }
            }
        }
        forget();
    }

    /// A page of cards as a navigation view draws it (each card moved by whole pixels):
    /// its blurred shadows on whole device pixels from images, at scale 1 and 2, against
    /// GSK's own drawing of the page; a page between device pixels is left alone; the
    /// second frame finds the first frame's work by GTK's nodes.
    #[test]
    fn shadows_on_grid_look_as_drawn() {
        let _turn = crate::software::GSK_SHADOWS.lock().unwrap_or_else(|e| e.into_inner());
        let cards: Vec<gsk::RenderNode> = (0..6)
            .map(|k| {
                let at = graphene::Point::new(12.0 + 230.0 * (k % 3) as f32, 10.0 + 160.0 * (k / 3) as f32);
                gsk::TransformNode::new(card(190.0, 120.0, k == 4), Some(&gsk::Transform::new().translate(&at))).upcast()
            })
            .collect();
        let page: gsk::RenderNode = gsk::ContainerNode::new(&cards).upcast();
        let moved: gsk::RenderNode = gsk::TransformNode::new(&page, Some(&gsk::Transform::new().translate(&graphene::Point::new(3.0, 47.0)))).upcast();
        for device in [1.0f64, 2.0] {
            let rendered = shadow_counts().0;
            let lite = shadows_on_grid(&moved, device, (0.0, 0.0), 1).expect("shadows replaced");
            // One image a shadow of a style: the six cards share three (two blurred
            // shadows each, and the larger card's third).
            assert_eq!(shadow_counts().0 - rendered, 3, "device {device}");
            let draw = |n: &gsk::RenderNode| {
                let (w, h) = ((900.0 * device) as i32, (420.0 * device) as i32);
                let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).unwrap();
                surface.set_device_scale(device, device);
                {
                    let cr = cairo::Context::new(&surface).unwrap();
                    cr.set_source_rgb(0.92, 0.92, 0.93);
                    cr.paint().unwrap();
                    n.draw(&cr);
                }
                surface.flush();
                surface.data().unwrap().to_vec()
            };
            let (a, b) = (draw(&moved), draw(&lite));
            let max = a.iter().zip(&b).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap_or(0);
            let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count();
            // GSK's pixels, put down after they were drawn: the same bytes.
            assert!(max == 0, "device {device}: max {max}, {differ} bytes differ");
            // The next frame: the same nodes, the same drawing, nothing rendered or rebuilt.
            let rendered = shadow_counts().0;
            let again = shadows_on_grid(&moved, device, (0.0, 0.0), 2).expect("shadows replaced");
            assert_eq!(again.as_ptr(), lite.as_ptr());
            assert_eq!(shadow_counts().0, rendered);
            // Between device pixels: left as GSK draws it.
            assert!(shadows_on_grid(&moved, device, (0.5, 0.0), 2).is_none());
        }
        // A page moved by half a unit at scale 2 is on whole device pixels.
        let half: gsk::RenderNode = gsk::TransformNode::new(&page, Some(&gsk::Transform::new().translate(&graphene::Point::new(0.5, 0.0)))).upcast();
        assert!(shadows_on_grid(&half, 2.0, (0.0, 0.0), 3).is_some());
        assert!(shadows_on_grid(&half, 1.0, (0.0, 0.0), 3).is_none());
    }

    /// Children that settle (their state forgotten, see [`ScaledCache::clear`]) and
    /// move again are listed again each time, with either renderer; the list keeps only
    /// the children still there (with Cairo nothing else let go of them, and
    /// [`layout_change`] looked through all of them in every frame).
    #[test]
    fn the_list_of_scaled_children_keeps_only_those_there() {
        let count = || GPU.with(|g| g.states.borrow().len());
        let there: Vec<Rc<RefCell<State>>> = (0..3).map(|_| Rc::default()).collect();
        there.iter().for_each(list);
        for _ in 0..500 {
            let gone: Rc<RefCell<State>> = Rc::default();
            list(&gone);
        }
        assert!(count() <= there.len() + 1, "{} listed for {} children", count(), there.len());
        assert_eq!(GPU.with(|g| g.states.borrow().iter().filter(|w| w.strong_count() > 0).count()), there.len());
    }

    #[test]
    fn a_gpu_render_cost_is_learned_on_the_high_side() {
        let mut fit = Fit::default();
        assert_eq!(fit.guess(0.0), GPU_FIRST_FIXED_US);
        // 2 ms and 8 ns a pixel, two sizes in turn.
        for k in 0..40 {
            let px = if k % 2 == 0 { 100_000.0 } else { 1_000_000.0 };
            fit.learn(px, 2000.0 + 0.008 * px);
        }
        let (fixed, per_pixel) = fit.line();
        assert!((fixed - 2000.0).abs() < 1.0 && (per_pixel - 0.008).abs() < 1e-5, "{fixed} {per_pixel}");
        // One render that took 5 ms longer: the guesses after it are higher by about that,
        // and come down again.
        fit.learn(100_000.0, 7800.0);
        let high = fit.guess(500_000.0);
        assert!(high > 2000.0 + 0.008 * 500_000.0 + 4000.0, "{high}");
        for _ in 0..40 {
            fit.learn(100_000.0, 2800.0);
        }
        assert!(fit.guess(500_000.0) < high - 3000.0);
    }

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

    /// The zoom a step reaches is the zoom of its level, to the last bit: a texture
    /// rendered for one is found by the other.
    #[test]
    fn zoom_steps_land_on_levels() {
        for k in -12..=4 {
            let z = zoom_at(k);
            let s = z * (1.0 - 1e-9);
            assert_eq!(zoom_for(s), Some(z), "level {k}");
            assert_eq!(next_zoom(z, true), zoom_at(k + 1), "up from level {k}");
            assert_eq!(next_zoom(z, false), zoom_at(k - 1), "down from level {k}");
            if k < 4 {
                assert_eq!(zoom_for(next_zoom(z, true) * (1.0 - 1e-9)), Some(next_zoom(z, true)));
            }
        }
    }
}
