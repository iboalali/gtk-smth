//! Popups anchored inside a shared element while the layer draws it elsewhere: the
//! touch carets of a text view (`GtkTextHandle`, a surface of its own placed from the
//! text view's allocation), and an open popover. They can't be drawn moved and scaled
//! with the element, so they turn see-through while it flies and show again when it
//! lands, still shown and open, with the text's focus, cursor and selection untouched;
//! and they are as they were once a page that is taken away unmaps them. Popups that
//! appear on the way (a popover popped up, a caret from a tap) turn see-through too.
//!
//! The carets come from a real click (the headless shell's remote desktop pointer)
//! with `GTK_DEBUG=touch-ui`, which shows GTK's touch interface for pointer events. GTK
//! runs on the main thread, so this test has its own `main` (`harness = false`).
//! Without a display it is skipped; outside the headless test session
//! (`demos/scripts/headless.sh`) the clicks are skipped.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gio, glib, graphene, gsk, prelude::*};
use gtk_smth::{SharedElement, SharedMode, SharedPicture, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

/// Run until `widget`'s frame clock has drawn `n` more frames.
fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

/// A real pointer: the headless shell's remote desktop (`org.gnome.Mutter.RemoteDesktop`).
/// Only in the test session (`demos/scripts/headless.sh` sets `SMTH_TEST_SESSION`),
/// never on a desktop.
struct Pointer {
    bus: gio::DBusConnection,
    session: String,
}

impl Pointer {
    fn new() -> Option<Self> {
        let session = std::env::var("SMTH_TEST_SESSION").ok()?;
        if std::env::var("WAYLAND_DISPLAY").ok()? != session {
            return None;
        }
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let reply = bus
            .call_sync(
                Some("org.gnome.Mutter.RemoteDesktop"),
                "/org/gnome/Mutter/RemoteDesktop",
                "org.gnome.Mutter.RemoteDesktop",
                "CreateSession",
                None,
                Some(glib::VariantTy::new("(o)").unwrap()),
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .ok()?;
        let session = reply.child_value(0).str()?.to_string();
        let pointer = Pointer { bus, session };
        pointer.call("Start", None);
        Some(pointer)
    }

    fn call(&self, method: &str, args: Option<&glib::Variant>) {
        self.bus
            .call_sync(
                Some("org.gnome.Mutter.RemoteDesktop"),
                &self.session,
                "org.gnome.Mutter.RemoteDesktop.Session",
                method,
                args,
                None,
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .unwrap_or_else(|e| panic!("remote desktop {method}: {e}"));
    }

    /// A click with the pointer moved from the top left corner of the screen by
    /// `(x, y)`.
    fn click_at(&self, x: f64, y: f64) {
        self.call("NotifyPointerMotionRelative", Some(&(-5000.0f64, -5000.0f64).to_variant()));
        self.call("NotifyPointerMotionRelative", Some(&(x, y).to_variant()));
        for down in [true, false] {
            self.call("NotifyPointerButton", Some(&(0x110i32, down).to_variant()));
        }
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        let _ = self.bus.call_sync(
            Some("org.gnome.Mutter.RemoteDesktop"),
            &self.session,
            "org.gnome.Mutter.RemoteDesktop.Session",
            "Stop",
            None,
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        );
    }
}

/// The text view's touch caret that shows (one of its `GtkTextHandle` children).
fn shown_caret(view: &gtk::TextView) -> Option<gtk::Widget> {
    let mut child = view.first_child();
    while let Some(c) = child {
        if c.type_().name() == "GtkTextHandle" && c.is_visible() && c.is_mapped() {
            return Some(c);
        }
        child = c.next_sibling();
    }
    None
}

/// A maximized window with a layer around a stack: a "list" page with a small button
/// that opens an "editor" page in a container transform; the editor has a subject (with
/// a popover) and a text view that fills the window.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    stack: gtk::Stack,
    editor: SharedElement,
    view: gtk::TextView,
    popover: gtk::Popover,
}

impl Scene {
    fn new() -> Scene {
        let layer = TransitionLayer::new();
        // (A long crossfade: the editor stays mapped while the flight goes back.)
        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(4000).hexpand(true).vexpand(true).build();

        // Nothing on the list can take the focus: it stays in the text view.
        let compose = SharedElement::new("compose");
        compose.set_child(Some(gtk::DrawingArea::builder().content_width(120).content_height(46).build()));
        compose.set_mode(SharedMode::Bounds);
        compose.set_radius(23.0);
        compose.set_halign(gtk::Align::End);
        compose.set_valign(gtk::Align::End);
        compose.set_margin_end(18);
        compose.set_margin_bottom(18);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.set_vexpand(true);
        compose.set_vexpand(true);
        list.append(&compose);
        stack.add_named(&list, Some("list"));

        let subject = gtk::Label::new(Some("Subject"));
        let popover = gtk::Popover::builder().autohide(false).child(&gtk::Label::new(Some("A popover"))).build();
        popover.set_parent(&subject);
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_text("Dear all,\n\nsee you tomorrow.");
        let view = gtk::TextView::builder().buffer(&buffer).vexpand(true).hexpand(true).build();
        let form = gtk::Box::new(gtk::Orientation::Vertical, 6);
        form.append(&subject);
        form.append(&view);
        let editor = SharedElement::new("compose");
        editor.set_child(Some(form));
        editor.set_mode(SharedMode::Bounds);
        stack.add_named(&editor, Some("editor"));

        layer.set_child(Some(&stack));
        let window = gtk::Window::builder().child(&layer).default_width(1000).default_height(700).build();
        window.maximize();
        window.present();
        // (Each page laid out once.)
        wait_for("the list shown", || compose.is_mapped() && compose.width() > 0);
        frames(&layer, 2);
        stack.set_visible_child_full("editor", gtk::StackTransitionType::None);
        wait_for("shown", || view.is_mapped() && view.width() > 600 && view.height() > 400);
        frames(&layer, 3);
        Scene { window, layer, stack, editor, view, popover }
    }

    fn close(self) {
        self.popover.unparent();
        self.window.destroy();
    }

    /// Click in the text view (the middle of the screen) until its caret shows.
    fn tap_text(&self, pointer: &Pointer) -> gtk::Widget {
        for _ in 0..20 {
            pointer.click_at(640.0, 450.0);
            let sent = Instant::now();
            while shown_caret(&self.view).is_none() && sent.elapsed() < Duration::from_millis(250) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            }
            if let Some(caret) = shown_caret(&self.view) {
                wait_for("the focus in the text", || self.view.is_focus());
                frames(&self.layer, 2);
                return caret;
            }
        }
        panic!("no touch caret after clicking in the text view");
    }

    /// The texts the layer draws in the next frame (window coordinates), read right
    /// after it is drawn.
    fn drawn_texts(&self) -> Vec<(usize, graphene::Rect)> {
        let found = std::rc::Rc::new(std::cell::RefCell::new(None));
        let clock = self.layer.frame_clock().expect("realized");
        let (f, window, layer) = (found.clone(), self.window.clone(), self.layer.clone());
        let handler = clock.connect_after_paint(move |_| {
            if f.borrow().is_some() {
                return;
            }
            let snapshot = gtk::Snapshot::new();
            window.snapshot_child(&layer, &snapshot);
            let mut out = Vec::new();
            if let Some(node) = snapshot.to_node() {
                texts_in(&node, (1.0, 1.0, 0.0, 0.0), &mut out);
            }
            f.replace(Some(out));
        });
        wait_for("a frame", || {
            self.layer.queue_draw();
            found.borrow().is_some()
        });
        clock.disconnect(handler);
        found.take().unwrap()
    }

    fn cursor(&self) -> (i32, Option<(i32, i32)>) {
        let buffer = self.view.buffer();
        (buffer.cursor_position(), buffer.selection_bounds().map(|(a, b)| (a.offset(), b.offset())))
    }
}

fn see_through(w: &gtk::Widget) -> bool {
    w.opacity() < 0.01
}

/// The caret and the popover turn see-through while the editor flies back into the
/// button, stay shown and open, and show again when it lands; the text keeps its focus,
/// cursor and selection.
fn popups_hide_while_the_page_flies(pointer: &Pointer) {
    let s = Scene::new();
    let caret = s.tap_text(pointer);
    s.popover.popup();
    wait_for("the popover open", || s.popover.is_mapped());
    frames(&s.layer, 2);
    let before = s.cursor();
    assert!(!see_through(&caret) && !see_through(s.popover.upcast_ref()));
    assert!(s.editor.hidden_popups().is_empty());

    let t = s.layer.begin_transition();
    s.stack.set_visible_child_name("list");
    frames(&s.layer, 1);
    let flights = s.layer.shared_flights();
    assert_eq!(flights.len(), 1, "{flights:?}");
    assert!(flights[0].bounds, "a container transform");
    assert!(s.editor.is_hidden_in_place() && s.editor.is_mapped());
    let hidden = s.editor.hidden_popups();
    assert!(hidden.contains(&caret) && hidden.contains(s.popover.upcast_ref()), "{hidden:?}");
    assert!(see_through(&caret), "the caret is see-through: {}", caret.opacity());
    assert!(see_through(s.popover.upcast_ref()), "the popover is see-through: {}", s.popover.opacity());
    // Nothing else changes: still shown and open, the text as it was.
    frames(&s.layer, 3);
    assert!(s.layer.shared_flights().first().is_some_and(|f| f.openness > 0.0 && f.openness < 1.0), "mid-flight");
    assert!(caret.is_visible() && caret.is_mapped() && s.popover.is_visible() && s.popover.is_mapped());
    assert!(see_through(&caret) && see_through(s.popover.upcast_ref()));
    assert!(s.view.is_focus());
    assert_eq!(s.cursor(), before);

    // Landed (the stack still fades the editor out): as they were.
    wait_for("landed", || s.layer.shared_flights().is_empty());
    assert!(t.is_finished());
    assert!(!s.editor.is_hidden_in_place() && s.editor.is_mapped(), "the editor still fades out");
    assert!(s.editor.hidden_popups().is_empty());
    assert_eq!(caret.opacity(), 1.0);
    assert_eq!(s.popover.opacity(), 1.0);
    assert!(caret.is_visible() && s.popover.is_visible());
    assert!(s.view.is_focus());
    assert_eq!(s.cursor(), before);
    s.close();
}

/// Popups that appear while the element flies: a popover made and popped up and a touch caret
/// made by a real tap in the text view, while the editor opens from the button (held
/// half way). Each is see-through within a frame of showing, stays shown, and is as it
/// was when the editor lands.
fn popups_that_appear_on_the_way(pointer: &Pointer) {
    let s = Scene::new();
    s.stack.set_transition_type(gtk::StackTransitionType::None);
    s.stack.set_visible_child_name("list");
    frames(&s.layer, 3);
    assert!(shown_caret(&s.view).is_none());

    let t = s.layer.begin_transition();
    t.seek(0.4);
    s.stack.set_visible_child_name("editor");
    wait_for("the editor flying", || s.editor.is_hidden_in_place() && s.editor.is_mapped() && s.view.width() > 600);
    frames(&s.layer, 2);
    assert_eq!(s.layer.shared_flights().len(), 1);
    // (The closed popover is a popup of the editor already: turned see-through with it.)
    assert_eq!(s.editor.hidden_popups(), vec![s.popover.clone().upcast::<gtk::Widget>()]);

    // A popover made and popped up on the way.
    let subject = s.popover.parent().expect("the subject");
    let late = gtk::Popover::builder().autohide(false).child(&gtk::Label::new(Some("Late"))).build();
    late.set_parent(&subject);
    late.popup();
    wait_for("the late popover open", || late.is_mapped());
    frames(&s.layer, 1);
    assert!(see_through(late.upcast_ref()), "the popover made on the way is see-through: {}", late.opacity());
    assert!(s.editor.hidden_popups().contains(late.upcast_ref()));

    let caret = s.tap_text(pointer);
    assert!(s.editor.is_hidden_in_place(), "still flying");
    assert!(s.editor.hidden_popups().contains(&caret));
    assert!(see_through(&caret), "the caret made on the way is see-through: {}", caret.opacity());
    assert!(caret.is_visible() && caret.is_mapped() && late.is_visible() && late.is_mapped());
    let before = s.cursor();

    t.finish(true, 0.0);
    wait_for("landed", || s.layer.shared_flights().is_empty());
    assert!(!s.editor.is_hidden_in_place());
    assert!(s.editor.hidden_popups().is_empty());
    assert_eq!(caret.opacity(), 1.0);
    assert_eq!(late.opacity(), 1.0);
    assert_eq!(s.popover.opacity(), 1.0);
    assert!(caret.is_visible() && late.is_visible() && late.is_mapped());
    assert!(s.view.is_focus());
    assert_eq!(s.cursor(), before);
    late.unparent();
    s.close();
}

/// The text a node draws: each text node's number of glyphs and its bounds, through a
/// 2D transform `(sx, sy, dx, dy)`.
fn texts_in(node: &gsk::RenderNode, at: (f64, f64, f64, f64), out: &mut Vec<(usize, graphene::Rect)>) {
    use gsk::RenderNodeType as T;
    let down = |child: gsk::RenderNode, out: &mut Vec<(usize, graphene::Rect)>| texts_in(&child, at, out);
    match node.node_type() {
        T::ContainerNode => {
            let c = node.downcast_ref::<gsk::ContainerNode>().unwrap();
            for i in 0..c.n_children() {
                down(c.child(i), out);
            }
        }
        T::ClipNode => down(node.downcast_ref::<gsk::ClipNode>().unwrap().child(), out),
        T::RoundedClipNode => down(node.downcast_ref::<gsk::RoundedClipNode>().unwrap().child(), out),
        T::OpacityNode => down(node.downcast_ref::<gsk::OpacityNode>().unwrap().child(), out),
        T::DebugNode => down(node.downcast_ref::<gsk::DebugNode>().unwrap().child(), out),
        T::TransformNode => {
            let t = node.downcast_ref::<gsk::TransformNode>().unwrap();
            let (xx, yx, xy, yy, x0, y0) = t.transform().to_2d();
            assert!(yx.abs() < 1e-6 && xy.abs() < 1e-6, "only scales and offsets");
            let (sx, sy, dx, dy) = at;
            texts_in(&t.child(), (sx * xx as f64, sy * yy as f64, dx + sx * x0 as f64, dy + sy * y0 as f64), out);
        }
        T::TextNode => {
            let t = node.downcast_ref::<gsk::TextNode>().unwrap();
            let b = node.bounds();
            let (sx, sy, dx, dy) = at;
            let r = graphene::Rect::new((dx + b.x() as f64 * sx) as f32, (dy + b.y() as f64 * sy) as f32, (b.width() as f64 * sx) as f32, (b.height() as f64 * sy) as f32);
            out.push((t.num_glyphs() as usize, r));
        }
        _ => {}
    }
}

/// `begin_transition` right after a change that queues a layout inside the source, in
/// the same turn of the main loop: a popover popped up in it, and its subject grown to
/// two lines (the text view below it moves down). The source is laid out before it is
/// recorded: GTK doesn't warn about drawing it without an allocation, and what flies is
/// the editor as GTK lays it out and draws it (where its texts are, relative to each
/// other), not its old layout.
fn begin_right_after_a_change() {
    let s = Scene::new();
    s.stack.set_transition_type(gtk::StackTransitionType::None);
    // (Drawn live, not from a picture: its texts are read from the drawing.)
    s.editor.set_picture(SharedPicture::Never);
    let subject = s.popover.parent().and_downcast::<gtk::Label>().expect("the subject");
    let old_view_y = s.view.compute_bounds(&s.layer).unwrap().y();

    s.popover.popup();
    subject.set_label("Subject of\nthis mail");
    let t = s.layer.begin_transition();
    s.stack.set_visible_child_name("list");
    assert!(s.layer.shared_flights().len() <= 1);
    // The flight's first frame, drawn from what was recorded: the texts in it.
    // The flight's first frame, drawn from what was recorded: the texts in it.
    let flown = s.drawn_texts();
    wait_for("landed", || s.layer.shared_flights().is_empty());
    assert!(t.is_finished());

    // The editor as GTK lays it out and draws it.
    s.popover.popdown();
    s.stack.set_visible_child_name("editor");
    wait_for("the editor shown", || s.view.is_mapped());
    frames(&s.layer, 3);
    let new_view_y = s.view.compute_bounds(&s.layer).unwrap().y();
    assert!(new_view_y > old_view_y + 5.0, "the text view moved down: {old_view_y} → {new_view_y}");
    let stock = s.drawn_texts();
    // (The subject's two lines and the text view's three: as GTK draws them, relative to
    // the subject's first line, wherever the first frame put the box.)
    let relative = |texts: &[(usize, graphene::Rect)]| -> Vec<(usize, f32, f32)> {
        let first = texts.first().expect("texts").1;
        texts.iter().map(|(n, r)| (*n, r.x() - first.x(), r.y() - first.y())).collect()
    };
    let (flown, stock) = (relative(&flown), relative(&stock));
    assert_eq!(flown.len(), stock.len(), "the same texts: {flown:?} vs {stock:?}");
    println!("texts relative to the first: flown {flown:?}, GTK {stock:?}");
    for (f, g) in flown.iter().zip(&stock) {
        assert!(f.0 == g.0 && (f.1 - g.1).abs() < 1.0 && (f.2 - g.2).abs() < 1.0, "flown {flown:?}, GTK draws {stock:?}");
    }
    s.close();
}

/// A page taken away at once/// A page taken away at once (no stack transition) unmaps its popups: they are put
/// back as they were for when it shows again.
fn popups_of_a_page_taken_away(pointer: &Pointer) {
    let s = Scene::new();
    s.stack.set_transition_type(gtk::StackTransitionType::None);
    let caret = s.tap_text(pointer);
    s.layer.begin_transition();
    s.stack.set_visible_child_name("list");
    frames(&s.layer, 1);
    assert!(!s.editor.is_mapped() && !caret.is_mapped());
    assert!(s.editor.hidden_popups().is_empty());
    assert_eq!(caret.opacity(), 1.0);
    wait_for("landed", || s.layer.shared_flights().is_empty());
    assert_eq!(caret.opacity(), 1.0);
    s.close();
}

/// An element in a flight without popups, and one whose popup is see-through already
/// (it is left alone and not turned back).
fn popups_left_alone() {
    let s = Scene::new();
    s.popover.set_opacity(0.0);
    s.popover.popup();
    wait_for("the popover open", || s.popover.is_mapped());
    frames(&s.layer, 2);
    s.layer.begin_transition();
    s.stack.set_visible_child_name("list");
    frames(&s.layer, 1);
    assert!(s.editor.is_hidden_in_place());
    assert!(!s.editor.hidden_popups().contains(s.popover.upcast_ref()));
    wait_for("landed", || s.layer.shared_flights().is_empty());
    assert_eq!(s.popover.opacity(), 0.0);
    s.close();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    // GTK's touch interface for pointer events: a click in a text view shows its carets.
    unsafe { std::env::set_var("GTK_DEBUG", "touch-ui") };
    if gtk::init().is_err() {
        println!("no display: skipping the popup tests");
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
    for (name, test) in [("popups_left_alone", popups_left_alone as fn()), ("begin_right_after_a_change", begin_right_after_a_change)] {
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
    let Some(pointer) = Pointer::new() else {
        println!("not in the headless test session: skipping the clicks");
        return;
    };
    for (name, test) in [
        ("popups_hide_while_the_page_flies", popups_hide_while_the_page_flies as fn(&Pointer)),
        ("popups_of_a_page_taken_away", popups_of_a_page_taken_away),
        ("popups_that_appear_on_the_way", popups_that_appear_on_the_way),
    ] {
        let complaints = gtk_complaints(|| test(&pointer));
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
