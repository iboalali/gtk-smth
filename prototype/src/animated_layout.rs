//! `AnimatedLayout`: a container that animates its children to wherever its layout puts
//! them, and retargets smoothly if the layout changes again mid-flight.
//!
//! The container owns its layout like any GTK container: a layout kind (Grid, List,
//! Masonry, Featured; see `layouts.rs`), a column count, and per child a `ChildLayout`
//! (span, featured). The child order *is* the layout order, and the GTK sibling order is
//! kept equal to it, so keyboard focus follows what's on screen. Hidden children take no
//! space, and the layout mirrors for right-to-left text direction. Moving, inserting or
//! re-spanning a child animates everything that changes place. This follows the
//! "lookahead + approach" model from Jetpack Compose:
//!
//! - lookahead: the layout function gives every child its final rectangle;
//! - approach: each child has four springs (x, y, width, height) heading for that
//!   rectangle, and is drawn at the springs' current values.
//!
//! Size modes (`SizeMode`), position always comes from the allocation transform:
//! - `Clip`: a child is allocated once at its final size (or the larger of old and new
//!   while it shrinks) and its size animates as a rounded clip. Frames do no layout inside
//!   the child and GTK reuses its cached drawing, but text doesn't re-wrap mid-animation.
//! - `ReflowWidth`: the child gets its in-between *width*, so text re-wraps while
//!   it animates; height stays on the clip. Wrapping only depends on width, so height-only
//!   changes keep the cheap path. The width is stepped: it changes in `REFLOW_STEP` px
//!   steps, rounded up, while the clip shows the exact edge. The extra width is at most
//!   the tile padding, and every child's step grid is offset differently, so they don't all
//!   re-snapshot in the same frame.
//! - `ReflowAll` (default): exact in-between width and height every frame, like Compose.
//!   The only mode without a jump when a child settles: `ReflowWidth` and `Clip` lay the
//!   child out bigger than what's visible (up to a width step wider, or at the old height
//!   while shrinking), so right- and bottom-aligned content sits under the clip and snaps
//!   into place on the settle frame.
//!
//! Only a child allocated bigger than it is drawn goes through the clip. A clip also cuts
//! off what the child draws outside its bounds, like the `.card` shadow, which would then
//! pop in on the settle frame. In `ReflowAll` a child is allocated at its drawn size, so it
//! is drawn unclipped, shadow included (except while a new child is still smaller than its
//! minimum size).
//!
//! Profiling showed the cost of reflowing is painting, not layout: a child whose size
//! changes is re-snapshotted completely, while a child that only moves or is clipped
//! keeps its cached render nodes. With `gtk::Label` most of that is Pango re-shaping the
//! text at every new width; see `FastLabel`.

use std::cell::{Cell, RefCell};

use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::layouts::{self, LayoutKind};
use crate::spring::{Spring, SpringParams};

/// Per-child layout data: span in grid cells, and whether the child is featured.
pub type ChildLayout = layouts::Item;

/// Width step for `SizeMode::ReflowWidth`; matches the tiles' padding, so the part of a
/// child cut off by the clip is padding, not content.
const REFLOW_STEP: f64 = 12.0;

/// Corner radius of the clip while a child animates; matches libadwaita's `.card`.
const CLIP_RADIUS: f32 = 12.0;

/// How a child's size is drawn while it animates (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SizeMode {
    Clip,
    ReflowWidth,
    #[default]
    ReflowAll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

struct Item {
    widget: gtk::Widget,
    layout: ChildLayout,
    x: Spring,
    y: Spring,
    w: Spring,
    h: Spring,
    /// Allocation size used in transform + clip mode.
    alloc_w: f64,
    alloc_h: f64,
    /// Where the child is drawn right now (parent coordinates).
    current: Rect,
    settled: bool,
    /// Allocated bigger than `current` (cheaper size modes, or a child's minimum size),
    /// so it is drawn through a clip. A clip also cuts off the child's shadow, so it is
    /// only used when needed.
    clipped: bool,
    placed: bool,
    /// While dragged: drawn at this position, on top, instead of its slot.
    pinned: Option<(f64, f64)>,
}

impl Item {
    fn new(widget: gtk::Widget, layout: ChildLayout) -> Self {
        Self {
            widget,
            layout,
            x: Spring::at_rest(0.0),
            y: Spring::at_rest(0.0),
            w: Spring::at_rest(0.0),
            h: Spring::at_rest(0.0),
            alloc_w: 0.0,
            alloc_h: 0.0,
            current: Rect::default(),
            settled: true,
            clipped: false,
            placed: false,
            pinned: None,
        }
    }

    fn springs_mut(&mut self) -> [&mut Spring; 4] {
        [&mut self.x, &mut self.y, &mut self.w, &mut self.h]
    }

    fn rect_at(&self, now: f64) -> Rect {
        Rect { x: self.x.value(now), y: self.y.value(now), w: self.w.value(now), h: self.h.value(now) }
    }

    fn target(&self) -> Rect {
        Rect { x: self.x.target(), y: self.y.target(), w: self.w.target(), h: self.h.target() }
    }

    fn snap_to(&mut self, t: Rect) {
        self.x = Spring::at_rest(t.x);
        self.y = Spring::at_rest(t.y);
        self.w = Spring::at_rest(t.w);
        self.h = Spring::at_rest(t.h);
        self.alloc_w = t.w;
        self.alloc_h = t.h;
    }
}

mod imp {
    use super::*;

    pub struct AnimatedLayout {
        pub(super) items: RefCell<Vec<Item>>,
        pub(super) kind: Cell<LayoutKind>,
        pub(super) columns: Cell<u32>,
        pub(super) size_mode: Cell<SizeMode>,
        pub(super) time_scale: Cell<f64>,
        /// Spring used for retargets from now on (in-flight springs keep their own).
        pub(super) params: Cell<SpringParams>,
        /// Animation clock in seconds. Advances only while something moves.
        pub(super) now: Cell<f64>,
        pub(super) last_frame_time: Cell<Option<i64>>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) moving: Cell<bool>,
        pub(super) last_width: Cell<i32>,
        /// Time spent building child render nodes (snapshot) while animating, and frames.
        pub(super) snapshot_us: Cell<(u64, u64)>,
    }

    impl Default for AnimatedLayout {
        fn default() -> Self {
            Self {
                items: RefCell::default(),
                kind: Cell::new(LayoutKind::default()),
                columns: Cell::new(4),
                size_mode: Cell::new(SizeMode::default()),
                time_scale: Cell::new(1.0),
                params: Cell::new(SpringParams::new(0.75, 1.0, 300.0)),
                now: Cell::new(0.0),
                last_frame_time: Cell::new(None),
                tick: RefCell::default(),
                moving: Cell::new(false),
                last_width: Cell::new(-1),
                snapshot_us: Cell::new((0, 0)),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AnimatedLayout {
        const NAME: &'static str = "ProtoAnimatedLayout";
        type Type = super::AnimatedLayout;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for AnimatedLayout {
        fn dispose(&self) {
            if let Some(id) = self.tick.take() {
                id.remove();
            }
            for item in self.items.borrow_mut().drain(..) {
                item.widget.unparent();
            }
        }
    }

    impl WidgetImpl for AnimatedLayout {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => {
                    // The widest child, plus some margin; the layout decides the rest.
                    // One column of the widest child, plus padding.
                    let min = self
                        .items
                        .borrow()
                        .iter()
                        .filter(|i| i.widget.should_layout())
                        .map(|i| i.widget.measure(gtk::Orientation::Horizontal, -1).0)
                        .max()
                        .unwrap_or(0);
                    let pad = (2.0 * layouts::PADDING) as i32;
                    (min + pad, min + pad, -1, -1)
                }
                _ => {
                    let width = if for_size < 0 { self.last_width.get().max(400) } else { for_size };
                    let h = self.compute_layout(width as f64).1.ceil() as i32;
                    (h, h, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            self.layout_and_place(width);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let started = std::time::Instant::now();
            self.snapshot_children(snapshot);
            if self.moving.get() {
                let (us, n) = self.snapshot_us.get();
                self.snapshot_us.set((us + started.elapsed().as_micros() as u64, n + 1));
            }
        }
    }

    impl AnimatedLayout {
        fn snapshot_children(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            // Children at rest first, then moving ones, then the dragged one on top.
            let items = self.items.borrow();
            let layer = |i: &Item| if i.pinned.is_some() { 2 } else if i.settled { 0 } else { 1 };
            let visible = |i: &&Item| i.widget.should_layout();
            for item in (0..3).flat_map(|l| items.iter().filter(visible).filter(move |i| layer(i) == l)) {
                if item.settled || !item.clipped {
                    obj.snapshot_child(&item.widget, snapshot);
                    continue;
                }
                let r = item.current;
                let bounds = graphene::Rect::new(r.x as f32, r.y as f32, r.w.max(0.0) as f32, r.h.max(0.0) as f32);
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, CLIP_RADIUS));
                obj.snapshot_child(&item.widget, snapshot);
                snapshot.pop();
            }
        }

        /// Lookahead: the final rectangle of every child for `width` (in child order;
        /// `None` for hidden children) and the total height.
        pub(super) fn compute_layout(&self, width: f64) -> (Vec<Option<Rect>>, f64) {
            let items = self.items.borrow();
            let shown: Vec<usize> = (0..items.len()).filter(|&n| items[n].widget.should_layout()).collect();
            let infos: Vec<ChildLayout> = shown.iter().map(|&n| items[n].layout).collect();
            let natural = |k: usize, w: f64| items[shown[k]].widget.measure(gtk::Orientation::Vertical, w as i32).1 as f64;
            let (rects, height) = layouts::compute(self.kind.get(), &infos, self.columns.get(), width, &natural);
            let rtl = self.obj().direction() == gtk::TextDirection::Rtl;
            let mut result = vec![None; items.len()];
            for (n, r) in shown.into_iter().zip(rects) {
                result[n] = Some(if rtl { Rect { x: width - r.x - r.w, ..r } } else { r });
            }
            (result, height)
        }

        /// Approach: retarget springs that got a new target, then place every child.
        fn layout_and_place(&self, width: i32) {
            let p = self.params.get();
            let now = self.now.get();
            let width_changed = self.last_width.replace(width) != width;
            let animations_enabled = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
            let animate = animations_enabled && !width_changed;
            let size_mode = self.size_mode.get();

            let targets = self.compute_layout(width as f64).0;
            let mut any_moving = false;
            let mut items = self.items.borrow_mut();

            for (index, (item, slot)) in items.iter_mut().zip(targets).enumerate() {
                let Some(slot) = slot else {
                    // Hidden: takes no space. Shown again later, it grows in like a new child.
                    item.placed = false;
                    continue;
                };
                // A dragged child sits where the pointer put it, not in its slot. When it is
                // let go, the next layout retargets it from there to its slot.
                let t = match item.pinned {
                    Some((px, py)) => {
                        item.x = Spring::at_rest(px);
                        item.y = Spring::at_rest(py);
                        Rect { x: px, y: py, ..slot }
                    }
                    None => slot,
                };
                if !item.placed {
                    item.placed = true;
                    item.snap_to(t);
                    if animate {
                        // New child: grow from zero height at its final spot.
                        item.h = Spring::at_rest(0.0);
                        item.h.retarget(p, now, t.h);
                    }
                } else if !animate {
                    item.snap_to(t);
                } else if item.target() != t {
                    let before = item.rect_at(now);
                    let [x, y, w, h] = item.springs_mut();
                    x.retarget(p, now, t.x);
                    y.retarget(p, now, t.y);
                    w.retarget(p, now, t.w);
                    h.retarget(p, now, t.h);
                    // Shrinking: keep the larger size allocated and let the clip shrink.
                    item.alloc_w = before.w.max(t.w);
                    item.alloc_h = before.h.max(t.h);
                }

                item.settled = item.springs_mut().iter().all(|s| s.is_settled(now));
                if item.settled {
                    item.springs_mut().into_iter().for_each(|s| s.snap());
                    item.alloc_w = t.w;
                    item.alloc_h = t.h;
                } else {
                    any_moving = true;
                }
                let cur = item.rect_at(now);
                item.current = cur;

                let (aw, ah) = match size_mode {
                    _ if item.settled => (item.alloc_w, item.alloc_h),
                    SizeMode::Clip => (item.alloc_w, item.alloc_h),
                    // Real in-between width in steps; the height stays on the clip.
                    SizeMode::ReflowWidth => {
                        let offset = (index * 5) as f64 % REFLOW_STEP;
                        let stepped = ((cur.w - offset) / REFLOW_STEP).ceil() * REFLOW_STEP + offset;
                        (stepped.max(cur.w), item.alloc_h)
                    }
                    SizeMode::ReflowAll => (cur.w, cur.h),
                };
                // Never below what the child can take (layouts may ask for less).
                let min_w = item.widget.measure(gtk::Orientation::Horizontal, -1).0 as f64;
                let aw = aw.max(min_w).ceil();
                let min_h = item.widget.measure(gtk::Orientation::Vertical, aw as i32).0 as f64;
                let ah = ah.max(min_h).ceil();
                // Allocations are whole pixels; less than one pixel over is not worth a clip.
                item.clipped = aw - cur.w >= 1.0 || ah - cur.h >= 1.0;
                let transform = gsk::Transform::new().translate(&graphene::Point::new(cur.x as f32, cur.y as f32));
                item.widget.allocate(aw as i32, ah as i32, -1, Some(transform));
            }
            drop(items);

            self.moving.set(any_moving);
            if any_moving {
                self.ensure_tick();
            }
        }

        fn ensure_tick(&self) {
            if self.tick.borrow().is_some() {
                return;
            }
            self.last_frame_time.set(None);
            let id = self.obj().add_tick_callback(|layout, clock| layout.imp().on_tick(clock));
            self.tick.replace(Some(id));
        }

        fn on_tick(&self, clock: &gdk::FrameClock) -> glib::ControlFlow {
            if !self.moving.get() {
                self.tick.take();
                self.last_frame_time.set(None);
                return glib::ControlFlow::Break;
            }
            let frame_time = clock.frame_time();
            if let Some(last) = self.last_frame_time.get() {
                let dt_us = (frame_time - last).max(0);
                self.now.set(self.now.get() + dt_us as f64 / 1e6 * self.time_scale.get());
            }
            self.last_frame_time.set(Some(frame_time));

            // Only our own children move; our size is already final.
            self.obj().queue_allocate();
            glib::ControlFlow::Continue
        }
    }
}

glib::wrapper! {
    pub struct AnimatedLayout(ObjectSubclass<imp::AnimatedLayout>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for AnimatedLayout {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl AnimatedLayout {
    pub fn append(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout) {
        let last = self.imp().items.borrow().last().map(|i| i.widget.clone());
        self.insert_after(widget, layout, last.as_ref());
    }

    /// Insert `widget` after `sibling` (`None`: at the start).
    pub fn insert_after(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout, sibling: Option<&gtk::Widget>) {
        let widget = widget.as_ref();
        widget.insert_after(self, sibling);
        let mut items = self.imp().items.borrow_mut();
        let at = sibling.and_then(|s| items.iter().position(|i| &i.widget == s)).map_or(0, |n| n + 1);
        items.insert(at, Item::new(widget.clone(), layout));
        drop(items);
        self.queue_resize();
    }

    /// Move `widget` after `sibling` (`None`: to the start); it animates to its new place.
    pub fn move_after(&self, widget: &impl IsA<gtk::Widget>, sibling: Option<&gtk::Widget>) {
        let widget = widget.as_ref();
        let mut items = self.imp().items.borrow_mut();
        let Some(from) = items.iter().position(|i| &i.widget == widget) else { return };
        let item = items.remove(from);
        let at = sibling.and_then(|s| items.iter().position(|i| &i.widget == s)).map_or(0, |n| n + 1);
        items.insert(at, item);
        drop(items);
        // Keep GTK's sibling order (focus order) equal to the layout order.
        widget.insert_after(self, sibling);
        self.queue_resize();
    }

    /// Put the children in this order (all must be children already).
    pub fn set_order<'a>(&self, order: impl IntoIterator<Item = &'a gtk::Widget>) {
        let mut previous: Option<gtk::Widget> = None;
        for widget in order {
            let current = self.imp().items.borrow().iter().position(|i| &i.widget == widget);
            let wanted = previous.as_ref().and_then(|p| self.imp().items.borrow().iter().position(|i| &i.widget == p)).map_or(0, |n| n + 1);
            if current.is_some() && current != Some(wanted) {
                self.move_after(widget, previous.as_ref());
            }
            previous = Some(widget.clone());
        }
    }

    pub fn set_child_layout(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout) {
        let widget = widget.as_ref();
        if let Some(item) = self.imp().items.borrow_mut().iter_mut().find(|i| &i.widget == widget) {
            if item.layout == layout {
                return;
            }
            item.layout = layout;
        }
        self.queue_resize();
    }

    pub fn set_layout_kind(&self, kind: LayoutKind) {
        if self.imp().kind.replace(kind) != kind {
            self.queue_resize();
        }
    }

    pub fn layout_kind(&self) -> LayoutKind {
        self.imp().kind.get()
    }

    pub fn set_columns(&self, columns: u32) {
        if self.imp().columns.replace(columns.max(1)) != columns.max(1) {
            self.queue_resize();
        }
    }

    pub fn columns(&self) -> u32 {
        self.imp().columns.get()
    }

    /// Children in layout order.
    pub fn layout_children(&self) -> Vec<gtk::Widget> {
        self.imp().items.borrow().iter().map(|i| i.widget.clone()).collect()
    }

    /// The child whose final slot (not where it's drawn now) contains the point.
    pub fn child_at_slot(&self, x: f64, y: f64) -> Option<gtk::Widget> {
        let (rects, _) = self.imp().compute_layout(self.width() as f64);
        let items = self.imp().items.borrow();
        items.iter().zip(rects).find(|(_, r)| r.is_some_and(|r| r.contains(x, y))).map(|(i, _)| i.widget.clone())
    }

    pub fn remove(&self, widget: &impl IsA<gtk::Widget>) {
        let widget = widget.as_ref();
        let mut items = self.imp().items.borrow_mut();
        if let Some(index) = items.iter().position(|i| &i.widget == widget) {
            items.remove(index);
            drop(items);
            widget.unparent();
            self.queue_resize();
        }
    }

    /// Something the layout depends on changed (e.g. a child's natural height):
    /// animate every child to its new rectangle.
    pub fn relayout(&self) {
        self.queue_resize();
    }

    /// Spring for retargets from now on; springs already running keep theirs.
    pub fn set_spring(&self, params: SpringParams) {
        self.imp().params.set(params);
    }

    /// Pin a child at a position (drag), or `None` to let it settle into its slot.
    pub fn set_pinned(&self, widget: &impl IsA<gtk::Widget>, position: Option<(f64, f64)>) {
        let widget = widget.as_ref();
        if let Some(item) = self.imp().items.borrow_mut().iter_mut().find(|i| &i.widget == widget) {
            item.pinned = position;
        }
        self.queue_allocate();
    }

    /// Where a child is drawn right now.
    pub fn position_of(&self, widget: &impl IsA<gtk::Widget>) -> Option<(f64, f64)> {
        let widget = widget.as_ref();
        self.imp().items.borrow().iter().find(|i| &i.widget == widget).map(|i| (i.current.x, i.current.y))
    }

    pub fn set_size_mode(&self, mode: SizeMode) {
        self.imp().size_mode.set(mode);
        self.queue_allocate();
    }

    pub fn set_time_scale(&self, scale: f64) {
        self.imp().time_scale.set(scale);
    }

    /// Average time (ms) per animated frame spent snapshotting the children.
    pub fn avg_snapshot_ms(&self) -> f64 {
        let (us, n) = self.imp().snapshot_us.get();
        if n == 0 { 0.0 } else { us as f64 / n as f64 / 1000.0 }
    }

    pub fn is_animating(&self) -> bool {
        self.imp().moving.get()
    }
}
