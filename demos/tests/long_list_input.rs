//! The `long-list` demo's window (`demos/src/bin/long-list.rs`, the same code the demo
//! runs, built by its own `build_ui`) driven with real clicks, keys and fingers through
//! the headless shell's remote desktop, as a user's, holding nothing of the demo but its
//! window (as its `main` holds nothing): a row opened, the page's **Back** drop-down set
//! to "Back: scroll to the row" with a click and the keyboard (before **+1000**, and
//! after it, while the page rests), **+1000** clicked (the page goes on to a row that
//! isn't built), then back with Escape, a click on the back button, or a swipe: the
//! number flies to the row the list was scrolled to in every frame and lands in it,
//! and the list shows it after. The drop-down set back to "Back: over the edge" after
//! **+1000** flies over the list's edge instead, and to "Back: fade" nothing flies;
//! neither scrolls the list. List and grid, and at scale 2 where the headless shell's
//! monitor can be set to it (`demos/scripts/headless.sh -s 2560x1600`; only the test
//! session's own shell is asked, never a desktop's). GTK runs on the main thread, so
//! this test has its own `main` (`harness = false`). Without a display or outside the
//! test session (`demos/scripts/headless.sh`) it is skipped; it fails on any GTK warning
//! or critical.

#[path = "../src/bin/long-list.rs"]
#[allow(dead_code)]
mod long_list;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use gtk_smth::{SharedElement, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
    }
}

/// Run the main loop for `ms` milliseconds.
fn run_for(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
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

/// Real key presses, pointer and fingers through the headless shell's remote desktop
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
    const RETURN: u32 = 0xff0d;
    const ESCAPE: u32 = 0xff1b;
    const DOWN: u32 = 0xff54;
    const HOME: u32 = 0xff50;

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

    /// A touchpad scroll with a finger source by `dx` (`finish`: the fingers lift).
    fn finger(&self, dx: f64, finish: bool) {
        const FINISH: u32 = 1;
        const FINGER: u32 = 4;
        self.send("NotifyPointerAxis", &(dx, 0.0f64, FINGER | if finish { FINISH } else { 0 }).to_variant(), false);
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

/// The first widget under `root` (`root` included) that `f` takes.
fn find(root: &gtk::Widget, f: &impl Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if f(root) {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find(&c, f) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn all(root: &gtk::Widget, f: &impl Fn(&gtk::Widget) -> bool, found: &mut Vec<gtk::Widget>) {
    if f(root) {
        found.push(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        all(&c, f, found);
        child = c.next_sibling();
    }
}

fn number_of(object: &glib::Object) -> u32 {
    object.property::<u32>("number")
}

/// The demo's window under the remote desktop's pointer and keys: where its top left
/// corner is on the screen (read from the pointer), active, watched. Nothing of the
/// demo is held but the window: its widgets are found in it.
struct Driven {
    remote: Remote,
    window: adw::ApplicationWindow,
    /// The window's origin on the screen, in the remote desktop's units.
    origin: (f64, f64),
    /// Popovers whose keys are counted too.
    watched: RefCell<Vec<gtk::Widget>>,
    pages: RefCell<Vec<adw::NavigationPage>>,
}

impl Driven {
    fn new(remote: Remote, window: adw::ApplicationWindow) -> Driven {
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
        // (The first motions the remote desktop sends may be lost, as its keys: again
        // until one comes, then once more for a place after a whole move.)
        for _ in 0..40 {
            remote.move_to(600.0, 400.0);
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
        remote.move_to(600.0, 400.0);
        wait_for("the pointer to settle", || at.get().is_some());
        run_for(100);
        let (x, y) = at.get().unwrap();
        let driven = Driven { remote, window: window.clone(), origin: (600.0 - x, 400.0 - y), watched: RefCell::default(), pages: RefCell::default() };
        // Active: Shift until a key comes (the first keys the remote desktop sends may
        // be lost).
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

    fn root(&self) -> gtk::Widget {
        self.window.clone().upcast()
    }

    fn layer(&self) -> TransitionLayer {
        self.window.content().and_downcast::<TransitionLayer>().expect("the window's content is the layer")
    }

    fn nav(&self) -> adw::NavigationView {
        find(&self.root(), &|w| w.is::<adw::NavigationView>()).and_downcast().unwrap()
    }

    fn on_page(&self) -> bool {
        self.nav().visible_page().and_then(|p| p.tag()).as_deref() == Some("row")
    }

    /// The page tagged `tag` (the row's page is kept from when it was last pushed: a
    /// pop takes it out of the view).
    fn page(&self, tag: &str) -> gtk::Widget {
        if let Some(page) = self.nav().find_page(tag) {
            self.pages.borrow_mut().retain(|p| p.tag().as_deref() != Some(tag));
            self.pages.borrow_mut().push(page.clone());
            return page.upcast();
        }
        self.pages.borrow().iter().find(|p| p.tag().as_deref() == Some(tag)).expect("the page").clone().upcast()
    }

    /// The list or grid view of the first page.
    fn list(&self) -> gtk::Widget {
        find(&self.page("list"), &|w| w.is::<gtk::ListView>() || w.is::<gtk::GridView>()).expect("the list")
    }

    /// The page's large number.
    fn hero(&self) -> SharedElement {
        find(&self.page("row"), &|w| w.is::<SharedElement>() && w.first_child().is_some_and(|c| c.has_css_class("detail-number"))).and_downcast().unwrap()
    }

    /// The number of the row the page shows.
    fn shown(&self) -> u32 {
        number_of(&self.hero().key_item().expect("the page shows a row"))
    }

    /// The row element (built, mapped) of the row numbered `number`.
    fn row_of(&self, number: u32) -> Option<SharedElement> {
        let mut found = Vec::new();
        all(&self.list(), &|w| w.is::<SharedElement>(), &mut found);
        found.into_iter().filter_map(|w| w.downcast::<SharedElement>().ok()).find(|e| e.is_mapped() && e.key_item().is_some_and(|i| number_of(&i) == number))
    }

    /// A real click in the middle of `widget`.
    fn click_on(&self, widget: &impl IsA<gtk::Widget>) {
        let b = widget.compute_bounds(&self.window).expect("bounds");
        let (x, y) = (b.x() + b.width() / 2.0, b.y() + b.height() / 2.0);
        self.remote.move_to(self.origin.0 + x as f64, self.origin.1 + y as f64);
        self.remote.click();
    }

    fn button(&self, page: &str, label: &str) -> gtk::Button {
        let label = label.to_string();
        find(&self.page(page), &move |w| w.downcast_ref::<gtk::Button>().is_some_and(|b| b.label().as_deref() == Some(label.as_str()))).and_downcast().unwrap()
    }

    /// A drop-down of `page` whose model has `first` first.
    fn drop_down(&self, page: &str, first: &str) -> gtk::DropDown {
        let first = first.to_string();
        find(&self.page(page), &move |w| {
            w.downcast_ref::<gtk::DropDown>().and_then(|d| d.model()).and_downcast::<gtk::StringList>().is_some_and(|m| m.string(0).as_deref() == Some(first.as_str()))
        })
        .and_downcast()
        .unwrap()
    }

    /// Pick entry `to` of `drop_down` as a user does: a click opens it, Home and the
    /// arrow keys go to the entry, Enter picks it.
    fn pick(&self, drop_down: &gtk::DropDown, to: u32) {
        self.click_on(drop_down);
        let popover = find(drop_down.upcast_ref(), &|w| w.is::<gtk::Popover>()).expect("the drop-down's popover");
        wait_for("the drop-down to open", || popover.is_mapped());
        // (Its own surface: the keys it gets are counted there.)
        if !self.watched.borrow().contains(&popover) {
            self.remote.watch(&popover);
            self.watched.borrow_mut().push(popover.clone());
        }
        run_for(150);
        // (From the first entry: the focus in the popover may be on the entry picked
        // last by the keyboard, not on the one shown.)
        self.remote.tap(Remote::HOME);
        for _ in 0..to {
            self.remote.tap(Remote::DOWN);
        }
        // (The press picks the entry and closes the popover: its release may go
        // nowhere.)
        self.remote.key(Remote::RETURN, true);
        self.remote.send("NotifyKeyboardKeysym", &(Remote::RETURN, false).to_variant(), false);
        wait_for("the drop-down to close", || !popover.is_visible());
        run_for(100);
        assert_eq!(drop_down.selected(), to, "the entry picked");
    }

    /// Nothing flies and the view is on one page.
    fn calm(&self) -> bool {
        self.layer().shared_flights().is_empty() && !(self.page("list").is_mapped() && self.page("row").is_mapped())
    }
}

/// How the page goes back.
#[derive(Clone, Copy, Debug)]
enum Back {
    Escape,
    Button,
    Swipe,
}

/// When the drop-down is set: before **+1000**, or after it, while the page rests.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Set {
    Before,
    After,
}

/// What every frame of the way back showed.
#[derive(Default, Debug)]
struct Seen {
    frames: u32,
    /// Frames in which it flew to a place without an element (over the list's edge).
    to_place: u32,
    /// Frames in which it flew to an element (the row).
    to_row: u32,
    lost: u32,
}

/// Open a row (the **Back** drop-down on entry `from`, as left on the page before), set
/// the drop-down to entry `way` (`Set`) and go on 1000 rows, then go back by `back`,
/// watching every frame.
fn open_far_and_back(d: &Driven, from: u32, way: u32, set: Set, back: Back) -> (u32, Seen) {
    let layer = d.layer();
    // (From the top of the list each time: the rows 1000 further stay in it.)
    let scrolled = d.list().parent().and_downcast::<gtk::ScrolledWindow>().expect("the list's scrolled window");
    scrolled.vadjustment().set_value(0.0);
    frames(&layer, 3);
    // A row in the middle of what the list shows, opened with its arrow button.
    let mut opens = Vec::new();
    all(&d.list(), &|w| w.downcast_ref::<gtk::Button>().is_some_and(|b| b.icon_name().as_deref() == Some("go-next-symbolic")) && w.is_mapped(), &mut opens);
    // (Built rows reach past what the list shows: one well inside it.)
    let shows = d.list().parent().unwrap().compute_bounds(&d.window).unwrap();
    opens.retain(|b| {
        let b = b.compute_bounds(&d.window).unwrap();
        b.y() > shows.y() + 40.0 && b.y() + b.height() < shows.y() + shows.height() - 40.0
    });
    opens.sort_by(|a, b| a.compute_bounds(&d.window).unwrap().y().total_cmp(&b.compute_bounds(&d.window).unwrap().y()));
    let open = opens.get(2).expect("a few rows shown").clone();
    d.click_on(&open);
    wait_for("the page to open", || d.on_page());
    wait_for("the page to rest", || d.calm());
    frames(&layer, 3);
    let opened = d.shown();
    let back_to = d.drop_down("row", "Back: over the edge");
    back_to.set_selected(from);
    run_for(400);
    if set == Set::Before {
        d.pick(&back_to, way);
    }
    d.click_on(&d.button("row", "+1000"));
    wait_for("the page to go on", || d.shown() != opened);
    let far = d.shown();
    assert!(d.row_of(far).is_none(), "the row 1000 further isn't built");
    // (A person's pause on the page: it rests.)
    run_for(400);
    if set == Set::After {
        d.pick(&back_to, way);
        run_for(400);
    }
    let seen: Rc<RefCell<Seen>> = Rc::default();
    let clock = layer.frame_clock().expect("realized");
    let handler = {
        let (layer, seen) = (layer.clone(), seen.clone());
        clock.connect_after_paint(move |_| {
            let flights = layer.shared_flights();
            let Some(f) = flights.first() else { return };
            let mut seen = seen.borrow_mut();
            seen.frames += 1;
            if f.lost {
                seen.lost += 1;
            } else if f.to_place {
                seen.to_place += 1;
            } else if f.target.is_some() {
                seen.to_row += 1;
            }
        })
    };
    match back {
        Back::Escape => d.remote.tap(Remote::ESCAPE),
        Back::Button => {
            let button = find(&d.page("row"), &|w| w.downcast_ref::<gtk::Button>().is_some_and(|b| b.action_name().as_deref() == Some("navigation.pop")) && w.is_mapped()).expect("the back button");
            d.click_on(&button);
        }
        Back::Swipe => {
            // Over the page, then fingers towards the end edge (natural scrolling).
            let b = d.page("row").compute_bounds(&d.window).unwrap();
            d.remote.move_to(d.origin.0 + (b.x() + b.width() / 2.0) as f64, d.origin.1 + (b.y() + b.height() / 2.0) as f64);
            run_for(100);
            let towards = if d.window.direction() == gtk::TextDirection::Rtl { 10.0 } else { -10.0 };
            for _ in 0..45 {
                d.remote.finger(towards, false);
                run_for(16);
            }
            d.remote.finger(0.0, true);
        }
    }
    wait_for("the way back to end", || !d.on_page() && d.calm());
    frames(&layer, 2);
    clock.disconnect(handler);
    (far, seen.take())
}

/// Back to the row the list is scrolled to, with the drop-down set `set`: what went
/// wrong, if anything.
fn case(d: &Driven, set: Set, back: Back, what: &str) -> Vec<String> {
    let (far, seen) = open_far_and_back(d, 0, 1, set, back);
    println!("{what}: row {far}: {seen:?}");
    let mut wrong = Vec::new();
    let mut check = |ok: bool, how: &str| {
        if !ok {
            wrong.push(format!("{what}: {how} ({seen:?})"));
        }
    };
    check(seen.frames >= 5, "it flew");
    check(seen.to_place == 0, "not over the list's edge");
    check(seen.lost == 0, "not lost");
    check(seen.to_row + 2 >= seen.frames, "to the row the list was scrolled to");
    check(d.row_of(far).is_some(), "the list shows the row after");
    wrong
}

/// The demo's window, built by its own `build_ui`, maximized and shown, with the list
/// or the grid picked in its drop-down by real input.
fn demo(app: &adw::Application, remote: Remote, grid: bool) -> Driven {
    let before = app.windows();
    app.activate();
    let window = app.windows().into_iter().find(|w| !before.contains(w)).and_downcast::<adw::ApplicationWindow>().expect("the demo's window");
    window.maximize();
    wait_for("the window to show", || window.is_maximized() && window.is_mapped() && window.width() > 0);
    run_for(500);
    println!("scale {}, renderer {}", window.scale_factor(), window.renderer().map_or("?".into(), |r| r.type_().name().to_string()));
    let d = Driven::new(remote, window);
    wait_for("rows built", || d.list().first_child().is_some_and(|c| c.is_mapped()));
    if grid {
        d.pick(&d.drop_down("list", "List"), 1);
        wait_for("the grid", || d.list().is::<gtk::GridView>() && d.list().is_mapped());
        run_for(300);
    }
    d
}

fn back_to_the_row(app: &adw::Application, grid: bool) {
    let Some(remote) = Remote::new() else {
        println!("not in the headless test session: skipping");
        return;
    };
    let kind = if grid { "grid" } else { "list" };
    let d = demo(app, remote, grid);
    let mut wrong = Vec::new();
    for back in [Back::Escape, Back::Button, Back::Swipe] {
        for set in [Set::Before, Set::After] {
            wrong.extend(case(&d, set, back, &format!("{kind}, set {set:?} +1000, back by {back:?}")));
        }
    }
    // And the other way: set back to over the edge after +1000 (from the row).
    let (far, seen) = open_far_and_back(&d, 1, 0, Set::After, Back::Escape);
    println!("{kind}, set back to the edge after +1000: row {far}: {seen:?}");
    if !(seen.frames >= 5 && seen.to_place + 2 >= seen.frames && d.row_of(far).is_none()) {
        wrong.push(format!("{kind}, set back to the edge after +1000: over the edge, nothing scrolled ({seen:?})"));
    }
    // Or to fade after +1000 (from the row): nothing flies, nothing is scrolled.
    let (far, seen) = open_far_and_back(&d, 1, 2, Set::After, Back::Escape);
    println!("{kind}, set to fade after +1000: row {far}: {seen:?}");
    if !(seen.frames == 0 && d.row_of(far).is_none()) {
        wrong.push(format!("{kind}, set to fade after +1000: nothing flies, nothing scrolled ({seen:?})"));
    }
    d.window.close();
    run_for(200);
    assert!(wrong.is_empty(), "{} failed:\n{}", wrong.len(), wrong.join("\n"));
}

/// Sets the test session's own monitor to `scale` (a temporary configuration of the
/// headless shell; never outside a test session). `false` when it can't be.
fn monitor_scale(scale: f64) -> bool {
    if std::env::var_os("SMTH_TEST_SESSION").is_none() {
        return false;
    }
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return false };
    let call = |method: &str, args: Option<&glib::Variant>| {
        bus.call_sync(Some("org.gnome.Mutter.DisplayConfig"), "/org/gnome/Mutter/DisplayConfig", "org.gnome.Mutter.DisplayConfig", method, args, None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE)
    };
    let Ok(state) = call("GetCurrentState", None) else { return false };
    let serial = state.child_value(0).get::<u32>().unwrap_or(0);
    let monitors = state.child_value(1);
    if monitors.n_children() != 1 {
        return false;
    }
    let monitor = monitors.child_value(0);
    let connector = monitor.child_value(0).child_value(0).get::<String>().unwrap_or_default();
    let modes = monitor.child_value(1);
    let Some(mode) = (0..modes.n_children()).map(|k| modes.child_value(k)).find(|m| {
        let current = glib::VariantDict::new(Some(&m.child_value(6))).lookup::<bool>("is-current").ok().flatten().unwrap_or(false);
        let scales = m.child_value(5);
        current && (0..scales.n_children()).any(|k| scales.child_value(k).get::<f64>().is_some_and(|s| (s - scale).abs() < 1e-6))
    }) else {
        return false;
    };
    let mode_id = mode.child_value(0).get::<String>().unwrap_or_default();
    let props = glib::VariantDict::new(None).end();
    let config = glib::Variant::tuple_from_iter([
        serial.to_variant(),
        1u32.to_variant(),
        glib::Variant::array_from_iter_with_type(
            glib::VariantTy::new("(iiduba(ssa{sv}))").unwrap(),
            [glib::Variant::tuple_from_iter([
                0i32.to_variant(),
                0i32.to_variant(),
                scale.to_variant(),
                0u32.to_variant(),
                true.to_variant(),
                glib::Variant::array_from_iter_with_type(glib::VariantTy::new("(ssa{sv})").unwrap(), [glib::Variant::tuple_from_iter([connector.to_variant(), mode_id.to_variant(), props.clone()])]),
            ])],
        ),
        props,
    ]);
    call("ApplyMonitorsConfig", Some(&config)).is_ok()
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if adw::init().is_err() {
        println!("no display: skipping the long-list demo's input tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    let app = adw::Application::builder().application_id("org.example.LongListInput").flags(gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_startup(|_| long_list::startup());
    app.connect_activate(long_list::build_ui);
    app.register(gio::Cancellable::NONE).expect("the application registers");
    let only = std::env::args().nth(1);
    let scaled = std::env::var("SMTH_LONG_LIST_TEST_SCALE").is_ok_and(|v| v == "2");
    for (name, grid) in [("list", false), ("grid", true)] {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let complaints = gtk_complaints(|| back_to_the_row(&app, grid));
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name}{} ... ok", if scaled { " (scale 2)" } else { "" });
    }
    // Once more at scale 2 where the test session's monitor can be set to it (a monitor
    // of 2560 × 1600: `demos/scripts/headless.sh -s 2560x1600`).
    if !scaled && std::env::var_os("SMTH_TEST_SESSION").is_some() {
        if monitor_scale(2.0) {
            let mut command = std::process::Command::new(std::env::current_exe().expect("this test"));
            command.env("SMTH_LONG_LIST_TEST_SCALE", "2");
            if let Some(only) = &only {
                command.arg(only);
            }
            let status = command.status().expect("run again");
            assert!(monitor_scale(1.0), "the test session's monitor back at scale 1");
            assert!(status.success(), "the tests at scale 2 failed");
        } else {
            println!("the monitor can't be set to scale 2 here: tested at scale 1 only");
        }
    }
}
