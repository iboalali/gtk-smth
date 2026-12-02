//! Springs without a container, on a cairo `DrawingArea`.
//!
//! - Click: the boxes spring to a cluster around the point, each a little softer than the
//!   one before, so they trail. Click again while they move: they turn towards the new
//!   point and keep their speed. All boxes are `SpringValue<graphene::Point>`s stepped by
//!   hand from one frame clock callback of the area, the way a canvas with many objects
//!   would do it.
//! - Ctrl+scroll, a pinch on a touchpad or touchscreen, or Ctrl+plus / Ctrl+minus /
//!   Ctrl+0: the zoom springs, retargeting with every step. The zoom is a
//!   `SpringAnimation<f64>` on the area's frame clock that redraws on every change.
//! - The drop-down picks the spring (`motion::Preset`), Slow runs at 20% speed. With
//!   reduced motion or animations off (`motion::level`) everything jumps.
//!
//! Scripted run: `PROTO_SPRINGS=<file.mp4>` records clicks (one mid-flight), zooms in and
//! out mid-flight and quits, printing positions and velocities around each retarget;
//! with `PROTO_CAPTURE=<dir>` it saves PNGs. `PROTO_SPRINGS=-` runs it without the video:
//! the recorder writes the frames of an idle stretch in one go when drawing resumes, which
//! stalls the frame clock, so take the PNGs from a run without it. `PROTO_REDUCED_MOTION=1` asks GTK for
//! reduced motion (GTK ≥ 4.20) first.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib, graphene};
use gtk_smth::motion::{self, MotionLevel, Preset};
use gtk_smth::spring::{SpringAnimation, SpringValue};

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
    /// The boxes' clock (seconds), advanced by frame time while they move.
    now: Cell<f64>,
    last_frame: Cell<Option<i64>>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
    zoom: SpringAnimation<f64>,
    preset: Cell<Preset>,
    time_scale: Cell<f64>,
}

impl Canvas {
    fn new(area: &gtk::DrawingArea, status: &gtk::Label) -> Rc<Self> {
        let boxes = (0..BOXES).map(|k| SpringValue::new(graphene::Point::new(80.0 + 70.0 * k as f32, 80.0))).collect();
        let zoom = SpringAnimation::new(area, 1.0_f64);
        // A zoom factor, not pixels: settle within 1/2000.
        zoom.set_precision(0.0005);
        let canvas = Rc::new(Self {
            area: area.clone(),
            status: status.clone(),
            boxes: RefCell::new(boxes),
            now: Cell::new(0.0),
            last_frame: Cell::new(None),
            tick: RefCell::new(None),
            zoom,
            preset: Cell::new(Preset::ExpressiveSpatialDefault),
            time_scale: Cell::new(1.0),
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
        self.time_scale.set(scale);
        self.zoom.set_time_scale(scale);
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
        let now = self.now.get();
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
        self.ensure_tick();
        self.area.queue_draw();
    }

    fn zoom_to(&self, zoom: f64) {
        self.zoom.animate_to(zoom.clamp(MIN_ZOOM, MAX_ZOOM));
        self.update_status();
    }

    fn ensure_tick(self: &Rc<Self>) {
        if self.tick.borrow().is_some() || self.settled() {
            return;
        }
        self.last_frame.set(None);
        let weak = Rc::downgrade(self);
        let id = self.area.add_tick_callback(move |_, clock| {
            let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
            let frame_time = clock.frame_time();
            if let Some(last) = c.last_frame.get() {
                c.now.set(c.now.get() + (frame_time - last).max(0) as f64 / 1e6 * c.time_scale.get());
            }
            c.last_frame.set(Some(frame_time));
            let now = c.now.get();
            for b in c.boxes.borrow_mut().iter_mut() {
                if b.is_settled(now) {
                    b.finish();
                }
            }
            c.area.queue_draw();
            c.update_status();
            if c.settled() {
                c.tick.take();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        self.tick.replace(Some(id));
    }

    fn settled(&self) -> bool {
        let now = self.now.get();
        self.boxes.borrow().iter().all(|b| b.is_settled(now))
    }

    fn update_status(&self) {
        let now = self.now.get();
        let moving = self.boxes.borrow().iter().filter(|b| !b.is_settled(now)).count();
        let level = match motion::level(&self.area) {
            MotionLevel::Full => "full motion",
            MotionLevel::Reduced => "reduced motion: jumps",
            MotionLevel::Off => "animations off: jumps",
        };
        self.status.set_label(&format!(
            "zoom {:.2} → {:.2} · {moving} of {BOXES} boxes moving · {} · {level}",
            self.zoom.value(),
            self.zoom.target(),
            self.preset.get().label()
        ));
    }

    fn draw(&self, cr: &gtk::cairo::Context, width: f64, height: f64) {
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
        let now = self.now.get();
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
    let canvas = Canvas::new(&area, &status);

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
    let slow = gtk::ToggleButton::builder().label("Slow").tooltip_text("20% speed").build();
    let c = canvas.clone();
    slow.connect_toggled(move |b| c.set_time_scale(if b.is_active() { 0.2 } else { 1.0 }));

    let header = adw::HeaderBar::new();
    header.pack_start(&presets);
    header.pack_start(&slow);
    let hint = gtk::Label::new(Some("Click to send the boxes · Ctrl+scroll or pinch to zoom"));
    hint.add_css_class("dim-label");
    header.set_title_widget(Some(&hint));

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&area));
    view.add_bottom_bar(&status);

    let window = adw::ApplicationWindow::builder().application(app).title("Springs").default_width(960).default_height(640).content(&view).build();
    window.present();
    canvas.update_status();

    if let Some(path) = std::env::var_os("PROTO_SPRINGS") {
        script(app, &window, &canvas, std::path::PathBuf::from(path));
    }
}

/// Where box 1 is and how fast it moves, as of the boxes' clock.
fn box_state(c: &Canvas) -> String {
    let now = c.now.get();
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
