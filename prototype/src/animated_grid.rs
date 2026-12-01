//! `AnimatedGrid`: a tile grid that animates its children to their new place whenever
//! the layout changes, and retargets smoothly if it changes again mid-flight.
//!
//! Children are placed on a grid of homogeneous cells (`Placement`: column, row and
//! spans), like `gtk::Grid` with homogeneous rows and columns. The difference is what
//! happens when a placement or the column count changes:
//!
//! - lookahead: `compute_layout` gives every child its final rectangle;
//! - approach: each child has four springs (x, y, width, height) heading for that
//!   rectangle, and is drawn at the springs' current values.
//!
//! Size modes (`SizeMode`), position always comes from the allocation transform:
//! - `Clip`: a child is allocated once at its final size (or the larger of old and new
//!   while it shrinks) and its size animates as a rounded clip. Frames do no layout inside
//!   the child and GTK reuses its cached drawing, but text doesn't re-wrap mid-animation.
//! - `ReflowWidth` (default): the child gets its in-between *width*, so text re-wraps while
//!   it animates; height stays on the clip. Wrapping only depends on width, so height-only
//!   changes keep the cheap path. The width is stepped: it changes in `REFLOW_STEP` px
//!   steps, rounded up, while the clip shows the exact edge. Text only re-wraps between
//!   words anyway, the extra width is at most the tile padding, and each step costs a
//!   full re-snapshot of the child, so this cuts the cost to a few re-snapshots per
//!   animation. Every child's step grid is offset differently, so they don't all
//!   re-snapshot in the same frame.
//! - `ReflowAll`: in-between width and height every frame, like resizing for real.
//!
//! Profiling showed the cost of reflowing is mostly painting, not layout: a child whose
//! size changes is re-snapshotted completely, while a child that only moves or is clipped
//! keeps its cached render nodes.

use std::cell::{Cell, RefCell};
use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::spring::{Spring, SpringParams};

pub const SPACING: i32 = 12;
pub const PADDING: i32 = 12;
pub const ROW_HEIGHT: i32 = 150;
/// Width step for `SizeMode::ReflowWidth`; matches the tiles' padding, so the part of a
/// child cut off by the clip is padding, not content.
const REFLOW_STEP: f64 = 12.0;

/// Corner radius of the clip while a tile animates; matches libadwaita's `.card`.
const CLIP_RADIUS: f32 = 12.0;

/// How a child's size is drawn while it animates (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SizeMode {
    Clip,
    #[default]
    ReflowWidth,
    ReflowAll,
}

/// Where a child sits on the grid, in cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    pub column: u32,
    pub row: u32,
    pub columns: u32,
    pub rows: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Final rectangle of a placement on a grid `width` pixels wide. Shared with the
/// libadwaita variant of the demo so both put tiles in exactly the same spots.
pub fn cell_rect(p: Placement, columns: u32, width: f64) -> Rect {
    let cols = columns.max(1) as f64;
    let (pad, gap, row_h) = (PADDING as f64, SPACING as f64, ROW_HEIGHT as f64);
    let cell_w = ((width - 2.0 * pad - gap * (cols - 1.0)) / cols).floor().max(1.0);
    Rect {
        x: pad + p.column as f64 * (cell_w + gap),
        y: pad + p.row as f64 * (row_h + gap),
        w: p.columns as f64 * cell_w + (p.columns as f64 - 1.0) * gap,
        h: p.rows as f64 * row_h + (p.rows as f64 - 1.0) * gap,
    }
}

/// Total height of a grid whose lowest tile ends at `rows`.
pub fn grid_height(rows: u32) -> i32 {
    let rows = rows as i32;
    rows * ROW_HEIGHT + SPACING * (rows - 1).max(0) + 2 * PADDING
}

struct Item {
    widget: gtk::Widget,
    placement: Placement,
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
    placed: bool,
    /// While dragged: drawn at this position, on top, instead of its grid slot.
    pinned: Option<(f64, f64)>,
}

impl Item {
    fn new(widget: gtk::Widget, placement: Placement) -> Self {
        Self {
            widget,
            placement,
            x: Spring::at_rest(0.0),
            y: Spring::at_rest(0.0),
            w: Spring::at_rest(0.0),
            h: Spring::at_rest(0.0),
            alloc_w: 0.0,
            alloc_h: 0.0,
            current: Rect::default(),
            settled: true,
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

    pub struct AnimatedGrid {
        pub(super) items: RefCell<Vec<Item>>,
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

    impl Default for AnimatedGrid {
        fn default() -> Self {
            Self {
                items: RefCell::default(),
                columns: Cell::new(3),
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
    impl ObjectSubclass for AnimatedGrid {
        const NAME: &'static str = "ProtoAnimatedGrid";
        type Type = super::AnimatedGrid;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for AnimatedGrid {
        fn dispose(&self) {
            if let Some(id) = self.tick.take() {
                id.remove();
            }
            for item in self.items.borrow_mut().drain(..) {
                item.widget.unparent();
            }
        }
    }

    impl WidgetImpl for AnimatedGrid {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let items = self.items.borrow();
            let cols = self.columns.get() as i32;
            let size = match orientation {
                gtk::Orientation::Horizontal => {
                    // Widest cell any child needs, times the column count.
                    let (mut min, mut nat) = (0, 0);
                    for item in items.iter() {
                        let (m, n, _, _) = item.widget.measure(gtk::Orientation::Horizontal, -1);
                        let span = item.placement.columns as i32;
                        let gaps = SPACING * (span - 1);
                        min = min.max((m - gaps + span - 1) / span);
                        nat = nat.max((n - gaps + span - 1) / span);
                    }
                    let extra = SPACING * (cols - 1) + 2 * PADDING;
                    (min * cols + extra, nat * cols + extra)
                }
                _ => {
                    let h = grid_height(items.iter().map(|i| i.placement.row + i.placement.rows).max().unwrap_or(0));
                    (h, h)
                }
            };
            (size.0, size.1, -1, -1)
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

    impl AnimatedGrid {
        fn snapshot_children(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            // Tiles at rest first, then moving ones, then the dragged one on top.
            let items = self.items.borrow();
            let layer = |i: &Item| if i.pinned.is_some() { 2 } else if i.settled { 0 } else { 1 };
            for item in (0..3).flat_map(|l| items.iter().filter(move |i| layer(i) == l)) {
                if item.settled {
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
    }

    impl AnimatedGrid {
        /// Lookahead: the final rectangle of every child for `width`.
        fn compute_layout(&self, width: f64) -> Vec<Rect> {
            let columns = self.columns.get();
            self.items.borrow().iter().map(|i| cell_rect(i.placement, columns, width)).collect()
        }

        /// Approach: retarget springs that got a new target, then place every child.
        fn layout_and_place(&self, width: i32) {
            let p = self.params.get();
            let now = self.now.get();
            let width_changed = self.last_width.replace(width) != width;
            let animations_enabled = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
            let animate = animations_enabled && !width_changed;
            let size_mode = self.size_mode.get();

            let targets = self.compute_layout(width as f64);
            let mut any_moving = false;
            let mut items = self.items.borrow_mut();

            for (index, (item, slot)) in items.iter_mut().zip(targets).enumerate() {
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
                    _ if item.settled => (item.alloc_w.ceil(), item.alloc_h.ceil()),
                    SizeMode::Clip => (item.alloc_w.ceil(), item.alloc_h.ceil()),
                    // Real in-between width (never below what the child can take); the
                    // height only grows if the narrower text needs more lines.
                    SizeMode::ReflowWidth => {
                        let min_w = item.widget.measure(gtk::Orientation::Horizontal, -1).0 as f64;
                        let offset = (index * 5) as f64 % REFLOW_STEP;
                        let stepped = ((cur.w - offset) / REFLOW_STEP).ceil() * REFLOW_STEP + offset;
                        let aw = stepped.max(cur.w).max(min_w).ceil();
                        let min_h = item.widget.measure(gtk::Orientation::Vertical, aw as i32).0 as f64;
                        (aw, item.alloc_h.max(min_h).ceil())
                    }
                    SizeMode::ReflowAll => {
                        let min_w = item.widget.measure(gtk::Orientation::Horizontal, -1).0 as f64;
                        let aw = cur.w.max(min_w).round();
                        let min_h = item.widget.measure(gtk::Orientation::Vertical, aw as i32).0 as f64;
                        (aw, cur.h.max(min_h).round())
                    }
                };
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
            let id = self.obj().add_tick_callback(|grid, clock| grid.imp().on_tick(clock));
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
    pub struct AnimatedGrid(ObjectSubclass<imp::AnimatedGrid>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for AnimatedGrid {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl AnimatedGrid {
    pub fn append(&self, widget: &impl IsA<gtk::Widget>, placement: Placement) {
        widget.set_parent(self);
        self.imp().items.borrow_mut().push(Item::new(widget.clone().upcast(), placement));
        self.queue_resize();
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

    /// Set the column count and every child's placement in one go; the children
    /// animate from where they are to where they now belong.
    pub fn set_layout<'a>(&self, columns: u32, placements: impl IntoIterator<Item = (&'a gtk::Widget, Placement)>) {
        self.imp().columns.set(columns.max(1));
        let mut items = self.imp().items.borrow_mut();
        for (widget, placement) in placements {
            if let Some(item) = items.iter_mut().find(|i| &i.widget == widget) {
                item.placement = placement;
            }
        }
        drop(items);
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
