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
//! Inside a frame a texture is rendered only for new content (but not when it comes with
//! a new size: drawn live in that frame, a layout change's frame where the children that
//! start moving are drawn live too), and for a child that waited a few frames (with the
//! others that want one, as the frame's budget allows).
//!
//! With the Cairo renderer a texture costs about as much as drawing the child live, or
//! more (a card's shadows are blurred whole for any part of it), and rendered inside a
//! frame it made that frame late. So it is never rendered inside a frame: the child is
//! drawn live, and its texture rendered after the frame, in bands of rows, only as far as
//! the time before the next frame allows (each band's cost guessed from what earlier ones
//! cost, on the high side); the rest after the next frame. It is rendered at the zoom the
//! scale will be at when it is done, and the next zoom ahead of time while one is drawn.
//! Where frames leave no time (many cards at once), the children are drawn live as with
//! no cache. A drawing that changed before its texture was used is only rendered once it
//! held still for a frame after that.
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
const SPARE_US: i64 = 2000;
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
    Some(STEP.powf(k))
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
    /// In the list of children a GPU batch looks at.
    listed: bool,
    /// Frames drawn without a texture of its own zoom (GPU).
    waiting: u32,
    /// Its drawing in its last frame was the one of the frame before.
    held: bool,
    /// The size it was laid out at in its last frame.
    size: Option<(f64, f64)>,
    /// The frame clock's frame its drawing last came with a new size in (GPU): drawn live
    /// then, and left out of the renders inside that frame.
    resized_in: Option<i64>,
}

/// A child's drawing in its last frame, for a GPU batch made in another child's turn.
struct Seen {
    widget: glib::WeakRef<gtk::Widget>,
    key: gsk::RenderNode,
    node: gsk::RenderNode,
    covers: graphene::Rect,
    /// The frame clock's frame it was drawn in.
    frame: i64,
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
        let whole_us = self.state.borrow().whole_us;
        *self = ScaledCache::default();
        self.state.borrow_mut().whole_us = whole_us;
    }

    /// The texture to draw instead of `node` (the child's drawing this frame, in its
    /// coordinates; `key` is GTK's node inside it, the same while the child doesn't draw
    /// anew), drawn `scale` times as large on the surface (in logical pixels): the one
    /// kept, or a new one. `size` is the size the child is laid out at. `seen` is what can
    /// be seen of the child on its way (its coordinates); the texture covers that.
    /// `None`: draw it live.
    ///
    /// With a GPU renderer textures are rendered after the frame in batches (see
    /// [`gpu_between_frames`]), and inside it for new content or after waiting (see
    /// [`gpu_batch`]). With the Cairo renderer a texture costs about as much as drawing
    /// the child live, so it is never rendered inside a frame: the child is drawn live,
    /// and its texture rendered after the frame, if it fits in the time left before the
    /// next one (see [`run_ahead`]); the next zoom is rendered there too before the scale
    /// gets to it.
    pub(crate) fn image(
        &mut self,
        widget: &gtk::Widget,
        key: &gsk::RenderNode,
        node: &gsk::RenderNode,
        scale: (f64, f64),
        size: (f64, f64),
        seen: Option<graphene::Rect>,
    ) -> (Option<gsk::RenderNode>, Use) {
        if !ON.load(Ordering::Relaxed) {
            return (None, Use::Live);
        }
        let mut st = self.state.borrow_mut();
        let held = st.last.as_ref().is_some_and(|l| l.as_ptr() == key.as_ptr());
        // A new drawing at another size: the child was laid out anew.
        let resized = !held && st.size.replace(size).is_some_and(|l| l != size);
        st.last = Some(key.clone());
        st.held = held;
        let s = scale.0.max(scale.1);
        let step = st.last_scale.replace(s).map_or(0.0, |l| s - l);
        st.last_step = step;
        st.seen = None;
        if unscaled(scale) {
            st.kept.clear();
            return (None, Use::Live);
        }
        // Textures of an older drawing go; one rendered ahead and never drawn was wasted.
        if st.kept.iter().any(|k| k.key.as_ptr() != key.as_ptr() && !k.used) {
            st.wasted += 1;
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
        let Some(renderer) = widget.native().and_then(|n| n.renderer()) else { return (None, Use::Live) };
        let cairo = renderer.is::<gsk::CairoRenderer>();
        // On the GPU, a margin around what is seen now, so that a long child moving in
        // view isn't rendered again every few frames.
        let margin = need.width().max(need.height()) * 0.25;
        let wanted = graphene::Rect::new(need.x() - margin, need.y() - margin, need.width() + 2.0 * margin, need.height() + 2.0 * margin);
        let covers = bounds.intersection(&wanted).unwrap_or(need);
        if !cairo {
            // For the renders between frames and the batches (see [`gpu_batch`]).
            let frame = widget.frame_clock().map_or(0, |c| c.frame_counter());
            if resized {
                st.resized_in = Some(frame);
            }
            st.seen = Some(Seen { widget: widget.downgrade(), key: key.clone(), node: node.clone(), covers, frame });
            if !std::mem::replace(&mut st.listed, true) {
                GPU.with(|g| g.states.borrow_mut().push(Rc::downgrade(&self.state)));
            }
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
            let next = if step > 0.0 { zoom * STEP } else { zoom / STEP };
            st.kept.retain(|k| k.zoom == zoom || k.zoom == next);
            if cairo
                && step != 0.0
                && !fits(zoom, s + step * AHEAD_FRAMES)
                && next <= MAX_ZOOM * 1.0001
                && !st.kept.iter().any(|k| k.zoom == next)
            {
                drop(st);
                queue(&self.state, widget, key, node, next, covers, need);
            }
            return (Some(image), if first { Use::Ahead } else { Use::Kept });
        }
        if cairo {
            // Drawn live in this frame; rendered after it. A drawing that changes in every
            // frame would waste that render: after a few, only once it held still.
            if held || st.wasted < WASTED_LIMIT {
                // At the zoom for where the scale will be once the render is done.
                let area = device_box(widget, zoom_for(s).unwrap_or(1.0), covers).map_or(0.0, |(_, _, w, h, _)| w as f64 * h as f64);
                let frames = frames_to_render(area, st.whole_us);
                // Not for a while after a render that wasn't done in time.
                if st.resting > 0 {
                    st.resting -= 1;
                    return (None, Use::Live);
                }
                let zoom = zoom_for(s + step * frames).or_else(|| zoom_for(s));
                drop(st);
                if let Some(zoom) = zoom {
                    queue(&self.state, widget, key, node, zoom, covers, need);
                }
            }
            return (None, Use::Live);
        }
        // GPU: rendered between frames (see [`gpu_between_frames`]), as a render inside a
        // frame makes it longer by the time GTK waits for the GPU. Inside the frame only
        // for new content (shown from a texture in the frame it comes; live, as shown,
        // in a frame after one where children waited) and for a child that waited
        // [`WAIT_FRAMES`] for one, with what the frame's budget leaves. New content that
        // comes with a new size (the child laid out anew: a layout change that gives it
        // another size while it moves) is drawn live in its frame, its texture rendered
        // after it: that is a frame where the children that start moving are drawn live
        // anyway, and a render inside it (2–9 ms there) only made it longer.
        let Some(zoom) = zoom_for(s) else { return (None, Use::Live) };
        if (changed && !resized && gpu_calm(widget)) || st.waiting >= WAIT_FRAMES {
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

/// With a GPU renderer, what a frame may spend on rendering textures inside it, in µs
/// (one render always fits): the children that would take more go on waiting.
const GPU_BUDGET_US: f64 = 4000.0;
/// Frames a child is drawn without a texture at its zoom (from the zoom next to it, or
/// live) before one is rendered inside a frame (GPU).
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

#[derive(Default)]
struct Gpu {
    /// The frame (its frame clock and counter) and the µs spent on renders in it.
    frame: Cell<(usize, i64)>,
    spent: Cell<f64>,
    /// What a render costs, from the ones timed.
    fit: Cell<Fit>,
    /// The children drawn from textures with a GPU renderer (dropped as they go).
    states: RefCell<Vec<Weak<RefCell<State>>>>,
    /// Renders (batches), textures rendered, and the times a child was drawn another way
    /// for lack of time in its frame.
    counts: Cell<(u64, u64, u64)>,
    /// The budget, changed only by tests.
    budget: Cell<Option<f64>>,
    scheduled: Cell<bool>,
    /// The frame children last waited for a texture in, how many did, and how many did in
    /// the frame before it.
    waits: Cell<(i64, u32, u32)>,
}

thread_local! {
    static GPU: Gpu = Gpu::default();
}

/// GPU renders (each a batch of children's textures), textures rendered, and the times a
/// child was drawn from a texture at another zoom or live for lack of time in its frame
/// (this thread).
pub(crate) fn gpu_counts() -> (u64, u64, u64) {
    GPU.with(|g| g.counts.get())
}

/// Set the GPU renderer's budget for textures a frame (µs; `None`: the default). Tests.
pub(crate) fn set_gpu_budget(us: Option<f64>) {
    GPU.with(|g| g.budget.set(us));
}

fn gpu_count_put_off(widget: &gtk::Widget) {
    let frame = widget.frame_clock().map_or(0, |c| c.frame_counter());
    GPU.with(|g| {
        let (r, t, p) = g.counts.get();
        g.counts.set((r, t, p + 1));
        let (f, now, last) = g.waits.get();
        g.waits.set(if f == frame { (f, now + 1, last) } else { (frame, 1, if f == frame - 1 { now } else { 0 }) });
    });
}

/// Whether no child waited for a texture in the frame before this one (GPU): a frame
/// after one where children were drawn live or from another zoom is likely as heavy, and
/// a render inside it would make it longer still.
fn gpu_calm(widget: &gtk::Widget) -> bool {
    let frame = widget.frame_clock().map_or(0, |c| c.frame_counter());
    GPU.with(|g| {
        let (f, now, last) = g.waits.get();
        match frame - f {
            0 => last == 0,
            1 => now == 0,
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
/// given), not those whose drawing came with a new size in it.
fn wanted(g: &Gpu, except: Option<&Rc<RefCell<State>>>, renderer: &gsk::Renderer) -> Vec<(bool, f64, Weak<RefCell<State>>, Item)> {
    let mut out = Vec::new();
    g.states.borrow_mut().retain(|w| w.strong_count() > 0);
    for other in g.states.borrow().iter().filter_map(Weak::upgrade) {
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
        // Inside a frame, not one whose drawing came with a new size in it (it is drawn
        // live there and rendered after it).
        if except.is_some() && o.resized_in == Some(clock.frame_counter()) {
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
                let next = if o.last_step > 0.0 { k.zoom * STEP } else { k.zoom / STEP };
                (true, (next <= MAX_ZOOM * 1.0001).then_some(next))
            }
            Some(_) => continue,
        };
        let Some(zoom) = zoom.filter(|z| !has(*z)) else { continue };
        let Some((_, _, bw, bh, _)) = device_box(&w, zoom, seen.covers) else { continue };
        out.push((soon, bw as f64 * bh as f64, Rc::downgrade(&other), Item { key: key.clone(), node: seen.node.clone(), zoom, covers: seen.covers }));
    }
    out.sort_by_key(|o| o.0);
    out
}

/// Render `first` (the child of `state`, drawn now) inside the frame with a GPU renderer,
/// if it fits in what is left of this frame's budget (the first render of a frame always
/// does), and with it the other children's textures [`wanted`] as far as the budget
/// allows: a render costs a few ms whatever its size (GTK waits for the GPU to finish
/// it), so one render holds them all. Returns `first`'s.
fn gpu_batch(state: &Rc<RefCell<State>>, widget: &gtk::Widget, renderer: &gsk::Renderer, first: Item) -> Option<gsk::RenderNode> {
    let clock = widget.frame_clock()?;
    let frame = (clock.as_ptr() as usize, clock.frame_counter());
    GPU.with(|g| {
        if g.frame.replace(frame) != frame {
            g.spent.set(0.0);
        }
        let spent = g.spent.get();
        let budget = g.budget.get().unwrap_or(GPU_BUDGET_US);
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
        let Some(first) = g.states.borrow().iter().filter_map(Weak::upgrade).find_map(|s| {
            let st = s.try_borrow().ok()?;
            st.seen.as_ref()?.widget.upgrade()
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
    /// The texture so far and the rows of it drawn.
    partial: Option<(cairo::ImageSurface, i32)>,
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
fn next_frame_start(clock: &gdk::FrameClock) -> i64 {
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
                let Ok(surface) = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h) else { continue };
                surface.set_device_scale(z as f64, z as f64);
                surface.set_device_offset(-x0 as f64, -y0 as f64);
                job.partial = Some((surface, 0));
            }
            let (surface, mut done) = job.partial.take().expect("made above");
            let mut out_of_time = false;
            while done < h {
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
                let rows = ((time / (per_pixel * w as f64 * 1.5)).floor() as i32).min(h - done);
                if rows < MIN_ROWS.min(h - done) {
                    out_of_time = true;
                    break;
                }
                let band = graphene::Rect::new(x0 / z, (y0 + done as f32) / z, w as f32 / z, rows as f32 / z);
                let drawn = cairo::Context::new(&surface).is_ok_and(|cr| {
                    cr.rectangle(band.x() as f64, band.y() as f64, band.width() as f64, band.height() as f64);
                    cr.clip();
                    if let Some(part) = cull(&job.node, &band) {
                        part.draw(&cr);
                    }
                    true
                });
                let took = glib::monotonic_time() - now;
                if !drawn {
                    break;
                }
                done += rows;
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
                job.partial = Some((surface, done));
                left.push(job);
                // No time for any other either.
                left.extend(jobs.by_ref());
                break;
            }
            if done < h {
                continue;
            }
            surface.flush();
            let bounds = graphene::Rect::new(x0 / z, y0 / z, w as f32 / z, h as f32 / z);
            let image = gsk::CairoNode::new(&bounds);
            let cr = image.draw_context();
            if cr.set_source_surface(&surface, 0.0, 0.0).is_err() || cr.paint().is_err() {
                continue;
            }
            drop(cr);
            let (renders, us, put_off) = a.counts.get();
            a.counts.set((renders + 1, us, put_off));
            let mut st = state.borrow_mut();
            st.kept.retain(|k| k.zoom != job.zoom);
            st.kept.push(Kept { key: job.key, image: image.upcast(), zoom: job.zoom, covers: job.covers, used: false });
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

/// What of `node` can be seen in `r` (its coordinates): the nodes outside left out, so
/// that drawing a band of it doesn't load and draw every glyph of the rest (the Cairo
/// renderer draws a text node whole, clipped or not). Nodes it doesn't look into are kept
/// whole.
fn cull(node: &gsk::RenderNode, r: &graphene::Rect) -> Option<gsk::RenderNode> {
    node.bounds().intersection(r)?;
    if r.contains_rect(&node.bounds()) {
        return Some(node.clone());
    }
    match node.node_type() {
        gsk::RenderNodeType::ContainerNode => {
            let n = node.downcast_ref::<gsk::ContainerNode>()?;
            let mut kept: Vec<gsk::RenderNode> = (0..n.n_children()).filter_map(|k| cull(&n.child(k), r)).collect();
            match kept.len() {
                0 => None,
                1 => kept.pop(),
                _ => Some(gsk::ContainerNode::new(&kept).upcast()),
            }
        }
        gsk::RenderNodeType::TransformNode => {
            let n = node.downcast_ref::<gsk::TransformNode>()?;
            let t = n.transform();
            if !matches!(
                t.category(),
                gsk::TransformCategory::Identity | gsk::TransformCategory::_2dTranslate | gsk::TransformCategory::_2dAffine
            ) {
                return Some(node.clone());
            }
            let Ok(inverse) = t.clone().invert() else { return Some(node.clone()) };
            let child = cull(&n.child(), &inverse.transform_bounds(r))?;
            Some(gsk::TransformNode::new(child, Some(&t)).upcast())
        }
        gsk::RenderNodeType::ClipNode => {
            let n = node.downcast_ref::<gsk::ClipNode>()?;
            Some(gsk::ClipNode::new(cull(&n.child(), r)?, &n.clip()).upcast())
        }
        gsk::RenderNodeType::RoundedClipNode => {
            let n = node.downcast_ref::<gsk::RoundedClipNode>()?;
            Some(gsk::RoundedClipNode::new(cull(&n.child(), r)?, &n.clip()).upcast())
        }
        gsk::RenderNodeType::OpacityNode => {
            let n = node.downcast_ref::<gsk::OpacityNode>()?;
            Some(gsk::OpacityNode::new(cull(&n.child(), r)?, n.opacity()).upcast())
        }
        gsk::RenderNodeType::DebugNode => cull(&node.downcast_ref::<gsk::DebugNode>()?.child(), r),
        _ => Some(node.clone()),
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
        let bounds = |n: &gsk::RenderNode| {
            let b = n.bounds();
            (b.y(), b.height())
        };
        // The top band: the first colour only, still at half opacity.
        let part = cull(&all, &graphene::Rect::new(0.0, 0.0, 100.0, 30.0)).unwrap();
        assert_eq!(part.node_type(), gsk::RenderNodeType::OpacityNode);
        assert_eq!(bounds(&part), (0.0, 20.0));
        // A band over the moved one (150..170 once moved): only it, still moved.
        let part = cull(&all, &graphene::Rect::new(0.0, 140.0, 100.0, 40.0)).unwrap();
        assert_eq!(part.node_type(), gsk::RenderNodeType::TransformNode);
        assert_eq!(bounds(&part), (150.0, 20.0));
        // Nothing there, and everything in a band over all of it.
        assert!(cull(&all, &graphene::Rect::new(0.0, 80.0, 100.0, 10.0)).is_none());
        assert_eq!(cull(&all, &graphene::Rect::new(0.0, 0.0, 100.0, 200.0)).unwrap().as_ptr(), all.as_ptr());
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
}
