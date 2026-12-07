//! Shared elements into and out of libadwaita's dialogs: a window with the window hook
//! (`SmthWindow`, which is an `AdwWindow`) and a layer around its content; a thumbnail on
//! the page and a large element in an `AdwDialog` (floating, and as a bottom sheet) or an
//! `AdwAlertDialog` with the same key. Presenting the dialog flies the thumbnail into it
//! in step with the sheet (how far open it is, in every frame: its scale and overshoot
//! are the target's movement), drawn by the window's hook above the dialog and its
//! dimming (checked on the pixels); closing it (`close()`, which is what the close
//! button and Escape do) flies it back; closing it while it opens turns it around to
//! the thumbnail; a window without the hook, reduced motion and animations off fly
//! nothing; right to left; the keyboard focus after the dialog closes is where it is
//! without the layer. GTK runs on the main thread, so this test has its own `main`
//! (`harness = false`). Without a display it is skipped; it fails on any GTK warning or
//! critical.
//!
//! Escape and the close button pressed for real, and a bottom sheet swiped down with
//! fingers: `demos/scripts/drive-dialog.py` in the headless session, on the gallery.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, glib, graphene};
use gtk_smth::__private::FlightInfo;
use gtk_smth::{Rect, SharedElement, SharedMode, SharedTransition, SmthWindow, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The transitions seen, and how each ended (`None`: not yet).
type Seen = Rc<RefCell<Vec<(SharedTransition, Option<bool>)>>>;

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn close(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

fn lerp(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w + (b.w - a.w) * t, a.h + (b.h - a.h) * t)
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Option<Rect> {
    let b = widget.as_ref().compute_bounds(layer)?;
    Some(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))
}

fn settings() -> gtk::Settings {
    gtk::Settings::default().expect("settings")
}

/// The photo's colour (opaque blue), BGRA.
const BLUE: [u8; 4] = [255, 0, 0, 255];

fn photo(w: i32, h: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(w).content_height(h).build();
    area.set_draw_func(|_, cr, w, h| {
        cr.set_source_rgb(0.0, 0.0, 1.0);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    area
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Floating,
    Bottom,
    Alert,
}

/// One painted frame: the flight (if any) and how far open the sheet was.
#[derive(Clone, Debug)]
struct Frame {
    flight: Option<FlightInfo>,
    dialog_rect: Option<Rect>,
    open: f64,
    /// The layer's shared element tick ran (it follows something).
    ticking: bool,
}

/// A window (with the hook unless `plain`) whose content is a layer around a page with a
/// focusable button and a 96 × 64 thumbnail (key `photo`), and a dialog with a 320 ×
/// 200 element under the same key.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    button: gtk::Button,
    thumb: SharedElement,
    dialog: adw::Dialog,
    big: SharedElement,
    frames: Rc<RefCell<Vec<Frame>>>,
    transitions: Seen,
}

impl Scene {
    fn new(kind: Kind, plain: bool, mode: SharedMode) -> Scene {
        let layer = TransitionLayer::new();
        let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
        page.set_margin_top(40);
        page.set_margin_start(40);
        let button = gtk::Button::with_label("Open");
        button.set_halign(gtk::Align::Start);
        page.append(&button);
        let thumb = SharedElement::new("photo");
        thumb.set_child(Some(photo(96, 64)));
        thumb.set_halign(gtk::Align::Start);
        thumb.set_mode(mode);
        page.append(&thumb);
        layer.set_child(Some(&page));

        let big = SharedElement::new("photo");
        big.set_child(Some(photo(320, 200)));
        big.set_halign(gtk::Align::Center);
        big.set_mode(mode);
        let dialog: adw::Dialog = match kind {
            Kind::Alert => {
                let alert = adw::AlertDialog::new(Some("A photo"), Some("Blue, all of it."));
                alert.add_response("close", "Close");
                alert.set_extra_child(Some(&big));
                alert.upcast()
            }
            _ => {
                let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
                content.append(&adw::HeaderBar::new());
                big.set_margin_bottom(24);
                content.append(&big);
                content.append(&gtk::Label::new(Some("A photo")));
                let dialog = adw::Dialog::builder().child(&content).title("Photo").build();
                if kind == Kind::Bottom {
                    dialog.set_presentation_mode(adw::DialogPresentationMode::BottomSheet);
                }
                dialog
            }
        };

        let window: gtk::Window = if plain {
            let window = adw::Window::new();
            window.set_content(Some(&layer));
            window.upcast()
        } else {
            let window = SmthWindow::new();
            assert!(window.is_adwaita(), "libadwaita's window");
            window.set_content(Some(&layer));
            window.upcast()
        };
        window.set_default_size(900, 640);
        window.present();
        wait_for("shown", || thumb.is_mapped() && thumb.width() > 0);
        frames(&layer, 3);

        let frames_seen: Rc<RefCell<Vec<Frame>>> = Rc::default();
        let (f, l, d, b) = (frames_seen.clone(), layer.clone(), dialog.clone(), big.clone());
        window.frame_clock().expect("realized").connect_after_paint(move |_| {
            let flight = l.shared_flights().into_iter().next();
            let dialog_rect = b.is_mapped().then(|| bounds(&b, &l)).flatten();
            f.borrow_mut().push(Frame { flight, dialog_rect, open: openness(&d), ticking: l.shared_ticking() });
        });
        let transitions: Seen = Rc::default();
        let t = transitions.clone();
        layer.connect_transition_started(move |_, tr| t.borrow_mut().push((tr.clone(), None)));
        let t = transitions.clone();
        layer.connect_transition_finished(move |_, tr, committed| {
            if let Some(e) = t.borrow_mut().iter_mut().find(|(x, _)| x == tr) {
                e.1 = Some(committed);
            }
        });
        Scene { window, layer, button, thumb, dialog, big, frames: frames_seen, transitions }
    }

    fn open(&self) {
        self.frames.borrow_mut().clear();
        self.dialog.present(Some(&self.window));
    }

    fn opened(&self) {
        wait_for("opened", || openness(&self.dialog) >= 1.0 - 1e-6 && self.layer.shared_flights().is_empty());
        frames(&self.layer, 3);
    }

    fn closed(&self) {
        wait_for("closed", || self.dialog.parent().is_none() && self.layer.shared_flights().is_empty());
        frames(&self.layer, 3);
    }

    fn dialog_transitions(&self) -> Vec<(SharedTransition, Option<bool>)> {
        self.transitions.borrow().iter().filter(|(t, _)| t.follows_dialog()).cloned().collect()
    }
}

/// How far open the dialog's sheet is, as the test sees it (its dimming's opacity, which
/// libadwaita sets to the open progress, up to 1).
fn openness(dialog: &adw::Dialog) -> f64 {
    fn find(w: &gtk::Widget) -> Option<gtk::Widget> {
        let mut c = w.first_child();
        while let Some(child) = c {
            if child.css_name() == "dimming" && child.parent().is_some_and(|p| matches!(p.css_name().as_str(), "floating-sheet" | "bottom-sheet")) {
                return Some(child);
            }
            if let Some(found) = find(&child) {
                return Some(found);
            }
            c = child.next_sibling();
        }
        None
    }
    if dialog.parent().is_none() {
        return 0.0;
    }
    find(dialog.upcast_ref()).map_or(0.0, |d| if d.is_child_visible() { d.opacity() } else { 0.0 })
}

/// Every frame of the flight: in the window's hook, on its way between the thumbnail and
/// the dialog's element in step with the sheet, the target measured where the sheet
/// draws it in that frame.
fn check_flown(frames: &[Frame], thumb: Rect, opening: bool, what: &str) {
    let between = check_in_step(frames, thumb, opening, what);
    // (With software rendering frames are slower, and fewer fall in the middle.)
    assert!(between >= 2, "{what}: it moved with the sheet ({between} frames in the middle)");
}

/// Every flying frame in step with the sheet and between its two ends (the target
/// measured where the sheet draws it in that frame); how many were in the middle.
fn check_in_step(frames: &[Frame], thumb: Rect, opening: bool, what: &str) -> usize {
    let flown: Vec<&Frame> = frames.iter().filter(|f| f.flight.as_ref().is_some_and(|f| f.stage == "flying")).collect();
    assert!(flown.len() >= 5, "{what}: it flew for a while: {} frames of {}", flown.len(), frames.len());
    let mut between = 0;
    for f in &flown {
        let flight = f.flight.as_ref().unwrap();
        assert!(flight.in_window, "{what}: drawn by the window's hook: {flight:?}");
        let progress = if opening { f.open.clamp(0.0, 1.0) } else { 1.0 - f.open.clamp(0.0, 1.0) };
        assert!((flight.progress - progress).abs() < 0.02, "{what}: in step with the sheet: {} vs {progress} ({flight:?})", flight.progress);
        if let Some(dialog_rect) = f.dialog_rect {
            let (from, to) = if opening { (thumb, dialog_rect) } else { (dialog_rect, thumb) };
            if !flight.bounds {
                let want = lerp(from, to, flight.progress);
                assert!(close(flight.rect, want, 1.5), "{what}: between its ends: {:?} vs {want:?} at {}", flight.rect, flight.progress);
            }
        }
        if flight.progress > 0.1 && flight.progress < 0.9 {
            between += 1;
        }
    }
    between
}

fn open_and_close(kind: Kind, mode: SharedMode, what: &str) {
    let s = Scene::new(kind, false, mode);
    let thumb = bounds(&s.thumb, &s.layer).unwrap();
    s.open();
    s.opened();
    let frames = s.frames.borrow().clone();
    check_flown(&frames, thumb, true, &format!("{what}, opening"));
    let ts = s.dialog_transitions();
    assert_eq!(ts.len(), 1, "{what}: one transition following the dialog");
    assert_eq!(ts[0].1, Some(true), "{what}: it got to the dialog");
    assert_eq!(ts[0].0.keys(), [gtk_smth::SharedKey::name("photo")]);
    assert!(!s.big.is_hidden_in_place() && !s.thumb.is_hidden_in_place(), "{what}: both draw in place again");
    // Closed (as its close button and Escape close it): back to the thumbnail.
    s.frames.borrow_mut().clear();
    s.transitions.borrow_mut().clear();
    s.dialog.close();
    s.closed();
    let frames = s.frames.borrow().clone();
    check_flown(&frames, thumb, false, &format!("{what}, closing"));
    let ts = s.dialog_transitions();
    assert_eq!(ts.len(), 1, "{what}: one transition closing");
    assert_eq!(ts[0].1, Some(true), "{what}: it got back to the thumbnail");
    assert!(!s.thumb.is_hidden_in_place());
    s.window.destroy();
}

fn floating() {
    open_and_close(Kind::Floating, SharedMode::Element, "floating");
}

fn bottom_sheet() {
    open_and_close(Kind::Bottom, SharedMode::Element, "bottom sheet");
}

fn alert_dialog() {
    open_and_close(Kind::Alert, SharedMode::Element, "alert");
}

fn as_a_container() {
    open_and_close(Kind::Floating, SharedMode::Bounds, "container");
}

/// Above the dialog and its dimming: half way, the window shows the photo's own blue
/// where the flight is (not dimmed), and the dialog's element leaves a hole in place.
fn drawn_above_the_dialog() {
    let s = Scene::new(Kind::Floating, false, SharedMode::Element);
    s.open();
    wait_for("half way", || s.layer.shared_flights().first().is_some_and(|f| f.stage == "flying" && f.progress > 0.35));
    let flight = s.layer.shared_flights()[0].clone();
    assert!(flight.in_window);
    let paintable = gtk::WidgetPaintable::new(Some(&s.window));
    // (The paintable is the window's last frame.)
    frames(&s.window, 1);
    let image = paintable.current_image();
    let snapshot = gtk::Snapshot::new();
    image.snapshot(&snapshot, s.window.width() as f64, s.window.height() as f64);
    let node = snapshot.to_node().expect("drawn");
    let texture = s.window.renderer().expect("renderer").render_texture(&node, None);
    if let Ok(dir) = std::env::var("SMTH_DIALOG_PNG") {
        let _ = texture.save_to_png(format!("{dir}/above.png"));
        let _ = std::fs::write(format!("{dir}/above.node"), node.serialize());
    }
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let mut data = vec![0; width * height * 4];
    texture.download(&mut data, width * 4);
    // (A point inside the box of this frame and of the one before: the paintable may be
    // either.)
    let seen: Vec<Rect> = s.frames.borrow().iter().rev().filter_map(|f| f.flight.as_ref().map(|f| f.rect)).take(2).collect();
    let now = s.layer.shared_flights()[0].rect;
    let both = seen.iter().chain(std::iter::once(&now)).fold(now, |a, b| {
        let (x, y) = (a.x.max(b.x), a.y.max(b.y));
        Rect::new(x, y, (a.x + a.w).min(b.x + b.w) - x, (a.y + a.h).min(b.y + b.h) - y)
    });
    assert!(both.w > 4.0 && both.h > 4.0, "the box of the last frames: {both:?}");
    let at = s.layer.compute_point(&s.window, &graphene::Point::new((both.x + both.w / 2.0) as f32, (both.y + both.h / 2.0) as f32)).unwrap();
    let n = ((at.y() as usize).min(height - 1) * width + (at.x() as usize).min(width - 1)) * 4;
    let px = [data[n], data[n + 1], data[n + 2], data[n + 3]];
    assert!(px[0] >= 250 && px[1] <= 5 && px[2] <= 5, "the photo's blue, above the dimming: {px:?} (want {BLUE:?})");
    s.opened();
    s.window.destroy();
}

/// Closed while it opens: the flight turns around and ends at the thumbnail.
fn turned_around() {
    let s = Scene::new(Kind::Floating, false, SharedMode::Element);
    let thumb = bounds(&s.thumb, &s.layer).unwrap();
    s.open();
    wait_for("under way", || s.layer.shared_flights().first().is_some_and(|f| f.stage == "flying" && f.progress > 0.3));
    s.dialog.close();
    s.closed();
    let frames = s.frames.borrow().clone();
    // No jump at the turn: in every frame, before and after it, in step with the sheet
    // (which turns without a jump) and between the two ends.
    check_in_step(&frames, thumb, true, "turned around");
    let flown: Vec<&FlightInfo> = frames.iter().filter_map(|f| f.flight.as_ref()).filter(|f| f.stage == "flying").collect();
    let last = flown.last().expect("flown");
    assert!(close(last.rect, thumb, 3.0) || last.progress < 0.05, "ends at the thumbnail: {last:?}");
    let ts = s.dialog_transitions();
    assert!(!ts.is_empty() && ts.iter().all(|(_, c)| c.is_some()), "over: {ts:?}");
    assert_eq!(ts.last().unwrap().1, Some(false), "and not at the dialog: {:?}", ts.iter().map(|t| t.1).collect::<Vec<_>>());
    assert!(!s.thumb.is_hidden_in_place());
    s.window.destroy();
}

/// How many handlers `object`'s `signal` has.
fn handlers(object: &impl IsA<glib::Object>, signal: &str) -> u32 {
    use glib::translate::{IntoGlib, ToGlibPtr};
    let id = glib::subclass::signal::SignalId::lookup(signal, object.type_()).unwrap();
    let instance: *mut glib::gobject_ffi::GObject = object.upcast_ref::<glib::Object>().to_glib_none().0;
    // SAFETY: the object is alive; every handler blocked is unblocked again.
    unsafe {
        let n = glib::gobject_ffi::g_signal_handlers_block_matched(instance, glib::gobject_ffi::G_SIGNAL_MATCH_ID, id.into_glib(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        glib::gobject_ffi::g_signal_handlers_unblock_matched(instance, glib::gobject_ffi::G_SIGNAL_MATCH_ID, id.into_glib(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        n
    }
}

/// The layer unmapped while the dialog opens: its transition ends there, and once the
/// layer is back the sheet still opening is followed by a transition of its own (not
/// the one that ended). Disposed: it lets go of the dialog.
fn layer_unmapped_and_disposed() {
    let s = Scene::new(Kind::Floating, false, SharedMode::Element);
    let own = handlers(&s.dialog, "closed");
    s.open();
    wait_for("under way", || s.layer.shared_flights().first().is_some_and(|f| f.stage == "flying" && f.progress > 0.1 && f.progress < 0.5));
    s.layer.set_visible(false);
    wait_for("the transition to end with the layer", || s.dialog_transitions().iter().all(|(_, c)| c.is_some()));
    assert_eq!(s.dialog_transitions().len(), 1);
    frames(&s.window, 1);
    s.layer.set_visible(true);
    s.opened();
    let ts = s.dialog_transitions();
    assert!(ts.iter().all(|(_, c)| c.is_some()), "all over: {ts:?}");
    assert_eq!(ts.len(), 2, "the rest of the opening is a transition of its own: {ts:?}");
    assert_eq!(ts[1].1, Some(true), "that got to the dialog");
    assert!(!s.big.is_hidden_in_place() && !s.thumb.is_hidden_in_place(), "both draw in place again");
    assert_eq!(handlers(&s.dialog, "closed"), own + 1, "the dialog is watched");
    s.window.downcast_ref::<SmthWindow>().unwrap().set_content(None::<&gtk::Widget>);
    s.window.destroy();
    // SAFETY: nothing draws or uses the layer after this (it has no parent).
    unsafe { s.layer.run_dispose() };
    assert_eq!(handlers(&s.dialog, "closed"), own, "nothing left on the dialog");
}

/// A window without the hook: the dialog opens and closes by itself, nothing flies.
fn without_the_hook() {
    let s = Scene::new(Kind::Floating, true, SharedMode::Element);
    s.open();
    s.opened();
    assert!(s.frames.borrow().iter().all(|f| f.flight.is_none()), "nothing flew");
    assert!(s.dialog_transitions().is_empty());
    s.dialog.close();
    s.closed();
    assert!(s.frames.borrow().iter().all(|f| f.flight.is_none()), "nothing flew");
    // And an explicit transition into it falls back as well: nothing drawn under it.
    s.dialog.present(Some(&s.window));
    let t = s.layer.begin_transition();
    s.opened();
    assert!(s.frames.borrow().iter().all(|f| f.flight.as_ref().is_none_or(|f| f.stage != "flying")), "nothing flew");
    let _ = t;
    s.window.destroy();
}

/// Right to left: the same, mirrored by the page's own layout.
fn right_to_left() {
    gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    let s = Scene::new(Kind::Floating, false, SharedMode::Element);
    let thumb = bounds(&s.thumb, &s.layer).unwrap();
    assert!(thumb.x > 400.0, "the thumbnail is on the right: {thumb:?}");
    s.open();
    s.opened();
    check_flown(&s.frames.borrow().clone(), thumb, true, "right to left, opening");
    s.frames.borrow_mut().clear();
    s.dialog.close();
    s.closed();
    check_flown(&s.frames.borrow().clone(), thumb, false, "right to left, closing");
    s.window.destroy();
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

/// The keyboard focus after the dialog closes: where libadwaita puts it without a layer
/// (back on the button that opened it).
fn focus_after_close() {
    let run = |plain: bool| {
        let s = Scene::new(Kind::Floating, plain, SharedMode::Element);
        s.button.grab_focus();
        s.open();
        s.opened();
        s.dialog.close();
        s.closed();
        let focus = gtk::prelude::GtkWindowExt::focus(&s.window);
        let on_button = focus.as_ref() == Some(s.button.upcast_ref());
        s.window.destroy();
        on_button
    };
    let ours = run(false);
    let stock = run(true);
    assert_eq!(ours, stock, "the focus after the dialog is where it is without the hook");
}

/// Reduced motion: libadwaita fades the dialog in and out, nothing flies; animations
/// off: there at once.
fn reduced_motion_and_off() {
    let s = Scene::new(Kind::Floating, false, SharedMode::Element);
    if let Some(pspec) = settings().find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        settings().set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        s.open();
        s.opened();
        assert!(s.frames.borrow().iter().all(|f| f.flight.is_none()), "nothing flew (reduced)");
        // (Nothing to follow: the layer doesn't run its frames for the dialog.)
        let ticking = s.frames.borrow().iter().filter(|f| f.ticking).count();
        assert_eq!(ticking, 0, "the layer stayed idle while the dialog opened (reduced), {} frames", s.frames.borrow().len());
        s.frames.borrow_mut().clear();
        s.dialog.close();
        s.closed();
        assert!(s.frames.borrow().iter().all(|f| f.flight.is_none()), "nothing flew (reduced)");
        let ticking = s.frames.borrow().iter().filter(|f| f.ticking).count();
        assert_eq!(ticking, 0, "the layer stayed idle while the dialog closed (reduced)");
        settings().set_property_from_value("gtk-interface-reduced-motion", &class.to_value(0).unwrap());
    }
    settings().set_gtk_enable_animations(false);
    s.open();
    wait_for("open", || s.big.is_mapped());
    frames(&s.layer, 3);
    s.dialog.close();
    wait_for("closed", || s.dialog.parent().is_none());
    frames(&s.layer, 3);
    assert!(s.frames.borrow().iter().all(|f| f.flight.is_none()), "nothing flew (off)");
    assert!(s.dialog_transitions().is_empty());
    settings().set_gtk_enable_animations(true);
    s.window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if adw::init().is_err() {
        println!("no display: skipping the dialog tests");
        return;
    }
    if !settings().is_gtk_enable_animations() {
        println!("animations are off: skipping the dialog tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    gtk_smth::init();
    let _ = gdk::Display::default();
    let only = std::env::args().nth(1);
    let tests: [(&str, fn()); 11] = [
        ("floating", floating),
        ("bottom_sheet", bottom_sheet),
        ("alert_dialog", alert_dialog),
        ("as_a_container", as_a_container),
        ("drawn_above_the_dialog", drawn_above_the_dialog),
        ("turned_around", turned_around),
        ("without_the_hook", without_the_hook),
        ("right_to_left", right_to_left),
        ("focus_after_close", focus_after_close),
        ("layer_unmapped_and_disposed", layer_unmapped_and_disposed),
        // Last: it changes the motion settings, which reloads the theme (a theme the
        // test session can't find complains then).
        ("reduced_motion_and_off", reduced_motion_and_off),
    ];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let mut complaints = gtk_complaints(test);
        if name == "reduced_motion_and_off" {
            complaints.retain(|c| !c.contains("Theme parser error"));
        }
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
