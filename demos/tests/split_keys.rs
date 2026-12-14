//! The `split` demo's window (`demos/src/bin/split/view.rs`, the same code the demo runs)
//! driven with real keys and a real click through the headless shell's remote desktop,
//! as a user's, holding the window's state only weakly as the demo's `main` holds none
//! (the window keeps it until it is closed): Enter from the window's first focus opens
//! the first row and a click on the close button closes it; Tab to a row and Enter
//! opens it from the empty pane, Enter on the open row does nothing, an arrow to another
//! row and keypad Enter, then Space, switch to it, a click on a row switches the same way; each opening flies as a click's does (nothing
//! held back, the row a gap in every frame, the old row drawn again, only the open row a
//! gap after), the focus stays on the activated row (no ring on its gap, the ring back
//! when it is no gap), left to right and right to left. As in a stock list with
//! activatable rows beside a detail pane (`GtkListBox`'s `row-activated`, a split view's
//! sidebar). GTK runs on the main thread, so this test has its own `main`
//! (`harness = false`). Without a display or outside the test session
//! (`demos/scripts/headless.sh`) it is skipped; it fails on any GTK warning or critical.

#[path = "../src/bin/split/view.rs"]
#[allow(dead_code)]
mod view;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use gtk_smth::SharedKey;
use view::{Split, ITEMS};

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

/// Real key presses and pointer through the headless shell's remote desktop
/// (`org.gnome.Mutter.RemoteDesktop`), as a user's. Only in the test session
/// (`demos/scripts/headless.sh` sets `SMTH_TEST_SESSION`), never on a desktop.
struct Remote {
    bus: gio::DBusConnection,
    session: String,
    /// Key and button presses and releases the watched window has seen.
    seen: Rc<Cell<u32>>,
    watching: Cell<bool>,
}

impl Remote {
    const SHIFT: u32 = 0xffe1;
    const TAB: u32 = 0xff09;
    const RETURN: u32 = 0xff0d;
    const KP_ENTER: u32 = 0xff8d;
    const SPACE: u32 = 0x20;
    const DOWN: u32 = 0xff54;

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
        let remote = Remote { bus, session, seen: Rc::default(), watching: Cell::new(false) };
        remote.call("Start", None);
        Some(remote)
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

    /// Count the key and button events that reach `window` (before anything takes them):
    /// from then on each key and button waits until the window has it.
    fn watch(&self, window: &impl IsA<gtk::Widget>) {
        let events = gtk::EventControllerLegacy::new();
        events.set_propagation_phase(gtk::PropagationPhase::Capture);
        let seen = self.seen.clone();
        events.connect_event(move |_, event| {
            use gdk::EventType::*;
            if matches!(event.event_type(), KeyPress | KeyRelease | ButtonPress | ButtonRelease) {
                seen.set(seen.get() + 1);
            }
            glib::Propagation::Proceed
        });
        window.add_controller(events);
        self.watching.set(true);
    }

    fn send(&self, method: &str, args: &glib::Variant, counts: bool) {
        let before = self.seen.get();
        self.call(method, Some(args));
        if counts && self.watching.get() {
            wait_for(method, || self.seen.get() > before);
        }
    }

    fn key(&self, keysym: u32, down: bool) {
        self.send("NotifyKeyboardKeysym", &(keysym, down).to_variant(), true);
    }

    fn tap(&self, keysym: u32) {
        self.key(keysym, true);
        self.key(keysym, false);
    }

    /// The pointer to `(x, y)` from the top left corner of the screen.
    fn move_to(&self, x: f64, y: f64) {
        self.send("NotifyPointerMotionRelative", &(-5000.0f64, -5000.0f64).to_variant(), false);
        self.send("NotifyPointerMotionRelative", &(x, y).to_variant(), false);
    }

    fn click(&self) {
        for down in [true, false] {
            self.send("NotifyPointerButton", &(0x110i32, down).to_variant(), true);
        }
    }
}

impl Drop for Remote {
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

/// The window under the remote desktop's pointer and keys: where its top left corner is
/// on the screen (read from the pointer), active, watched. It holds the demo's split
/// weakly, as the demo's `main` holds none: the window keeps it.
struct Driven {
    remote: Remote,
    split: Weak<Split>,
    /// The window's origin on the screen, in the remote desktop's units.
    origin: (f64, f64),
}

impl Driven {
    fn new(remote: Remote, split: Weak<Split>) -> Driven {
        let (window, pane) = {
            let split = split.upgrade().expect("the window keeps the demo's split");
            (split.window.clone(), split.pane.clone())
        };
        // Where the pointer is in the window.
        let at: Rc<Cell<Option<(f64, f64)>>> = Rc::default();
        let motion = gtk::EventControllerMotion::new();
        let a = at.clone();
        motion.connect_motion(move |_, x, y| a.set(Some((x, y))));
        let a = at.clone();
        motion.connect_enter(move |_, x, y| a.set(Some((x, y))));
        window.add_controller(motion);
        let any_key = Rc::new(Cell::new(false));
        let keys = gtk::EventControllerKey::new();
        let any = any_key.clone();
        keys.connect_key_pressed(move |_, _, _, _| {
            any.set(true);
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
        // The pointer somewhere in the middle of the screen: the window's origin from
        // where it is in the window.
        // (The first motions the remote desktop sends may be lost, as its keys: again
        // until one comes, then once more for a place after a whole move.)
        for _ in 0..40 {
            remote.move_to(700.0, 500.0);
            let sent = Instant::now();
            while at.get().is_none() && sent.elapsed() < Duration::from_millis(50) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            }
            if at.get().is_some() {
                break;
            }
        }
        assert!(at.get().is_some(), "the pointer never came over the window");
        at.set(None);
        remote.move_to(700.0, 500.0);
        wait_for("the pointer to settle", || at.get().is_some());
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(100) {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        let (x, y) = at.get().unwrap();
        let driven = Driven { remote, split, origin: (700.0 - x, 500.0 - y) };
        // Active: a click on the pane (it does nothing there), then Shift until a key
        // comes (the first keys the remote desktop sends may be lost).
        driven.click_on(&pane);
        for _ in 0..20 {
            driven.remote.tap(Remote::SHIFT);
            let sent = Instant::now();
            while !any_key.get() && sent.elapsed() < Duration::from_millis(50) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            }
            if any_key.get() {
                break;
            }
        }
        wait_for("the window to be active", || any_key.get() && window.is_active());
        driven.remote.watch(&window);
        driven
    }

    /// The demo's split, while the window has it.
    fn split(&self) -> Rc<Split> {
        self.split.upgrade().expect("the window keeps the demo's split")
    }

    /// A real click in the middle of `widget`.
    fn click_on(&self, widget: &impl IsA<gtk::Widget>) {
        let b = widget.compute_bounds(&self.split().window).expect("bounds");
        let (x, y) = (b.x() + b.width() / 2.0, b.y() + b.height() / 2.0);
        self.remote.move_to(self.origin.0 + x as f64, self.origin.1 + y as f64);
        self.remote.click();
    }

    fn focused(&self) -> Option<gtk::Widget> {
        gtk::prelude::GtkWindowExt::focus(&self.split().window)
    }

    /// The row whose list item has the focus.
    fn focused_row(&self) -> Option<usize> {
        let focus = self.focused()?;
        let split = self.split();
        (0..ITEMS.len()).find(|&n| split.item(n).is_some_and(|i| i.upcast_ref::<gtk::Widget>() == &focus))
    }
}

/// What every frame of an opening showed.
#[derive(Default, Debug)]
struct Seen {
    frames: u32,
    /// Frames with a flight held at its source.
    held: u32,
    /// Frames in which the opening row drew something in place (no gap).
    opening_drawn: u32,
    /// Frames in which both the closing and the opening box were on their way.
    both: u32,
    /// Frames in which the opening row's box was on its way.
    opening_flew: u32,
    /// Frames in which another row than the opening and the closing one was a gap.
    other_gaps: u32,
}

/// Do `act` (a key or a click) and watch the opening of row `n` from `old` (or the
/// empty pane) frame by frame until it has landed.
fn watch_opening(d: &Driven, n: usize, old: Option<usize>, act: impl FnOnce()) -> Seen {
    let s = d.split();
    let seen: Rc<RefCell<Seen>> = Rc::default();
    let begun = Rc::new(Cell::new(false));
    let clock = s.window.frame_clock().expect("realized");
    let handler = {
        let (s, seen, begun) = (s.clone(), seen.clone(), begun.clone());
        clock.connect_after_paint(move |_| {
            let flights = s.layer.shared_flights();
            if !begun.get() {
                if flights.is_empty() {
                    return;
                }
                begun.set(true);
            }
            if flights.is_empty() {
                return;
            }
            let mut seen = seen.borrow_mut();
            seen.frames += 1;
            if flights.iter().any(|f| f.stage == "waiting") {
                seen.held += 1;
            }
            if !s.rows[n].is_gap() {
                seen.opening_drawn += 1;
            }
            if s.rows.iter().enumerate().any(|(k, r)| k != n && Some(k) != old && r.is_gap()) {
                seen.other_gaps += 1;
            }
            let on_way = |id: u32| flights.iter().any(|f| f.key == SharedKey::from(format!("row:{id}")) && f.stage == "flying" && f.progress > 0.0 && f.progress < 1.0);
            if on_way(ITEMS[n].id) {
                seen.opening_flew += 1;
                if old.is_some_and(|o| on_way(ITEMS[o].id)) {
                    seen.both += 1;
                }
            }
        })
    };
    act();
    wait_for("the opening to begin", || begun.get());
    wait_for("the opening to land", || s.layer.shared_flights().is_empty());
    frames(&s.layer, 2);
    clock.disconnect(handler);
    seen.take()
}

/// After row `n` has opened (from `old`): the pane shows it, it is the only gap, every
/// row is drawn in place, the focus is on its list item without a ring on the gap.
fn check_open(d: &Driven, n: usize, seen: &Seen, old: Option<usize>, what: &str) {
    let s = &d.split();
    println!("{what}: {seen:?}");
    assert_eq!(s.shown.get(), Some(n), "{what}: the item opens");
    assert_eq!(s.pane.shared_key(), Some(SharedKey::from(format!("row:{}", ITEMS[n].id))), "{what}: the pane takes its key");
    assert!(seen.frames > 3, "{what}: it flies");
    assert_eq!(seen.held, 0, "{what}: nothing held back");
    assert_eq!(seen.opening_drawn, 0, "{what}: the opening row is a gap in every frame");
    assert_eq!(seen.other_gaps, 0, "{what}: no other row is a gap");
    assert!(seen.opening_flew * 2 >= seen.frames, "{what}: the row flies into the pane");
    if old.is_some() {
        assert!(seen.both * 2 >= seen.frames, "{what}: the pane closes into the old row while the new one opens");
    }
    assert!(s.rows.iter().enumerate().all(|(k, r)| r.is_gap() == (k == n) && !r.is_hidden_in_place()), "{what}: only the open row is a gap");
    assert!(!s.pane.is_hidden_in_place(), "{what}: the pane is drawn in place");
    assert_eq!(d.focused_row(), Some(n), "{what}: the focus stays on the activated row");
    for k in 0..ITEMS.len() {
        let item = s.item(k).unwrap();
        assert_eq!(item.has_css_class("split-open"), k == n, "{what}: the ring is hidden on the gap only");
    }
}

fn keys_and_clicks(rtl: bool) {
    let Some(remote) = Remote::new() else {
        println!("not in the headless test session: skipping the key presses");
        return;
    };
    gtk::Widget::set_default_direction(if rtl { gtk::TextDirection::Rtl } else { gtk::TextDirection::Ltr });
    let split = Split::new(None, view::TitleFlight::Bounds);
    split.window.maximize();
    split.window.present();
    wait_for("the window to show", || split.window.is_maximized() && split.rows[9].is_mapped() && split.rows[9].height() > 0);
    frames(&split.layer, 3);
    // As the demo's `main`: nothing but the window holds the split while the keys and
    // clicks come (the handlers hold it weakly; the window owns it).
    let weak = Rc::downgrade(&split);
    let close = split.close.clone();
    drop(split);
    frames(&close, 2);
    let d = Driven::new(remote, weak.clone());
    let shown = |n: Option<usize>| weak.upgrade().is_some_and(|s| s.shown.get() == n);
    let landed = || weak.upgrade().is_some_and(|s| s.layer.shared_flights().is_empty());

    // From the window's own first focus (the first row, no ring yet), Enter opens the
    // first row; a real click on the close button closes it.
    wait_for("the first row to have the window's first focus", || d.focused_row() == Some(0));
    d.remote.tap(Remote::RETURN);
    wait_for("Enter from the window's first focus to open the first row", || shown(Some(0)));
    wait_for("the opening to land", landed);
    d.click_on(&close);
    wait_for("a click on the close button to close the pane", || shown(None));
    wait_for("the closing to land", landed);
    assert!(weak.upgrade().is_some_and(|s| s.rows.iter().all(|r| !r.is_gap() && !r.is_hidden_in_place())), "closed: no gap");

    let s = d.split();
    let pane_x = s.pane.compute_bounds(&s.window).unwrap().x();
    let row_x = s.rows[0].compute_bounds(&s.window).unwrap().x();
    assert_eq!(rtl, pane_x < row_x, "the list is at the start side");

    // Tab from the header's close button: the first row (one stop per row, as a stock
    // list's row).
    s.close.grab_focus();
    wait_for("the close button to have the focus", || s.close.has_focus());
    d.remote.tap(Remote::TAB);
    wait_for("Tab to reach a row", || d.focused_row().is_some());
    assert_eq!(d.focused_row(), Some(0), "Tab lands on the first row");
    assert!(s.item(0).unwrap().state_flags().contains(gtk::StateFlags::FOCUS_VISIBLE), "the focus ring shows after Tab");
    assert!(!s.item(0).unwrap().has_css_class("split-open"));

    // Enter opens it from the empty pane.
    let seen = watch_opening(&d, 0, None, || d.remote.tap(Remote::RETURN));
    check_open(&d, 0, &seen, None, "Enter");

    // Enter on the open row: nothing (no transition, the focus stays).
    d.remote.tap(Remote::RETURN);
    frames(&s.layer, 4);
    assert!(s.layer.shared_flights().is_empty(), "Enter on the open row begins nothing");
    assert_eq!(s.shown.get(), Some(0));
    assert_eq!(d.focused_row(), Some(0));

    // Down to the next row (its ring shows: it is no gap), keypad Enter switches to it.
    d.remote.tap(Remote::DOWN);
    wait_for("Down to move to the second row", || d.focused_row() == Some(1));
    assert!(s.item(1).unwrap().state_flags().contains(gtk::StateFlags::FOCUS_VISIBLE));
    assert!(!s.item(1).unwrap().has_css_class("split-open"), "the focused row that isn't open has its ring");
    let seen = watch_opening(&d, 1, Some(0), || d.remote.tap(Remote::KP_ENTER));
    check_open(&d, 1, &seen, Some(0), "keypad Enter");

    // Down, Space switches again.
    d.remote.tap(Remote::DOWN);
    wait_for("Down to move to the third row", || d.focused_row() == Some(2));
    let seen = watch_opening(&d, 2, Some(1), || d.remote.tap(Remote::SPACE));
    check_open(&d, 2, &seen, Some(1), "Space");

    // A real click on the fifth row: the same flight, and the focus on the row clicked.
    let row = s.rows[4].clone();
    let seen = watch_opening(&d, 4, Some(2), || d.click_on(&row));
    check_open(&d, 4, &seen, Some(2), "a click");

    // Back to the keyboard from there: Up, Enter.
    d.remote.tap(0xff52);
    wait_for("Up to move to the fourth row", || d.focused_row() == Some(3));
    let seen = watch_opening(&d, 3, Some(4), || d.remote.tap(Remote::RETURN));
    check_open(&d, 3, &seen, Some(4), "Enter after a click");

    // Closed with the close button: no gap, no row marked open.
    let closing = Rc::new(Cell::new(None));
    let c = closing.clone();
    let id = s.close.connect_clicked(move |_| c.set(Some(Instant::now())));
    s.close.emit_clicked();
    s.close.disconnect(id);
    assert!(closing.get().is_some() && s.shown.get().is_none(), "the close button closes");
    wait_for("the pane to close", || !s.layer.shared_flights().is_empty());
    wait_for("the pane to land", || s.layer.shared_flights().is_empty());
    frames(&s.layer, 2);
    assert!(s.rows.iter().all(|r| !r.is_gap() && !r.is_hidden_in_place()));
    assert!((0..ITEMS.len()).all(|k| !s.item(k).unwrap().has_css_class("split-open")));

    // Closed, the window lets the split go.
    s.window.close();
    drop(s);
    drop(d);
    assert!(weak.upgrade().is_none(), "the split goes when its window is closed");
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

fn left_to_right() {
    keys_and_clicks(false);
}

fn right_to_left() {
    keys_and_clicks(true);
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if adw::init().is_err() {
        println!("no display: skipping the split demo's key tests");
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
    let only = std::env::args().nth(1);
    let tests: [(&str, fn()); 2] = [("left_to_right", left_to_right), ("right_to_left", right_to_left)];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
