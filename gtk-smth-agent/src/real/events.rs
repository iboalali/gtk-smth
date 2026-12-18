//! What the app has received of real input: every event GDK hands a surface of this
//! process, seen through an emission hook on `GdkSurface::event`. The hook runs before
//! GTK's own handler and adds nothing to the app's widgets (no controller a `key`
//! action or a test would see). A real action waits here until the app has its motion,
//! press, release or key before it goes on, so it never runs ahead of the app and knows
//! when the pointer landed somewhere else than meant.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gtk::glib::translate::{FromGlibPtrBorrow, IntoGlib};
use gtk::{gdk, glib, prelude::*};

/// How many events are kept.
const KEEP: usize = 512;

/// One event the app received.
#[derive(Clone, Debug)]
pub struct Seen {
    pub seq: u64,
    pub kind: gdk::EventType,
    pub surface: glib::WeakRef<gdk::Surface>,
    /// Where, in the surface's coordinates (logical pixels from its corner, the
    /// client-side shadow included).
    pub pos: Option<(f64, f64)>,
    pub button: u32,
    pub keyval: u32,
    /// A focus change: in (true) or out.
    pub focus_in: Option<bool>,
}

thread_local! {
    static LOG: RefCell<VecDeque<Seen>> = const { RefCell::new(VecDeque::new()) };
    static SEQ: Cell<u64> = const { Cell::new(0) };
    static HOOKED: Cell<bool> = const { Cell::new(false) };
}

/// Starts watching (once; it stays for the life of the process, as the hook is cheap).
pub fn watch() {
    if HOOKED.get() {
        return;
    }
    HOOKED.set(true);
    unsafe {
        let ty = gdk::Surface::static_type();
        let id = glib::gobject_ffi::g_signal_lookup(c"event".as_ptr(), ty.into_glib());
        if id == 0 {
            return;
        }
        glib::gobject_ffi::g_signal_add_emission_hook(
            id,
            0,
            Some(hook),
            std::ptr::null_mut(),
            None,
        );
    }
}

unsafe extern "C" fn hook(
    _hint: *mut glib::gobject_ffi::GSignalInvocationHint,
    n: u32,
    params: *const glib::gobject_ffi::GValue,
    _data: glib::ffi::gpointer,
) -> glib::ffi::gboolean {
    if n < 2 || params.is_null() {
        return glib::ffi::GTRUE;
    }
    unsafe {
        let surface = glib::gobject_ffi::g_value_get_object(params) as *mut gdk::ffi::GdkSurface;
        let event =
            glib::gobject_ffi::g_value_peek_pointer(params.add(1)) as *mut gdk::ffi::GdkEvent;
        if surface.is_null() || event.is_null() {
            return glib::ffi::GTRUE;
        }
        let surface = gdk::Surface::from_glib_borrow(surface);
        let event = gdk::Event::from_glib_borrow(event);
        record(&surface, &event);
    }
    // (Keep the hook.)
    glib::ffi::GTRUE
}

fn record(surface: &gdk::Surface, event: &gdk::Event) {
    let kind = event.event_type();
    let mut seen = Seen {
        seq: SEQ.get() + 1,
        kind,
        surface: surface.downgrade(),
        pos: event.position(),
        button: 0,
        keyval: 0,
        focus_in: None,
    };
    if let Some(b) = event.downcast_ref::<gdk::ButtonEvent>() {
        seen.button = b.button();
    }
    if let Some(k) = event.downcast_ref::<gdk::KeyEvent>() {
        seen.keyval = k.keyval().into_glib();
    }
    if let Some(f) = event.downcast_ref::<gdk::FocusEvent>() {
        seen.focus_in = Some(f.is_in());
    }
    SEQ.set(seen.seq);
    LOG.with_borrow_mut(|log| {
        log.push_back(seen);
        while log.len() > KEEP {
            log.pop_front();
        }
    });
}

/// The last event's number: what came after it is new.
pub fn mark() -> u64 {
    SEQ.get()
}

/// The events after `since` that `f` takes.
pub fn since(since: u64, f: impl Fn(&Seen) -> bool) -> Vec<Seen> {
    LOG.with_borrow(|log| {
        log.iter()
            .filter(|s| s.seq > since && f(s))
            .cloned()
            .collect()
    })
}

/// Waits (on the main loop) until an event after `since` that `f` takes has come, at
/// most `timeout`.
pub async fn wait_for(
    since_seq: u64,
    timeout: Duration,
    f: impl Fn(&Seen) -> bool,
) -> Option<Seen> {
    let end = Instant::now() + timeout;
    loop {
        if let Some(s) = since(since_seq, &f).into_iter().next() {
            return Some(s);
        }
        if Instant::now() >= end {
            return None;
        }
        glib::timeout_future(Duration::from_millis(2)).await;
    }
}

/// Waits until `count` events after `since` that `f` takes have come, at most
/// `timeout`; how many came.
pub async fn wait_count(
    since_seq: u64,
    count: usize,
    timeout: Duration,
    f: impl Fn(&Seen) -> bool,
) -> usize {
    let end = Instant::now() + timeout;
    loop {
        let n = since(since_seq, &f).len();
        if n >= count || Instant::now() >= end {
            return n;
        }
        glib::timeout_future(Duration::from_millis(2)).await;
    }
}

/// Whether `window` has the keyboard as far as its events tell: the last focus change
/// on its surface was a focus in. `None` if none was seen.
pub fn keyboard_seen(window: &gtk::Window) -> Option<bool> {
    let surface = window.surface()?;
    LOG.with_borrow(|log| {
        log.iter()
            .rev()
            .find(|s| s.focus_in.is_some() && s.surface.upgrade().as_ref() == Some(&surface))
            .and_then(|s| s.focus_in)
    })
}

/// `s`'s point in `window`'s coordinates, if `s` is `window`'s surface or a popup of it.
pub fn in_window(s: &Seen, window: &gtk::Window) -> Option<(f64, f64)> {
    let surface = s.surface.upgrade()?;
    let (x, y) = s.pos?;
    let (ox, oy) = crate::tree::surface_in(&surface, &window.surface()?)?;
    let (tx, ty) = window.surface_transform();
    Some((x + ox - tx, y + oy - ty))
}

/// Whether `s` came to `window`'s surface or one of its popups.
pub fn of_window(s: &Seen, window: &gtk::Window) -> bool {
    match (s.surface.upgrade(), window.surface()) {
        (Some(a), Some(b)) => crate::tree::surface_in(&a, &b).is_some(),
        _ => false,
    }
}
