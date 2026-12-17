//! Springs and timed curves without a container, on cairo `DrawingArea`s. Two pages:
//!
//! **Springs**
//!
//! - Click on a box (or press its number): it opens into its page, a container
//!   transform, on an `AdwNavigationView` under a `TransitionLayer` that follows it. The
//!   boxes aren't widgets: the canvas draws them and gives the layer each box and a
//!   drawing of it (`TransitionLayer::register_bounds`), keeps them up to date as they
//!   move or zoom (`SharedBounds::update`), and leaves a box out while the layer draws it
//!   (`element-hidden`). Back (the header's button, Escape, a swipe) closes the page into
//!   the box wherever it is by then: sent elsewhere, zoomed, or still on its way.
//! - Click elsewhere: the boxes spring to a cluster around the point, each a little
//!   softer than the one before, so they trail. Click again while they move: they turn towards the new
//!   point and keep their speed. All boxes are `SpringValue<graphene::Point>`s stepped by
//!   hand from one frame clock callback of the area, the way a canvas with many objects
//!   would do it.
//! - Ctrl+scroll, a pinch on a touchpad or touchscreen, or Ctrl+plus / Ctrl+minus /
//!   Ctrl+0: the zoom springs, retargeting with every step. The zoom is a
//!   `SpringAnimation<f64>` on the area's frame clock that redraws on every change.
//! - The drop-down picks the spring (`motion::Preset`). The boxes run on a
//!   `motion::AnimationClock`, the clock the library's own animations use.
//!
//! **Curves**
//!
//! - Every easing preset (`motion::EasingPreset`: Material 3's standard and emphasized
//!   curves, the emphasized one as Android's two-piece path, legacy and CSS curves) is
//!   plotted, with a dot running along the curve and a box along a track. Play sends them
//!   all across; a click on one sends it back, also mid-flight: the retarget is additive
//!   (the running curve finishes and a new one adds the way back), so it turns without a
//!   jump. The drop-down picks the duration (`motion::DurationToken`).
//!
//! On both: Slow runs at 20% speed. "Slow start" makes the first frame of each animation
//! take 300 ms, like a frame that builds many widgets or decodes a picture; with "Guard"
//! on (the default) the animation still starts from its beginning, with it off it skips
//! the first 300 ms. With reduced motion or animations off (`motion::level`) everything
//! jumps.
//!
//! Scripted run: `SMTH_SPRINGS=<file.mp4>` records clicks (one mid-flight), zooms in and
//! out mid-flight and quits, printing positions and velocities around each retarget;
//! with `SMTH_CAPTURE=<dir>` it saves PNGs. `SMTH_SPRINGS=-` runs it without the video:
//! the recorder writes the frames of an idle stretch in one go when drawing resumes, which
//! stalls the frame clock, so take the PNGs from a run without it. `SMTH_REDUCED_MOTION=1` asks GTK for
//! reduced motion (GTK ≥ 4.20) first.
//!
//! `SMTH_SPRINGS_TOUR=<file.mp4>` (or `-`): opens boxes and goes back in every case
//! above (at rest, sent elsewhere while open, moving on the way back, opened while
//! moving, zoomed, turned around) and checks each frame of each step; prints
//! `check ...: ok` lines and `checks: N ok, M failed` (exit status 1 if one failed).
//! Works with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` and `SMTH_ANIMATIONS=0` (nothing
//! flies then); `SMTH_CAPTURE=<dir>` also saves PNGs of the first opening and closing
//! (each picture stalls a frame: the check of that step may fail).
//! `SMTH_SPRINGS_PROBE=1`: for `demos/scripts/drive-springs.py`, which swipes back with
//! real (simulated) fingers. `SMTH_OPEN_BENCH=<seconds>`: opens a box and goes back every
//! 700 ms, prints the CPU time per frame of the navigation and quits;
//! `SMTH_CANVAS_BENCH=<seconds>`: sends the boxes around every 700 ms, the same for the
//! frames in which they move. `SMTH_SPRINGS_SHARED=0` is either without shared elements.
//! With `SMTH_OPEN_BENCH`, `SMTH_OPEN_BENCH_AB=1` measures the full look and the lighter
//! software effects in turn in one run (`SMTH_SOFTWARE_EFFECTS`, see
//! `gtk_smth_demos::toggles`), and `SMTH_RENDER_PROFILE=1` splits the Cairo rendering by
//! node type.
//!
//! `SMTH_CURVES=<file.mp4>` (or `-`) switches to the curves page, plays every curve,
//! sends the emphasized one back at 40%, prints the progress of each curve after the first
//! frame and around the retarget, and quits. `SMTH_SLOW_FIRST_FRAME=<ms>` turns on the
//! slow start (on either run), `SMTH_PACING_GUARD=0` turns the guard off.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use gtk_smth::__private::FlightInfo;
use gtk_smth::motion::{self, AnimationClock, DurationToken, EasingPreset, MotionLevel, Preset};
use gtk_smth::{FadeMode, Rect, SharedBounds, SharedElement, SharedKey, SharedMode, TransitionLayer};
use gtk_smth_demos::stats::FrameStats;
use gtk_smth::spring::{SpringAnimation, SpringValue};
use gtk_smth::timed::{TimedParams, TimedValue};
use gtk_smth_demos::toggles::SlowStart;

const BOXES: usize = 6;
const BOX: f64 = 56.0;
const BOX_RADIUS: f64 = 12.0;
const COLORS: [(f64, f64, f64); BOXES] = [
    (0.21, 0.52, 0.89),
    (0.15, 0.64, 0.41),
    (0.96, 0.76, 0.07),
    (0.90, 0.38, 0.0),
    (0.75, 0.11, 0.16),
    (0.51, 0.24, 0.61),
];
const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 6.0;

struct Canvas {
    area: gtk::DrawingArea,
    status: gtk::Label,
    boxes: RefCell<Vec<SpringValue<graphene::Point>>>,
    /// The boxes' clock, advanced by frame time while they move.
    clock: RefCell<AnimationClock>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
    zoom: SpringAnimation<f64>,
    preset: Cell<Preset>,
    slow: Rc<SlowStart>,
    /// The next draw is the first frame of an animation (for the slow start).
    stall_next: Cell<bool>,
    /// Each box as one end of its key (`box-1` to `box-6`) on the transition layer;
    /// none with `SMTH_SPRINGS_SHARED=0`.
    handles: Vec<SharedBounds>,
    /// The boxes' drawings for the layer, and the zoom they are drawn at.
    drawings: RefCell<(f64, Vec<gsk::RenderNode>)>,
    /// Which boxes the last draw drew (a box the layer flies is left out).
    drawn: Cell<[bool; BOXES]>,
}

/// The key of box `k` (counted from 0).
fn box_key(k: usize) -> SharedKey {
    SharedKey::from(format!("box-{}", k + 1))
}

/// Box `k` around (`x`, `y`), in canvas units: what the canvas draws, and the drawing the
/// layer flies (the same cairo calls).
fn draw_box(cr: &gtk::cairo::Context, k: usize, x: f64, y: f64) {
    rounded(cr, x - BOX / 2.0, y - BOX / 2.0, BOX, BOX, BOX_RADIUS);
    let (r, g, bl) = COLORS[k];
    cr.set_source_rgb(r, g, bl);
    let _ = cr.fill();
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.set_font_size(20.0);
    let text = format!("{}", k + 1);
    if let Ok(ext) = cr.text_extents(&text) {
        cr.move_to(x - ext.width() / 2.0 - ext.x_bearing(), y - ext.height() / 2.0 - ext.y_bearing());
        let _ = cr.show_text(&text);
    }
}

/// Box `k` as a render node at zoom `z`: its top left corner at 0, 0. (A cairo node: GSK
/// draws it again at the scale it is shown at, so it stays sharp as it grows.)
fn box_drawing(k: usize, z: f64) -> gsk::RenderNode {
    let side = BOX * z;
    let snapshot = gtk::Snapshot::new();
    let cr = snapshot.append_cairo(&graphene::Rect::new(0.0, 0.0, side as f32, side as f32));
    cr.scale(z, z);
    draw_box(&cr, k, BOX / 2.0, BOX / 2.0);
    drop(cr);
    snapshot.to_node().expect("a drawing")
}

impl Canvas {
    fn new(area: &gtk::DrawingArea, status: &gtk::Label, slow: &Rc<SlowStart>, layer: Option<&TransitionLayer>) -> Rc<Self> {
        let boxes: Vec<_> = (0..BOXES).map(|k| SpringValue::new(graphene::Point::new(80.0 + 70.0 * k as f32, 80.0))).collect();
        // (Where they are is set by `sync`, as soon as the canvas has a size.)
        let handles = layer.map_or_else(Vec::new, |layer| {
            (0..BOXES)
                .map(|k| {
                    let handle = layer.register_bounds(box_key(k), area, Rect::new(0.0, 0.0, BOX, BOX), None);
                    // A box that opens into a page: a container transform.
                    handle.element().set_mode(SharedMode::Bounds);
                    handle.element().set_radius(BOX_RADIUS);
                    // For a screen reader: a button that opens box N's page.
                    handle.accessible().update_property(&[gtk::accessible::Property::Label(&format!("Box {}", k + 1))]);
                    handle
                })
                .collect()
        });
        let zoom = SpringAnimation::new(area, 1.0_f64);
        // A zoom factor, not pixels: settle within 1/2000.
        zoom.set_precision(0.0005);
        let canvas = Rc::new(Self {
            area: area.clone(),
            status: status.clone(),
            boxes: RefCell::new(boxes),
            clock: RefCell::new(AnimationClock::new()),
            tick: RefCell::new(None),
            zoom,
            preset: Cell::new(Preset::ExpressiveSpatialDefault),
            slow: slow.clone(),
            stall_next: Cell::new(false),
            handles,
            drawings: RefCell::new((0.0, Vec::new())),
            drawn: Cell::new([true; BOXES]),
        });
        canvas.apply_preset();
        let weak = Rc::downgrade(&canvas);
        canvas.zoom.connect_value_changed(move |_| {
            if let Some(c) = weak.upgrade() {
                c.sync();
                c.area.queue_draw();
                c.update_status();
            }
        });
        let weak = Rc::downgrade(&canvas);
        area.connect_resize(move |_, _, _| {
            if let Some(c) = weak.upgrade() {
                c.sync();
            }
        });
        canvas.sync();
        canvas
    }

    /// Box `k`'s box on the widget at `now` (zoomed).
    fn box_rect(&self, k: usize, now: f64) -> Rect {
        let p = self.boxes.borrow()[k].value(now);
        let (cx, cy) = (self.area.width() as f64 / 2.0, self.area.height() as f64 / 2.0);
        let z = self.zoom.value();
        let (x, y) = (cx + (p.x() as f64 - cx) * z, cy + (p.y() as f64 - cy) * z);
        Rect::new(x - BOX * z / 2.0, y - BOX * z / 2.0, BOX * z, BOX * z)
    }

    /// Tell the layer where the boxes are and what they look like: whenever they move or
    /// the zoom changes.
    fn sync(&self) {
        if self.handles.is_empty() {
            return;
        }
        let z = self.zoom.value();
        let mut drawings = self.drawings.borrow_mut();
        let fresh = drawings.0 != z || drawings.1.is_empty();
        if fresh {
            *drawings = (z, (0..BOXES).map(|k| box_drawing(k, z)).collect());
        }
        let now = self.now();
        for (k, handle) in self.handles.iter().enumerate() {
            let rect = self.box_rect(k, now);
            if fresh || rect != handle.rect() {
                handle.update(rect, Some(&drawings.1[k]));
            }
            if fresh {
                handle.element().set_radius(BOX_RADIUS * z);
            }
        }
    }

    /// The box at a point of the widget, the one on top (box 1 is drawn last); a box the
    /// layer flies isn't there.
    fn box_at(&self, x: f64, y: f64) -> Option<usize> {
        let now = self.now();
        (0..BOXES).find(|&k| {
            let r = self.box_rect(k, now);
            x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h && !self.is_hidden(k)
        })
    }

    /// Whether the layer draws box `k` elsewhere now: the canvas leaves it out.
    fn is_hidden(&self, k: usize) -> bool {
        self.handles.get(k).is_some_and(SharedBounds::is_hidden)
    }

    /// The spring for box `k`: the preset, each box a little softer than the one before.
    fn box_params(&self, k: usize) -> gtk_smth::spring::SpringParams {
        let (damping, mass, stiffness) = self.preset.get().params().parts();
        gtk_smth::spring::SpringParams::new(damping, mass, stiffness * (1.0 - 0.11 * k as f64))
    }

    fn apply_preset(&self) {
        for (k, b) in self.boxes.borrow_mut().iter_mut().enumerate() {
            b.set_params(self.box_params(k));
        }
        self.zoom.set_params(self.preset.get().params());
    }

    fn set_time_scale(&self, scale: f64) {
        self.clock.borrow_mut().set_time_scale(scale);
        self.zoom.set_time_scale(scale);
    }

    fn now(&self) -> f64 {
        self.clock.borrow().now()
    }

    /// Canvas coordinates of a point on the widget (undoing the zoom around the middle).
    fn to_canvas(&self, x: f64, y: f64) -> (f64, f64) {
        let (cx, cy) = (self.area.width() as f64 / 2.0, self.area.height() as f64 / 2.0);
        let z = self.zoom.value();
        (cx + (x - cx) / z, cy + (y - cy) / z)
    }

    /// Send the boxes to a ring around a point (widget coordinates).
    fn send_to(self: &Rc<Self>, x: f64, y: f64) {
        let (x, y) = self.to_canvas(x, y);
        let level = motion::level(&self.area);
        let now = self.now();
        let mut boxes = self.boxes.borrow_mut();
        for (k, b) in boxes.iter_mut().enumerate() {
            let angle = 2.0 * PI * k as f64 / BOXES as f64 - PI / 2.0;
            let target = graphene::Point::new((x + 70.0 * angle.cos()) as f32, (y + 70.0 * angle.sin()) as f32);
            if level == MotionLevel::Full && self.area.is_mapped() {
                b.animate_to(now, target);
            } else {
                b.jump_to(target);
            }
        }
        drop(boxes);
        self.sync();
        // The frame that shows this may be slow; it must not count.
        self.clock.borrow_mut().started();
        self.stall_next.set(true);
        self.ensure_tick();
        self.area.queue_draw();
    }

    fn zoom_to(&self, zoom: f64) {
        if !self.zoom.is_animating() {
            self.stall_next.set(true);
        }
        self.zoom.animate_to(zoom.clamp(MIN_ZOOM, MAX_ZOOM));
        self.update_status();
    }

    fn ensure_tick(self: &Rc<Self>) {
        if self.tick.borrow().is_some() || self.settled() {
            return;
        }
        self.clock.borrow_mut().stopped();
        let weak = Rc::downgrade(self);
        let id = self.area.add_tick_callback(move |_, clock| {
            let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = c.clock.borrow_mut().tick(clock);
            for b in c.boxes.borrow_mut().iter_mut() {
                if b.is_settled(now) {
                    b.finish();
                }
            }
            c.sync();
            c.area.queue_draw();
            c.update_status();
            if c.settled() {
                c.tick.take();
                c.clock.borrow_mut().stopped();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        self.tick.replace(Some(id));
    }

    fn settled(&self) -> bool {
        let now = self.now();
        self.boxes.borrow().iter().all(|b| b.is_settled(now))
    }

    fn update_status(&self) {
        let now = self.now();
        let moving = self.boxes.borrow().iter().filter(|b| !b.is_settled(now)).count();
        let level = match motion::level(&self.area) {
            MotionLevel::Full => "full motion",
            MotionLevel::Reduced => "reduced motion: jumps",
            MotionLevel::Off => "animations off: jumps",
        };
        self.status.set_label(&format!(
            "zoom {:.2} → {:.2} · {moving} of {BOXES} boxes moving · {} · {level} · click a box to open it, elsewhere to send the boxes, Ctrl+scroll or pinch to zoom",
            self.zoom.value(),
            self.zoom.target(),
            self.preset.get().label()
        ));
    }

    fn draw(&self, cr: &gtk::cairo::Context, width: f64, height: f64) {
        if self.stall_next.take() {
            self.slow.stall();
        }
        let dark = adw::StyleManager::default().is_dark();
        let (bg, dot) = if dark { (0.14, 0.3) } else { (0.97, 0.78) };
        cr.set_source_rgb(bg, bg, bg);
        let _ = cr.paint();
        let (cx, cy) = (width / 2.0, height / 2.0);
        let z = self.zoom.value();
        cr.translate(cx, cy);
        cr.scale(z, z);
        cr.translate(-cx, -cy);
        // A dot grid, to see the zoom.
        cr.set_source_rgb(dot, dot, dot);
        let step = 40.0;
        let (x0, y0) = self.to_canvas(0.0, 0.0);
        let (x1, y1) = self.to_canvas(width, height);
        let mut y = (y0 / step).floor() * step;
        while y <= y1 {
            let mut x = (x0 / step).floor() * step;
            while x <= x1 {
                cr.arc(x, y, 1.6, 0.0, 2.0 * PI);
                let _ = cr.fill();
                x += step;
            }
            y += step;
        }
        let now = self.now();
        let mut drawn = [false; BOXES];
        for (k, b) in self.boxes.borrow().iter().enumerate().rev() {
            // (One the layer flies is drawn there.)
            if self.is_hidden(k) {
                continue;
            }
            let p = b.value(now);
            draw_box(cr, k, p.x() as f64, p.y() as f64);
            drawn[k] = true;
        }
        self.drawn.set(drawn);
    }
}

/// Size of one plot on the curves page.
const CELL_W: f64 = 230.0;
const CELL_H: f64 = 210.0;
const PLOT: f64 = 120.0;

/// One easing preset on the curves page: its box's position (0 to 1 along the track) on
/// a timed curve, and when its last curve started (for the dot on the plot).
struct Plot {
    preset: EasingPreset,
    value: TimedValue<f64>,
    started: f64,
}

/// The curves page: every easing preset plotted and played, stepped by hand from one
/// frame clock callback with an `AnimationClock`.
struct Curves {
    area: gtk::DrawingArea,
    status: gtk::Label,
    plots: RefCell<Vec<Plot>>,
    clock: RefCell<AnimationClock>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
    duration: Cell<DurationToken>,
    slow: Rc<SlowStart>,
    stall_next: Cell<bool>,
}

impl Curves {
    fn new(area: &gtk::DrawingArea, status: &gtk::Label, slow: &Rc<SlowStart>) -> Rc<Self> {
        let plots = EasingPreset::ALL.iter().map(|&preset| Plot { preset, value: TimedValue::new(0.0), started: f64::NEG_INFINITY }).collect();
        Rc::new(Self {
            area: area.clone(),
            status: status.clone(),
            plots: RefCell::new(plots),
            clock: RefCell::new(AnimationClock::new()),
            tick: RefCell::new(None),
            duration: Cell::new(DurationToken::Long2),
            slow: slow.clone(),
            stall_next: Cell::new(false),
        })
    }

    fn now(&self) -> f64 {
        self.clock.borrow().now()
    }

    fn params(&self, preset: EasingPreset) -> TimedParams {
        TimedParams::new(self.duration.get().seconds(), preset.easing().expect("a preset with a curve"))
    }

    /// Send plot `k` to the other end of its track (all of them for `None`).
    fn toggle(self: &Rc<Self>, which: Option<usize>) {
        let level = motion::level(&self.area);
        let now = self.now();
        let mut plots = self.plots.borrow_mut();
        // Play all: every box to where the first one isn't heading.
        let all_to = if plots[0].value.target() < 0.5 { 1.0 } else { 0.0 };
        for (k, plot) in plots.iter_mut().enumerate() {
            if which.is_some_and(|w| w != k) {
                continue;
            }
            let target = if which.is_some() { 1.0 - plot.value.target() } else { all_to };
            let params = self.params(plot.preset);
            plot.value.set_params(params);
            if level == MotionLevel::Full && self.area.is_mapped() {
                if plot.value.animate_to(now, target) {
                    plot.started = now;
                }
            } else {
                plot.value.jump_to(target);
            }
        }
        drop(plots);
        self.clock.borrow_mut().started();
        self.stall_next.set(true);
        self.ensure_tick();
        self.area.queue_draw();
        self.update_status();
    }

    fn settled(&self) -> bool {
        let now = self.now();
        self.plots.borrow().iter().all(|p| p.value.is_settled(now))
    }

    fn ensure_tick(self: &Rc<Self>) {
        if self.tick.borrow().is_some() || self.settled() {
            return;
        }
        self.clock.borrow_mut().stopped();
        let weak = Rc::downgrade(self);
        let id = self.area.add_tick_callback(move |_, clock| {
            let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = c.clock.borrow_mut().tick(clock);
            for p in c.plots.borrow_mut().iter_mut() {
                if p.value.is_settled(now) {
                    p.value.finish();
                }
            }
            c.area.queue_draw();
            c.update_status();
            if c.settled() {
                c.tick.take();
                c.clock.borrow_mut().stopped();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        self.tick.replace(Some(id));
    }

    fn update_status(&self) {
        let now = self.now();
        let moving = self.plots.borrow().iter().filter(|p| !p.value.is_settled(now)).count();
        let level = match motion::level(&self.area) {
            MotionLevel::Full => "full motion",
            MotionLevel::Reduced => "reduced motion: jumps",
            MotionLevel::Off => "animations off: jumps",
        };
        self.status.set_label(&format!(
            "{} · {moving} of {} moving · {level} · click a curve to send it back, also mid-flight",
            self.duration.get().label(),
            EasingPreset::ALL.len(),
        ));
    }

    /// The plot under a point: its index.
    fn plot_at(&self, x: f64, y: f64) -> Option<usize> {
        let cols = ((self.area.width() as f64 / CELL_W).floor() as usize).max(1);
        let (col, row) = ((x / CELL_W).floor(), (y / CELL_H).floor());
        if col < 0.0 || row < 0.0 || col as usize >= cols {
            return None;
        }
        let k = row as usize * cols + col as usize;
        (k < EasingPreset::ALL.len()).then_some(k)
    }

    fn draw(&self, cr: &gtk::cairo::Context, width: f64, _height: f64) {
        if self.stall_next.take() {
            self.slow.stall();
        }
        let dark = adw::StyleManager::default().is_dark();
        let (bg, fg, faint) = if dark { (0.14, 0.92, 0.32) } else { (0.97, 0.12, 0.82) };
        cr.set_source_rgb(bg, bg, bg);
        let _ = cr.paint();
        let cols = ((width / CELL_W).floor() as usize).max(1);
        let now = self.now();
        let accent = (0.21, 0.52, 0.89);
        for (k, plot) in self.plots.borrow().iter().enumerate() {
            let (cx, cy) = ((k % cols) as f64 * CELL_W, (k / cols) as f64 * CELL_H);
            let (px, py) = (cx + (CELL_W - PLOT) / 2.0, cy + 34.0);
            // Title.
            cr.set_source_rgb(fg, fg, fg);
            cr.set_font_size(13.0);
            let title = plot.preset.label();
            if let Ok(ext) = cr.text_extents(title) {
                cr.move_to(cx + (CELL_W - ext.width()) / 2.0 - ext.x_bearing(), cy + 22.0);
                let _ = cr.show_text(title);
            }
            // Axes and the curve.
            cr.set_source_rgb(faint, faint, faint);
            cr.set_line_width(1.0);
            cr.rectangle(px + 0.5, py + 0.5, PLOT, PLOT);
            let _ = cr.stroke();
            let easing = plot.preset.easing().expect("a preset with a curve");
            cr.set_source_rgb(accent.0, accent.1, accent.2);
            cr.set_line_width(2.0);
            for i in 0..=120 {
                let t = i as f64 / 120.0;
                let (x, y) = (px + t * PLOT, py + PLOT - easing.transform(t) * PLOT);
                if i == 0 {
                    cr.move_to(x, y);
                } else {
                    cr.line_to(x, y);
                }
            }
            let _ = cr.stroke();
            // Where it is: time along x since its last curve started, value along y.
            let value = plot.value.value(now);
            let duration = self.duration.get().seconds();
            let time = if plot.value.is_settled(now) { 1.0 } else { ((now - plot.started) / duration).clamp(0.0, 1.0) };
            let shown = if plot.value.target() >= 0.5 { value } else { 1.0 - value };
            cr.set_source_rgb(fg, fg, fg);
            cr.arc(px + time * PLOT, py + PLOT - shown * PLOT, 4.0, 0.0, 2.0 * PI);
            let _ = cr.fill();
            // The box on its track.
            let ty = py + PLOT + 18.0;
            cr.set_source_rgb(faint, faint, faint);
            cr.rectangle(px, ty + 9.0, PLOT, 2.0);
            let _ = cr.fill();
            let bx = px - 10.0 + value * PLOT;
            rounded(cr, bx, ty, 20.0, 20.0, 5.0);
            cr.set_source_rgb(accent.0, accent.1, accent.2);
            let _ = cr.fill();
        }
    }
}

fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = ["SMTH_SPRINGS", "SMTH_CURVES", "SMTH_SPRINGS_TOUR", "SMTH_SPRINGS_PROBE", "SMTH_OPEN_BENCH", "SMTH_CANVAS_BENCH"].iter().any(|v| std::env::var_os(v).is_some());
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Springs").flags(flags).build();
    app.connect_startup(|_| {
        if std::env::var_os("SMTH_RTL").is_some() {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
        let provider = gtk::CssProvider::new();
        provider.load_from_string(&page_css());
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        adw::StyleManager::default().connect_dark_notify(move |_| provider.load_from_string(&page_css()));
    });
    app.connect_activate(build);
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}

/// The colour behind a page (the window's): what the box of the transform has under its
/// contents while the box's drawing fades out and the page hasn't come yet.
fn page_color() -> gdk::RGBA {
    if adw::StyleManager::default().is_dark() { gdk::RGBA::new(0.133, 0.133, 0.149, 1.0) } else { gdk::RGBA::new(0.98, 0.98, 0.984, 1.0) }
}

fn page_css() -> String {
    format!(".box-page {{ background: {}; }}", page_color())
}

/// The canvas and the page a box opens into, on an `AdwNavigationView` under a
/// `TransitionLayer` that follows it.
struct Demo {
    canvas: Rc<Canvas>,
    layer: TransitionLayer,
    nav: adw::NavigationView,
    root: adw::NavigationPage,
    page: adw::NavigationPage,
    /// The whole page, header included: the open end of the box's container transform.
    hero: SharedElement,
    title: adw::WindowTitle,
    heading: gtk::Label,
    banner: gtk::DrawingArea,
    opened: Rc<Cell<Option<usize>>>,
    shared: bool,
}

impl Demo {
    fn on_page(&self) -> bool {
        self.nav.visible_page().as_ref() == Some(&self.page)
    }

    /// Open box `k`'s page.
    fn open(&self, k: usize) {
        if self.on_page() {
            return;
        }
        self.opened.set(Some(k));
        let name = format!("Box {}", k + 1);
        self.title.set_title(&name);
        self.heading.set_label(&name);
        self.page.set_title(&name);
        self.banner.queue_draw();
        if self.shared {
            self.hero.set_shared_key(Some(box_key(k)));
        }
        // The box the user is on when they come back (a flight makes it so as well, but
        // with reduced motion or animations off nothing flies).
        if let Some(handle) = self.canvas.handles.get(k) {
            handle.set_current(true);
        }
        self.nav.push(&self.page);
    }

    fn back(&self) {
        self.nav.pop();
    }

    /// Where box `k` is (layer coordinates), if the canvas is shown.
    fn box_in_layer(&self, k: usize) -> Option<Rect> {
        let area = &self.canvas.area;
        if !area.is_mapped() {
            return None;
        }
        let r = self.canvas.box_rect(k, self.canvas.now());
        let p = area.compute_point(&self.layer, &graphene::Point::new(r.x as f32, r.y as f32))?;
        Some(Rect::new(p.x() as f64, p.y() as f64, r.w, r.h))
    }

    fn rect(&self, widget: &impl IsA<gtk::Widget>) -> Rect {
        widget.as_ref().compute_bounds(&self.layer).map_or_else(Rect::default, |b| Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))
    }

    fn flight(&self) -> Option<FlightInfo> {
        self.layer.shared_flights().into_iter().next()
    }

    fn pages_busy(&self) -> bool {
        self.root.is_mapped() && self.page.is_mapped()
    }

    /// How far the page is slid from its resting place.
    fn page_slide(&self) -> f64 {
        self.page.compute_point(&self.nav, &graphene::Point::zero()).map_or(0.0, |p| p.x() as f64)
    }

    fn page_shown(&self) -> Option<f64> {
        self.page.is_mapped().then(|| (1.0 - self.page_slide().abs() / self.nav.width().max(1) as f64).clamp(0.0, 1.0))
    }

    fn calm(&self) -> bool {
        self.layer.shared_flights().is_empty() && !self.pages_busy()
    }
}

fn build(app: &adw::Application) {
    gtk_smth_demos::toggles::reduced_motion_from_env();
    if std::env::var("SMTH_ANIMATIONS").is_ok_and(|v| v == "0")
        && let Some(settings) = gtk::Settings::default()
    {
        settings.set_gtk_enable_animations(false);
    }
    let shared = std::env::var("SMTH_SPRINGS_SHARED").map_or(true, |v| v != "0");
    let layer = TransitionLayer::new();
    gtk_smth_demos::toggles::software_effects_from_env(&layer);
    gtk_smth_demos::toggles::raster_cache_from_env();

    // (A group, not the drawing area's generic role, which can't have a name.)
    let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).focusable(true).accessible_role(gtk::AccessibleRole::Group).build();
    let status = gtk::Label::builder().xalign(0.0).margin_start(12).margin_end(12).margin_top(6).margin_bottom(6).build();
    status.add_css_class("dim-label");
    status.add_css_class("caption");
    let slow_start = SlowStart::from_env();
    let canvas = Canvas::new(&area, &status, &slow_start, shared.then_some(&layer));

    let c = canvas.clone();
    area.set_draw_func(move |_, cr, w, h| c.draw(cr, w as f64, h as f64));
    // A box the layer flies (or one it has landed) is drawn by the canvas again.
    let c = canvas.clone();
    layer.connect_element_hidden(move |_, key, _| {
        if key.as_name().is_some_and(|n| n.starts_with("box-")) {
            c.area.queue_draw();
        }
    });

    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    let c = canvas.clone();
    scroll.connect_scroll(move |controller, _, dy| {
        if !controller.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
            return glib::Propagation::Proceed;
        }
        c.zoom_to(c.zoom.target() * 1.2_f64.powf(-dy));
        glib::Propagation::Stop
    });
    area.add_controller(scroll);

    let pinch = gtk::GestureZoom::new();
    let start = Rc::new(Cell::new(1.0));
    let (c, s) = (canvas.clone(), start.clone());
    pinch.connect_begin(move |_, _| s.set(c.zoom.target()));
    let c = canvas.clone();
    pinch.connect_scale_changed(move |_, scale| c.zoom_to(start.get() * scale));
    area.add_controller(pinch);

    let keys = gtk::EventControllerKey::new();
    let c = canvas.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        if !state.contains(gdk::ModifierType::CONTROL_MASK) {
            return glib::Propagation::Proceed;
        }
        match key {
            gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => c.zoom_to(c.zoom.target() * 1.5),
            gdk::Key::minus | gdk::Key::KP_Subtract => c.zoom_to(c.zoom.target() / 1.5),
            gdk::Key::_0 | gdk::Key::KP_0 => c.zoom_to(1.0),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    area.add_controller(keys);

    let labels: Vec<&str> = Preset::ALL.iter().map(|p| p.label()).collect();
    let presets = gtk::DropDown::from_strings(&labels);
    presets.set_tooltip_text(Some("Spring"));
    presets.set_selected(Preset::ALL.iter().position(|&p| p == canvas.preset.get()).unwrap_or(0) as u32);
    let c = canvas.clone();
    presets.connect_selected_notify(move |d| {
        c.preset.set(Preset::ALL[d.selected() as usize]);
        c.apply_preset();
        c.update_status();
    });
    // The curves page.
    let curves_area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).build();
    let curves_status = gtk::Label::builder().xalign(0.0).margin_start(12).margin_end(12).margin_top(6).margin_bottom(6).build();
    curves_status.add_css_class("dim-label");
    curves_status.add_css_class("caption");
    let curves = Curves::new(&curves_area, &curves_status, &slow_start);
    let c = curves.clone();
    curves_area.set_draw_func(move |_, cr, w, h| c.draw(cr, w as f64, h as f64));
    let click = gtk::GestureClick::new();
    let c = curves.clone();
    click.connect_pressed(move |gesture, _, x, y| {
        if let Some(k) = c.plot_at(x, y) {
            c.toggle(Some(k));
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    curves_area.add_controller(click);
    let curves_scroll = gtk::ScrolledWindow::builder().child(&curves_area).hscrollbar_policy(gtk::PolicyType::Never).build();
    let c = curves.clone();
    curves_area.connect_resize(move |area, w, _| {
        let cols = ((w as f64 / CELL_W).floor() as usize).max(1);
        let rows = EasingPreset::ALL.len().div_ceil(cols);
        area.set_content_height((rows as f64 * CELL_H) as i32);
        c.area.queue_draw();
    });

    let durations: Vec<String> = DurationToken::ALL.iter().map(|d| d.label()).collect();
    let durations: Vec<&str> = durations.iter().map(String::as_str).collect();
    let duration = gtk::DropDown::from_strings(&durations);
    duration.set_tooltip_text(Some("Duration"));
    duration.set_selected(DurationToken::ALL.iter().position(|&d| d == curves.duration.get()).unwrap_or(0) as u32);
    let c = curves.clone();
    duration.connect_selected_notify(move |d| {
        c.duration.set(DurationToken::ALL[d.selected() as usize]);
        c.update_status();
    });
    let play = gtk::Button::builder().label("Play").tooltip_text("Send every box to the other end").build();
    let c = curves.clone();
    play.connect_clicked(move |_| c.toggle(None));

    let slow = gtk::ToggleButton::builder().label("Slow").tooltip_text("20% speed").build();
    let (c, cv) = (canvas.clone(), curves.clone());
    slow.connect_toggled(move |b| {
        let scale = if b.is_active() { 0.2 } else { 1.0 };
        c.set_time_scale(scale);
        cv.clock.borrow_mut().set_time_scale(scale);
    });
    let slow_first = gtk::ToggleButton::builder()
        .label("Slow start")
        .tooltip_text("The first frame of each animation takes 300 ms, like a frame that builds many widgets")
        .active(slow_start.ms() > 0)
        .build();
    let s = slow_start.clone();
    slow_first.connect_toggled(move |b| s.set_ms(if b.is_active() { 300 } else { 0 }));
    let guard = gtk::ToggleButton::builder()
        .label("Guard")
        .tooltip_text("Frame-pacing guard: time starts with the first frame that shows a change, so a slow one doesn't skip the start")
        .active(std::env::var("SMTH_PACING_GUARD").map_or(true, |v| v != "0"))
        .build();
    guard.connect_toggled(|b| gtk_smth::__private::set_frame_pacing_guard(b.is_active()));

    let stack = adw::ViewStack::new();
    let springs_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    springs_page.append(&area);
    springs_page.append(&status);
    stack.add_titled_with_icon(&springs_page, Some("springs"), "Springs", "find-location-symbolic");
    let curves_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    curves_scroll.set_vexpand(true);
    curves_page.append(&curves_scroll);
    curves_page.append(&curves_status);
    stack.add_titled_with_icon(&curves_page, Some("curves"), "Curves", "media-playlist-shuffle-symbolic");
    let switcher = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build();

    let header = adw::HeaderBar::new();
    header.pack_start(&presets);
    header.pack_start(&duration);
    header.pack_start(&play);
    header.pack_end(&guard);
    header.pack_end(&slow_first);
    header.pack_end(&slow);
    header.set_title_widget(Some(&switcher));
    let on_page = {
        let (presets, duration, play) = (presets.clone(), duration.clone(), play.clone());
        move |stack: &adw::ViewStack| {
            let curves = stack.visible_child_name().as_deref() == Some("curves");
            presets.set_visible(!curves);
            duration.set_visible(curves);
            play.set_visible(curves);
        }
    };
    on_page(&stack);
    stack.connect_visible_child_name_notify(on_page);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&stack));
    let root = adw::NavigationPage::builder().title("Springs and curves").tag("canvas").child(&view).build();

    // The page a box opens into: one element, the whole page with its header.
    let opened: Rc<Cell<Option<usize>>> = Rc::default();
    let banner = gtk::DrawingArea::builder().content_height(180).hexpand(true).build();
    let o = opened.clone();
    banner.set_draw_func(move |_, cr, w, h| {
        let (r, g, b) = COLORS[o.get().unwrap_or(0)];
        cr.set_source_rgb(r, g, b);
        let _ = cr.paint();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_font_size(72.0);
        let text = format!("{}", o.get().unwrap_or(0) + 1);
        if let Ok(ext) = cr.text_extents(&text) {
            cr.move_to(w as f64 / 2.0 - ext.width() / 2.0 - ext.x_bearing(), h as f64 / 2.0 - ext.height() / 2.0 - ext.y_bearing());
            let _ = cr.show_text(&text);
        }
    });
    let heading = gtk::Label::builder().xalign(0.0).css_classes(["title-1"]).build();
    let about = gtk::Label::builder()
        .label("A box of the canvas. It isn't a widget: the canvas draws it, and gives the transition layer its box and a drawing of it (register_bounds). The layer opens it into this page and closes the page into the box, wherever it is on the canvas by then: sent elsewhere, zoomed, or still on its way.")
        .wrap(true)
        .xalign(0.0)
        .build();
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(24).margin_bottom(24).margin_start(24).margin_end(24).build();
    text.append(&heading);
    text.append(&about);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&banner);
    content.append(&adw::Clamp::builder().child(&text).maximum_size(720).vexpand(true).build());
    let title = adw::WindowTitle::new("Box", "");
    let page_view = adw::ToolbarView::builder().css_classes(["box-page"]).build();
    page_view.add_top_bar(&adw::HeaderBar::builder().title_widget(&title).build());
    page_view.set_content(Some(&content));
    let hero = SharedElement::unkeyed();
    hero.set_child(Some(page_view));
    hero.set_mode(SharedMode::Bounds);
    // One content after the other, on the page's colour.
    hero.set_fade_mode(FadeMode::Through);
    hero.set_container_color(Some(page_color()));
    let h = hero.clone();
    adw::StyleManager::default().connect_dark_notify(move |_| h.set_container_color(Some(page_color())));
    let page = adw::NavigationPage::builder().title("Box").tag("box").child(&hero).build();

    let nav = adw::NavigationView::new();
    nav.add(&root);
    layer.set_child(Some(&nav));
    if shared {
        layer.set_navigation_view(Some(&nav));
    }
    let demo = Rc::new(Demo { canvas: canvas.clone(), layer: layer.clone(), nav, root, page, hero, title, heading, banner, opened, shared });

    // A click on a box opens it (when the button is let go on it, as a button does);
    // anywhere else, the boxes are sent there.
    let click = gtk::GestureClick::new();
    let pressed_on: Rc<Cell<Option<usize>>> = Rc::default();
    let (d, on) = (demo.clone(), pressed_on.clone());
    click.connect_pressed(move |gesture, _, x, y| {
        d.canvas.area.grab_focus();
        on.set(d.canvas.box_at(x, y));
        if on.get().is_none() {
            d.canvas.send_to(x, y);
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    let d = demo.clone();
    click.connect_released(move |_, _, x, y| {
        if let Some(k) = pressed_on.take()
            && d.canvas.box_at(x, y) == Some(k)
        {
            d.open(k);
        }
    });
    area.add_controller(click);
    // From the keyboard: 1 to 6 open a box.
    let keys = gtk::EventControllerKey::new();
    let d = demo.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        let n = key.to_unicode().and_then(|c| c.to_digit(10)).unwrap_or(0) as usize;
        if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) || !(1..=BOXES).contains(&n) {
            return glib::Propagation::Proceed;
        }
        d.open(n - 1);
        glib::Propagation::Stop
    });
    area.add_controller(keys);
    area.update_property(&[gtk::accessible::Property::Label("Canvas with six boxes"), gtk::accessible::Property::Description("Click a box or press its number to open it; click elsewhere to send the boxes there")]);

    let window = adw::ApplicationWindow::builder().application(app).title("Springs and curves").default_width(1000).default_height(680).content(&layer).build();
    if let Some(path) = std::env::var_os("SMTH_SPRINGS_TOUR") {
        tour(app, &window, &demo, path.into());
    } else if std::env::var_os("SMTH_SPRINGS_PROBE").is_some() {
        probe(&window, &demo);
    } else if let Some(seconds) = std::env::var("SMTH_OPEN_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        // (`SMTH_OPEN_BENCH_AB=1`: the lighter software effects and the full look in
        // turn, one opening and closing each, measured apart in one run.)
        let ab = std::env::var_os("SMTH_OPEN_BENCH_AB").is_some();
        let measured = |light: Option<bool>| {
            let d = demo.clone();
            FrameStats::attach(&window, move || {
                light.is_none_or(|light| (d.layer.software_effects() == gtk_smth::SharedEffects::Light) == light)
                    && d.pages_busy()
                    && d.page_shown().is_some_and(|shown| shown > 0.02 && shown < 0.98)
            })
        };
        if ab {
            let (full, light) = (measured(Some(false)), measured(Some(true)));
            // (Snapshot and rendering apart: both measure the layer's snapshot.)
            window.set_content(None::<&gtk::Widget>);
            window.set_content(Some(&full.meter(&light.meter(&layer))));
            open_bench(app, &demo, &full, seconds, Some(&light));
        } else {
            let stats = measured(None);
            if std::env::var_os("SMTH_RENDER_PROFILE").is_some() {
                // (Measured from the layer down: the frames' render nodes are kept.)
                window.set_content(None::<&gtk::Widget>);
                window.set_content(Some(&stats.meter(&layer)));
            }
            open_bench(app, &demo, &stats, seconds, None);
        }
    } else if let Some(seconds) = std::env::var("SMTH_CANVAS_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        let c = canvas.clone();
        let stats = FrameStats::attach(&window, move || !c.settled());
        canvas_bench(app, &canvas, &stats, seconds);
    }
    window.present();
    canvas.update_status();
    curves.update_status();
    status.set_tooltip_text(Some("Click a box to open it, anywhere else to send the boxes · Ctrl+scroll or pinch to zoom"));

    if let Some(path) = std::env::var_os("SMTH_CURVES") {
        stack.set_visible_child_name("curves");
        script_curves(app, &window, &curves, std::path::PathBuf::from(path));
        return;
    }
    if let Some(path) = std::env::var_os("SMTH_SPRINGS") {
        script(app, &window, &canvas, std::path::PathBuf::from(path));
    }
}

/// Where box 1 is and how fast it moves, as of the boxes' clock.
fn box_state(c: &Canvas) -> String {
    let now = c.now();
    let b = &c.boxes.borrow()[0];
    let (p, v) = (b.value(now), b.velocity(now));
    format!("box 1 at ({:.1}, {:.1}) moving ({:.0}, {:.0}) px/s", p.x(), p.y(), v.x(), v.y())
}

fn script(app: &adw::Application, window: &adw::ApplicationWindow, canvas: &Rc<Canvas>, path: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let dir = std::env::var_os("SMTH_CAPTURE").map(std::path::PathBuf::from);
    let shot = |ms: u64, name: &'static str| {
        if let Some(dir) = dir.clone() {
            let w = window.clone();
            at(ms, Box::new(move || gtk_smth_demos::demo::capture(&w, &dir.join(name))));
        }
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    if path.as_os_str() != "-" {
        at(0, Box::new(move || match Recorder::start(&w, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        }));
    }
    shot(100, "1-start.png");
    let c = canvas.clone();
    at(200, Box::new(move || {
        c.send_to(260.0, 380.0);
        println!("click at (260, 380): {}", box_state(&c));
    }));
    shot(280, "2-on-the-way.png");
    // Mid-flight: a new point. Position and velocity carry over.
    let c = canvas.clone();
    at(320, Box::new(move || {
        println!("before the second click: {}", box_state(&c));
        c.send_to(700.0, 200.0);
        println!("right after it:          {}", box_state(&c));
    }));
    shot(400, "3-turning.png");
    shot(560, "4-trailing.png");
    let c = canvas.clone();
    at(1800, Box::new(move || println!("settled: {}, {}", c.settled(), box_state(&c))));
    shot(1850, "5-arrived.png");
    // Zoom in, and back out before it gets there.
    let c = canvas.clone();
    at(2100, Box::new(move || c.zoom_to(2.5)));
    shot(2160, "6-zooming-in.png");
    let c = canvas.clone();
    at(2200, Box::new(move || {
        println!("zoom before retarget: {:.3} at {:.2}/s", c.zoom.value(), c.zoom.velocity());
        c.zoom_to(0.6);
        println!("zoom after retarget:  {:.3} at {:.2}/s", c.zoom.value(), c.zoom.velocity());
    }));
    shot(2300, "7-zoom-turning.png");
    let c = canvas.clone();
    at(3600, Box::new(move || println!("zoom settled: {} at {:.3}", !c.zoom.is_animating(), c.zoom.value())));
    shot(3650, "8-zoomed-out.png");
    // While zoomed out, send the boxes again (clicks map through the zoom).
    let c = canvas.clone();
    at(3800, Box::new(move || c.send_to(480.0, 300.0)));
    let c = canvas.clone();
    at(3950, Box::new(move || println!("150 ms later: {}", box_state(&c))));
    shot(4000, "9-zoomed-out-moving.png");
    let c = canvas.clone();
    at(4300, Box::new(move || c.zoom_to(1.0)));
    shot(5400, "10-end.png");
    let (r, w, app) = (recorder, window.clone(), app.clone());
    at(5600, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        app.quit();
    }));
}

/// `SMTH_CURVES`: play every curve, send the emphasized one back at 40 %, print progress.
fn script_curves(app: &adw::Application, window: &adw::ApplicationWindow, curves: &Rc<Curves>, path: std::path::PathBuf) {
    use gtk_smth::timed::Easing;
    use gtk_smth_demos::record::Recorder;
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let dir = std::env::var_os("SMTH_CAPTURE").map(std::path::PathBuf::from);
    let shot = |ms: u64, name: &'static str| {
        if let Some(dir) = dir.clone() {
            let w = window.clone();
            at(ms, Box::new(move || gtk_smth_demos::demo::capture(&w, &dir.join(name))));
        }
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    if path.as_os_str() != "-" {
        at(0, Box::new(move || match Recorder::start(&w, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        }));
    }
    let linear = EasingPreset::ALL.iter().position(|&p| p == EasingPreset::Linear).unwrap();
    let emphasized = EasingPreset::ALL.iter().position(|&p| p == EasingPreset::Emphasized).unwrap();
    shot(100, "curves-1-start.png");
    let c = curves.clone();
    at(200, Box::new(move || {
        c.toggle(None);
        // After the first frame that moved: linear progress is the time that counted.
        let c2 = c.clone();
        let frames = Rc::new(Cell::new(0));
        c.area.add_tick_callback(move |_, _| {
            frames.set(frames.get() + 1);
            if frames.get() < 3 {
                return glib::ControlFlow::Continue;
            }
            let now = c2.now();
            let p = c2.plots.borrow()[linear].value.value(now);
            println!(
                "after the first frames: linear at {:.3} ({:.0} ms of {} ms; slow start {} ms, guard {})",
                p,
                p * c2.duration.get().seconds() * 1000.0,
                c2.duration.get().millis(),
                c2.slow.ms(),
                if std::env::var("SMTH_PACING_GUARD").is_ok_and(|v| v == "0") { "off" } else { "on" }
            );
            glib::ControlFlow::Break
        });
    }));
    shot(450, "curves-2-halfway.png");
    // Emphasized at about 40 % of its time: send it back.
    let c = curves.clone();
    at(400, Box::new(move || {
        let now = c.now();
        let (v, s) = {
            let plots = c.plots.borrow();
            (plots[emphasized].value.value(now), plots[emphasized].value.velocity(now))
        };
        let t = (now - c.plots.borrow()[emphasized].started) / c.duration.get().seconds();
        println!("emphasized at {:.0} % of its time: {v:.3} (the curve gives {:.3}), moving {s:.2}/s", t * 100.0, Easing::EMPHASIZED.transform(t));
        c.toggle(Some(emphasized));
        let (v2, s2) = {
            let plots = c.plots.borrow();
            (plots[emphasized].value.value(now), plots[emphasized].value.velocity(now))
        };
        println!("right after sending it back:        {v2:.3}, moving {s2:.2}/s (no jump, same speed)");
    }));
    shot(520, "curves-3-turning.png");
    let c = curves.clone();
    at(1600, Box::new(move || {
        let now = c.now();
        let values: Vec<String> = c.plots.borrow().iter().map(|p| format!("{} {:.2}", p.preset.label(), p.value.value(now))).collect();
        println!("settled: {} · {}", c.settled(), values.join(", "));
    }));
    shot(1650, "curves-4-end.png");
    let (r, w, app) = (recorder, window.clone(), app.clone());
    at(1900, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        app.quit();
    }));
}

/// `SMTH_CANVAS_BENCH`: send the boxes to another point every 700 ms (what registering
/// them costs a canvas whose items move: `SMTH_SPRINGS_SHARED=0` is the same without).
fn canvas_bench(app: &adw::Application, canvas: &Rc<Canvas>, stats: &Rc<FrameStats>, seconds: u64) {
    let (c, s, a) = (canvas.clone(), stats.clone(), app.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        s.reset();
        let n = Rc::new(Cell::new(0_u32));
        let (c2, n2) = (c.clone(), n.clone());
        glib::timeout_add_local(Duration::from_millis(700), move || {
            let points = [(260.0, 380.0), (700.0, 200.0), (480.0, 300.0), (200.0, 160.0)];
            let (x, y) = points[n2.get() as usize % points.len()];
            c2.send_to(x, y);
            n2.set(n2.get() + 1);
            glib::ControlFlow::Continue
        });
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            let st = s.get();
            println!("boxes moving (registered {}): {} · {} sends", !c.handles.is_empty(), st.summary(), n.get());
            println!("{}", st.phases_summary());
            println!("{}", st.presented_summary());
            a.quit();
        });
    });
}

/// `SMTH_OPEN_BENCH`: open a box and go back, every 700 ms. With `light`, the layer's
/// software effects change after every closing, and `stats` measures the full look,
/// `light` the lighter one.
fn open_bench(app: &adw::Application, demo: &Rc<Demo>, stats: &Rc<FrameStats>, seconds: u64, light: Option<&Rc<FrameStats>>) {
    let (d, s, a, l) = (demo.clone(), stats.clone(), app.clone(), light.cloned());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        s.reset();
        if let Some(l) = &l {
            l.reset();
        }
        // (`SMTH_RENDER_PROFILE=1`: where the rendering time goes, by node type.)
        let profile = std::env::var_os("SMTH_RENDER_PROFILE").is_some();
        if profile {
            for (stats, light) in std::iter::once((&s, false)).chain(l.as_ref().map(|l| (l, true))) {
                let d = d.clone();
                let ab = l.is_some();
                stats.sample_nodes_when(3, 12, move || {
                    (!ab || (d.layer.software_effects() == gtk_smth::SharedEffects::Light) == light) && d.pages_busy() && d.page_shown().is_some_and(|shown| shown > 0.1 && shown < 0.9)
                });
            }
        }
        let switches = Rc::new(Cell::new(0_u32));
        let (d2, n, ab) = (d.clone(), switches.clone(), l.is_some());
        let (s2, l2) = (s.clone(), l.clone());
        glib::timeout_add_local(Duration::from_millis(700), move || {
            if d2.on_page() {
                d2.back()
            } else {
                // (In turn: the first opening, which takes the pictures, isn't counted.)
                if ab && n.get() == 2 {
                    s2.reset();
                    l2.iter().for_each(|l| l.reset());
                }
                if ab {
                    // (A B B A: neither is always the odd one.)
                    let cycle = n.get() / 2;
                    let light = cycle.div_ceil(2) % 2 == 0;
                    d2.layer.set_software_effects(if light { gtk_smth::SharedEffects::Light } else { gtk_smth::SharedEffects::Full });
                }
                d2.open(2)
            }
            n.set(n.get() + 1);
            glib::ControlFlow::Continue
        });
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            for (name, s) in std::iter::once(("", &s)).chain(l.as_ref().map(|l| (" light", l))) {
                let st = s.get();
                println!("boxes that open (shared {}{name}): {} · {} page switches", d.shared, st.summary(), switches.get());
                println!("{}", st.phases_summary());
                println!("{}", st.presented_summary());
                if let Some(line) = gtk_smth_demos::toggles::kept_shadows_line() {
                    println!("{line}");
                }
                if let Some(line) = gtk_smth_demos::toggles::occlusion_line() {
                    println!("{line}");
                }
                if profile {
                    println!("{}", gtk_smth_demos::render_profile::report(&s.take_samples(), None));
                }
            }
            a.quit();
        });
    });
}

/// What one painted frame showed.
struct Sample {
    flight: Option<FlightInfo>,
    /// The open box's box (layer coordinates), if the canvas was shown.
    box_rect: Option<Rect>,
    /// The canvas drew the open box.
    box_drawn: bool,
    /// The page drew itself in place.
    page_in_place: bool,
    /// The page's resting place (layer coordinates, without its slide), if it was shown.
    page_rest: Option<Rect>,
    busy: bool,
}

fn sampler(window: &adw::ApplicationWindow, demo: &Rc<Demo>) -> Rc<RefCell<Vec<Sample>>> {
    let samples: Rc<RefCell<Vec<Sample>>> = Rc::default();
    let (d, s) = (demo.clone(), samples.clone());
    window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (d, s) = (d.clone(), s.clone());
        clock.connect_after_paint(move |_| {
            let k = d.opened.get().unwrap_or(0);
            s.borrow_mut().push(Sample {
                flight: d.flight(),
                box_rect: d.box_in_layer(k),
                box_drawn: d.canvas.area.is_mapped() && d.canvas.drawn.get()[k],
                page_in_place: d.hero.is_mapped() && !d.hero.is_hidden_in_place(),
                page_rest: d.hero.is_mapped().then(|| {
                    let mut rest = d.rect(&d.hero);
                    rest.x -= d.page_slide();
                    rest
                }),
                busy: d.pages_busy(),
            });
        });
    });
    samples
}

fn flown(samples: &[Sample]) -> Vec<&FlightInfo> {
    samples.iter().filter_map(|s| s.flight.as_ref()).collect()
}

/// Five frames of flight, or every frame the navigation had and at least three (a busy
/// machine's first frame maps the page).
fn enough_frames(samples: &[Sample]) -> bool {
    let flown = flown(samples).len();
    flown >= 5 || (flown >= 3 && flown >= samples.iter().filter(|s| s.busy).count())
}

/// No frame without the box (on the canvas, in flight or as the page), none with it
/// twice: the canvas leaves it out in every frame the layer draws it.
fn seamless(samples: &[Sample]) -> Result<(), String> {
    let gaps = samples.iter().filter(|s| s.busy && s.flight.is_none() && !s.box_drawn && !s.page_in_place).count();
    let twice = samples.iter().filter(|s| s.flight.is_some() && (s.box_drawn || s.page_in_place)).count();
    if gaps + twice == 0 { Ok(()) } else { Err(format!("{} frames: {gaps} without it, {twice} with it twice", samples.len())) }
}

/// No jump: in every frame the flight's box is the container transform's from the box
/// (where it is in that frame) to the page at the flight's openness, and the openness
/// goes one way, or turns around once without a jump. (Its steps are the page's: a frame
/// the machine drops is a larger step of both. How far open it is follows the page; the
/// swipe probe checks that against the slide.)
fn no_jump(d: &Demo, samples: &[Sample]) -> Result<(), String> {
    for (n, s) in samples.iter().enumerate() {
        if let (Some(f), Some(closed), Some(open)) = (&s.flight, s.box_rect, s.page_rest) {
            let want = d.hero.container().bounds(closed, open, f.openness);
            let off = [want.x - f.rect.x, want.y - f.rect.y, want.w - f.rect.w, want.h - f.rect.h].into_iter().map(f64::abs).fold(0.0, f64::max);
            if off > 1.0 {
                return Err(format!("frame {n}: at {:?}, the transform at {:.3} open is at {want:?}", f.rect, f.openness));
            }
        }
    }
    let open: Vec<f64> = flown(samples).iter().map(|f| f.openness).collect();
    let steps: Vec<f64> = open.windows(2).map(|w| w[1] - w[0]).filter(|s| s.abs() > 1e-9).collect();
    let turns: Vec<usize> = (1..steps.len()).filter(|&n| steps[n].signum() != steps[n - 1].signum()).collect();
    match turns.as_slice() {
        [] => Ok(()),
        [n] => {
            let around = steps[n - 1].abs().max(steps.get(n + 1).map_or(0.0, |s| s.abs()));
            if steps[*n].abs() <= 3.0 * around + 0.05 { Ok(()) } else { Err(format!("turned around with a jump of {:.3} (steps around it {around:.3})", steps[*n])) }
        }
        _ => Err(format!("the openness turned {} times: {open:?}", turns.len())),
    }
}

fn near(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

/// In every frame, the flight's closed end is where the box is in that frame.
fn with_the_box(samples: &[Sample], end: impl Fn(&FlightInfo) -> Option<Rect>) -> Result<(), String> {
    for (n, s) in samples.iter().enumerate() {
        if let (Some(f), Some(at)) = (&s.flight, s.box_rect) {
            let Some(end) = end(f) else { return Err(format!("frame {n}: no end")) };
            if !near(end, at, 2.0) {
                return Err(format!("frame {n}: the flight's end {end:?}, the box {at:?}"));
            }
        }
    }
    Ok(())
}

type Judge = Box<dyn Fn(&Rc<Demo>, &[Sample]) -> Result<(), String>>;
type Step = Box<dyn FnOnce(&Rc<Demo>)>;

/// `SMTH_SPRINGS_TOUR`: boxes of the canvas that open into their page and go back, in
/// every case.
fn tour(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, path: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let tour = gtk_smth_demos::tour::Tour::new(1000);
    let samples = sampler(window, demo);
    let flies = motion::level(&demo.layer) == MotionLevel::Full;
    println!("tour: motion {:?}", motion::level(&demo.layer));
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path.as_os_str() != "-" {
        let (r, w) = (recorder.clone(), window.clone());
        tour.at(0, move || match Recorder::start(&w, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    let clock = Cell::new(200_u64);
    let after = |ms: u64| {
        clock.set(clock.get() + ms);
        clock.get()
    };
    let act = |ms: u64, f: Step| {
        let (d, s) = (demo.clone(), samples.clone());
        tour.at(ms, move || {
            s.borrow_mut().clear();
            f(&d);
        });
    };
    // Once the page is part of the way: out (`closing`) or in.
    let midway = |ms: u64, what: &'static str, closing: bool, f: Step| {
        let (d, d2) = (demo.clone(), demo.clone());
        tour.wait_then(
            ms,
            what,
            move || !flies || (d.pages_busy() && d.page_shown().is_some_and(|s| if closing { s < 0.75 } else { s < 0.85 })),
            move || f(&d2),
        );
    };
    let landed = |ms: u64, what: &'static str, on_page: bool| {
        let d = demo.clone();
        tour.check(ms, what, move || d.calm() && d.on_page() == on_page);
    };
    let judge = |ms: u64, what: &'static str, f: Judge| {
        let (d, s, t) = (demo.clone(), samples.clone(), tour.clone());
        tour.at(ms, move || {
            let samples = s.borrow();
            let mut result = if flies {
                f(&d, &samples)
            } else if flown(&samples).is_empty() {
                Ok(())
            } else {
                Err("something flew".into())
            };
            let left = (0..BOXES).filter(|&k| d.canvas.is_hidden(k)).count() + usize::from(d.hero.is_hidden_in_place() || d.hero.is_in_flight());
            if left > 0 {
                result = Err(format!("{left} ends left out of their place"));
            }
            if d.canvas.area.is_mapped() && d.canvas.drawn.get() != [true; BOXES] {
                result = Err(format!("the canvas doesn't draw every box: {:?}", d.canvas.drawn.get()));
            }
            if let Err(why) = &result {
                println!("  {why}");
            }
            t.report(what, result.is_ok());
        });
    };
    // As a click on box `k` would: on its middle, through the canvas's hit test.
    let open = |ms: u64, k: usize| {
        act(ms, Box::new(move |d| {
            let r = d.canvas.box_rect(k, d.canvas.now());
            d.canvas.area.grab_focus();
            match d.canvas.box_at(r.x + r.w / 2.0, r.y + r.h / 2.0) {
                Some(hit) if hit == k => d.open(k),
                hit => println!("  the hit test found {hit:?} at box {k}'s middle"),
            }
        }));
    };
    let back = |ms: u64| act(ms, Box::new(|d| d.back()));
    let opened_from_its_box = || -> Judge {
        Box::new(|d, samples| {
            let flown = flown(samples);
            if !enough_frames(samples) || flown.iter().any(|f| f.to_place || f.lost || !f.bounds) {
                return Err(format!("{} frames (container transforms: {})", flown.len(), flown.iter().filter(|f| f.bounds).count()));
            }
            with_the_box(samples, |f| Some(f.source))?;
            seamless(samples)?;
            no_jump(d, samples)
        })
    };
    let closed_into_its_box = || -> Judge {
        Box::new(|d, samples| {
            let flown = flown(samples);
            if !enough_frames(samples) || flown.iter().any(|f| f.to_place || f.lost || !f.bounds) {
                return Err(format!("{} frames (container transforms: {})", flown.len(), flown.iter().filter(|f| f.bounds).count()));
            }
            with_the_box(samples, |f| f.target)?;
            seamless(samples)?;
            no_jump(d, samples)
        })
    };
    // And the box moved on the canvas while it flew (or was larger: zoomed).
    let and_moving = |judge: Judge| -> Judge {
        Box::new(move |d, samples| {
            judge(d, samples)?;
            let at: Vec<Rect> = samples.iter().filter(|s| s.flight.is_some()).filter_map(|s| s.box_rect).collect();
            let moved = at.windows(2).filter(|w| !near(w[0], w[1], 0.5)).count();
            if moved >= 3 || (moved >= 1 && moved + 1 >= at.len()) { Ok(()) } else { Err(format!("the box moved in {moved} of {} frames of flight", at.len())) }
        })
    };
    let and_zoomed = |judge: Judge| -> Judge {
        Box::new(move |d, samples| {
            judge(d, samples)?;
            match samples.iter().find_map(|s| s.flight.as_ref().and(s.box_rect)) {
                Some(r) if (r.w - BOX * 1.6).abs() < 1.0 => Ok(()),
                r => Err(format!("the box wasn't zoomed: {r:?}")),
            }
        })
    };
    let focus_on_the_canvas = || -> Judge {
        Box::new(|d, _| {
            let focus = d.canvas.area.root().and_then(|r| r.focus());
            if focus.as_ref() == Some(d.canvas.area.upcast_ref::<gtk::Widget>()) { Ok(()) } else { Err(format!("the focus is on {focus:?}")) }
        })
    };
    let settled = |ms: u64, what: &'static str| {
        let d = demo.clone();
        tour.check(ms, what, move || d.canvas.settled() && !d.canvas.zoom.is_animating());
    };

    // `SMTH_CAPTURE=<dir>`: pictures of the way there and back.
    let dir = std::env::var_os("SMTH_CAPTURE").map(std::path::PathBuf::from);
    let shot = |ms: u64, name: &'static str, closing: bool, at: f64| {
        if let Some(dir) = dir.clone() {
            let (d, w) = (demo.clone(), window.clone());
            tour.wait_then(
                ms,
                name,
                move || d.flight().is_some_and(|f| if closing { f.openness <= at } else { f.openness >= at }),
                move || gtk_smth_demos::demo::capture(&w, &dir.join(name)),
            );
        }
    };

    // A box opens into its page and the page closes into it.
    open(after(300), 2);
    shot(after(1), "1-opening.png", false, 0.3);
    shot(after(1), "2-opening.png", false, 0.7);
    landed(after(150), "box 3's page is shown", true);
    judge(after(20), "it opened from the box, in every frame", opened_from_its_box());
    back(after(350));
    shot(after(1), "3-closing.png", true, 0.6);
    shot(after(1), "4-closing.png", true, 0.2);
    landed(after(150), "back on the canvas", false);
    judge(after(20), "and closed into the box", closed_into_its_box());
    judge(after(1), "the focus is back on the canvas", focus_on_the_canvas());

    // The boxes were sent elsewhere while the page was open.
    open(after(350), 1);
    landed(after(150), "box 2's page is shown", true);
    act(after(200), Box::new(|d| d.canvas.send_to(720.0, 260.0)));
    settled(after(1), "the boxes are there");
    back(after(200));
    landed(after(150), "back on the canvas", false);
    judge(after(20), "sent elsewhere while open: into where the box is now", closed_into_its_box());

    // The boxes move while the page closes: the flight follows the box.
    open(after(350), 0);
    landed(after(150), "box 1's page is shown", true);
    back(after(300));
    midway(after(1), "the page is part of the way out", true, Box::new(|d| d.canvas.send_to(300.0, 420.0)));
    landed(after(150), "back on the canvas", false);
    judge(after(20), "the box moves on the way back: the page follows it, without a jump", and_moving(closed_into_its_box()));
    settled(after(1), "the boxes are there");

    // Opened while the boxes move.
    act(after(300), Box::new(|d| d.canvas.send_to(640.0, 330.0)));
    open(after(60), 4);
    landed(after(150), "box 5's page is shown", true);
    judge(after(20), "opened while moving: from where the box is in every frame", and_moving(opened_from_its_box()));
    back(after(350));
    landed(after(150), "back on the canvas", false);
    judge(after(20), "and closed into it", closed_into_its_box());
    settled(after(1), "the boxes are there");

    // Zoomed in: from and into the larger box.
    act(after(200), Box::new(|d| d.canvas.zoom_to(1.6)));
    settled(after(1), "zoomed in");
    open(after(200), 5);
    landed(after(150), "box 6's page is shown", true);
    judge(after(20), "zoomed: it opened from the larger box", and_zoomed(opened_from_its_box()));
    back(after(350));
    landed(after(150), "back on the canvas", false);
    judge(after(20), "and closed into the larger box", and_zoomed(closed_into_its_box()));
    act(after(200), Box::new(|d| d.canvas.zoom_to(1.0)));
    settled(after(1), "zoomed out again");

    // Turned around: back while the page opens.
    open(after(300), 3);
    midway(after(1), "the page is part of the way in", false, Box::new(|d| d.back()));
    landed(after(150), "back on the canvas", false);
    judge(after(20), "turned around: back into the box, without a jump", Box::new(|d, samples| {
        let flown = flown(samples);
        if flown.len() < 3 || flown.iter().any(|f| f.to_place || f.lost) {
            return Err(format!("{} frames", flown.len()));
        }
        // (The view turns its push around, or pops in a transition of its own from the
        // page: the box is the smaller end either way.)
        with_the_box(samples, |f| if f.target.is_none_or(|t| f.source.w <= t.w) { Some(f.source) } else { f.target })?;
        seamless(samples)?;
        no_jump(d, samples)
    }));
    judge(after(1), "the focus is back on the canvas", focus_on_the_canvas());

    let (t, a, r) = (tour.clone(), app.clone(), recorder.clone());
    let w = window.clone();
    tour.at(after(500), move || {
        t.summary();
        if let Some(rec) = r.borrow_mut().take() {
            rec.finish(w.frame_clock().map_or(0, |c| c.frame_time()));
        }
        FAILED.set(t.results().1 > 0);
        a.quit();
    });
    tour.start();
}

/// `SMTH_SPRINGS_PROBE`: for swiping back with real (simulated) fingers from outside
/// (`demos/scripts/drive-springs.py`). Maximized, it opens box 3 and prints
/// `probe: ready` when that is shown; from then on it checks every transition the layer
/// follows, frame by frame, and prints how it ended.
fn probe(window: &adw::ApplicationWindow, demo: &Rc<Demo>) {
    /// One painted frame of a transition.
    struct Frame {
        /// The flight: how far open, whether it is a container transform, and how far
        /// its box is from the transform's at that openness (px).
        flight: Option<(f64, bool, f64)>,
        /// How much of the page was in, if it was shown.
        shown: Option<f64>,
        in_place: bool,
    }
    const K: usize = 2;
    window.maximize();
    let frames: Rc<RefCell<Vec<Frame>>> = Rc::default();
    let ready = Rc::new(Cell::new(false));
    let (d, f) = (demo.clone(), frames.clone());
    window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (d, f) = (d.clone(), f.clone());
        clock.connect_after_paint(move |_| {
            let shown = d.page_shown();
            let flight = d.flight().map(|flight| {
                let off = match d.box_in_layer(K) {
                    Some(closed) if d.hero.is_mapped() => {
                        // The page's resting place: where it is, without its slide.
                        let mut open = d.rect(&d.hero);
                        open.x -= d.page_slide();
                        let want = d.hero.container().bounds(closed, open, flight.openness);
                        [want.x - flight.rect.x, want.y - flight.rect.y, want.w - flight.rect.w, want.h - flight.rect.h].into_iter().map(f64::abs).fold(0.0, f64::max)
                    }
                    _ => 0.0,
                };
                (flight.openness, flight.bounds, off)
            });
            let in_place = (d.canvas.area.is_mapped() && d.canvas.drawn.get()[K]) || (d.hero.is_mapped() && !d.hero.is_hidden_in_place());
            f.borrow_mut().push(Frame { flight, shown, in_place });
        });
    });
    let (f, r) = (frames.clone(), ready.clone());
    demo.layer.connect_transition_started(move |_, transition| {
        if r.get() && transition.follows_navigation() {
            f.borrow_mut().clear();
            println!("probe: started");
        }
    });
    let (d, f, r) = (demo.clone(), frames.clone(), ready.clone());
    demo.layer.connect_transition_finished(move |_, transition, committed| {
        if !r.get() || !transition.follows_navigation() {
            return;
        }
        let frames = f.borrow();
        let check = |what: &str, ok: bool| println!("check swipe: {what}: {}", if ok { "ok" } else { "FAILED" });
        let flown: Vec<(f64, bool, f64, Option<f64>)> = frames.iter().filter_map(|f| f.flight.map(|(o, b, off)| (o, b, off, f.shown))).collect();
        check("a container transform in every frame", !flown.is_empty() && flown.iter().all(|f| f.1));
        check("as far open as the page is in, in every frame", flown.iter().all(|(o, _, _, shown)| shown.is_none_or(|s| (o - s).abs() < 1e-6)));
        check("its box is the transform's for how far open it is", flown.iter().all(|(_, _, off, _)| *off < 1.0));
        let mut between: Vec<i64> = flown.iter().filter(|(o, ..)| *o > 0.02 && *o < 0.98).map(|(o, ..)| (o * 1000.0) as i64).collect();
        between.dedup();
        check("it moved with the page", between.len() >= 5);
        let gaps = frames.iter().filter(|f| f.flight.is_none() && !f.in_place).count();
        let twice = frames.iter().filter(|f| f.flight.is_some() && f.in_place).count();
        check("no frame without it, none with two", gaps == 0 && twice == 0);
        let left = (0..BOXES).filter(|&k| d.canvas.is_hidden(k)).count();
        check("no box left out of the canvas", left == 0 || d.layer.shared_flights().len() == left);
        let furthest = flown.iter().map(|(o, ..)| 1.0 - *o).fold(0.0, f64::max);
        println!("probe: finished committed={committed} on_page={} frames={} furthest={furthest:.2}", d.on_page(), frames.len());
    });
    let d = demo.clone();
    glib::timeout_add_local_once(Duration::from_millis(1000), move || {
        // (As a click on it or its number key would: the canvas has the focus.)
        d.canvas.area.grab_focus();
        d.open(K);
        let d = d.clone();
        glib::timeout_add_local(Duration::from_millis(20), move || {
            if d.on_page() && d.calm() {
                ready.set(true);
                println!("probe: ready");
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    });
}
