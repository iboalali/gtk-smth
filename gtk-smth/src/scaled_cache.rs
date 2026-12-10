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
    /// The textures of the drawing shown: the one drawn, and with Cairo one at the next
    /// zoom rendered ahead.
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
    /// Drawn from a texture rendered between frames, for the first time.
    Ahead,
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
    /// kept, or a new one. `seen` is what can be seen of the child on its way (its
    /// coordinates); the texture covers that. `None`: draw it live.
    ///
    /// With a GPU renderer a texture is rendered in the frame that needs it. With the
    /// Cairo renderer a texture costs about as much as drawing the child live, so it is
    /// never rendered inside a frame: the child is drawn live, and its texture rendered
    /// after the frame, if it fits in the time left before the next one (see
    /// [`run_ahead`]); the next zoom is rendered there too before the scale gets to it.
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
        let mut st = self.state.borrow_mut();
        let held = st.last.as_ref().is_some_and(|l| l.as_ptr() == key.as_ptr());
        st.last = Some(key.clone());
        let s = scale.0.max(scale.1);
        let step = st.last_scale.replace(s).map_or(0.0, |l| s - l);
        st.last_step = step;
        if unscaled(scale) {
            st.kept.clear();
            return (None, Use::Live);
        }
        // Textures of an older drawing go; one rendered ahead and never drawn was wasted.
        if st.kept.iter().any(|k| k.key.as_ptr() != key.as_ptr() && !k.used) {
            st.wasted += 1;
        }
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
        let usable = |k: &Kept| fits(k.zoom, s) && k.covers.contains_rect(&need);
        // The texture drawn last if it still does, else another one that does.
        let found = st.kept.iter().position(|k| k.used && usable(k)).or_else(|| st.kept.iter().position(usable));
        if let Some(i) = found {
            st.wasted = 0;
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
        st.kept.clear();
        let Some(zoom) = zoom_for(s) else { return (None, Use::Live) };
        match render(widget, &renderer, node, zoom, covers) {
            Some(image) => {
                st.kept.push(Kept { key: key.clone(), image: image.clone(), zoom, covers, used: true });
                (Some(image), Use::Rendered)
            }
            None => (None, Use::Live),
        }
    }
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

/// `node` (a widget's drawing, in its coordinates) over `covers`, rendered at `zoom`
/// times the surface scale with `widget`'s window's renderer, as a node in the widget's
/// coordinates.
fn render(widget: &gtk::Widget, renderer: &gsk::Renderer, node: &gsk::RenderNode, zoom: f64, covers: graphene::Rect) -> Option<gsk::RenderNode> {
    if renderer.is::<gsk::CairoRenderer>() {
        return render_cairo(widget, node, zoom, covers);
    }
    let (x0, y0, w, h, z) = device_box(widget, zoom, covers)?;
    let bounds = graphene::Rect::new(x0 / z, y0 / z, w / z, h / z);
    let snapshot = gtk::Snapshot::new();
    snapshot.scale(z, z);
    snapshot.append_node(node);
    let zoomed = snapshot.to_node()?;
    let texture = renderer.render_texture(zoomed, Some(&graphene::Rect::new(x0, y0, w, h)));
    Some(gsk::TextureNode::new(&texture, &bounds).upcast())
}

/// [`render`] for the Cairo renderer: an image surface in a Cairo node, which it paints
/// as it is (a texture node would be copied into a new surface on every draw).
fn render_cairo(widget: &gtk::Widget, node: &gsk::RenderNode, zoom: f64, covers: graphene::Rect) -> Option<gsk::RenderNode> {
    let (x0, y0, w, h, z) = device_box(widget, zoom, covers)?;
    let bounds = graphene::Rect::new(x0 / z, y0 / z, w / z, h / z);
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
    Some(image.upcast())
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
