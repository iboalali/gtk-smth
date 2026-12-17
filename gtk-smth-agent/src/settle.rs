//! Whether a window has settled: nothing of gtk-smth moving, waiting or queued, no stock
//! transition running that properties show, and no frame painted for a while (which
//! catches every other animation: each one asks for frames).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use gtk::{gdk, glib, prelude::*};

thread_local! {
    /// When each window (by address) or one of its popovers last painted, or when the
    /// agent began watching it.
    static LAST_PAINT: RefCell<HashMap<usize, Instant>> = RefCell::default();
    /// When each window (by address) painted its last frames: its own frame clock only,
    /// not its popovers' (a picture compares the gaps between them).
    static PAINTS: RefCell<HashMap<usize, VecDeque<Instant>>> = RefCell::default();
}

/// Frames kept in `PAINTS` per window.
const PAINTS_KEPT: usize = 64;

const HOOKED: &str = "gtk-smth-agent-hooked";

fn addr(o: &impl IsA<glib::Object>) -> usize {
    o.as_ref().as_ptr() as usize
}

fn mark(o: &impl IsA<glib::Object>) -> bool {
    // SAFETY: only this module sets the key, always to a `bool`.
    unsafe {
        if o.as_ref().data::<bool>(HOOKED).is_some() {
            return false;
        }
        o.as_ref().set_data(HOOKED, true);
    }
    true
}

fn hook_clock(clock: &gdk::FrameClock, window: usize, own: bool) {
    if !mark(clock) {
        return;
    }
    LAST_PAINT.with_borrow_mut(|m| {
        m.entry(window).or_insert_with(Instant::now);
    });
    clock.connect_after_paint(move |_| {
        let now = Instant::now();
        // (A touch in the future, a search box's delay, stays.)
        LAST_PAINT.with_borrow_mut(|m| {
            let t = m.entry(window).or_insert(now);
            if *t < now {
                *t = now;
            }
        });
        if own {
            PAINTS.with_borrow_mut(|m| {
                let log = m.entry(window).or_default();
                if log.len() == PAINTS_KEPT {
                    log.pop_front();
                }
                log.push_back(now);
            });
        }
    });
}

/// When `window` itself painted its last frames (at most 64), oldest first.
pub fn paints(window: &gtk::Window) -> Vec<Instant> {
    PAINTS.with_borrow(|m| {
        m.get(&addr(window))
            .map(|l| l.iter().copied().collect())
            .unwrap_or_default()
    })
}

/// Watch `window`'s paints (from now on, and again whenever it is realized anew).
pub fn hook(window: &gtk::Window) {
    let key = addr(window);
    if mark(window) {
        LAST_PAINT.with_borrow_mut(|m| m.insert(key, Instant::now()));
        window.connect_realize(move |w| {
            if let Some(clock) = w.frame_clock() {
                hook_clock(&clock, key, true);
            }
        });
    }
    if let Some(clock) = window.frame_clock() {
        hook_clock(&clock, key, true);
    }
}

/// Count `at` as a paint of `window`: an action done then, or something it set off that
/// comes later (a search box's delay). `settled` then waits until the window has been
/// quiet for `quiet_ms` after it, even if the action asked for no frame at once.
pub fn touch(window: &gtk::Window, at: Instant) {
    hook(window);
    LAST_PAINT.with_borrow_mut(|m| {
        let t = m.entry(addr(window)).or_insert(at);
        if *t < at {
            *t = at;
        }
    });
}

/// Watch the paints of `window`'s popovers too (they have frame clocks of their own).
pub fn hook_popovers(window: &gtk::Window) {
    let key = addr(window);
    fn go(w: &gtk::Widget, key: usize) {
        let mut c = w.first_child();
        while let Some(child) = c {
            c = child.next_sibling();
            if !child.is_mapped() {
                continue;
            }
            if child.is::<gtk::Native>()
                && let Some(clock) = child.frame_clock()
            {
                hook_clock(&clock, key, false);
            }
            go(&child, key);
        }
    }
    go(window.upcast_ref(), key);
}

/// Stock transitions running in `window` that their properties show.
fn stock_transitions(window: &gtk::Window) -> Vec<String> {
    let mut out = Vec::new();
    fn go(w: &gtk::Widget, out: &mut Vec<String>) {
        let mut c = w.first_child();
        while let Some(child) = c {
            c = child.next_sibling();
            if !child.is_mapped() {
                continue;
            }
            if let Some(s) = child.downcast_ref::<gtk::Stack>()
                && s.is_transition_running()
            {
                out.push(format!("GtkStack [{}] transition", crate::ids::id_of(s)));
            }
            if let Some(r) = child.downcast_ref::<gtk::Revealer>()
                && r.reveals_child() != r.is_child_revealed()
            {
                out.push(format!("GtkRevealer [{}] transition", crate::ids::id_of(r)));
            }
            go(&child, out);
        }
    }
    go(window.upcast_ref(), &mut out);
    out
}

/// How a window is now.
#[derive(Clone, Debug)]
pub struct State {
    /// Nothing of gtk-smth ticking, waiting or queued.
    pub smth_idle: bool,
    /// Stock transitions still running.
    pub stock: Vec<String>,
    /// Since the window or one of its popovers last painted (ms).
    pub since_paint_ms: f64,
    pub quiet_ms: u64,
}

impl State {
    pub fn settled(&self) -> bool {
        self.smth_idle && self.stock.is_empty() && self.since_paint_ms >= self.quiet_ms as f64
    }

    /// One word for the tree's header: `settled`, `moving`, `painting`.
    pub fn word(&self) -> &'static str {
        if self.settled() {
            "settled"
        } else if !self.smth_idle || !self.stock.is_empty() {
            "moving"
        } else {
            "painting"
        }
    }
}

pub fn state(window: &gtk::Window, quiet_ms: u64) -> State {
    hook(window);
    hook_popovers(window);
    let since = LAST_PAINT.with_borrow(|m| {
        m.get(&addr(window))
            .map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0)
    });
    State {
        smth_idle: gtk_smth::introspect::is_idle(window),
        stock: stock_transitions(window),
        since_paint_ms: since,
        quiet_ms,
    }
}
