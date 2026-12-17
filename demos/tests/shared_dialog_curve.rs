//! Flights into and out of libadwaita's dialogs on a curve of the app's own
//! (`TransitionLayer::set_dialog_curve`): a window with the window hook (`SmthWindow`)
//! and a layer around its content; a box drawn on a canvas (`register_bounds`, 120 ×
//! 48) on the page, and a dialog with the same key: the dialog's whole content as a
//! container transform (`Bounds`, `FadeMode::Through`, no scrim), floating and as a
//! bottom sheet, or a photo in the dialog among its other content.
//!
//! In every frame of each flight: its progress is the curve's at that frame's time (not
//! the sheet's), and its box is where that progress puts it between its two ends. The
//! whole content: the dialog's end is where the dialog rests, the same in every frame
//! (the sheet's scale or slide taken out); the sheet is hidden while the box flies and
//! shown in the frame it lands, with the content in place (never both, never neither);
//! closing, the box is the dialog from the first frame, still large when the dialog is
//! gone, and shrinks into the canvas's box. A photo among other content: the sheet shows
//! as libadwaita draws it, and the photo flies to where the sheet draws its place.
//! Closed while it opens, presented again while it closes and after it is gone: the box
//! turns from where it is drawn, without a jump. Right to left; reduced motion and
//! animations off fly nothing and hide nothing. GTK runs on the main thread, so this
//! test has its own `main` (`harness = false`). Without a display it is skipped; it
//! fails on any GTK warning or critical.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use gtk_smth::__private::FlightInfo;
use gtk_smth::motion::Preset;
use gtk_smth::spring::Spring;
use gtk_smth::{ContainerTransform, FadeMode, Rect, SharedBounds, SharedElement, SharedMode, SharedTransition, SmthWindow, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The curve the flights run on.
const CURVE: Preset = Preset::ExpressiveSpatialDefault;

/// How long the dialog's content takes to draw the first time it is shown: a heavy
/// first frame, as a dialog with real content has (seconds).
const SLOW_FIRST_DRAW: f64 = 0.1;

/// The box on the canvas (its coordinates).
const BLOCK: Rect = Rect { x: 60.0, y: 80.0, w: 120.0, h: 48.0 };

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

/// The largest difference between two boxes' edges.
fn apart(a: Rect, b: Rect) -> f64 {
    [a.x - b.x, a.y - b.y, a.x + a.w - b.x - b.w, a.y + a.h - b.y - b.h].iter().fold(0.0, |m: f64, d| m.max(d.abs()))
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Option<Rect> {
    let b = widget.as_ref().compute_bounds(layer)?;
    Some(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))
}

fn settings() -> gtk::Settings {
    gtk::Settings::default().expect("settings")
}

fn photo(w: i32, h: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(w).content_height(h).build();
    area.set_draw_func(|_, cr, w, h| {
        cr.set_source_rgb(0.0, 0.0, 1.0);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    area
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Floating,
    Bottom,
}

/// What the dialog's element is.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Content {
    /// The dialog's whole content, as a container transform.
    Whole,
    /// A photo among the dialog's other content.
    Photo,
}

/// One painted frame.
#[derive(Clone, Debug)]
struct Frame {
    flight: Option<FlightInfo>,
    /// How far open the sheet is (its dimming's opacity).
    open: f64,
    /// The opacity the sheet itself was drawn with (0 when it isn't shown).
    sheet: f64,
    /// The dialog's element: where it is drawn, and whether it draws in place.
    element: Option<Rect>,
    in_place: bool,
    /// The canvas draws its box.
    block_drawn: bool,
}

struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    canvas: gtk::DrawingArea,
    block: Rc<RefCell<Option<SharedBounds>>>,
    dialog: adw::Dialog,
    element: SharedElement,
    /// The dialog's content draws slowly the next time it is drawn.
    slow: Rc<std::cell::Cell<bool>>,
    curve: Option<Preset>,
    frames: Rc<RefCell<Vec<Frame>>>,
    transitions: Seen,
}

impl Scene {
    fn new(kind: Kind, content: Content, curve: Option<Preset>) -> Scene {
        let layer = TransitionLayer::new();
        if let Some(curve) = curve {
            layer.set_dialog_curve(curve);
        }
        let canvas = gtk::DrawingArea::builder().content_width(640).content_height(400).halign(gtk::Align::Start).valign(gtk::Align::Start).build();
        let block: Rc<RefCell<Option<SharedBounds>>> = Rc::default();
        let b = block.clone();
        canvas.set_draw_func(move |_, cr, _, _| {
            if let Some(block) = b.borrow().as_ref().filter(|b| !b.is_hidden()) {
                let r = block.rect();
                cr.set_source_rgb(0.0, 0.0, 1.0);
                cr.rectangle(r.x, r.y, r.w, r.h);
                let _ = cr.fill();
            }
        });
        layer.set_child(Some(&canvas));
        let c = canvas.clone();
        layer.connect_element_hidden(move |_, _, _| c.queue_draw());

        let element = SharedElement::new("block");
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_start(24);
        body.set_margin_end(24);
        body.set_margin_bottom(24);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&body));
        let slow: Rc<std::cell::Cell<bool>> = Rc::default();
        let heavy = gtk::DrawingArea::builder().content_width(320).content_height(24).build();
        let sl = slow.clone();
        heavy.set_draw_func(move |_, _, _, _| {
            if sl.replace(false) {
                std::thread::sleep(Duration::from_secs_f64(SLOW_FIRST_DRAW));
            }
        });
        let dialog_child: gtk::Widget = match content {
            Content::Whole => {
                body.append(&photo(320, 200));
                body.append(&heavy);
                body.append(&gtk::Label::new(Some("Logged time")));
                element.set_child(Some(view.clone()));
                element.set_mode(SharedMode::Bounds);
                element.set_fade_mode(FadeMode::Through);
                element.clear_scrim();
                element.clone().upcast()
            }
            Content::Photo => {
                element.set_child(Some(photo(320, 200)));
                element.set_halign(gtk::Align::Center);
                body.append(&element);
                body.append(&gtk::Label::new(Some("A photo")));
                view.upcast()
            }
        };
        let dialog = adw::Dialog::builder().child(&dialog_child).title("Details").build();
        if kind == Kind::Bottom {
            dialog.set_presentation_mode(adw::DialogPresentationMode::BottomSheet);
        } else {
            dialog.set_presentation_mode(adw::DialogPresentationMode::Floating);
        }

        let window = SmthWindow::new();
        window.set_content(Some(&layer));
        window.set_default_size(900, 640);
        window.present();
        wait_for("shown", || canvas.is_mapped() && canvas.width() > 0);
        let node = gsk::ColorNode::new(&gdk::RGBA::new(0.0, 0.0, 1.0, 1.0), &graphene::Rect::new(0.0, 0.0, BLOCK.w as f32, BLOCK.h as f32));
        // (Right to left, the box is mirrored, as the page's own layout would be.)
        let x = if canvas.direction() == gtk::TextDirection::Rtl { canvas.width() as f64 - BLOCK.x - BLOCK.w } else { BLOCK.x };
        let handle = layer.register_bounds("block", &canvas, Rect::new(x, BLOCK.y, BLOCK.w, BLOCK.h), Some(node.upcast_ref()));
        if content == Content::Whole {
            handle.element().set_mode(SharedMode::Bounds);
        }
        *block.borrow_mut() = Some(handle);
        frames(&layer, 3);

        let frames_seen: Rc<RefCell<Vec<Frame>>> = Rc::default();
        let (f, l, d, e, b) = (frames_seen.clone(), layer.clone(), dialog.clone(), element.clone(), block.clone());
        window.frame_clock().expect("realized").connect_after_paint(move |_| {
            let flight = l.shared_flights().into_iter().next();
            let shown = d.parent().is_some() && e.is_mapped();
            let element = shown.then(|| bounds(&e, &l)).flatten();
            let in_place = shown && !e.is_hidden_in_place();
            let block_drawn = b.borrow().as_ref().is_some_and(|b| !b.is_hidden());
            f.borrow_mut().push(Frame { flight, open: openness(&d), sheet: sheet_opacity(&d), element, in_place, block_drawn });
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
        Scene { window: window.upcast(), layer, canvas, block, dialog, element, slow, curve, frames: frames_seen, transitions }
    }

    /// The canvas's box, in the layer.
    fn block_rect(&self) -> Rect {
        let r = self.block.borrow().as_ref().unwrap().rect();
        let p = self.canvas.compute_point(&self.layer, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
        Rect::new(p.x() as f64, p.y() as f64, r.w, r.h)
    }

    fn open(&self) {
        self.frames.borrow_mut().clear();
        self.transitions.borrow_mut().clear();
        self.slow.set(true);
        self.dialog.present(Some(&self.window));
    }

    fn close(&self) {
        self.frames.borrow_mut().clear();
        self.transitions.borrow_mut().clear();
        self.dialog.close();
    }

    fn opened(&self) {
        wait_for("opened", || self.idle() && self.dialog.parent().is_some() && openness(&self.dialog) >= 1.0 - 1e-6 && self.element.is_mapped());
        frames(&self.layer, 3);
    }

    fn closed(&self) {
        wait_for("closed", || self.idle() && self.dialog.parent().is_none());
        frames(&self.layer, 3);
    }

    fn idle(&self) -> bool {
        self.layer.shared_flights().is_empty() && self.transitions.borrow().iter().all(|(_, c)| c.is_some())
    }

    fn ended(&self) -> Vec<Option<bool>> {
        self.transitions.borrow().iter().filter(|(t, _)| t.follows_dialog()).map(|(_, c)| *c).collect()
    }

    /// Where the dialog's element rests (the dialog open and still).
    fn element_at_rest(&self) -> Rect {
        bounds(&self.element, &self.layer).expect("the dialog's element")
    }
}

/// The widget `dialog` is drawn in by its sheet (CSS name `sheet`), if it is shown.
fn sheet_bin(dialog: &adw::Dialog) -> Option<gtk::Widget> {
    fn find(w: &gtk::Widget) -> Option<gtk::Widget> {
        let mut c = w.first_child();
        while let Some(child) = c {
            if child.css_name() == "sheet" && child.parent().is_some_and(|p| matches!(p.css_name().as_str(), "floating-sheet" | "bottom-sheet")) {
                return Some(child);
            }
            if let Some(found) = find(&child) {
                return Some(found);
            }
            c = child.next_sibling();
        }
        None
    }
    find(dialog.upcast_ref())
}

/// The opacity the dialog's sheet is drawn with (0 when it isn't shown).
fn sheet_opacity(dialog: &adw::Dialog) -> f64 {
    if dialog.parent().is_none() {
        return 0.0;
    }
    sheet_bin(dialog).filter(|b| b.is_child_visible() && b.is_mapped()).map_or(0.0, |b| b.opacity())
}

/// How far open the dialog's sheet is (its dimming's opacity, which libadwaita sets to
/// the open progress, up to 1).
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

/// The frames that drew a flight.
fn flown(frames: &[Frame]) -> Vec<(&Frame, &FlightInfo)> {
    frames.iter().filter_map(|f| f.flight.as_ref().filter(|i| i.stage == "flying").map(|i| (f, i))).collect()
}

/// Every flying frame's progress is `curve`'s at its time, from 0 in its first frame,
/// and no frame takes a large part of the way at once (a slow first frame counts one
/// refresh interval).
fn check_on_curve(frames: &[(&Frame, &FlightInfo)], curve: Preset, what: &str) {
    let first = frames.first().unwrap_or_else(|| panic!("{what}: it flew")).1;
    assert_eq!(first.progress, 0.0, "{what}: the first frame is at the start: {first:?}");
    let spring = Spring::moving(curve.params(), first.time, 1.0, 0.0, 0.0);
    for (_, f) in frames {
        let want = spring.value(f.time);
        assert!((f.progress - want).abs() < 1e-9, "{what}: on the curve at {:.4} s: {} vs {want}", f.time - first.time, f.progress);
    }
    let middle = frames.iter().filter(|(_, f)| (0.1..0.9).contains(&f.progress)).count();
    assert!(middle >= 3, "{what}: frames in the middle: {middle} of {}", frames.len());
    let step = frames.windows(2).map(|w| (w[1].1.progress - w[0].1.progress).abs()).fold(0.0, f64::max);
    assert!(step < 0.3, "{what}: no frame takes a large part of the way: {step}");
}

/// The whole content: every flying frame draws the box where its progress puts it
/// between the canvas's box and where the dialog rests (the same in every frame), with
/// the sheet hidden and the dialog's content nowhere else; every other frame shows the
/// dialog itself with its content in place, or no dialog. The dialog's end, where it
/// rests.
fn check_whole(frames: &[Frame], block: Rect, curve: Preset, opening: bool, what: &str) -> Rect {
    let flying = flown(frames);
    check_on_curve(&flying, curve, what);
    let dialog_end = if opening { flying[0].1.target.unwrap() } else { flying[0].1.source };
    for (f, i) in &flying {
        let (source, target) = (i.source, i.target.unwrap());
        let (closed, open) = if opening { (source, target) } else { (target, source) };
        assert!(close(closed, block, 0.01), "{what}: the canvas's box is one end: {closed:?} vs {block:?}");
        assert!(close(open, dialog_end, 0.01), "{what}: the dialog's end is where it rests, in every frame: {open:?} vs {dialog_end:?}");
        let openness = if opening { i.progress } else { 1.0 - i.progress };
        let want = ContainerTransform::default().bounds(closed, open, openness);
        assert!(close(i.rect, want, 0.01), "{what}: where its progress puts it: {:?} vs {want:?} at {}", i.rect, i.progress);
        assert!(i.in_window && i.bounds, "{what}: a container transform above the dialog: {i:?}");
        assert_eq!(f.sheet, 0.0, "{what}: the sheet is hidden while the box flies: {f:?}");
        assert!(!f.in_place, "{what}: the content isn't drawn in place as well: {f:?}");
        assert!(!f.block_drawn, "{what}: nor the canvas's box: {f:?}");
    }
    for f in frames.iter().filter(|f| f.flight.is_none()) {
        if f.element.is_some() && f.open > 0.0 {
            assert!(f.in_place && f.sheet > 0.0, "{what}: no flight: the dialog shows itself: {f:?}");
        } else {
            assert!(f.block_drawn, "{what}: no flight and no dialog: the canvas's box is there: {f:?}");
        }
    }
    dialog_end
}

/// Open and close the dialog whose whole content flies (`kind`).
fn whole(kind: Kind, what: &str) {
    let s = Scene::new(kind, Content::Whole, Some(CURVE));
    let block = s.block_rect();
    s.open();
    s.opened();
    let frames = s.frames.borrow().clone();
    let end = check_whole(&frames, block, CURVE, true, &format!("{what}, opening"));
    let rest = s.element_at_rest();
    assert!(close(end, rest, 0.01), "{what}: it flew to where the dialog rests: {end:?} vs {rest:?}");
    let landed = frames.iter().rposition(|f| f.flight.is_some()).unwrap();
    let after = &frames[landed + 1];
    assert!(after.in_place && after.sheet == 1.0 && close(after.element.unwrap(), end, 0.01), "{what}: the dialog shows where the box landed, in the next frame: {after:?}");
    assert_eq!(s.ended(), [Some(true)], "{what}: one transition, at the dialog");
    // (The sheet's own spring is done long before: the box was slower.)
    let sheet_open = frames.iter().position(|f| f.open >= 1.0 - 1e-6).unwrap();
    assert!(sheet_open < landed, "{what}: the sheet opened before the box landed ({sheet_open} vs {landed})");

    s.close();
    s.closed();
    let frames = s.frames.borrow().clone();
    let start = check_whole(&frames, block, CURVE, false, &format!("{what}, closing"));
    assert!(close(start, rest, 0.01), "{what}: it closed from where the dialog rested: {start:?} vs {rest:?}");
    let flying = flown(&frames);
    assert!(close(flying[0].1.rect, rest, 0.01), "{what}: the box is the dialog in the first frame: {:?}", flying[0].1);
    // The dialog is gone while the box flies on: a floating sheet's spring closes in
    // about 130 ms, and the box is still large then; it shrinks into the canvas's box.
    let gone = frames.iter().position(|f| f.flight.is_some() && f.element.is_none()).expect("the dialog went away while the box flew");
    let at_gone = frames[gone].flight.as_ref().unwrap();
    if kind == Kind::Floating {
        assert!(at_gone.rect.w * at_gone.rect.h > 2.0 * block.w * block.h && at_gone.progress < 0.9, "{what}: still large when the dialog is gone: {at_gone:?}");
    }
    let last = flying.last().unwrap().1;
    assert!(close(last.rect, block, 1.0), "{what}: it shrank into the canvas's box: {last:?}");
    assert_eq!(s.ended(), [Some(true)], "{what}: one transition, at the canvas's box");
    // (A floating sheet's spring fades it out; a bottom sheet's slides it down as it is.)
    let left = if kind == Kind::Floating { 0.0 } else { 1.0 };
    assert_eq!(sheet_bin(&s.dialog).map(|b| b.opacity()), Some(left), "{what}: the closed sheet as libadwaita left it");
    s.window.destroy();
}

fn floating() {
    whole(Kind::Floating, "floating");
}

fn bottom_sheet() {
    whole(Kind::Bottom, "bottom sheet");
}

/// A photo among the dialog's other content: the sheet shows as libadwaita draws it, and
/// the photo flies on the curve to and from where the sheet draws its place.
fn photo_among_content() {
    let s = Scene::new(Kind::Floating, Content::Photo, Some(CURVE));
    let block = s.block_rect();
    for opening in [true, false] {
        if opening {
            s.open();
            s.opened();
        } else {
            s.close();
            s.closed();
        }
        let what = if opening { "photo, opening" } else { "photo, closing" };
        let frames = s.frames.borrow().clone();
        let flying = flown(&frames);
        check_on_curve(&flying, CURVE, what);
        let mut shown = 0;
        for (f, i) in &flying {
            if let Some(place) = f.element {
                let want = if opening { lerp(block, place, i.progress) } else { lerp(place, block, i.progress) };
                assert!(close(i.rect, want, 0.01), "{what}: between the box and where the sheet draws the photo: {:?} vs {want:?}", i.rect);
            }
            assert!(!f.in_place, "{what}: a hole in the dialog: {f:?}");
            if f.sheet > 0.0 {
                shown += 1;
            }
        }
        assert!(shown >= 3, "{what}: the sheet shows as libadwaita draws it ({shown} frames)");
        assert_eq!(s.ended(), [Some(true)]);
    }
    s.window.destroy();
}

/// How fast the box's edges moved from each frame to the next (px/s, the largest).
fn speeds(frames: &[(&Frame, &FlightInfo)]) -> Vec<f64> {
    frames.windows(2).map(|w| apart(w[0].1.rect, w[1].1.rect) / (w[1].1.time - w[0].1.time).max(1e-3)).collect()
}

/// No step around the turn (frame `turn`, the first of the new transition) is faster
/// than the steps before it: it goes on from where its old way puts it, with its speed,
/// which the curve then changes a little in a frame.
fn check_turn(frames: &[(&Frame, &FlightInfo)], turn: usize, what: &str) {
    assert!(turn >= 3, "{what}: it flew before the turn ({turn} frames)");
    let v = speeds(frames);
    let before = v[turn - 3..turn - 1].iter().fold(0.0_f64, |m, d| m.max(*d));
    for (n, speed) in v.iter().enumerate().skip(turn - 1).take(3) {
        assert!(*speed <= before * 1.5 + 120.0, "{what}: no jump at the turn: {speed} px/s from frame {n}, {before} px/s before ({:?} → {:?})", frames[n].1.rect, frames[n + 1].1.rect);
    }
}

/// Closed while it opens: the box turns from where it is drawn and shrinks into the
/// canvas's box; the sheet stays hidden and is left as libadwaita closed it.
fn closed_while_opening() {
    for kind in [Kind::Floating, Kind::Bottom] {
        let what = format!("{kind:?}: closed while it opens");
        let s = Scene::new(kind, Content::Whole, Some(CURVE));
        let block = s.block_rect();
        s.open();
        wait_for("under way", || s.layer.shared_flights().first().is_some_and(|f| f.stage == "flying" && f.progress > 0.35));
        s.dialog.close();
        s.closed();
        let frames = s.frames.borrow().clone();
        let flying = flown(&frames);
        let turn = flying.iter().position(|(_, i)| apart(i.source, flying[0].1.source) > 1.0).expect("turned");
        check_turn(&flying, turn, &what);
        for (f, _) in &flying {
            assert_eq!(f.sheet, 0.0, "{what}: the sheet stays hidden: {f:?}");
        }
        let last = flying.last().unwrap().1;
        assert!(close(last.rect, block, 1.0), "{what}: into the canvas's box: {last:?}");
        assert_eq!(s.ended(), [Some(false), Some(true)], "{what}: the opening was taken over, the closing landed");
        assert!(s.block.borrow().as_ref().is_some_and(|b| !b.is_hidden()));
        s.window.destroy();
    }
}

/// Presented again while it closes (`gone`: after the dialog has gone from the window,
/// the box still flying): the box turns from where it is drawn and grows into the
/// dialog, which shows where it lands.
fn presented_while_closing(gone: bool) {
    let what = if gone { "presented again after it was gone" } else { "presented again while it closes" };
    // (A slower curve: the sheet closes in about 130 ms, and the box is still on its way
    // then.)
    let s = Scene::new(Kind::Floating, Content::Whole, Some(if gone { Preset::ExpressiveSpatialSlow } else { CURVE }));
    s.open();
    s.opened();
    let rest = s.element_at_rest();
    s.close();
    if gone {
        wait_for("the dialog gone", || s.dialog.parent().is_none());
        assert!(s.layer.shared_flights().first().is_some_and(|f| f.stage == "flying" && f.progress < 0.9), "{what}: the box still flies: {:?}", s.layer.shared_flights());
    } else {
        wait_for("under way", || s.layer.shared_flights().first().is_some_and(|f| f.stage == "flying" && f.progress > 0.2));
        assert!(s.dialog.parent().is_some(), "{what}: the dialog is still there");
    }
    s.slow.set(true);
    s.dialog.present(Some(&s.window));
    s.opened();
    let frames = s.frames.borrow().clone();
    let flying = flown(&frames);
    let turn = flying.iter().position(|(_, i)| apart(i.source, flying[0].1.source) > 1.0).expect("turned");
    check_turn(&flying, turn, what);
    for (f, _) in &flying {
        assert_eq!(f.sheet, 0.0, "{what}: the sheet stays hidden: {f:?}");
    }
    let last = flying.last().unwrap().1;
    assert!(close(last.rect, rest, 1.0), "{what}: into the dialog: {last:?} vs {rest:?}");
    let landed = frames.iter().rposition(|f| f.flight.is_some()).unwrap();
    let after = &frames[landed + 1];
    assert!(after.in_place && after.sheet == 1.0, "{what}: the dialog shows where the box landed: {after:?}");
    assert_eq!(s.ended(), [Some(false), Some(true)], "{what}: the closing was taken over, the opening landed");
    s.window.destroy();
}

fn presented_while_still_there() {
    presented_while_closing(false);
}

fn presented_after_gone() {
    presented_while_closing(true);
}

/// Right to left: the canvas's box on the right; the same.
fn right_to_left() {
    gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    let s = Scene::new(Kind::Floating, Content::Whole, Some(CURVE));
    let block = s.block_rect();
    assert!(block.x > 400.0, "the box is on the right: {block:?}");
    s.open();
    s.opened();
    check_whole(&s.frames.borrow().clone(), block, CURVE, true, "right to left, opening");
    s.close();
    s.closed();
    check_whole(&s.frames.borrow().clone(), block, CURVE, false, "right to left, closing");
    s.window.destroy();
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

/// Without the curve the same dialog follows the sheet, whose spring runs on the frame
/// clock's time: the slow first frame puts it most of the way open at once (the jump
/// the curve is for), and the sheet shows under the box.
fn without_the_curve() {
    let s = Scene::new(Kind::Floating, Content::Whole, None);
    s.open();
    s.opened();
    let frames = s.frames.borrow().clone();
    let flying = flown(&frames);
    let progress: Vec<f64> = flying.iter().map(|(_, i)| i.progress).collect();
    let step = progress.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max);
    assert!(step > 0.4, "the sheet's spring jumps after the slow frame: {progress:?}");
    assert!(flying.iter().any(|(f, _)| f.sheet > 0.0), "the sheet shows under the box");
    assert!(s.curve.is_none());
    s.window.destroy();
}

/// Reduced motion: libadwaita fades the dialog in and out, nothing flies and nothing is
/// hidden; animations off: there at once.
fn reduced_motion_and_off() {
    let s = Scene::new(Kind::Floating, Content::Whole, Some(CURVE));
    if let Some(pspec) = settings().find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        settings().set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        s.open();
        s.opened();
        assert!(s.frames.borrow().iter().all(|f| f.flight.is_none()), "nothing flew (reduced)");
        assert!(s.frames.borrow().iter().any(|f| f.sheet > 0.0 && f.sheet < 1.0), "the sheet faded in (reduced)");
        s.close();
        s.closed();
        assert!(s.frames.borrow().iter().all(|f| f.flight.is_none()), "nothing flew (reduced)");
        settings().set_property_from_value("gtk-interface-reduced-motion", &class.to_value(0).unwrap());
    }
    settings().set_gtk_enable_animations(false);
    s.open();
    wait_for("open", || s.element.is_mapped());
    frames(&s.layer, 3);
    assert_eq!(sheet_opacity(&s.dialog), 1.0, "shown at once (off)");
    s.close();
    wait_for("closed", || s.dialog.parent().is_none());
    frames(&s.layer, 3);
    assert!(s.frames.borrow().iter().all(|f| f.flight.is_none()), "nothing flew (off)");
    assert!(s.ended().is_empty());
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
        println!("no display: skipping the dialog curve tests");
        return;
    }
    if !settings().is_gtk_enable_animations() {
        println!("animations are off: skipping the dialog curve tests");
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
    let tests: [(&str, fn()); 9] = [
        ("floating", floating),
        ("bottom_sheet", bottom_sheet),
        ("photo_among_content", photo_among_content),
        ("closed_while_opening", closed_while_opening),
        ("presented_while_still_there", presented_while_still_there),
        ("presented_after_gone", presented_after_gone),
        ("right_to_left", right_to_left),
        ("without_the_curve", without_the_curve),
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
