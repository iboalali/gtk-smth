//! Whether a window has settled: nothing of gtk-smth moving, waiting or queued, no stock
//! transition running that properties show, and no frame painted for a while (which
//! catches every other animation: each one asks for frames), frames that only blink a
//! text cursor left out.
//!
//! # The caret's frames
//!
//! A focused text's cursor blinks for `gtk-cursor-blink-timeout` (10 s) after the last
//! key: `GtkText` and `GtkTextView` run a tick callback on the frame clock all that
//! time, fading the cursor in and out through an opacity node, so frames come every
//! refresh. Those frames are told apart exactly, by what they draw: while a focused
//! text's cursor blinks (GTK's own conditions: the window active, the text focused and
//! editable, `gtk-cursor-blink` on, nothing selected in a `GtkText`), each frame's render
//! node is compared with the last one's. GTK keeps the render node of every widget that
//! didn't draw again, so most of the two trees are the same nodes and the walk stops
//! there; where they differ, nodes are compared by what they draw (`gsk_render_node_serialize`
//! for drawing nodes, a texture by its texture). A frame whose changes all lie in the
//! cursor's box (`gtk_text_compute_cursor_extents`, `gtk_text_view_get_cursor_locations`,
//! widened by the caret's width) or that changes nothing on screen (the blink's own
//! ticks between fades) doesn't count as a paint. Anything else drawn, anywhere else, in
//! the same frame does. No timing guess: a spinner turning while the cursor blinks keeps
//! the window from settling.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use gtk::{gdk, glib, graphene, gsk, prelude::*};

thread_local! {
    /// When each window (by address) or one of its popovers last painted, or when the
    /// agent began watching it.
    static LAST_PAINT: RefCell<HashMap<usize, Instant>> = RefCell::default();
    /// When each window (by address) painted its last frames: its own frame clock only,
    /// not its popovers' (a picture compares the gaps between them).
    static PAINTS: RefCell<HashMap<usize, VecDeque<Instant>>> = RefCell::default();
    /// When each window (by address) or one of its popovers last drew a frame that only
    /// blinked a text cursor.
    static LAST_CARET: RefCell<HashMap<usize, Instant>> = RefCell::default();
    /// The last frame's render node of each native (by address) with a blinking cursor.
    static LAST_NODE: RefCell<HashMap<usize, gsk::RenderNode>> = RefCell::default();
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

fn hook_clock(clock: &gdk::FrameClock, window: usize, own: bool, native: &gtk::Widget) {
    if !mark(clock) {
        return;
    }
    LAST_PAINT.with_borrow_mut(|m| {
        m.entry(window).or_insert_with(Instant::now);
    });
    let native = native.downgrade();
    clock.connect_after_paint(move |_| {
        let now = Instant::now();
        if native.upgrade().is_some_and(|n| caret_only(&n)) {
            LAST_CARET.with_borrow_mut(|m| m.insert(window, now));
        } else {
            // (A touch in the future, a search box's delay, stays.)
            LAST_PAINT.with_borrow_mut(|m| {
                let t = m.entry(window).or_insert(now);
                if *t < now {
                    *t = now;
                }
            });
        }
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
                hook_clock(&clock, key, true, w.upcast_ref());
            }
        });
    }
    if let Some(clock) = window.frame_clock() {
        hook_clock(&clock, key, true, window.upcast_ref());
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
                hook_clock(&clock, key, false, &child);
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
    /// Since the last frame that only blinked a text cursor (ms), if one came.
    pub since_caret_ms: Option<f64>,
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
    let since_caret = LAST_CARET.with_borrow(|m| {
        m.get(&addr(window))
            .map(|t| t.elapsed().as_secs_f64() * 1000.0)
    });
    State {
        smth_idle: gtk_smth::introspect::is_idle(window),
        stock: stock_transitions(window),
        since_paint_ms: since,
        since_caret_ms: since_caret,
        quiet_ms,
    }
}

/// The text widgets of `window` and its popovers whose cursor blinks now (GTK's own
/// conditions, `cursor_blinks()` in `gtktext.c` and `gtktextview.c`): the root's focus
/// widget, if it is a `GtkText` or `GtkTextView` that blinks.
pub fn blinking(window: &gtk::Window) -> Vec<gtk::Widget> {
    gtk::prelude::RootExt::focus(window)
        .filter(|f| !carets(f).is_empty())
        .into_iter()
        .collect()
}

/// The boxes of the cursor of `w` (in `w`'s coordinates), widened by the caret's width,
/// if `w` is a text widget whose cursor blinks now; else none.
fn carets(w: &gtk::Widget) -> Vec<graphene::Rect> {
    let Some(window) = w.root().and_downcast::<gtk::Window>() else {
        return Vec::new();
    };
    if !w.is_mapped()
        || !window.is_active()
        || !w.has_focus()
        || !w.settings().is_gtk_cursor_blink()
    {
        return Vec::new();
    }
    let rects: Vec<graphene::Rect> = if let Some(t) = w.downcast_ref::<gtk::Text>() {
        if !t.is_editable() || t.selection_bounds().is_some_and(|(a, b)| a != b) {
            return Vec::new();
        }
        let (strong, weak) = t.compute_cursor_extents(t.position().max(0) as usize);
        vec![strong, weak]
    } else if let Some(v) = w.downcast_ref::<gtk::TextView>() {
        if !v.is_editable() || !v.is_cursor_visible() {
            return Vec::new();
        }
        let (strong, weak) = v.cursor_locations(None);
        [strong, weak]
            .into_iter()
            .map(|r| {
                let (x, y) = v.buffer_to_window_coords(gtk::TextWindowType::Widget, r.x(), r.y());
                graphene::Rect::new(x as f32, y as f32, r.width() as f32, r.height() as f32)
            })
            .collect()
    } else {
        return Vec::new();
    };
    rects
        .into_iter()
        .map(|r| {
            // (The caret is drawn about a 25th of its height wide, around its line, and
            // anti-aliased: a few pixels each side.)
            let side = 3.0 + r.height() * 0.08;
            graphene::Rect::new(
                r.x() - side,
                r.y() - 2.0,
                r.width() + 2.0 * side,
                r.height() + 4.0,
            )
        })
        .collect()
}

/// The cursor boxes of `native`'s blinking text (in `native`'s coordinates), if its
/// root's focus is in it and blinks.
fn native_carets(native: &gtk::Widget) -> Vec<graphene::Rect> {
    let Some(root) = native.root() else {
        return Vec::new();
    };
    let Some(focus) = gtk::prelude::RootExt::focus(&root) else {
        return Vec::new();
    };
    if focus
        .native()
        .as_ref()
        .map(|n| n.upcast_ref::<gtk::Widget>())
        != Some(native)
    {
        return Vec::new();
    }
    carets(&focus)
        .into_iter()
        .filter_map(|r| {
            let b = gtk::prelude::WidgetExt::compute_bounds(&focus, native)?;
            Some(graphene::Rect::new(
                r.x() + b.x(),
                r.y() + b.y(),
                r.width(),
                r.height(),
            ))
        })
        .collect()
}

/// Whether the frame `native` just drew only blinked a text cursor (see the module's
/// docs). Keeps the frame's node for the next one's comparison while a cursor blinks.
fn caret_only(native: &gtk::Widget) -> bool {
    let key = addr(native);
    let carets = native_carets(native);
    if carets.is_empty() {
        LAST_NODE.with_borrow_mut(|m| m.remove(&key));
        return false;
    }
    let Some(node) = current_node(native) else {
        LAST_NODE.with_borrow_mut(|m| m.remove(&key));
        return false;
    };
    let Some(before) = LAST_NODE.with_borrow_mut(|m| m.insert(key, node.clone())) else {
        return false;
    };
    let mut changes = Vec::new();
    let mut budget = 20_000;
    changed(
        &before,
        &node,
        &gsk::Transform::new(),
        &mut changes,
        &mut budget,
    );
    changes.iter().all(|c| {
        carets.iter().any(|k| {
            c.x() >= k.x() - 0.5
                && c.y() >= k.y() - 0.5
                && c.x() + c.width() <= k.x() + k.width() + 0.5
                && c.y() + c.height() <= k.y() + k.height() + 0.5
        })
    })
}

/// The render node `native` drew last (its own, not a new snapshot).
fn current_node(native: &gtk::Widget) -> Option<gsk::RenderNode> {
    let image = gtk::WidgetPaintable::new(Some(native)).current_image();
    let snapshot = gtk::Snapshot::new();
    image.snapshot(
        &snapshot,
        image.intrinsic_width() as f64,
        image.intrinsic_height() as f64,
    );
    snapshot.to_node()
}

/// The boxes (through `t`, in the native's coordinates) where `a` and `b` draw
/// differently. Nodes that are the same object draw the same; containers, transforms,
/// opacities and clips are compared by their own parameters and then their children;
/// any other node by what it draws (its serialization; a texture node by its texture).
/// Past `budget` nodes, what differs counts as changed whole.
fn changed(
    a: &gsk::RenderNode,
    b: &gsk::RenderNode,
    t: &gsk::Transform,
    out: &mut Vec<graphene::Rect>,
    budget: &mut usize,
) {
    use gsk::RenderNodeType as T;
    if a.as_ptr() == b.as_ptr() {
        return;
    }
    let whole = |out: &mut Vec<graphene::Rect>| {
        out.push(t.transform_bounds(&a.bounds()));
        out.push(t.transform_bounds(&b.bounds()));
    };
    if *budget == 0 || a.node_type() != b.node_type() {
        return whole(out);
    }
    *budget -= 1;
    match a.node_type() {
        T::ContainerNode => {
            let (Some(ca), Some(cb)) = (
                a.downcast_ref::<gsk::ContainerNode>(),
                b.downcast_ref::<gsk::ContainerNode>(),
            ) else {
                return whole(out);
            };
            let xs: Vec<gsk::RenderNode> = (0..ca.n_children()).map(|k| ca.child(k)).collect();
            let ys: Vec<gsk::RenderNode> = (0..cb.n_children()).map(|k| cb.child(k)).collect();
            if xs.len() == ys.len() {
                for (x, y) in xs.iter().zip(&ys) {
                    changed(x, y, t, out, budget);
                }
                return;
            }
            // A child drawn in one frame and not the other (the caret at opacity 0 is
            // left out of its text's node): the others paired in order.
            let same = |x: &gsk::RenderNode, y: &gsk::RenderNode, budget: &mut usize| {
                let mut d = Vec::new();
                changed(x, y, t, &mut d, budget);
                d.is_empty()
            };
            let (mut i, mut j) = (0, 0);
            while i < xs.len() && j < ys.len() {
                if same(&xs[i], &ys[j], budget) {
                    i += 1;
                    j += 1;
                } else if j + 1 < ys.len() && same(&xs[i], &ys[j + 1], budget) {
                    out.push(t.transform_bounds(&ys[j].bounds()));
                    j += 1;
                } else if i + 1 < xs.len() && same(&xs[i + 1], &ys[j], budget) {
                    out.push(t.transform_bounds(&xs[i].bounds()));
                    i += 1;
                } else {
                    changed(&xs[i], &ys[j], t, out, budget);
                    i += 1;
                    j += 1;
                }
            }
            for x in &xs[i..] {
                out.push(t.transform_bounds(&x.bounds()));
            }
            for y in &ys[j..] {
                out.push(t.transform_bounds(&y.bounds()));
            }
        }
        T::TransformNode => {
            let (Some(x), Some(y)) = (
                a.downcast_ref::<gsk::TransformNode>(),
                b.downcast_ref::<gsk::TransformNode>(),
            ) else {
                return whole(out);
            };
            if x.transform().to_matrix().values() != y.transform().to_matrix().values() {
                return whole(out);
            }
            let inner = t.clone().transform(Some(&x.transform()));
            changed(&x.child(), &y.child(), &inner, out, budget);
        }
        T::OpacityNode => {
            let (Some(x), Some(y)) = (
                a.downcast_ref::<gsk::OpacityNode>(),
                b.downcast_ref::<gsk::OpacityNode>(),
            ) else {
                return whole(out);
            };
            if x.opacity() != y.opacity() {
                return whole(out);
            }
            changed(&x.child(), &y.child(), t, out, budget);
        }
        T::ClipNode => {
            let (Some(x), Some(y)) = (
                a.downcast_ref::<gsk::ClipNode>(),
                b.downcast_ref::<gsk::ClipNode>(),
            ) else {
                return whole(out);
            };
            if x.clip() != y.clip() {
                return whole(out);
            }
            changed(&x.child(), &y.child(), t, out, budget);
        }
        T::RoundedClipNode => {
            let (Some(x), Some(y)) = (
                a.downcast_ref::<gsk::RoundedClipNode>(),
                b.downcast_ref::<gsk::RoundedClipNode>(),
            ) else {
                return whole(out);
            };
            let (p, q) = (x.clip(), y.clip());
            if p.bounds() != q.bounds() || p.corner() != q.corner() {
                return whole(out);
            }
            changed(&x.child(), &y.child(), t, out, budget);
        }
        T::DebugNode => {
            let (Some(x), Some(y)) = (
                a.downcast_ref::<gsk::DebugNode>(),
                b.downcast_ref::<gsk::DebugNode>(),
            ) else {
                return whole(out);
            };
            changed(&x.child(), &y.child(), t, out, budget);
        }
        T::TextureNode => {
            let (Some(x), Some(y)) = (
                a.downcast_ref::<gsk::TextureNode>(),
                b.downcast_ref::<gsk::TextureNode>(),
            ) else {
                return whole(out);
            };
            if x.texture() != y.texture() || a.bounds() != b.bounds() {
                whole(out);
            }
        }
        _ => {
            if a.bounds() != b.bounds() || a.serialize() != b.serialize() {
                whole(out);
            }
        }
    }
}
