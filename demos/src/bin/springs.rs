//! Springs and timed curves without a container, on cairo `DrawingArea`s. Two pages:
//!
//! **Springs**
//!
//! - Click: the boxes spring to a cluster around the point, each a little softer than the
//!   one before, so they trail. Click again while they move: they turn towards the new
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
//! Scripted run: `PROTO_SPRINGS=<file.mp4>` records clicks (one mid-flight), zooms in and
//! out mid-flight and quits, printing positions and velocities around each retarget;
//! with `PROTO_CAPTURE=<dir>` it saves PNGs. `PROTO_SPRINGS=-` runs it without the video:
//! the recorder writes the frames of an idle stretch in one go when drawing resumes, which
//! stalls the frame clock, so take the PNGs from a run without it. `PROTO_REDUCED_MOTION=1` asks GTK for
//! reduced motion (GTK ≥ 4.20) first.
//!
//! `PROTO_CURVES=<file.mp4>` (or `-`) switches to the curves page, plays every curve,
//! sends the emphasized one back at 40%, prints the progress of each curve after the first
//! frame and around the retarget, and quits. `PROTO_SLOW_FIRST_FRAME=<ms>` turns on the
//! slow start (on either run), `PROTO_PACING_GUARD=0` turns the guard off.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib, graphene};
use gtk_smth::motion::{self, AnimationClock, DurationToken, EasingPreset, MotionLevel, Preset};
use gtk_smth::spring::{SpringAnimation, SpringValue};
use gtk_smth::timed::{TimedParams, TimedValue};
use gtk_smth_demos::toggles::SlowStart;

const BOXES: usize = 6;
const BOX: f64 = 56.0;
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
}

impl Canvas {
    fn new(area: &gtk::DrawingArea, status: &gtk::Label, slow: &Rc<SlowStart>) -> Rc<Self> {
        let boxes = (0..BOXES).map(|k| SpringValue::new(graphene::Point::new(80.0 + 70.0 * k as f32, 80.0))).collect();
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
        });
        canvas.apply_preset();
        let weak = Rc::downgrade(&canvas);
        canvas.zoom.connect_value_changed(move |_| {
            if let Some(c) = weak.upgrade() {
                c.area.queue_draw();
                c.update_status();
            }
        });
        canvas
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
            "zoom {:.2} → {:.2} · {moving} of {BOXES} boxes moving · {} · {level} · click to send the boxes, Ctrl+scroll or pinch to zoom",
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
        for (k, b) in self.boxes.borrow().iter().enumerate().rev() {
            let p = b.value(now);
            let (x, y) = (p.x() as f64 - BOX / 2.0, p.y() as f64 - BOX / 2.0);
            rounded(cr, x, y, BOX, BOX, 12.0);
            let (r, g, bl) = COLORS[k];
            cr.set_source_rgb(r, g, bl);
            let _ = cr.fill();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_font_size(20.0);
            let text = format!("{}", k + 1);
            if let Ok(ext) = cr.text_extents(&text) {
                cr.move_to(p.x() as f64 - ext.width() / 2.0 - ext.x_bearing(), p.y() as f64 - ext.height() / 2.0 - ext.y_bearing());
                let _ = cr.show_text(&text);
            }
        }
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

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id("org.example.Springs").build();
    app.connect_activate(build);
    app.run_with_args::<&str>(&[])
}

fn build(app: &adw::Application) {
    if std::env::var_os("PROTO_REDUCED_MOTION").is_some()
        && let Some(settings) = gtk::Settings::default()
        && let Some(pspec) = settings.find_property("gtk-interface-reduced-motion")
        && let Some(class) = glib::EnumClass::with_type(pspec.value_type())
        && let Some(value) = class.to_value(1)
    {
        settings.set_property_from_value("gtk-interface-reduced-motion", &value);
    }

    let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).focusable(true).build();
    let status = gtk::Label::builder().xalign(0.0).margin_start(12).margin_end(12).margin_top(6).margin_bottom(6).build();
    status.add_css_class("dim-label");
    status.add_css_class("caption");
    let slow_start = SlowStart::from_env();
    let canvas = Canvas::new(&area, &status, &slow_start);

    let c = canvas.clone();
    area.set_draw_func(move |_, cr, w, h| c.draw(cr, w as f64, h as f64));

    let click = gtk::GestureClick::new();
    let c = canvas.clone();
    click.connect_pressed(move |gesture, _, x, y| {
        c.area.grab_focus();
        c.send_to(x, y);
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    area.add_controller(click);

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
        .active(std::env::var("PROTO_PACING_GUARD").map_or(true, |v| v != "0"))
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

    let window = adw::ApplicationWindow::builder().application(app).title("Springs and curves").default_width(1000).default_height(680).content(&view).build();
    window.present();
    canvas.update_status();
    curves.update_status();
    status.set_tooltip_text(Some("Click to send the boxes · Ctrl+scroll or pinch to zoom"));

    if let Some(path) = std::env::var_os("PROTO_CURVES") {
        stack.set_visible_child_name("curves");
        script_curves(app, &window, &curves, std::path::PathBuf::from(path));
        return;
    }
    if let Some(path) = std::env::var_os("PROTO_SPRINGS") {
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
    let dir = std::env::var_os("PROTO_CAPTURE").map(std::path::PathBuf::from);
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

/// `PROTO_CURVES`: play every curve, send the emphasized one back at 40 %, print progress.
fn script_curves(app: &adw::Application, window: &adw::ApplicationWindow, curves: &Rc<Curves>, path: std::path::PathBuf) {
    use gtk_smth::timed::Easing;
    use gtk_smth_demos::record::Recorder;
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let dir = std::env::var_os("PROTO_CAPTURE").map(std::path::PathBuf::from);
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
                if std::env::var("PROTO_PACING_GUARD").is_ok_and(|v| v == "0") { "off" } else { "on" }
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
