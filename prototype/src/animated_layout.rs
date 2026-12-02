//! `AnimatedLayout`: a container that animates its children to wherever its layout puts
//! them, and retargets smoothly if the layout changes again mid-flight.
//!
//! The container owns its layout like any GTK container: a layout kind (Grid, List,
//! Masonry, Featured; see `layouts.rs`), a column count, and per child a span and a
//! featured flag. All of them are GObject properties (`layout-kind`, `columns`, and
//! `column-span`, `row-span`, `featured` on each `AnimatedLayoutItem`), so they work from
//! `.ui` files, with property bindings and relm4's `#[watch]`. Every child sits in an
//! `AnimatedLayoutItem`, like `GtkFlowBox` wraps its children in `GtkFlowBoxChild`.
//!
//! The child order *is* the layout order, and the GTK sibling order is kept equal to it,
//! so keyboard focus follows what's on screen. Hidden children take no space, and the
//! layout mirrors for right-to-left text direction. Moving, inserting, removing or
//! re-spanning a child animates everything that changes place. This follows the
//! "lookahead + approach" model from Jetpack Compose:
//!
//! - lookahead: the layout function gives every child its final rectangle;
//! - approach: each child has four springs (x, y, width, height) heading for that
//!   rectangle, and is drawn at the springs' current values.
//!
//! Size: the container measures like a stock container (height-for-width). Its minimum
//! width gives every child at least its minimum width in its cell, its natural width
//! every child its natural width, and its height at a width is the height of the layout
//! there; rows grow so that no child gets less than its minimum height. So it works in a
//! `GtkScrolledWindow` as well as directly in a box, a window or a pane.
//!
//! Removal: a removed child is unparented right away, like in any stock container (the app
//! can put it somewhere else at once), but the container keeps drawing a still image of
//! it (a "ghost", from `GtkWidgetPaintable`) that shrinks and fades away where it was,
//! while the others close the gap. If the same widget is added back before it is gone, it
//! continues from where the ghost is, with the ghost's speed.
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
//! Accessibility and keyboard: the container has the `list` role and its items
//! `list-item`, with their position in the set. Alt+Shift+arrow keys (and Alt+Shift+Home
//! / End) move the focused item; the move goes through the `reorder` signal, so an app that
//! keeps its own order (a model, a relm4 factory) can do it there, and is announced to
//! screen readers. When focus moves to an item, or the focused item moves, the nearest
//! scrollable ancestor scrolls the item's final place into view.
//!
//! Selection, like `GtkFlowBox` (the same rules, ported from GTK 4.22's `gtkflowbox.c`):
//! `selection-mode` (none, single, browse, multiple; default single) and
//! `activate-on-single-click` (default true). A click selects (Ctrl toggles, Shift extends
//! from the last selected child in child order); with single-click activation off a double
//! click emits `child-activated`. Keyboard: arrows, Home/End and Page Up/Down move the
//! cursor and select (Shift extends, Ctrl moves without selecting), Ctrl+Space toggles,
//! Enter/Space activate, Ctrl+A / Shift+Ctrl+A select and unselect all. In multiple mode a
//! drag from anywhere that nothing else claims draws a rubber band (the stock `rubberband`
//! CSS node); it selects every child it touches when let go (Shift adds, Ctrl toggles,
//! Escape cancels) and scrolls the view when dragged past its edge. Unlike
//! `GtkFlowBox`, whose band selects a range in child order, it selects by area, like
//! `GtkGridView`: in Masonry and Featured the child order doesn't follow the rows. Selected
//! items get `:selected` and the accessible `selected` state; the container is
//! `multiselectable` in multiple mode. Selection belongs to the items, so it survives
//! moves, reorders and animations; a removed child leaves the selection.
//!
//! List models: `bind_model` fills the container from a `GListModel` like
//! `GtkFlowBox::bind_model` and follows `items-changed`. A model item that is removed and
//! added again in one `items-changed`, or in the same main loop turn (`GListStore` has no
//! move, so apps remove and insert), keeps its widget: it moves to its new place instead
//! of fading out and in, and keeps its selection and focus. Keyboard reordering goes
//! through `reorder` as usual; with a bound `GListStore` and no handler that takes it, the
//! container moves the item in the store.
//!
//! The rest of `GtkFlowBox` (ported from GTK 4.22): a filter function
//! (`set_filter_func`, `invalidate_filter`; filtered-out children fade and shrink away,
//! let back in they grow, and they keep their selection but leave keyboard navigation,
//! the rubber band and the accessibility tree), a sort function (`set_sort_func`,
//! `invalidate_sort`; children move to their sorted places, and while it is set moves and
//! reorders are refused), `homogeneous`, `min-children-per-line` /
//! `max-children-per-line` (with `columns` 0: as many as fit, `GtkFlowBox`'s line length)
//! and `row-spacing` / `column-spacing` (changes animate). With a bound model, filter and
//! sort functions are ignored with a warning, as in `GtkFlowBox`: filter and sort the
//! model, and the container animates its changes. The padding around the children is CSS
//! (`animatedlayout { padding: 12px; }` at the lowest priority, so themes override it).
//!
//! Drag to reorder (`reorderable`, off by default): a drag on a child lifts it (style
//! class `dragging`), it follows the pointer, and the child it hovers over makes room;
//! each change goes through `reorder` like keyboard reordering, so a handler, a bound
//! `GListStore` (also behind `GtkFilterListModel` / `GtkSortListModel` without a sorter) or
//! the container itself moves it. Past the view's edge it scrolls, it mirrors for right to
//! left, Escape puts the child back, and a drag from a gap still draws the rubber band. On
//! a touchscreen the scrolled window's long press starts it (a plain swipe scrolls).
//!
//! Profiling showed the cost of reflowing is painting, not layout: a child whose size
//! changes is re-snapshotted completely, while a child that only moves or is clipped
//! keeps its cached render nodes. With `gtk::Label` most of that is Pango re-shaping the
//! text at every new width; see `FastLabel`.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;

use gtk::{gdk, gio, glib, graphene, gsk, prelude::*, subclass::prelude::*};

pub use crate::animated_layout_item::AnimatedLayoutItem;
use crate::layouts::{self, Columns, LayoutKind};
use crate::spring::{Spring, SpringParams};

/// Per-child layout data: span in grid cells, and whether the child is featured.
pub type ChildLayout = layouts::Item;

/// Width step for `SizeMode::ReflowWidth`; matches the tiles' padding, so the part of a
/// child cut off by the clip is padding, not content.
const REFLOW_STEP: f64 = 12.0;

/// Corner radius of the clip while a child animates; matches libadwaita's `.card`.
const CLIP_RADIUS: f32 = 12.0;

/// A child's visibility in percent: drawn at this opacity, and scaled between
/// `EXIT_SCALE` (at 0) and 1 (at `SHOWN`). Percent, so the springs' settle threshold
/// (0.1) is fine-grained enough.
const SHOWN: f64 = 100.0;
const EXIT_SCALE: f64 = 0.8;

/// Keyboard reordering, also announced as each item's key shortcuts.
const REORDER_SHORTCUTS: &str =
    "Alt+Shift+ArrowLeft Alt+Shift+ArrowRight Alt+Shift+ArrowUp Alt+Shift+ArrowDown Alt+Shift+Home Alt+Shift+End";

/// How a child's size is drawn while it animates (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, glib::Enum)]
#[enum_type(name = "ProtoAnimatedLayoutSizeMode")]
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

/// Keyboard reordering directions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Move {
    Left,
    Right,
    Up,
    Down,
    Start,
    End,
}

/// Where the item in `rects[from]` goes for a keyboard move (an index into `rects`, which
/// has `None` for hidden children), or `None` if it can't move that way. Left and right
/// step through the order (mirrored for right-to-left); up and down go to the nearest
/// child above or below, preferring one that overlaps horizontally.
fn reorder_target(rects: &[Option<Rect>], from: usize, direction: Move, rtl: bool) -> Option<usize> {
    let shown: Vec<usize> = (0..rects.len()).filter(|&n| rects[n].is_some()).collect();
    let k = shown.iter().position(|&n| n == from)?;
    let back = |d| matches!((d, rtl), (Move::Left, false) | (Move::Right, true));
    let to = match direction {
        Move::Start => shown[0],
        Move::End => *shown.last()?,
        Move::Left | Move::Right if back(direction) => shown[k.checked_sub(1)?],
        Move::Left | Move::Right => *shown.get(k + 1)?,
        Move::Up | Move::Down => {
            let cur = rects[from]?;
            let overlap = |r: &Rect| r.x < cur.x + cur.w && cur.x < r.x + r.w;
            let center_dx = |r: &Rect| ((r.x + r.w / 2.0) - (cur.x + cur.w / 2.0)).abs();
            shown
                .iter()
                .filter(|&&n| n != from)
                .filter_map(|&n| {
                    let r = rects[n]?;
                    let gap = if direction == Move::Up { cur.y - (r.y + r.h) } else { r.y - (cur.y + cur.h) };
                    (gap > -0.5).then_some((n, (!overlap(&r), gap.round() as i64, center_dx(&r).round() as i64)))
                })
                .min_by_key(|(_, key)| *key)?
                .0
        }
    };
    (to != from).then_some(to)
}

/// Where the keyboard cursor goes from `rects[from]` (an index into `rects`, `None` for
/// hidden children) for one `move-cursor` step, or `None` if it can't. Positions step
/// through the order (mirrored for right-to-left), lines go to the nearest child above or
/// below, pages to the furthest child at most `page` above or below (at least one line),
/// buffer ends to the first or last child.
fn cursor_target(rects: &[Option<Rect>], from: usize, step: gtk::MovementStep, count: i32, rtl: bool, page: f64) -> Option<usize> {
    let shown: Vec<usize> = (0..rects.len()).filter(|&n| rects[n].is_some()).collect();
    match step {
        gtk::MovementStep::BufferEnds => return if count < 0 { shown.first().copied() } else { shown.last().copied() },
        gtk::MovementStep::Pages => {
            let cur = rects[from]?;
            let up = count < 0;
            let within = |r: &Rect| if up { r.y < cur.y - 0.5 && r.y >= cur.y - page } else { r.y > cur.y + 0.5 && r.y <= cur.y + page };
            let center_dx = |r: &Rect| ((r.x + r.w / 2.0) - (cur.x + cur.w / 2.0)).abs().round() as i64;
            let far = shown
                .iter()
                .filter_map(|&n| rects[n].filter(within).map(|r| (n, r)))
                .min_by_key(|(_, r)| ((if up { r.y } else { -r.y }).round() as i64, center_dx(r)))
                .map(|(n, _)| n);
            return far.or_else(|| reorder_target(rects, from, if up { Move::Up } else { Move::Down }, rtl));
        }
        _ => {}
    }
    let direction = match (step, count < 0) {
        (gtk::MovementStep::DisplayLines, true) => Move::Up,
        (gtk::MovementStep::DisplayLines, false) => Move::Down,
        // Visual positions are screen directions; `reorder_target` mirrors them.
        (_, true) => Move::Left,
        (_, false) => Move::Right,
    };
    let mut at = from;
    for _ in 0..count.unsigned_abs().max(1) {
        at = reorder_target(rects, at, direction, rtl)?;
    }
    Some(at)
}

/// What a rubber band does to the selection when it is let go, like `GtkFlowBox`: without
/// modifiers it replaces the selection, Shift (`extend`) adds to it, Ctrl (`modify`)
/// toggles the children under it. `selected[n]` is the selection before, `touched[n]`
/// whether the band covers child `n`.
fn rubberband_result(selected: &[bool], touched: &[bool], modify: bool, extend: bool) -> Vec<bool> {
    selected
        .iter()
        .zip(touched)
        .map(|(&was, &hit)| match (hit, modify) {
            (true, true) => !was,
            (true, false) => true,
            (false, _) => was && (modify || extend),
        })
        .collect()
}

/// The children in child order from `a` to `b` (either way round), like
/// `gtk_flow_box_select_all_between`; `None` means the first or last child.
fn range_between(len: usize, a: Option<usize>, b: Option<usize>) -> std::ops::RangeInclusive<usize> {
    let (a, b) = (a.unwrap_or(0), b.unwrap_or(len.saturating_sub(1)));
    a.min(b)..=a.max(b)
}

struct Slot {
    item: AnimatedLayoutItem,
    /// The widget the app added: the item's child if the container wrapped it, or the item.
    widget: gtk::Widget,
    /// The container made the item, so it lets go of the child on removal.
    wrapped: bool,
    x: Spring,
    y: Spring,
    w: Spring,
    h: Spring,
    /// Visibility in percent (see `SHOWN`): below 100 only for a child added back while
    /// its ghost was fading out.
    shown: Spring,
    /// Allocation size used in transform + clip mode.
    alloc_w: f64,
    alloc_h: f64,
    /// Where the child is drawn right now (parent coordinates), and how visible.
    current: Rect,
    current_shown: f64,
    settled: bool,
    /// Allocated bigger than `current` (cheaper size modes, or a child's minimum size),
    /// so it is drawn through a clip. A clip also cuts off the child's shadow, so it is
    /// only used when needed.
    clipped: bool,
    placed: bool,
    /// While dragged: drawn at this position, on top, instead of its slot.
    pinned: Option<(f64, f64)>,
    /// The model item it shows, with a bound model.
    model_item: Option<glib::Object>,
}

impl Slot {
    fn new(item: AnimatedLayoutItem, widget: gtk::Widget, wrapped: bool) -> Self {
        Self {
            item,
            widget,
            wrapped,
            x: Spring::at_rest(0.0),
            y: Spring::at_rest(0.0),
            w: Spring::at_rest(0.0),
            h: Spring::at_rest(0.0),
            shown: Spring::at_rest(SHOWN),
            alloc_w: 0.0,
            alloc_h: 0.0,
            current: Rect::default(),
            current_shown: SHOWN,
            settled: true,
            clipped: false,
            placed: false,
            pinned: None,
            model_item: None,
        }
    }

    fn springs_mut(&mut self) -> [&mut Spring; 5] {
        [&mut self.x, &mut self.y, &mut self.w, &mut self.h, &mut self.shown]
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

    fn matches(&self, widget: &gtk::Widget) -> bool {
        &self.widget == widget || self.item.upcast_ref::<gtk::Widget>() == widget
    }
}

/// A removed child, still drawn while it shrinks and fades away.
struct Ghost {
    /// The widget the app removed, to pick up the motion if it is added back.
    widget: glib::WeakRef<gtk::Widget>,
    image: gdk::Paintable,
    x: Spring,
    y: Spring,
    w: f64,
    h: f64,
    shown: Spring,
    current: Rect,
    current_shown: f64,
}

/// A child taken out by its model in this main loop turn. If the same model item comes
/// back before the turn ends, it is a move: the same item is put back with its selection
/// and focus, and it continues from where it was.
struct Recent {
    model_item: glib::Object,
    item: AnimatedLayoutItem,
    widget: gtk::Widget,
    wrapped: bool,
    selected: bool,
    anchor: bool,
    had_focus: bool,
}

/// Makes the widget for a model item (`bind_model`'s function).
type CreateWidget = Rc<dyn Fn(&glib::Object) -> gtk::Widget>;

/// `set_filter_func`'s and `set_sort_func`'s functions.
type FilterFunc = Rc<dyn Fn(&AnimatedLayoutItem) -> bool>;
type SortFunc = Rc<dyn Fn(&AnimatedLayoutItem, &AnimatedLayoutItem) -> Ordering>;

/// Where an item goes among `others` (in order) by `sort`: after every item it doesn't
/// sort before, like `g_sequence_insert_sorted` (ties keep their order).
fn sorted_position(sort: &dyn Fn(&AnimatedLayoutItem, &AnimatedLayoutItem) -> Ordering, item: &AnimatedLayoutItem, others: &[AnimatedLayoutItem]) -> usize {
    others.partition_point(|other| sort(item, other) != Ordering::Less)
}

/// A bound list model.
struct Binding {
    model: gio::ListModel,
    handler: glib::SignalHandlerId,
    create: CreateWidget,
}

/// A rubber band being dragged (container coordinates).
struct RubberBand {
    widget: gtk::Widget,
    start: (f64, f64),
    pointer: (f64, f64),
    modify: bool,
    extend: bool,
    /// Items under the band.
    touched: Vec<AnimatedLayoutItem>,
    /// Items selected if the band is let go now, marked `:active`.
    preview: Vec<AnimatedLayoutItem>,
}

/// A press on a child of a `reorderable` container, which turns into a drag to reorder
/// past the drag threshold (container coordinates).
struct ReorderDrag {
    item: AnimatedLayoutItem,
    /// Where the item was drawn at the press.
    item_start: (f64, f64),
    pointer_start: (f64, f64),
    pointer: (f64, f64),
    active: bool,
    /// Its index when the drag started, for Escape.
    from: usize,
    /// The child it last took the place of; no swapping back until the pointer leaves it.
    last_swap: Option<AnimatedLayoutItem>,
}

/// Autoscroll while a rubber band or a drag is past the view's edge: pixels per frame
/// (negative: up), and its tick.
#[derive(Default)]
struct Autoscroll {
    speed: f64,
    tick: Option<gtk::TickCallbackId>,
}

impl RubberBand {
    fn rect(&self) -> Rect {
        let (x0, y0) = self.start;
        let (x1, y1) = self.pointer;
        Rect { x: x0.min(x1), y: y0.min(y1), w: (x1 - x0).abs(), h: (y1 - y0).abs() }
    }
}

/// Rubber band autoscroll, like `GtkFlowBox`: past the view's edge it scrolls a tenth of
/// a step per frame (`AUTOSCROLL_FACTOR`), more than `AUTOSCROLL_FAST_DISTANCE` past it
/// twice as fast.
const AUTOSCROLL_FACTOR: f64 = 20.0;
const AUTOSCROLL_FACTOR_FAST: f64 = 10.0;
const AUTOSCROLL_FAST_DISTANCE: f64 = 32.0;

pub(crate) mod rubberband {
    use super::*;

    /// The rubber band's widget: only a CSS node named `rubberband`, like GTK's list
    /// views use (themes style it; libadwaita draws an accent border and tint).
    #[derive(Default)]
    pub(crate) struct Rubberband;

    #[glib::object_subclass]
    impl ObjectSubclass for Rubberband {
        const NAME: &'static str = "ProtoAnimatedLayoutRubberband";
        type Type = super::RubberbandWidget;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("rubberband");
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Rubberband {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_can_target(false);
            self.obj().set_focusable(false);
        }
    }

    impl WidgetImpl for Rubberband {}
}

glib::wrapper! {
    pub(crate) struct RubberbandWidget(ObjectSubclass<rubberband::Rubberband>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// Opacity and scale for a visibility in percent.
fn fade(shown: f64) -> (f64, f64) {
    let p = (shown / SHOWN).clamp(0.0, 1.0);
    (p, EXIT_SCALE + (1.0 - EXIT_SCALE) * p)
}

mod imp {
    use std::sync::OnceLock;

    use glib::subclass::Signal;
    use glib::translate::IntoGlib;

    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::AnimatedLayout)]
    pub struct AnimatedLayout {
        pub(super) slots: RefCell<Vec<Slot>>,
        pub(super) ghosts: RefCell<Vec<Ghost>>,
        /// How children are arranged.
        #[property(get, set = Self::set_layout_kind, explicit_notify, builder(LayoutKind::Grid))]
        pub(super) layout_kind: Cell<LayoutKind>,
        /// Number of columns (Grid, Masonry, Featured). 0: as many as fit, between
        /// `min-children-per-line` and `max-children-per-line` (like `GtkFlowBox`).
        #[property(get, set = Self::set_columns, minimum = 0, maximum = 64, default = 4, explicit_notify)]
        pub(super) columns: Cell<u32>,
        /// With `columns` 0: the fewest columns, like `GtkFlowBox:min-children-per-line`.
        /// Setting it sets `columns` to 0.
        #[property(get, set = Self::set_min_children_per_line, minimum = 0, maximum = 64, default = 0, explicit_notify)]
        pub(super) min_children_per_line: Cell<u32>,
        /// With `columns` 0: the most columns, like `GtkFlowBox:max-children-per-line`.
        /// Setting it sets `columns` to 0.
        #[property(get, set = Self::set_max_children_per_line, minimum = 1, maximum = 64, default = layouts::DEFAULT_MAX_CHILDREN_PER_LINE, explicit_notify)]
        pub(super) max_children_per_line: Cell<u32>,
        /// Every child the same size, like `GtkFlowBox:homogeneous`: List rows, Masonry
        /// and the featured children of Featured. Grid is homogeneous either way (see
        /// `layouts.rs`).
        #[property(get, set = Self::set_homogeneous, default = false, explicit_notify)]
        pub(super) homogeneous: Cell<bool>,
        /// Space between rows, like `GtkFlowBox:row-spacing`. Changes animate.
        #[property(get, set = Self::set_row_spacing, minimum = 0, maximum = 10000, default = 12, explicit_notify)]
        pub(super) row_spacing: Cell<u32>,
        /// Space between columns, like `GtkFlowBox:column-spacing`. Changes animate.
        #[property(get, set = Self::set_column_spacing, minimum = 0, maximum = 10000, default = 12, explicit_notify)]
        pub(super) column_spacing: Cell<u32>,
        /// A child can be dragged to a new place (through `reorder`).
        #[property(get, set = Self::set_reorderable, default = false, explicit_notify)]
        pub(super) reorderable: Cell<bool>,
        /// Spring for children moving while a child is dragged, and for the drop: by
        /// default SwiftUI's `spring(duration: 0.4, bounce: 0.05)`.
        #[property(get, set = Self::set_reorder_spring_damping_ratio, minimum = 0.0, maximum = 100.0, default = 0.95, explicit_notify)]
        pub(super) reorder_spring_damping_ratio: Cell<f64>,
        #[property(get, set = Self::set_reorder_spring_mass, minimum = 0.001, maximum = 10000.0, default = 1.0, explicit_notify)]
        pub(super) reorder_spring_mass: Cell<f64>,
        #[property(get, set = Self::set_reorder_spring_stiffness, minimum = 0.001, maximum = 1e6, default = 246.740_110_027_233_96, explicit_notify)]
        pub(super) reorder_spring_stiffness: Cell<f64>,
        /// How a child's size is drawn while it animates.
        #[property(get, set = Self::set_size_mode, explicit_notify, builder(SizeMode::ReflowAll))]
        pub(super) size_mode: Cell<SizeMode>,
        /// Spring for changes from now on (springs already running keep theirs), as in
        /// `AdwSpringParams`: damping ratio, mass and stiffness.
        #[property(get, set = Self::set_spring_damping_ratio, minimum = 0.0, maximum = 100.0, default = 0.75, explicit_notify)]
        pub(super) spring_damping_ratio: Cell<f64>,
        #[property(get, set = Self::set_spring_mass, minimum = 0.001, maximum = 10000.0, default = 1.0, explicit_notify)]
        pub(super) spring_mass: Cell<f64>,
        #[property(get, set = Self::set_spring_stiffness, minimum = 0.001, maximum = 1e6, default = 300.0, explicit_notify)]
        pub(super) spring_stiffness: Cell<f64>,
        /// Speed of the animation clock (1 = real time; 0.2 = slow motion).
        #[property(get, set = Self::set_time_scale, minimum = 0.0, maximum = 100.0, default = 1.0, explicit_notify)]
        pub(super) time_scale: Cell<f64>,
        /// How children can be selected, like `GtkFlowBox:selection-mode`.
        #[property(get, set = Self::set_selection_mode, explicit_notify, builder(gtk::SelectionMode::Single))]
        pub(super) selection_mode: Cell<gtk::SelectionMode>,
        /// A single click activates (and selects) a child; otherwise a click selects and a
        /// double click activates. Like `GtkFlowBox:activate-on-single-click`.
        #[property(get, set = Self::set_activate_on_single_click, default = true, explicit_notify)]
        pub(super) activate_on_single_click: Cell<bool>,
        /// The last child selected by itself: where Shift extends from.
        pub(super) anchor: RefCell<Option<AnimatedLayoutItem>>,
        /// The keyboard cursor (the last child clicked or moved to).
        pub(super) cursor: RefCell<Option<AnimatedLayoutItem>>,
        /// The child under a press, until the release.
        pub(super) pressed: RefCell<Option<AnimatedLayoutItem>>,
        pub(super) rubberband: RefCell<Option<RubberBand>>,
        pub(super) reorder_drag: RefCell<Option<ReorderDrag>>,
        /// The next layout pass uses the reorder spring (a drag was let go).
        pub(super) reorder_settle: Cell<bool>,
        autoscroll: RefCell<Autoscroll>,
        pub(super) filter: RefCell<Option<FilterFunc>>,
        pub(super) sort: RefCell<Option<SortFunc>>,
        /// Escape ended the rubber band; no new one until the next press.
        pub(super) rubberband_cancelled: Cell<bool>,
        pub(super) drag_gesture: RefCell<Option<gtk::GestureDrag>>,
        pub(super) click_gesture: RefCell<Option<gtk::GestureClick>>,
        /// Selection changes are being collected (model updates): emit once at the end.
        pub(super) batch: Cell<Option<bool>>,
        pub(super) binding: RefCell<Option<Binding>>,
        pub(super) recent: RefCell<Vec<Recent>>,
        /// Animation clock in seconds. Advances only while something moves.
        pub(super) now: Cell<f64>,
        pub(super) last_frame_time: Cell<Option<i64>>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) moving: Cell<bool>,
        pub(super) last_width: Cell<i32>,
        /// Items as last told to accessibility (position in set, set size).
        pub(super) a11y_items: RefCell<Vec<AnimatedLayoutItem>>,
        /// Item moved with the keyboard, to announce once it is in its new place.
        pub(super) pending_move: RefCell<Option<(AnimatedLayoutItem, usize)>>,
        /// Time spent building child render nodes (snapshot) while animating, and frames.
        pub(super) snapshot_us: Cell<(u64, u64)>,
    }

    impl Default for AnimatedLayout {
        fn default() -> Self {
            Self {
                slots: RefCell::default(),
                ghosts: RefCell::default(),
                layout_kind: Cell::new(LayoutKind::default()),
                columns: Cell::new(4),
                min_children_per_line: Cell::new(0),
                max_children_per_line: Cell::new(layouts::DEFAULT_MAX_CHILDREN_PER_LINE),
                homogeneous: Cell::new(false),
                row_spacing: Cell::new(layouts::SPACING as u32),
                column_spacing: Cell::new(layouts::SPACING as u32),
                reorderable: Cell::new(false),
                reorder_spring_damping_ratio: Cell::new(0.95),
                reorder_spring_mass: Cell::new(1.0),
                reorder_spring_stiffness: Cell::new(246.740_110_027_233_96),
                size_mode: Cell::new(SizeMode::default()),
                spring_damping_ratio: Cell::new(0.75),
                spring_mass: Cell::new(1.0),
                spring_stiffness: Cell::new(300.0),
                time_scale: Cell::new(1.0),
                selection_mode: Cell::new(gtk::SelectionMode::Single),
                activate_on_single_click: Cell::new(true),
                anchor: RefCell::default(),
                cursor: RefCell::default(),
                pressed: RefCell::default(),
                rubberband: RefCell::default(),
                reorder_drag: RefCell::default(),
                reorder_settle: Cell::new(false),
                autoscroll: RefCell::default(),
                filter: RefCell::default(),
                sort: RefCell::default(),
                rubberband_cancelled: Cell::new(false),
                drag_gesture: RefCell::default(),
                click_gesture: RefCell::default(),
                batch: Cell::new(None),
                binding: RefCell::default(),
                recent: RefCell::default(),
                now: Cell::new(0.0),
                last_frame_time: Cell::new(None),
                tick: RefCell::default(),
                moving: Cell::new(false),
                last_width: Cell::new(-1),
                a11y_items: RefCell::default(),
                pending_move: RefCell::default(),
                snapshot_us: Cell::new((0, 0)),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AnimatedLayout {
        const NAME: &'static str = "ProtoAnimatedLayout";
        type Type = super::AnimatedLayout;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Buildable,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("animatedlayout");
            klass.set_accessible_role(gtk::AccessibleRole::List);
            let moves = [
                ("left", Move::Left, [gdk::Key::Left, gdk::Key::KP_Left]),
                ("right", Move::Right, [gdk::Key::Right, gdk::Key::KP_Right]),
                ("up", Move::Up, [gdk::Key::Up, gdk::Key::KP_Up]),
                ("down", Move::Down, [gdk::Key::Down, gdk::Key::KP_Down]),
                ("start", Move::Start, [gdk::Key::Home, gdk::Key::KP_Home]),
                ("end", Move::End, [gdk::Key::End, gdk::Key::KP_End]),
            ];
            for (name, direction, keys) in moves {
                let action = format!("animated-layout.move-{name}");
                klass.install_action(&action, None, move |layout, _, _| layout.imp().keyboard_move(direction));
                for key in keys {
                    klass.add_binding_action(key, gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK, &action);
                }
            }

            // Cursor and selection keys, the same as `GtkFlowBox`'s: each movement plain,
            // with Shift (extend), Ctrl (move without selecting) and both.
            use gdk::Key;
            use gtk::MovementStep as Step;
            let cursor_keys = [
                (Key::Home, Step::BufferEnds, -1),
                (Key::KP_Home, Step::BufferEnds, -1),
                (Key::End, Step::BufferEnds, 1),
                (Key::KP_End, Step::BufferEnds, 1),
                (Key::Up, Step::DisplayLines, -1),
                (Key::KP_Up, Step::DisplayLines, -1),
                (Key::Down, Step::DisplayLines, 1),
                (Key::KP_Down, Step::DisplayLines, 1),
                (Key::Page_Up, Step::Pages, -1),
                (Key::KP_Page_Up, Step::Pages, -1),
                (Key::Page_Down, Step::Pages, 1),
                (Key::KP_Page_Down, Step::Pages, 1),
                (Key::Right, Step::VisualPositions, 1),
                (Key::KP_Right, Step::VisualPositions, 1),
                (Key::Left, Step::VisualPositions, -1),
                (Key::KP_Left, Step::VisualPositions, -1),
            ];
            let (shift, ctrl) = (gdk::ModifierType::SHIFT_MASK, gdk::ModifierType::CONTROL_MASK);
            for (key, step, count) in cursor_keys {
                for (mods, extend, modify) in
                    [(gdk::ModifierType::empty(), false, false), (shift, true, false), (ctrl, false, true), (shift | ctrl, true, true)]
                {
                    let shortcut = gtk::Shortcut::new(
                        Some(gtk::KeyvalTrigger::new(key, mods)),
                        Some(gtk::SignalAction::new("move-cursor")),
                    );
                    shortcut.set_arguments(Some(&(step.into_glib(), count, extend, modify).to_variant()));
                    klass.add_shortcut(&shortcut);
                }
            }
            klass.add_binding_signal(Key::space, ctrl, "toggle-cursor-child");
            klass.add_binding_signal(Key::KP_Space, ctrl, "toggle-cursor-child");
            klass.add_binding_signal(Key::a, ctrl, "select-all");
            klass.add_binding_signal(Key::a, ctrl | shift, "unselect-all");
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for AnimatedLayout {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // Keyboard reordering asks to move `item` to `position` (an index among
                    // all children). Return true from a handler to say the app did it (for
                    // example in its model); otherwise the container moves the item itself.
                    // Like `GtkLabel::activate-link`.
                    Signal::builder("reorder")
                        .param_types([AnimatedLayoutItem::static_type(), u32::static_type()])
                        .return_type::<bool>()
                        .run_last()
                        .class_handler(|args| {
                            let layout = args[0].get::<super::AnimatedLayout>().expect("layout");
                            let item = args[1].get::<AnimatedLayoutItem>().expect("item");
                            let position = args[2].get::<u32>().expect("position");
                            Some(layout.imp().default_reorder(&item, position as usize).to_value())
                        })
                        .accumulator(|_hint, _acc, value| {
                            if value.get::<bool>().unwrap_or(false) {
                                std::ops::ControlFlow::Break(value.clone())
                            } else {
                                std::ops::ControlFlow::Continue(value.clone())
                            }
                        })
                        .build(),
                    // An item was activated: a click (or double click, see
                    // `activate-on-single-click`), Enter or Space.
                    Signal::builder("child-activated")
                        .param_types([AnimatedLayoutItem::static_type()])
                        .run_last()
                        .build(),
                    // The set of selected children changed.
                    Signal::builder("selected-children-changed").run_first().build(),
                    // Keybinding signals, like `GtkFlowBox`'s.
                    Signal::builder("move-cursor")
                        .param_types([gtk::MovementStep::static_type(), i32::static_type(), bool::static_type(), bool::static_type()])
                        .return_type::<bool>()
                        .run_last()
                        .action()
                        .class_handler(|args| {
                            let layout = args[0].get::<super::AnimatedLayout>().expect("layout");
                            let step = args[1].get::<gtk::MovementStep>().expect("step");
                            let count = args[2].get::<i32>().expect("count");
                            let (extend, modify) = (args[3].get::<bool>().expect("extend"), args[4].get::<bool>().expect("modify"));
                            Some(layout.imp().move_cursor(step, count, extend, modify).to_value())
                        })
                        .build(),
                    Signal::builder("toggle-cursor-child")
                        .run_last()
                        .action()
                        .class_handler(|args| {
                            args[0].get::<super::AnimatedLayout>().expect("layout").imp().toggle_cursor_child();
                            None
                        })
                        .build(),
                    Signal::builder("activate-cursor-child")
                        .run_last()
                        .action()
                        .class_handler(|args| {
                            let layout = args[0].get::<super::AnimatedLayout>().expect("layout");
                            let cursor = layout.imp().cursor_item();
                            if let Some(item) = cursor {
                                layout.imp().select_and_activate(&item);
                            }
                            None
                        })
                        .build(),
                    Signal::builder("select-all")
                        .run_last()
                        .action()
                        .class_handler(|args| {
                            args[0].get::<super::AnimatedLayout>().expect("layout").select_all();
                            None
                        })
                        .build(),
                    Signal::builder("unselect-all")
                        .run_last()
                        .action()
                        .class_handler(|args| {
                            args[0].get::<super::AnimatedLayout>().expect("layout").unselect_all();
                            None
                        })
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.update_property(&[gtk::accessible::Property::MultiSelectable(false)]);
            if let Some(display) = gdk::Display::default() {
                crate::animated_layout_item::ensure_css(&display);
            }

            // Click: select and activate, like `GtkFlowBox` (primary button, bubble phase).
            let click = gtk::GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            click.connect_pressed(glib::clone!(#[weak] obj, move |g, n, x, y| {
                if obj.imp().press(n, x, y) {
                    g.set_state(gtk::EventSequenceState::Claimed);
                }
            }));
            click.connect_released(glib::clone!(#[weak] obj, move |g, _, x, y| {
                let state = g.current_event_state();
                let mut modify = state.contains(gdk::ModifierType::CONTROL_MASK);
                let extend = state.contains(gdk::ModifierType::SHIFT_MASK);
                // On touch, taps add to the selection (Ctrl starts over), like GtkFlowBox.
                let touch = g
                    .last_event(g.current_sequence().as_ref())
                    .and_then(|e| e.device())
                    .is_some_and(|d| d.source() == gdk::InputSource::Touchscreen);
                if touch {
                    modify = !modify;
                }
                if let Some(item) = obj.imp().release_target(x, y) {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    obj.imp().click(&item, modify, extend);
                }
            }));
            click.connect_stopped(glib::clone!(#[weak] obj, move |_| {
                obj.imp().pressed.take();
            }));
            obj.add_controller(click.clone());
            self.click_gesture.replace(Some(click));

            // Drag to reorder (a `reorderable` container, from a child) or a rubber band
            // (multiple selection, from anywhere else), in the bubble phase like
            // `GtkGridView`'s rubber band: a child (or an app gesture in the capture phase)
            // that claims the drag first wins. On a touchscreen in a scrolled window, the
            // scrolled window pans; after a long press it lets go, and the drag is ours.
            let drag = gtk::GestureDrag::new();
            drag.set_button(gdk::BUTTON_PRIMARY);
            drag.connect_drag_begin(glib::clone!(#[weak] obj, move |g, x, y| {
                let imp = obj.imp();
                imp.rubberband_cancelled.set(false);
                if imp.reorder_drag_begin(x, y) {
                    return;
                }
                if imp.selection_mode.get() != gtk::SelectionMode::Multiple {
                    g.set_state(gtk::EventSequenceState::Denied);
                }
            }));
            drag.connect_drag_update(glib::clone!(#[weak] obj, move |g, dx, dy| {
                let imp = obj.imp();
                let Some((x, y)) = g.start_point() else { return };
                if imp.reorder_drag.borrow().is_some() {
                    if imp.reorder_drag_update(x + dx, y + dy) {
                        g.set_state(gtk::EventSequenceState::Claimed);
                    }
                    return;
                }
                if imp.rubberband.borrow().is_none() {
                    let threshold = obj.settings().gtk_dnd_drag_threshold() as f64;
                    if imp.rubberband_cancelled.get() || dx.hypot(dy) < threshold {
                        return;
                    }
                    let state = g.current_event_state();
                    g.set_state(gtk::EventSequenceState::Claimed);
                    imp.rubberband_begin(
                        x,
                        y,
                        state.contains(gdk::ModifierType::CONTROL_MASK),
                        state.contains(gdk::ModifierType::SHIFT_MASK),
                    );
                }
                imp.rubberband_update(x + dx, y + dy);
            }));
            drag.connect_drag_end(glib::clone!(#[weak] obj, move |g, _, _| {
                let handled = g.current_sequence().is_some_and(|s| g.handles_sequence(Some(&s)));
                obj.imp().reorder_drag_end(true);
                obj.imp().rubberband_end(handled);
            }));
            drag.connect_cancel(glib::clone!(#[weak] obj, move |_, _| {
                // Cancelled by someone else (a scrolled window panning): the drop stays
                // where it is, as if let go.
                obj.imp().reorder_drag_end(true);
                obj.imp().rubberband_end(false);
            }));
            obj.add_controller(drag.clone());
            self.drag_gesture.replace(Some(drag));

            // Escape stops a rubber band, as in GtkFlowBox, and a drag to reorder (which
            // puts the child back where it started).
            let keys = gtk::EventControllerKey::new();
            keys.connect_key_pressed(glib::clone!(#[weak] obj, #[upgrade_or] glib::Propagation::Proceed, move |_, key, _, _| {
                let imp = obj.imp();
                if key == gdk::Key::Escape && imp.reorder_drag.borrow().as_ref().is_some_and(|d| d.active) {
                    imp.rubberband_cancelled.set(true);
                    imp.reorder_drag_end(false);
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Escape && imp.rubberband.borrow().is_some() {
                    imp.rubberband_cancelled.set(true);
                    imp.rubberband_end(false);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }));
            obj.add_controller(keys);
        }

        fn dispose(&self) {
            if let Some(id) = self.tick.take() {
                id.remove();
            }
            self.rubberband_end(false);
            self.reorder_drag_end(true);
            self.filter.take();
            self.sort.take();
            if let Some(binding) = self.binding.take() {
                binding.model.disconnect(binding.handler);
            }
            self.drop_recent();
            self.ghosts.borrow_mut().clear();
            for slot in self.slots.take() {
                slot.item.unparent();
                if slot.wrapped {
                    slot.item.set_child(None::<&gtk::Widget>);
                }
            }
        }
    }

    impl WidgetImpl for AnimatedLayout {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (min_w, nat_w) = self.width_range();
            match orientation {
                // The column count is fixed, so the width needed doesn't depend on height.
                gtk::Orientation::Horizontal => (min_w.ceil() as i32, nat_w.ceil() as i32, -1, -1),
                _ if for_size >= 0 => {
                    let h = self.compute_layout(for_size.max(min_w as i32) as f64).1.ceil() as i32;
                    (h, h, -1, -1)
                }
                _ => {
                    // No width given: the height at the natural width, like `GtkFlowBox`
                    // ("Return the height for the natural width"). The height at the
                    // minimum width would be taller (fewer children per line, more
                    // wrapping), and GTK's windows measure their width for their current
                    // height, which mustn't be below this minimum.
                    let h = self.compute_layout(nat_w).1.ceil() as i32;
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

        fn set_focus_child(&self, child: Option<&gtk::Widget>) {
            self.parent_set_focus_child(child);
            if let Some(item) = child.and_then(|c| c.downcast_ref::<AnimatedLayoutItem>()) {
                self.cursor.replace(Some(item.clone()));
                self.scroll_to_item_later(item);
            }
        }

        /// Focus coming in from outside lands on the selected child, like in `GtkFlowBox`.
        fn focus(&self, direction: gtk::DirectionType) -> bool {
            if self.obj().focus_child().is_none() {
                let anchor = self.anchor.borrow().clone();
                if let Some(anchor) = anchor.filter(|a| a.is_selected() && a.is_laid_out() && a.is_sensitive()) {
                    return anchor.child_focus(direction) || anchor.grab_focus();
                }
            }
            self.parent_focus(direction)
        }

        fn unmap(&self) {
            self.stop_autoscroll();
            self.parent_unmap();
        }
    }

    impl BuildableImpl for AnimatedLayout {
        fn add_child(&self, builder: &gtk::Builder, child: &glib::Object, type_: Option<&str>) {
            match child.downcast_ref::<gtk::Widget>() {
                // An `AnimatedLayoutItem` keeps the span set on it in the .ui file.
                Some(widget) => {
                    let at = self.slots.borrow().len();
                    self.insert(widget, None, at);
                }
                None => self.parent_add_child(builder, child, type_),
            }
        }
    }

    impl AnimatedLayout {
        fn set_layout_kind(&self, kind: LayoutKind) {
            if self.layout_kind.replace(kind) != kind {
                self.obj().queue_resize();
                self.obj().notify_layout_kind();
            }
        }

        fn set_columns(&self, columns: u32) {
            if self.columns.replace(columns) != columns {
                self.obj().queue_resize();
                self.obj().notify_columns();
            }
        }

        fn set_min_children_per_line(&self, n: u32) {
            let _guard = self.obj().freeze_notify();
            self.set_columns(0);
            if self.min_children_per_line.replace(n) != n {
                self.obj().queue_resize();
                self.obj().notify_min_children_per_line();
            }
        }

        fn set_max_children_per_line(&self, n: u32) {
            let n = n.max(1);
            let _guard = self.obj().freeze_notify();
            self.set_columns(0);
            if self.max_children_per_line.replace(n) != n {
                self.obj().queue_resize();
                self.obj().notify_max_children_per_line();
            }
        }

        fn set_homogeneous(&self, homogeneous: bool) {
            if self.homogeneous.replace(homogeneous) != homogeneous {
                self.obj().queue_resize();
                self.obj().notify_homogeneous();
            }
        }

        fn set_row_spacing(&self, spacing: u32) {
            if self.row_spacing.replace(spacing) != spacing {
                self.obj().queue_resize();
                self.obj().notify_row_spacing();
            }
        }

        fn set_column_spacing(&self, spacing: u32) {
            if self.column_spacing.replace(spacing) != spacing {
                self.obj().queue_resize();
                self.obj().notify_column_spacing();
            }
        }

        fn set_reorderable(&self, reorderable: bool) {
            if self.reorderable.replace(reorderable) != reorderable {
                if !reorderable {
                    self.reorder_drag_end(false);
                }
                self.obj().notify_reorderable();
            }
        }

        fn set_reorder_spring_damping_ratio(&self, value: f64) {
            if self.reorder_spring_damping_ratio.replace(value) != value {
                self.obj().notify_reorder_spring_damping_ratio();
            }
        }

        fn set_reorder_spring_mass(&self, value: f64) {
            if self.reorder_spring_mass.replace(value) != value {
                self.obj().notify_reorder_spring_mass();
            }
        }

        fn set_reorder_spring_stiffness(&self, value: f64) {
            if self.reorder_spring_stiffness.replace(value) != value {
                self.obj().notify_reorder_spring_stiffness();
            }
        }

        /// The layout settings, for `layouts`. The padding is CSS, so 0 here.
        pub(super) fn config(&self) -> layouts::Config {
            let columns = match self.columns.get() {
                0 => Columns::Fit { min: self.min_children_per_line.get(), max: self.max_children_per_line.get() },
                n => Columns::Fixed(n),
            };
            layouts::Config {
                kind: self.layout_kind.get(),
                columns,
                homogeneous: self.homogeneous.get(),
                row_spacing: self.row_spacing.get() as f64,
                column_spacing: self.column_spacing.get() as f64,
                padding: 0.0,
            }
        }

        fn set_size_mode(&self, mode: SizeMode) {
            if self.size_mode.replace(mode) != mode {
                self.obj().queue_allocate();
                self.obj().notify_size_mode();
            }
        }

        fn set_spring_damping_ratio(&self, value: f64) {
            if self.spring_damping_ratio.replace(value) != value {
                self.obj().notify_spring_damping_ratio();
            }
        }

        fn set_spring_mass(&self, value: f64) {
            if self.spring_mass.replace(value) != value {
                self.obj().notify_spring_mass();
            }
        }

        fn set_spring_stiffness(&self, value: f64) {
            if self.spring_stiffness.replace(value) != value {
                self.obj().notify_spring_stiffness();
            }
        }

        fn set_time_scale(&self, value: f64) {
            if self.time_scale.replace(value) != value {
                self.obj().notify_time_scale();
            }
        }

        fn set_selection_mode(&self, mode: gtk::SelectionMode) {
            let old = self.selection_mode.get();
            if old == mode {
                return;
            }
            // As in GtkFlowBox: to none, or from multiple, the selection is cleared.
            let mut dirty = false;
            if mode == gtk::SelectionMode::None || old == gtk::SelectionMode::Multiple {
                dirty = self.unselect_all_internal();
                self.anchor.take();
            }
            self.selection_mode.set(mode);
            if mode != gtk::SelectionMode::Multiple {
                self.rubberband_end(false);
            }
            let obj = self.obj();
            obj.update_property(&[gtk::accessible::Property::MultiSelectable(mode == gtk::SelectionMode::Multiple)]);
            obj.notify_selection_mode();
            if dirty {
                self.selection_changed();
            }
        }

        fn set_activate_on_single_click(&self, value: bool) {
            if self.activate_on_single_click.replace(value) != value {
                self.obj().notify_activate_on_single_click();
            }
        }

        /// The spring for changes made now: the reorder spring while a child is dragged
        /// (and for the drop), otherwise the `spring-*` one.
        pub(super) fn params(&self) -> SpringParams {
            if self.reorder_settle.get() || self.reorder_drag.borrow().as_ref().is_some_and(|d| d.active) {
                return self.reorder_params();
            }
            SpringParams::new(self.spring_damping_ratio.get(), self.spring_mass.get(), self.spring_stiffness.get())
        }

        pub(super) fn reorder_params(&self) -> SpringParams {
            SpringParams::new(self.reorder_spring_damping_ratio.get(), self.reorder_spring_mass.get(), self.reorder_spring_stiffness.get())
        }

        /// The spring for fading in and out: like `params`, but without overshoot.
        fn fade_params(&self) -> SpringParams {
            let (damping, mass, stiffness) = self.params().parts();
            SpringParams::new(damping.max(1.0), mass, stiffness)
        }

        fn animations_enabled(&self) -> bool {
            self.obj().settings().is_gtk_enable_animations()
        }

        pub(super) fn index_of(&self, widget: &gtk::Widget) -> Option<usize> {
            self.slots.borrow().iter().position(|s| s.matches(widget))
        }

        /// Add `widget` at index `at` (wrapped in an item unless it is one). `layout`
        /// sets the span; `None` keeps an item's own. With a sort function (and no model)
        /// it goes where the sort puts it instead, like `gtk_flow_box_insert`, and the
        /// filter function decides whether it is shown.
        pub(super) fn insert(&self, widget: &gtk::Widget, layout: Option<ChildLayout>, at: usize) -> Option<AnimatedLayoutItem> {
            if widget.parent().is_some() {
                glib::g_critical!("AnimatedLayout", "Can't add a widget that already has a parent");
                return None;
            }
            let (item, wrapped) = match widget.downcast_ref::<AnimatedLayoutItem>() {
                Some(item) => (item.clone(), false),
                None => (AnimatedLayoutItem::new(Some(widget)), true),
            };
            if let Some(layout) = layout {
                item.set_child_layout(layout);
            }
            let at = match self.active_sort() {
                Some(sort) => sorted_position(&*sort, &item, &self.items()),
                None => at,
            };
            if let Some(filter) = self.active_filter() {
                item.set_filtered(!filter(&item));
            }
            self.insert_slot(Slot::new(item.clone(), widget.clone(), wrapped), at);
            Some(item)
        }

        /// Put a slot's item in at `at`, picking up a fading ghost of its widget.
        fn insert_slot(&self, mut slot: Slot, at: usize) {
            let obj = self.obj();
            let (item, widget) = (slot.item.clone(), slot.widget.clone());
            item.update_property(&[gtk::accessible::Property::KeyShortcuts(REORDER_SHORTCUTS)]);

            // Added back while its ghost is still fading: carry on from there (unless the
            // filter hides it, then the ghost fades on).
            if item.is_laid_out()
                && let Some(ghost) = self.take_ghost(&widget)
            {
                self.adopt_ghost(&mut slot, ghost);
            }

            let mut slots = self.slots.borrow_mut();
            let at = at.min(slots.len());
            let sibling = at.checked_sub(1).map(|n| slots[n].item.clone());
            slots.insert(at, slot);
            drop(slots);
            item.insert_after(&*obj, sibling.as_ref());
            obj.queue_resize();
        }

        /// Move the child at `from` to index `to` (in the order after taking it out).
        pub(super) fn move_index(&self, from: usize, to: usize) {
            let mut slots = self.slots.borrow_mut();
            if from >= slots.len() {
                return;
            }
            let to = to.min(slots.len() - 1);
            if from == to {
                return;
            }
            let slot = slots.remove(from);
            let item = slot.item.clone();
            slots.insert(to, slot);
            let sibling = to.checked_sub(1).map(|n| slots[n].item.clone());
            drop(slots);
            // Keep GTK's sibling order (focus order) equal to the layout order.
            item.insert_after(&*self.obj(), sibling.as_ref());
            self.obj().queue_resize();
        }

        /// Take the child at `index` out (it fades away). A child its model took out is
        /// kept until the end of the main loop turn, in case the model puts it back.
        pub(super) fn remove_index(&self, index: usize) {
            let obj = self.obj();
            let slot = self.slots.borrow_mut().remove(index);
            let item = slot.item.clone();

            // It leaves the selection, the cursor and a rubber band; as in GtkFlowBox the
            // selection change is signalled.
            let was_selected = item.set_selected(false);
            let was_anchor = self.anchor.borrow().as_ref() == Some(&item);
            for r in [&self.anchor, &self.cursor, &self.pressed] {
                if r.borrow().as_ref() == Some(&item) {
                    r.take();
                }
            }
            if let Some(band) = self.rubberband.borrow_mut().as_mut() {
                band.touched.retain(|i| i != &item);
                band.preview.retain(|i| i != &item);
            }
            item.unset_state_flags(gtk::StateFlags::ACTIVE);

            // Keep drawing a picture of it while it fades away where it is now.
            self.fade_out(&slot);

            // Focus was in the removed item: keyboard users stay where they were, on
            // the item that takes its place (or the one before it).
            let had_focus = obj.focus_child().as_ref() == Some(item.upcast_ref());
            item.unparent();
            match slot.model_item {
                Some(model_item) => {
                    if self.recent.borrow().is_empty() {
                        // Not put back in this turn: it is gone for good.
                        glib::idle_add_local_full(
                            glib::Priority::HIGH_IDLE,
                            glib::clone!(#[weak(rename_to = obj)] self.obj(), #[upgrade_or] glib::ControlFlow::Break, move || {
                                obj.imp().drop_recent();
                                glib::ControlFlow::Break
                            }),
                        );
                    }
                    self.recent.borrow_mut().push(Recent {
                        model_item,
                        item: item.clone(),
                        widget: slot.widget.clone(),
                        wrapped: slot.wrapped,
                        selected: was_selected,
                        anchor: was_anchor,
                        had_focus,
                    });
                }
                None if slot.wrapped => item.set_child(None::<&gtk::Widget>),
                None => {}
            }
            if was_selected {
                self.selection_changed();
            }
            if had_focus {
                self.focus_near(index);
            }
            obj.queue_resize();
        }

        /// Focus the first shown item from `index` on (or the last before it): where
        /// keyboard users were, after the item there went away.
        fn focus_near(&self, index: usize) {
            let slots = self.slots.borrow();
            let index = index.min(slots.len());
            let next = slots[index..].iter().chain(slots[..index].iter().rev());
            if let Some(next) = next.map(|s| s.item.clone()).find(|i| i.is_laid_out()) {
                drop(slots);
                next.grab_focus();
            }
        }

        /// A picture of a child that goes away (removed or filtered out), drawn where it
        /// is now while it shrinks and fades out. Taken before it goes: once unmapped,
        /// there is nothing to draw.
        fn fade_out(&self, slot: &Slot) {
            let item = &slot.item;
            if !(self.animations_enabled() && self.obj().is_mapped() && slot.placed && item.is_laid_out() && item.is_mapped()) {
                return;
            }
            let image = gtk::WidgetPaintable::new(Some(item)).current_image();
            let now = self.now.get();
            let mut shown = slot.shown;
            shown.retarget(self.fade_params(), now, 0.0);
            self.ghosts.borrow_mut().push(Ghost {
                widget: slot.widget.downgrade(),
                image,
                x: slot.x,
                y: slot.y,
                w: item.width() as f64,
                h: item.height() as f64,
                shown,
                current: slot.current,
                current_shown: slot.current_shown,
            });
            self.moving.set(true);
            self.ensure_tick();
        }

        /// Take the fading picture of `widget`, if there is one (it comes back).
        fn take_ghost(&self, widget: &gtk::Widget) -> Option<Ghost> {
            let mut ghosts = self.ghosts.borrow_mut();
            let found = ghosts.iter().position(|g| g.widget.upgrade().as_ref() == Some(widget));
            found.map(|n| ghosts.remove(n))
        }

        /// Carry on from a fading picture: from where it is drawn, with its speed, growing
        /// back in.
        fn adopt_ghost(&self, slot: &mut Slot, ghost: Ghost) {
            let now = self.now.get();
            slot.x = ghost.x;
            slot.y = ghost.y;
            slot.w = Spring::at_rest(ghost.w);
            slot.h = Spring::at_rest(ghost.h);
            slot.alloc_w = ghost.w;
            slot.alloc_h = ghost.h;
            slot.shown = ghost.shown;
            slot.shown.retarget(self.fade_params(), now, SHOWN);
            slot.current = ghost.current;
            slot.current_shown = ghost.current_shown;
            slot.placed = true;
            slot.settled = false;
        }

        fn snapshot_children(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            // Ghosts are drawn first, under everything else.
            for ghost in self.ghosts.borrow().iter() {
                let (opacity, scale) = fade(ghost.current_shown);
                if opacity <= 0.0 {
                    continue;
                }
                let r = ghost.current;
                snapshot.save();
                snapshot.translate(&graphene::Point::new((r.x + ghost.w / 2.0) as f32, (r.y + ghost.h / 2.0) as f32));
                snapshot.scale(scale as f32, scale as f32);
                snapshot.translate(&graphene::Point::new((-ghost.w / 2.0) as f32, (-ghost.h / 2.0) as f32));
                snapshot.push_opacity(opacity);
                ghost.image.snapshot(snapshot, ghost.w, ghost.h);
                snapshot.pop();
                snapshot.restore();
            }

            // Children at rest first, then moving ones, then the dragged one on top.
            let slots = self.slots.borrow();
            let layer = |s: &Slot| if s.pinned.is_some() { 2 } else if s.settled { 0 } else { 1 };
            let visible = |s: &&Slot| s.item.is_laid_out();
            for slot in (0..3).flat_map(|l| slots.iter().filter(visible).filter(move |s| layer(s) == l)) {
                let (opacity, _) = fade(slot.current_shown);
                let faded = opacity < 1.0;
                if faded {
                    snapshot.push_opacity(opacity);
                }
                if slot.settled || !slot.clipped {
                    obj.snapshot_child(&slot.item, snapshot);
                } else {
                    let r = slot.current;
                    let bounds = graphene::Rect::new(r.x as f32, r.y as f32, r.w.max(0.0) as f32, r.h.max(0.0) as f32);
                    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, CLIP_RADIUS));
                    obj.snapshot_child(&slot.item, snapshot);
                    snapshot.pop();
                }
                if faded {
                    snapshot.pop();
                }
            }
            drop(slots);
            if let Some(band) = self.rubberband.borrow().as_ref() {
                obj.snapshot_child(&band.widget, snapshot);
            }
        }

        /// The minimum and natural width of the layout.
        fn width_range(&self) -> (f64, f64) {
            let slots = self.slots.borrow();
            let shown = slots.iter().filter(|s| s.item.is_laid_out());
            let (infos, widths): (Vec<ChildLayout>, Vec<layouts::SizeRange>) = shown
                .map(|s| {
                    let (min, nat, _, _) = s.item.measure(gtk::Orientation::Horizontal, -1);
                    (s.item.child_layout(), (min as f64, nat as f64))
                })
                .unzip();
            layouts::width_range(&self.config(), &infos, &widths)
        }

        /// Lookahead: the final rectangle of every child for `width` (in child order;
        /// `None` for hidden children) and the total height.
        pub(super) fn compute_layout(&self, width: f64) -> (Vec<Option<Rect>>, f64) {
            let (rects, total, _) = self.compute_layout_and_min_widths(width);
            (rects, total)
        }

        /// `compute_layout`, plus every child's minimum width (0 for hidden ones), which
        /// it needs anyway and `layout_and_place` uses too.
        fn compute_layout_and_min_widths(&self, width: f64) -> (Vec<Option<Rect>>, f64, Vec<i32>) {
            let slots = self.slots.borrow();
            let shown: Vec<usize> = (0..slots.len()).filter(|&n| slots[n].item.is_laid_out()).collect();
            let infos: Vec<ChildLayout> = shown.iter().map(|&n| slots[n].item.child_layout()).collect();
            let mut min_widths = vec![0; slots.len()];
            let mut widths = Vec::with_capacity(shown.len());
            for &n in &shown {
                let (min, nat, _, _) = slots[n].item.measure(gtk::Orientation::Horizontal, -1);
                min_widths[n] = min;
                widths.push((min as f64, nat as f64));
            }
            let height = |k: usize, w: f64| {
                // Never below the child's minimum width (GTK warns): a container allocated
                // less than its minimum (briefly, while a window is set up) has tiny cells.
                let n = shown[k];
                let (min, nat, _, _) = slots[n].item.measure(gtk::Orientation::Vertical, (w as i32).max(min_widths[n]));
                (min as f64, nat as f64)
            };
            let (rects, total) = layouts::compute(&self.config(), &infos, &widths, width, &height);
            let rtl = self.obj().direction() == gtk::TextDirection::Rtl;
            let mut result = vec![None; slots.len()];
            for (n, r) in shown.into_iter().zip(rects) {
                result[n] = Some(if rtl { Rect { x: width - r.x - r.w, ..r } } else { r });
            }
            (result, total, min_widths)
        }

        /// Approach: retarget springs that got a new target, then place every child.
        fn layout_and_place(&self, width: i32) {
            let p = self.params();
            // The drop of a drag used the reorder spring; later changes don't.
            self.reorder_settle.set(false);
            let now = self.now.get();
            let width_changed = self.last_width.replace(width) != width;
            let animate = self.animations_enabled() && !width_changed;
            let size_mode = self.size_mode.get();

            let (targets, _, min_widths) = self.compute_layout_and_min_widths(width as f64);
            let mut any_moving = false;
            let mut slots = self.slots.borrow_mut();

            for (index, (slot, target)) in slots.iter_mut().zip(targets).enumerate() {
                let Some(target) = target else {
                    // Hidden: takes no space. Shown again later, it grows in like a new child.
                    slot.placed = false;
                    continue;
                };
                // A dragged child sits where the pointer put it, not in its slot. When it is
                // let go, the next layout retargets it from there to its slot.
                let t = match slot.pinned {
                    Some((px, py)) => {
                        slot.x = Spring::at_rest(px);
                        slot.y = Spring::at_rest(py);
                        Rect { x: px, y: py, ..target }
                    }
                    None => target,
                };
                if !slot.placed {
                    slot.placed = true;
                    slot.snap_to(t);
                    if animate {
                        // New child: grow from zero height at its final spot.
                        slot.h = Spring::at_rest(0.0);
                        slot.h.retarget(p, now, t.h);
                    }
                } else if !animate {
                    slot.snap_to(t);
                    slot.shown = Spring::at_rest(SHOWN);
                } else if slot.target() != t {
                    let before = slot.rect_at(now);
                    slot.x.retarget(p, now, t.x);
                    slot.y.retarget(p, now, t.y);
                    slot.w.retarget(p, now, t.w);
                    slot.h.retarget(p, now, t.h);
                    // Shrinking: keep the larger size allocated and let the clip shrink.
                    slot.alloc_w = before.w.max(t.w);
                    slot.alloc_h = before.h.max(t.h);
                }

                slot.settled = slot.springs_mut().iter().all(|s| s.is_settled(now));
                if slot.settled {
                    slot.springs_mut().into_iter().for_each(|s| s.snap());
                    slot.alloc_w = t.w;
                    slot.alloc_h = t.h;
                } else {
                    any_moving = true;
                }
                let cur = slot.rect_at(now);
                slot.current = cur;
                slot.current_shown = slot.shown.value(now);

                let (aw, ah) = match size_mode {
                    _ if slot.settled => (slot.alloc_w, slot.alloc_h),
                    SizeMode::Clip => (slot.alloc_w, slot.alloc_h),
                    // Real in-between width in steps; the height stays on the clip.
                    SizeMode::ReflowWidth => {
                        let offset = (index * 5) as f64 % REFLOW_STEP;
                        let stepped = ((cur.w - offset) / REFLOW_STEP).ceil() * REFLOW_STEP + offset;
                        (stepped.max(cur.w), slot.alloc_h)
                    }
                    SizeMode::ReflowAll => (cur.w, cur.h),
                };
                // Never below what the child can take (layouts may ask for less).
                let aw = aw.max(min_widths[index] as f64).ceil();
                let min_h = slot.item.measure(gtk::Orientation::Vertical, aw as i32).0 as f64;
                let ah = ah.max(min_h).ceil();
                // Allocations are whole pixels; less than one pixel over is not worth a clip.
                slot.clipped = aw - cur.w >= 1.0 || ah - cur.h >= 1.0;
                let mut transform = gsk::Transform::new().translate(&graphene::Point::new(cur.x as f32, cur.y as f32));
                let (_, scale) = fade(slot.current_shown);
                if scale < 1.0 {
                    // Coming back from a fade: grow around the centre.
                    let (cx, cy) = ((cur.w / 2.0) as f32, (cur.h / 2.0) as f32);
                    transform = transform
                        .translate(&graphene::Point::new(cx, cy))
                        .scale(scale as f32, scale as f32)
                        .translate(&graphene::Point::new(-cx, -cy));
                }
                slot.item.allocate(aw as i32, ah as i32, -1, Some(transform));
            }

            // Position in the set, for screen readers, when the order or visibility changed.
            let laid_out: Vec<AnimatedLayoutItem> =
                slots.iter().filter(|s| s.placed).map(|s| s.item.clone()).collect();
            drop(slots);
            if *self.a11y_items.borrow() != laid_out {
                let n = laid_out.len() as i32;
                for (k, item) in laid_out.iter().enumerate() {
                    item.update_relation(&[
                        gtk::accessible::Relation::PosInSet(k as i32 + 1),
                        gtk::accessible::Relation::SetSize(n),
                    ]);
                }
                self.a11y_items.replace(laid_out);
            }

            // The rubber band, over everything.
            if let Some(band) = self.rubberband.borrow().as_ref() {
                let r = band.rect();
                // Inside the border box: the padding is ours too.
                let obj = self.obj();
                let b = obj.compute_bounds(&*obj).unwrap_or_else(|| graphene::Rect::new(0.0, 0.0, obj.width() as f32, obj.height() as f32));
                let (left, top, right, bottom) = (b.x() as f64, b.y() as f64, (b.x() + b.width()) as f64, (b.y() + b.height()) as f64);
                let (x0, y0) = (r.x.clamp(left, right).floor(), r.y.clamp(top, bottom).floor());
                let (x1, y1) = ((r.x + r.w).clamp(left, right).ceil(), (r.y + r.h).clamp(top, bottom).ceil());
                let (min_w, min_h) = (band.widget.measure(gtk::Orientation::Horizontal, -1).0, band.widget.measure(gtk::Orientation::Vertical, -1).0);
                let transform = gsk::Transform::new().translate(&graphene::Point::new(x0 as f32, y0 as f32));
                band.widget.allocate(((x1 - x0) as i32).max(min_w), ((y1 - y0) as i32).max(min_h), -1, Some(transform));
            }

            let mut ghosts = self.ghosts.borrow_mut();
            if !animate {
                ghosts.clear();
            }
            for ghost in ghosts.iter_mut() {
                ghost.current = Rect { x: ghost.x.value(now), y: ghost.y.value(now), w: ghost.w, h: ghost.h };
                ghost.current_shown = ghost.shown.value(now);
                any_moving = true;
            }
            drop(ghosts);

            self.moving.set(any_moving);
            if any_moving {
                self.ensure_tick();
            }

            let landed = match &*self.pending_move.borrow() {
                Some((item, from)) => self.index_of(item.upcast_ref()).is_some_and(|n| n != *from).then(|| item.clone()),
                None => None,
            };
            if let Some(item) = landed {
                self.pending_move.take();
                // Not during allocation: scrolling reallocates the viewport.
                glib::idle_add_local_full(
                    glib::Priority::HIGH_IDLE,
                    glib::clone!(#[weak(rename_to = obj)] self.obj(), #[weak] item, #[upgrade_or] glib::ControlFlow::Break, move || {
                        obj.imp().announce_position(&item);
                        obj.imp().scroll_to_item(&item);
                        glib::ControlFlow::Break
                    }),
                );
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

            // Ghosts are drawn by the container itself, so they need a redraw; done
            // ones go.
            let now = self.now.get();
            let mut ghosts = self.ghosts.borrow_mut();
            ghosts.retain(|g| !g.shown.is_settled(now));
            let any_ghosts = !ghosts.is_empty();
            drop(ghosts);
            if any_ghosts {
                self.obj().queue_draw();
            }
            // Children moving under a rubber band change what it touches.
            self.update_rubberband_touched();
            // Only our own children move; our size is already final.
            self.obj().queue_allocate();
            glib::ControlFlow::Continue
        }

        fn keyboard_move(&self, direction: Move) {
            let obj = self.obj();
            let Some(item) = obj.focus_child().and_downcast::<AnimatedLayoutItem>() else { return };
            let Some(from) = self.index_of(item.upcast_ref()) else { return };
            let rects = self.compute_layout(obj.width() as f64).0;
            let rtl = obj.direction() == gtk::TextDirection::Rtl;
            let Some(to) = reorder_target(&rects, from, direction, rtl) else {
                obj.error_bell();
                return;
            };
            // Announced and scrolled to once the move has landed (checked after the
            // next allocation): the container or a handler may do it right away, an app
            // through its model later (relm4 handles the message after this returns),
            // and by moving other children around it (`set_order`).
            self.pending_move.replace(Some((item.clone(), from)));
            if !obj.emit_by_name::<bool>("reorder", &[&item, &(to as u32)]) {
                // Nobody could move it (a sort function decides the order, or a model the
                // container can't change and no handler did).
                self.pending_move.take();
                obj.error_bell();
            }
        }

        fn announce_position(&self, item: &AnimatedLayoutItem) {
            let slots = self.slots.borrow();
            let shown: Vec<&Slot> = slots.iter().filter(|s| s.item.is_laid_out()).collect();
            if let Some(k) = shown.iter().position(|s| &s.item == item) {
                let message = format!("Moved to position {} of {}", k + 1, shown.len());
                drop(slots);
                self.obj().announce(&message, gtk::AccessibleAnnouncementPriority::Medium);
            }
        }

        /// After focus changes settle (GtkViewport scrolls to the focus widget where it
        /// is drawn now), scroll to where the item ends up.
        fn scroll_to_item_later(&self, item: &AnimatedLayoutItem) {
            glib::idle_add_local_full(
                glib::Priority::DEFAULT_IDLE,
                glib::clone!(#[weak(rename_to = obj)] self.obj(), #[weak] item, #[upgrade_or] glib::ControlFlow::Break, move || {
                    if obj.focus_child().as_ref() == Some(item.upcast_ref()) {
                        obj.imp().scroll_to_item(&item);
                    }
                    glib::ControlFlow::Break
                }),
            );
        }

        /// Scroll the nearest scrollable ancestor so that the item's final place (not
        /// where it is drawn mid-animation) is in view. Respects a `GtkViewport` with
        /// `scroll-to-focus` off. An item taller than the view is left to the viewport,
        /// which keeps the focused widget inside it visible.
        pub(super) fn scroll_to_item(&self, item: &AnimatedLayoutItem) {
            let obj = self.obj();
            let Some(index) = self.index_of(item.upcast_ref()) else { return };
            let Some(rect) = self.compute_layout(obj.width() as f64).0[index] else { return };
            let mut ancestor = obj.parent();
            while let Some(widget) = ancestor {
                if let Some(scrollable) = widget.dynamic_cast_ref::<gtk::Scrollable>() {
                    if widget.downcast_ref::<gtk::Viewport>().is_some_and(|v| !v.is_scroll_to_focus()) {
                        return;
                    }
                    let Some(p) = obj.compute_point(&widget, &graphene::Point::new(rect.x as f32, rect.y as f32)) else {
                        return;
                    };
                    for (adjustment, start, size, spacing) in [
                        (scrollable.vadjustment(), p.y() as f64, rect.h, self.row_spacing.get()),
                        (scrollable.hadjustment(), p.x() as f64, rect.w, self.column_spacing.get()),
                    ] {
                        let Some(adjustment) = adjustment else { continue };
                        // With the spacing around it, so it doesn't sit flush on the edge.
                        let margin = (spacing as f64).min((adjustment.page_size() - size) / 2.0).max(0.0);
                        if size <= adjustment.page_size() {
                            let start = start + adjustment.value() - margin;
                            adjustment.clamp_page(start, start + size + 2.0 * margin);
                        }
                    }
                    return;
                }
                ancestor = widget.parent();
            }
        }
    }

    /// Selection, rubber band and model binding.
    impl AnimatedLayout {
        /// `selected-children-changed`, or noted for later while a model update runs.
        pub(super) fn selection_changed(&self) {
            match self.batch.get() {
                Some(_) => self.batch.set(Some(true)),
                None => self.obj().emit_by_name::<()>("selected-children-changed", &[]),
            }
        }

        pub(super) fn items(&self) -> Vec<AnimatedLayoutItem> {
            self.slots.borrow().iter().map(|s| s.item.clone()).collect()
        }

        pub(super) fn unselect_all_internal(&self) -> bool {
            if self.selection_mode.get() == gtk::SelectionMode::None {
                return false;
            }
            self.items().iter().fold(false, |dirty, item| item.set_selected(false) | dirty)
        }

        pub(super) fn select_child_internal(&self, item: &AnimatedLayoutItem) {
            let mode = self.selection_mode.get();
            if item.is_selected() || mode == gtk::SelectionMode::None {
                return;
            }
            if mode != gtk::SelectionMode::Multiple {
                self.unselect_all_internal();
            }
            item.set_selected(true);
            self.anchor.replace(Some(item.clone()));
            self.selection_changed();
        }

        pub(super) fn unselect_child_internal(&self, item: &AnimatedLayoutItem) {
            if !item.is_selected() {
                return;
            }
            match self.selection_mode.get() {
                gtk::SelectionMode::None => return,
                gtk::SelectionMode::Multiple => {
                    item.set_selected(false);
                }
                _ => {
                    self.unselect_all_internal();
                }
            }
            self.selection_changed();
        }

        /// Select (or with `modify` toggle) the shown children from `a` to `b` in child
        /// order; `None` is the first or last child. True if anything changed.
        pub(super) fn select_all_between(&self, a: Option<&AnimatedLayoutItem>, b: Option<&AnimatedLayoutItem>, modify: bool) -> bool {
            let items = self.items();
            if items.is_empty() {
                return false;
            }
            let pos = |i: Option<&AnimatedLayoutItem>| i.and_then(|i| items.iter().position(|x| x == i));
            let mut dirty = false;
            for item in &items[range_between(items.len(), pos(a), pos(b))] {
                if item.is_laid_out() {
                    dirty |= item.set_selected(!modify || !item.is_selected());
                }
            }
            dirty
        }

        fn update_cursor(&self, item: &AnimatedLayoutItem) {
            self.cursor.replace(Some(item.clone()));
            item.grab_focus();
        }

        /// A click or a cursor move on `item`: `gtk_flow_box_update_selection`.
        pub(super) fn update_selection(&self, item: &AnimatedLayoutItem, modify: bool, extend: bool) {
            self.update_cursor(item);
            match self.selection_mode.get() {
                gtk::SelectionMode::None => return,
                gtk::SelectionMode::Browse => {
                    self.unselect_all_internal();
                    item.set_selected(true);
                    self.anchor.replace(Some(item.clone()));
                }
                gtk::SelectionMode::Single => {
                    let was = item.is_selected();
                    self.unselect_all_internal();
                    item.set_selected(if modify { !was } else { true });
                    self.anchor.replace(item.is_selected().then(|| item.clone()));
                }
                _ if extend => {
                    self.unselect_all_internal();
                    let anchor = self.anchor.borrow().clone();
                    match anchor {
                        Some(anchor) => {
                            self.select_all_between(Some(&anchor), Some(item), false);
                        }
                        None => {
                            item.set_selected(true);
                            self.anchor.replace(Some(item.clone()));
                        }
                    }
                }
                _ if modify => {
                    item.set_selected(!item.is_selected());
                }
                _ => {
                    self.unselect_all_internal();
                    item.set_selected(!item.is_selected());
                    self.anchor.replace(Some(item.clone()));
                }
            }
            self.selection_changed();
        }

        pub(super) fn select_and_activate(&self, item: &AnimatedLayoutItem) {
            self.select_child_internal(item);
            self.update_cursor(item);
            self.obj().emit_by_name::<()>("child-activated", &[item]);
        }

        /// The keyboard cursor, if it is still a child.
        pub(super) fn cursor_item(&self) -> Option<AnimatedLayoutItem> {
            let cursor = self.cursor.borrow().clone();
            cursor.filter(|c| self.index_of(c.upcast_ref()).is_some())
        }

        fn toggle_cursor_child(&self) {
            let Some(item) = self.cursor_item() else { return };
            let mode = self.selection_mode.get();
            if matches!(mode, gtk::SelectionMode::Single | gtk::SelectionMode::Multiple) && item.is_selected() {
                self.unselect_child_internal(&item);
            } else {
                self.select_and_activate(&item);
            }
        }

        /// The nearest scrollable ancestor (the widget and its interface).
        fn scrollable(&self) -> Option<(gtk::Widget, gtk::Scrollable)> {
            let mut ancestor = self.obj().parent();
            while let Some(widget) = ancestor {
                if let Some(scrollable) = widget.dynamic_cast_ref::<gtk::Scrollable>() {
                    return Some((widget.clone(), scrollable.clone()));
                }
                ancestor = widget.parent();
            }
            None
        }

        /// `move-cursor`: `gtk_flow_box_move_cursor`, on the final places of the children.
        fn move_cursor(&self, step: gtk::MovementStep, count: i32, extend: bool, modify: bool) -> bool {
            let obj = self.obj();
            let mut rects = self.compute_layout(obj.width() as f64).0;
            // Like GtkFlowBox, insensitive children are skipped.
            for (rect, item) in rects.iter_mut().zip(self.items()) {
                if !item.is_sensitive() {
                    *rect = None;
                }
            }
            let rtl = obj.direction() == gtk::TextDirection::Rtl;
            let page = self.scrollable().and_then(|(_, s)| s.vadjustment()).map_or(100.0, |a| a.page_increment());
            // A cursor on a child that is no longer shown (filtered out, hidden) counts as
            // none, like a cursor that left.
            let from = self.cursor_item().and_then(|c| self.index_of(c.upcast_ref())).filter(|&n| rects[n].is_some());
            let target = match from {
                Some(from) => cursor_target(&rects, from, step, count, rtl, page),
                None if step == gtk::MovementStep::BufferEnds => cursor_target(&rects, 0, step, count, rtl, page),
                None => None,
            };
            let Some(to) = target.filter(|&t| Some(t) != from) else {
                let direction = if count < 0 { gtk::DirectionType::Up } else { gtk::DirectionType::Down };
                return obj.keynav_failed(direction);
            };
            let item = self.slots.borrow()[to].item.clone();
            self.update_cursor(&item);
            if !modify {
                self.update_selection(&item, false, extend);
            }
            true
        }

        /// A press; true to claim it (a double click that activates).
        pub(super) fn press(&self, n_press: i32, x: f64, y: f64) -> bool {
            let obj = self.obj();
            let Some(item) = obj.child_at_pos(x, y) else { return false };
            // Only a first press starts a rubber band.
            if n_press != 1
                && let Some(drag) = self.drag_gesture.borrow().as_ref()
            {
                drag.set_state(gtk::EventSequenceState::Denied);
            }
            self.pressed.replace(Some(item.clone()));
            if n_press == 2 && !self.activate_on_single_click.get() {
                obj.emit_by_name::<()>("child-activated", &[&item]);
                return true;
            }
            false
        }

        /// The child a release selects: the one pressed, if the release is still on it.
        pub(super) fn release_target(&self, x: f64, y: f64) -> Option<AnimatedLayoutItem> {
            let pressed = self.pressed.borrow().clone()?;
            (self.obj().child_at_pos(x, y).as_ref() == Some(&pressed)).then_some(pressed)
        }

        pub(super) fn click(&self, item: &AnimatedLayoutItem, modify: bool, extend: bool) {
            if self.activate_on_single_click.get() {
                self.select_and_activate(item);
            } else {
                self.update_selection(item, modify, extend);
            }
        }

        pub(super) fn rubberband_begin(&self, x: f64, y: f64, modify: bool, extend: bool) {
            let obj = self.obj();
            self.rubberband_end(false);
            let widget: gtk::Widget = glib::Object::new::<RubberbandWidget>().upcast();
            widget.set_parent(&*obj);
            obj.add_css_class("rubberband-active");
            // Focus the child under the start, so Escape reaches the container (GtkFlowBox
            // does the same; without one, the first child the band touches).
            if let Some(item) = obj.child_at_pos(x, y) {
                self.update_cursor(&item);
            }
            self.rubberband.replace(Some(RubberBand {
                widget,
                start: (x, y),
                pointer: (x, y),
                modify,
                extend,
                touched: Vec::new(),
                preview: Vec::new(),
            }));
        }

        pub(super) fn rubberband_update(&self, x: f64, y: f64) {
            match self.rubberband.borrow_mut().as_mut() {
                Some(band) => band.pointer = (x, y),
                None => return,
            }
            self.update_rubberband_touched();
            self.update_autoscroll();
            self.obj().queue_allocate();
        }

        /// Find the children under the band (drawn now, not their final place: what the
        /// user sees under it) and preview the selection it makes: those children get
        /// `:active`, and the container the `rubberband-active` style class, so a theme
        /// can show the outcome while the band is dragged (the default style shows the
        /// ring of `:active` instead of `:selected`).
        fn update_rubberband_touched(&self) {
            let Some(rect) = self.rubberband.borrow().as_ref().map(RubberBand::rect) else { return };
            let hit = |r: &Rect| r.x < rect.x + rect.w && rect.x < r.x + r.w && r.y < rect.y + rect.h && rect.y < r.y + r.h;
            let touched: Vec<AnimatedLayoutItem> =
                self.slots.borrow().iter().filter(|s| s.placed && s.item.is_laid_out() && hit(&s.current)).map(|s| s.item.clone()).collect();
            let (old_preview, preview) = {
                let mut band = self.rubberband.borrow_mut();
                let Some(band) = band.as_mut() else { return };
                let items = self.items();
                let selected: Vec<bool> = items.iter().map(|i| i.is_selected()).collect();
                let under: Vec<bool> = items.iter().map(|i| touched.contains(i)).collect();
                let result = rubberband_result(&selected, &under, band.modify, band.extend);
                let preview: Vec<AnimatedLayoutItem> = items.into_iter().zip(result).filter(|(_, on)| *on).map(|(i, _)| i).collect();
                band.touched = touched.clone();
                (std::mem::replace(&mut band.preview, preview.clone()), preview)
            };
            for item in old_preview.iter().filter(|i| !preview.contains(i)) {
                item.unset_state_flags(gtk::StateFlags::ACTIVE);
            }
            for item in preview.iter().filter(|i| !old_preview.contains(i)) {
                item.set_state_flags(gtk::StateFlags::ACTIVE, false);
            }
            let focus_inside = self.obj().focus_child().is_some();
            if !focus_inside && let Some(first) = touched.first() {
                self.update_cursor(first);
            }
        }

        /// Let go (`apply`) or cancel the rubber band.
        pub(super) fn rubberband_end(&self, apply: bool) {
            let Some(band) = self.rubberband.take() else { return };
            let obj = self.obj();
            self.stop_autoscroll();
            for item in &band.preview {
                item.unset_state_flags(gtk::StateFlags::ACTIVE);
            }
            band.widget.unparent();
            obj.remove_css_class("rubberband-active");
            if apply && self.selection_mode.get() == gtk::SelectionMode::Multiple {
                let items = self.items();
                let selected: Vec<bool> = items.iter().map(|i| i.is_selected()).collect();
                let touched: Vec<bool> = items.iter().map(|i| band.touched.contains(i)).collect();
                let result = rubberband_result(&selected, &touched, band.modify, band.extend);
                let dirty = items.iter().zip(result).fold(false, |dirty, (item, on)| item.set_selected(on) | dirty);
                if dirty {
                    self.selection_changed();
                }
            }
            obj.queue_allocate();
        }

        /// Where the pointer of a rubber band or a drag to reorder is (container
        /// coordinates).
        fn drag_pointer(&self) -> Option<(f64, f64)> {
            let band = self.rubberband.borrow().as_ref().map(|b| b.pointer);
            band.or_else(|| self.reorder_drag.borrow().as_ref().filter(|d| d.active).map(|d| d.pointer))
        }

        /// Past the view's edge, scroll (see `AUTOSCROLL_FACTOR`).
        fn update_autoscroll(&self) {
            let obj = self.obj();
            let Some(pointer) = self.drag_pointer() else { return };
            let speed = match self.scrollable() {
                Some((view, scrollable)) => {
                    let step = scrollable.vadjustment().map_or(0.0, |a| a.step_increment());
                    let pos = obj.compute_point(&view, &graphene::Point::new(pointer.0 as f32, pointer.1 as f32)).map_or(0.0, |p| p.y() as f64);
                    let size = view.height() as f64;
                    if pos < -AUTOSCROLL_FAST_DISTANCE {
                        -step / AUTOSCROLL_FACTOR_FAST
                    } else if pos > size + AUTOSCROLL_FAST_DISTANCE {
                        step / AUTOSCROLL_FACTOR_FAST
                    } else if pos < 0.0 {
                        -step / AUTOSCROLL_FACTOR
                    } else if pos > size {
                        step / AUTOSCROLL_FACTOR
                    } else {
                        0.0
                    }
                }
                None => 0.0,
            };
            let mut auto = self.autoscroll.borrow_mut();
            auto.speed = speed;
            if speed == 0.0 {
                if let Some(id) = auto.tick.take() {
                    id.remove();
                }
            } else if auto.tick.is_none() {
                auto.tick = Some(obj.add_tick_callback(|layout, _| layout.imp().autoscroll_tick()));
            }
        }

        fn autoscroll_tick(&self) -> glib::ControlFlow {
            if self.drag_pointer().is_none() {
                self.autoscroll.borrow_mut().tick.take();
                return glib::ControlFlow::Break;
            }
            let speed = self.autoscroll.borrow().speed;
            let Some(adjustment) = self.scrollable().and_then(|(_, s)| s.vadjustment()) else { return glib::ControlFlow::Continue };
            let before = adjustment.value();
            adjustment.set_value(before + speed);
            // The pointer stays put on screen, so it moves through the content.
            let moved = adjustment.value() - before;
            if let Some(band) = self.rubberband.borrow_mut().as_mut() {
                band.pointer.1 += moved;
            }
            let drag = self.reorder_drag.borrow_mut().as_mut().filter(|d| d.active).map(|d| {
                d.pointer.1 += moved;
                d.pointer
            });
            match drag {
                Some((x, y)) => {
                    self.reorder_drag_update(x, y);
                }
                None => self.update_rubberband_touched(),
            }
            self.obj().queue_allocate();
            glib::ControlFlow::Continue
        }

        fn stop_autoscroll(&self) {
            let mut auto = self.autoscroll.borrow_mut();
            auto.speed = 0.0;
            if let Some(id) = auto.tick.take() {
                id.remove();
            }
        }

        /// `reorder`'s own handler: move the child here, or in the `GListStore` under the
        /// bound model (in one `items-changed`, so it animates as a move). Refused (false)
        /// when a sort function or a sorter decides the order, or the model is one the
        /// container can't change: then it's up to a handler.
        fn default_reorder(&self, item: &AnimatedLayoutItem, position: usize) -> bool {
            let model = self.binding.borrow().as_ref().map(|b| b.model.clone());
            let Some(from) = self.index_of(item.upcast_ref()) else { return false };
            let Some(model) = model else {
                if self.sort.borrow().is_some() {
                    return false;
                }
                self.move_index(from, position);
                return true;
            };
            let to = position.min((model.n_items() as usize).saturating_sub(1));
            let (Some(moved), Some(target)) = (model.item(from as u32), model.item(to as u32)) else { return false };
            let Some(store) = underlying_store(&model) else { return false };
            let (Some(from), Some(to)) = (store.find(&moved), store.find(&target)) else { return false };
            let (from, to) = (from as usize, to as usize);
            if from != to {
                let (lo, hi) = (from.min(to), from.max(to));
                let mut objects: Vec<glib::Object> = (lo..=hi).filter_map(|n| store.item(n as u32)).collect();
                if from < to {
                    objects.rotate_left(1);
                } else {
                    objects.rotate_right(1);
                }
                store.splice(lo as u32, (hi - lo + 1) as u32, &objects);
            }
            true
        }

        pub(super) fn bind_model(&self, model: Option<gio::ListModel>, create: Option<CreateWidget>) {
            if let Some(binding) = self.binding.take() {
                binding.model.disconnect(binding.handler);
            }
            // Clear out the old children (they fade out); the new model's items never
            // pick up the old ones' widgets.
            for slot in self.slots.borrow_mut().iter_mut() {
                slot.model_item = None;
            }
            loop {
                let Some(last) = self.slots.borrow().len().checked_sub(1) else { break };
                self.remove_index(last);
            }
            self.drop_recent();
            let (Some(model), Some(create)) = (model, create) else { return };
            let handler = model.connect_items_changed(glib::clone!(
                #[weak(rename_to = obj)] self.obj(),
                move |model, position, removed, added| obj.imp().model_changed(model, position, removed, added)
            ));
            self.binding.replace(Some(Binding { model: model.clone(), handler, create }));
            self.check_model_compat();
            self.model_changed(&model, 0, 0, model.n_items());
        }

        /// Follow `items-changed`. Removed items that come back in the same change move
        /// (their widget stays); the rest fade out, new ones grow in.
        fn model_changed(&self, model: &gio::ListModel, position: u32, removed: u32, added: u32) {
            let Some(create) = self.binding.borrow().as_ref().map(|b| b.create.clone()) else { return };
            let position = position as usize;
            let new: Vec<glib::Object> = (0..added).filter_map(|k| model.item(position as u32 + k)).collect();
            self.batch.set(Some(false));

            // Pair each re-added model item with a removed child showing it.
            let mut moved: Vec<Option<AnimatedLayoutItem>> = vec![None; new.len()];
            let removed_items: Vec<AnimatedLayoutItem> = {
                let slots = self.slots.borrow();
                let range = position.min(slots.len())..(position + removed as usize).min(slots.len());
                for slot in &slots[range.clone()] {
                    let Some(mi) = slot.model_item.as_ref() else { continue };
                    if let Some(k) = (0..new.len()).find(|&k| moved[k].is_none() && &new[k] == mi) {
                        moved[k] = Some(slot.item.clone());
                    }
                }
                slots[range].iter().map(|s| s.item.clone()).collect()
            };
            for item in removed_items.iter().filter(|i| !moved.contains(&Some((*i).clone()))) {
                if let Some(index) = self.index_of(item.upcast_ref()) {
                    self.remove_index(index);
                }
            }

            for (k, object) in new.iter().enumerate() {
                let at = position + k;
                if let Some(item) = &moved[k] {
                    if let Some(from) = self.index_of(item.upcast_ref()) {
                        self.move_index(from, at);
                    }
                    continue;
                }
                let recent = {
                    let mut recent = self.recent.borrow_mut();
                    recent.iter().position(|r| &r.model_item == object).map(|n| recent.remove(n))
                };
                match recent {
                    Some(recent) => self.put_back(recent, at),
                    None => {
                        let widget = create(object);
                        widget.set_visible(true);
                        if self.insert(&widget, None, at).is_some() {
                            self.slots.borrow_mut()[at].model_item = Some(object.clone());
                        }
                    }
                }
            }
            if self.batch.take() == Some(true) {
                self.selection_changed();
            }
        }

        /// A model item that came back in the same main loop turn: the same item, with
        /// its selection and focus.
        fn put_back(&self, recent: Recent, at: usize) {
            let item = recent.item.clone();
            let mut slot = Slot::new(recent.item, recent.widget, recent.wrapped);
            slot.model_item = Some(recent.model_item);
            self.insert_slot(slot, at);
            if recent.selected && self.selection_mode.get() != gtk::SelectionMode::None {
                if self.selection_mode.get() != gtk::SelectionMode::Multiple {
                    self.unselect_all_internal();
                }
                item.set_selected(true);
                self.selection_changed();
            }
            if recent.anchor {
                self.anchor.replace(Some(item.clone()));
            }
            if recent.had_focus {
                item.grab_focus();
            }
        }

        /// Children the model took out and didn't put back: let go of their widgets.
        pub(super) fn drop_recent(&self) {
            for recent in self.recent.take() {
                if recent.wrapped && recent.item.parent().is_none() {
                    recent.item.set_child(None::<&gtk::Widget>);
                }
            }
        }

        /// Public mutators are not for a container bound to a model (as in GtkFlowBox).
        pub(super) fn bound(&self) -> bool {
            let bound = self.binding.borrow().is_some();
            if bound {
                glib::g_critical!("AnimatedLayout", "The container is bound to a model; change the model instead");
            }
            bound
        }
    }

    /// Filter and sort functions, and dragging a child to a new place.
    impl AnimatedLayout {
        /// The filter function, unless a model is bound (then the model filters, as in
        /// `GtkFlowBox`).
        pub(super) fn active_filter(&self) -> Option<FilterFunc> {
            if self.binding.borrow().is_some() {
                return None;
            }
            self.filter.borrow().clone()
        }

        /// The sort function, unless a model is bound (then the model's order counts).
        pub(super) fn active_sort(&self) -> Option<SortFunc> {
            if self.binding.borrow().is_some() {
                return None;
            }
            self.sort.borrow().clone()
        }

        /// `gtk_flow_box_check_model_compat`.
        pub(super) fn check_model_compat(&self) {
            if self.binding.borrow().is_some() && (self.filter.borrow().is_some() || self.sort.borrow().is_some()) {
                glib::g_warning!("AnimatedLayout", "AnimatedLayout with a model will ignore sort and filter functions");
            }
        }

        /// `gtk_flow_box_apply_filter`: show or hide `item` by the filter function.
        pub(super) fn apply_filter(&self, item: &AnimatedLayoutItem) {
            let show = self.active_filter().is_none_or(|f| f(item));
            self.set_item_filtered(item, !show);
        }

        pub(super) fn apply_filter_all(&self) {
            for item in self.items() {
                self.apply_filter(&item);
            }
            self.obj().queue_resize();
        }

        /// Filter an item out (it fades and shrinks away where it is, the others close the
        /// gap) or back in (it grows in, or turns around if it is still fading). Its
        /// selection stays, as in `GtkFlowBox`; keyboard focus in it moves on, as when it
        /// is removed.
        fn set_item_filtered(&self, item: &AnimatedLayoutItem, filtered: bool) {
            if item.is_filtered_out() == filtered {
                return;
            }
            let obj = self.obj();
            let index = self.index_of(item.upcast_ref());
            if filtered {
                if let Some(index) = index {
                    self.fade_out(&self.slots.borrow()[index]);
                }
                let had_focus = obj.focus_child().as_ref() == Some(item.upcast_ref());
                item.unset_state_flags(gtk::StateFlags::ACTIVE);
                item.set_filtered(true);
                if let (true, Some(index)) = (had_focus, index) {
                    self.focus_near(index);
                }
            } else {
                item.set_filtered(false);
                // Back while its picture still fades out: turn around from there.
                if let Some(index) = index {
                    let widget = self.slots.borrow()[index].widget.clone();
                    if let Some(ghost) = self.take_ghost(&widget) {
                        self.adopt_ghost(&mut self.slots.borrow_mut()[index], ghost);
                    }
                }
            }
            obj.queue_resize();
        }

        /// `gtk_flow_box_invalidate_sort`: put every child where the sort function says
        /// (a stable sort); each one moves there.
        pub(super) fn apply_sort_all(&self) {
            let Some(sort) = self.active_sort() else { return };
            let items = self.items();
            let mut order: Vec<usize> = (0..items.len()).collect();
            order.sort_by(|&a, &b| sort(&items[a], &items[b]));
            if order.iter().enumerate().all(|(k, &n)| k == n) {
                return;
            }
            {
                let mut slots = self.slots.borrow_mut();
                let mut old: Vec<Option<Slot>> = slots.drain(..).map(Some).collect();
                *slots = order.iter().filter_map(|&n| old[n].take()).collect();
            }
            // GTK's sibling order (focus order) follows, like `gtk_flow_box_reorder_foreach`.
            let obj = self.obj();
            let mut previous: Option<&AnimatedLayoutItem> = None;
            for &n in &order {
                items[n].insert_after(&*obj, previous);
                previous = Some(&items[n]);
            }
            obj.queue_resize();
        }

        /// `gtk_flow_box_child_changed`: sort and filter one item again.
        pub(super) fn child_changed(&self, item: &AnimatedLayoutItem) {
            if let (Some(sort), Some(from)) = (self.active_sort(), self.index_of(item.upcast_ref())) {
                let mut others = self.items();
                others.remove(from);
                self.move_index(from, sorted_position(&*sort, item, &others));
            }
            self.apply_filter(item);
        }

        pub(super) fn set_pinned(&self, item: &AnimatedLayoutItem, position: Option<(f64, f64)>) {
            if let Some(slot) = self.slots.borrow_mut().iter_mut().find(|s| &s.item == item) {
                slot.pinned = position;
            }
            self.obj().queue_allocate();
        }

        /// A press at (x, y): on a child of a `reorderable` container, it may become a drag
        /// to reorder. True if it may.
        pub(super) fn reorder_drag_begin(&self, x: f64, y: f64) -> bool {
            self.reorder_drag_end(true);
            if !self.reorderable.get() {
                return false;
            }
            let obj = self.obj();
            let Some(item) = obj.child_at_pos(x, y).filter(|i| i.is_sensitive()) else { return false };
            let Some(from) = self.index_of(item.upcast_ref()) else { return false };
            let item_start = obj.position_of(&item).unwrap_or_default();
            self.reorder_drag.replace(Some(ReorderDrag {
                item,
                item_start,
                pointer_start: (x, y),
                pointer: (x, y),
                active: false,
                from,
                last_swap: None,
            }));
            true
        }

        /// The pointer is at (x, y). Past the drag threshold the child follows it, on top
        /// of the others; over another child's place it asks (through `reorder`) to take
        /// that place, and the others make room. True once it is a drag.
        pub(super) fn reorder_drag_update(&self, x: f64, y: f64) -> bool {
            let obj = self.obj();
            let (item, position) = {
                let mut guard = self.reorder_drag.borrow_mut();
                let Some(drag) = guard.as_mut() else { return false };
                drag.pointer = (x, y);
                let (dx, dy) = (x - drag.pointer_start.0, y - drag.pointer_start.1);
                if !drag.active {
                    if dx.hypot(dy) < obj.settings().gtk_dnd_drag_threshold() as f64 {
                        return false;
                    }
                    drag.active = true;
                    drag.item.add_css_class("dragging");
                }
                (drag.item.clone(), (drag.item_start.0 + dx, drag.item_start.1 + dy))
            };
            self.set_pinned(&item, Some(position));
            self.update_autoscroll();

            let hovered = obj.child_at_slot(x, y).and_then(|w| obj.item_for(&w)).filter(|h| h != &item);
            let mut guard = self.reorder_drag.borrow_mut();
            let Some(drag) = guard.as_mut() else { return true };
            match hovered {
                None => drag.last_swap = None,
                Some(h) if drag.last_swap.as_ref() == Some(&h) => {}
                Some(h) => {
                    drag.last_swap = Some(h.clone());
                    drop(guard);
                    if let Some(to) = self.index_of(h.upcast_ref()) {
                        obj.emit_by_name::<bool>("reorder", &[&item, &(to as u32)]);
                    }
                }
            }
            true
        }

        /// Let go (`drop`) or cancel (Escape: back to where it started, through
        /// `reorder`) a drag to reorder. The child settles into its place with the
        /// reorder spring.
        pub(super) fn reorder_drag_end(&self, drop: bool) {
            let Some(drag) = self.reorder_drag.take() else { return };
            if !drag.active {
                return;
            }
            self.stop_autoscroll();
            drag.item.remove_css_class("dragging");
            self.reorder_settle.set(true);
            let obj = self.obj();
            if !drop && self.index_of(drag.item.upcast_ref()).is_some_and(|n| n != drag.from) {
                obj.emit_by_name::<bool>("reorder", &[&drag.item, &(drag.from as u32)]);
            }
            self.set_pinned(&drag.item, None);
        }
    }
}

/// The `GListStore` a bound model shows, through filter models and sort models without a
/// sorter: where the container can move items for `reorder`.
fn underlying_store(model: &gio::ListModel) -> Option<gio::ListStore> {
    if let Some(store) = model.downcast_ref::<gio::ListStore>() {
        return Some(store.clone());
    }
    if let Some(filter) = model.downcast_ref::<gtk::FilterListModel>() {
        return filter.model().and_then(|m| underlying_store(&m));
    }
    if let Some(sort) = model.downcast_ref::<gtk::SortListModel>().filter(|s| s.sorter().is_none()) {
        return sort.model().and_then(|m| underlying_store(&m));
    }
    None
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
    pub fn new() -> Self {
        Self::default()
    }

    /// Add `widget` at the end. Like every method here that takes a child, `widget` can
    /// be the widget the app added or its `AnimatedLayoutItem`.
    pub fn append(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout) -> Option<AnimatedLayoutItem> {
        if self.imp().bound() {
            return None;
        }
        let at = self.imp().slots.borrow().len();
        self.imp().insert(widget.as_ref(), Some(layout), at)
    }

    pub fn prepend(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout) -> Option<AnimatedLayoutItem> {
        if self.imp().bound() {
            return None;
        }
        self.imp().insert(widget.as_ref(), Some(layout), 0)
    }

    /// Add `widget` at `position` (-1 or past the end: at the end).
    pub fn insert(&self, widget: &impl IsA<gtk::Widget>, position: i32, layout: ChildLayout) -> Option<AnimatedLayoutItem> {
        if self.imp().bound() {
            return None;
        }
        let len = self.imp().slots.borrow().len();
        let at = usize::try_from(position).map_or(len, |p| p.min(len));
        self.imp().insert(widget.as_ref(), Some(layout), at)
    }

    /// Insert `widget` after `sibling` (`None`: at the start).
    pub fn insert_after(
        &self,
        widget: &impl IsA<gtk::Widget>,
        layout: ChildLayout,
        sibling: Option<&impl IsA<gtk::Widget>>,
    ) -> Option<AnimatedLayoutItem> {
        if self.imp().bound() {
            return None;
        }
        let at = sibling.and_then(|s| self.imp().index_of(s.as_ref())).map_or(0, |n| n + 1);
        self.imp().insert(widget.as_ref(), Some(layout), at)
    }

    /// Move `widget` after `sibling` (`None`: to the start); it animates to its new place.
    /// Like every move, it does nothing while a sort function decides the order.
    pub fn move_after(&self, widget: &impl IsA<gtk::Widget>, sibling: Option<&impl IsA<gtk::Widget>>) {
        let imp = self.imp();
        if imp.bound() || imp.sort.borrow().is_some() {
            return;
        }
        let Some(from) = imp.index_of(widget.as_ref()) else { return };
        let to = match sibling.and_then(|s| imp.index_of(s.as_ref())) {
            Some(s) if s < from => s + 1,
            Some(s) => s,
            None => 0,
        };
        imp.move_index(from, to);
    }

    /// Move `widget` to `position` in the order of children.
    pub fn move_to(&self, widget: &impl IsA<gtk::Widget>, position: usize) {
        if self.imp().bound() || self.imp().sort.borrow().is_some() {
            return;
        }
        if let Some(from) = self.imp().index_of(widget.as_ref()) {
            self.imp().move_index(from, position);
        }
    }

    /// Put the children in this order (all must be children already).
    pub fn set_order<'a>(&self, order: impl IntoIterator<Item = &'a gtk::Widget>) {
        if self.imp().bound() || self.imp().sort.borrow().is_some() {
            return;
        }
        for (to, widget) in order.into_iter().enumerate() {
            if let Some(from) = self.imp().index_of(widget) {
                self.imp().move_index(from, to);
            }
        }
    }

    /// The item holding `widget` (or `widget` itself if it is an item of this container).
    pub fn item_for(&self, widget: &impl IsA<gtk::Widget>) -> Option<AnimatedLayoutItem> {
        let imp = self.imp();
        imp.index_of(widget.as_ref()).map(|n| imp.slots.borrow()[n].item.clone())
    }

    pub fn child_at_index(&self, index: usize) -> Option<AnimatedLayoutItem> {
        self.imp().slots.borrow().get(index).map(|s| s.item.clone())
    }

    /// The item drawn at a point (the topmost, as drawn right now), like
    /// `GtkFlowBox::child_at_pos`.
    pub fn child_at_pos(&self, x: f64, y: f64) -> Option<AnimatedLayoutItem> {
        let slots = self.imp().slots.borrow();
        let shown = || slots.iter().filter(|s| s.item.is_laid_out() && s.current.contains(x, y));
        // Same layers as drawing: dragged, then moving, then at rest.
        shown()
            .find(|s| s.pinned.is_some())
            .or_else(|| shown().find(|s| !s.settled))
            .or_else(|| shown().next())
            .map(|s| s.item.clone())
    }

    pub fn set_child_layout(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout) {
        if let Some(item) = self.item_for(widget) {
            item.set_child_layout(layout);
        }
    }

    pub fn child_layout(&self, widget: &impl IsA<gtk::Widget>) -> Option<ChildLayout> {
        self.item_for(widget).map(|i| i.child_layout())
    }

    /// Children in layout order, as added (the app's widgets, not their items).
    pub fn layout_children(&self) -> Vec<gtk::Widget> {
        self.imp().slots.borrow().iter().map(|s| s.widget.clone()).collect()
    }

    /// The child whose final slot (not where it's drawn now) contains the point.
    pub fn child_at_slot(&self, x: f64, y: f64) -> Option<gtk::Widget> {
        let (rects, _) = self.imp().compute_layout(self.width() as f64);
        let slots = self.imp().slots.borrow();
        slots.iter().zip(rects).find(|(_, r)| r.is_some_and(|r| r.contains(x, y))).map(|(s, _)| s.widget.clone())
    }

    /// Remove `widget`. It is unparented at once; a picture of it fades away while the
    /// others close the gap.
    pub fn remove(&self, widget: &impl IsA<gtk::Widget>) {
        if self.imp().bound() {
            return;
        }
        match self.imp().index_of(widget.as_ref()) {
            Some(index) => self.imp().remove_index(index),
            None => glib::g_critical!("AnimatedLayout", "Tried to remove a widget that isn't a child"),
        }
    }

    /// Remove every child. Does nothing while bound to a model (as in GtkFlowBox).
    pub fn remove_all(&self) {
        if self.imp().binding.borrow().is_some() {
            return;
        }
        while !self.imp().slots.borrow().is_empty() {
            let last = self.imp().slots.borrow().len() - 1;
            self.imp().remove_index(last);
        }
    }

    /// Something the layout depends on changed (e.g. a child's natural height):
    /// animate every child to its new rectangle.
    pub fn relayout(&self) {
        self.queue_resize();
    }

    /// Spring for changes from now on; springs already running keep theirs. Sets the
    /// three `spring-*` properties.
    pub fn set_spring(&self, params: SpringParams) {
        let _guard = self.freeze_notify();
        let (damping, mass, stiffness) = params.parts();
        self.set_spring_damping_ratio(damping);
        self.set_spring_mass(mass);
        self.set_spring_stiffness(stiffness);
    }

    pub fn spring(&self) -> SpringParams {
        self.imp().params()
    }

    /// Pin a child at a position (an app's own drag), or `None` to let it settle into its
    /// slot. With `reorderable` the container does this itself.
    pub fn set_pinned(&self, widget: &impl IsA<gtk::Widget>, position: Option<(f64, f64)>) {
        if let Some(item) = self.item_for(widget) {
            self.imp().set_pinned(&item, position);
        }
    }

    /// The number of columns the layout uses now (`columns`, or what fits with
    /// `columns` 0; 1 in List).
    pub fn columns_in_use(&self) -> u32 {
        let imp = self.imp();
        let slots = imp.slots.borrow();
        let (infos, widths): (Vec<ChildLayout>, Vec<layouts::SizeRange>) = slots
            .iter()
            .filter(|s| s.item.is_laid_out())
            .map(|s| {
                let (min, nat, _, _) = s.item.measure(gtk::Orientation::Horizontal, -1);
                (s.item.child_layout(), (min as f64, nat as f64))
            })
            .unzip();
        layouts::columns_at(&imp.config(), &infos, &widths, self.width() as f64)
    }

    // Filtering and sorting, like GtkFlowBox.

    /// Decide which children are shown, like `GtkFlowBox::set_filter_func`. It is called
    /// for every child now, for each child added, when a child says it `changed()` and on
    /// `invalidate_filter`. Children it filters out fade and shrink away while the others
    /// close the gap; children it lets back in grow in. They keep their selection (as in
    /// `GtkFlowBox`) but are skipped by keyboard navigation, `select_all`, the rubber band
    /// and accessibility (position in the set counts shown children only).
    ///
    /// With a bound model it is ignored, with a warning, as in `GtkFlowBox`: filter the
    /// model instead (`GtkFilterListModel`), and the container animates its changes.
    pub fn set_filter_func<F: Fn(&AnimatedLayoutItem) -> bool + 'static>(&self, filter_func: F) {
        self.imp().filter.replace(Some(Rc::new(filter_func)));
        self.imp().check_model_compat();
        self.imp().apply_filter_all();
    }

    /// Show every child again.
    pub fn unset_filter_func(&self) {
        self.imp().filter.take();
        self.imp().apply_filter_all();
    }

    /// The filter's outcome changed (say, the search text): filter every child again.
    pub fn invalidate_filter(&self) {
        if self.imp().filter.borrow().is_some() {
            self.imp().apply_filter_all();
        }
    }

    /// Order the children, like `GtkFlowBox::set_sort_func`. It sorts every child now, puts
    /// each child added where it sorts (the position given is ignored), and sorts again
    /// when a child says it `changed()` and on `invalidate_sort`. Children move to their
    /// new places. While it is set the order is the sort's: moves (`move_to`,
    /// `move_after`, `set_order`) do nothing and `reorder` (keyboard, drag) is refused
    /// unless a handler takes it, for example by changing what the sort compares and
    /// calling `invalidate_sort`.
    ///
    /// With a bound model it is ignored, with a warning, as in `GtkFlowBox`: sort the
    /// model instead (`GtkSortListModel`), and the container animates its changes.
    pub fn set_sort_func<F: Fn(&AnimatedLayoutItem, &AnimatedLayoutItem) -> Ordering + 'static>(&self, sort_func: F) {
        self.imp().sort.replace(Some(Rc::new(sort_func)));
        self.imp().check_model_compat();
        self.imp().apply_sort_all();
    }

    /// Stop sorting; the children stay in their current order.
    pub fn unset_sort_func(&self) {
        self.imp().sort.take();
    }

    /// What the sort compares changed: sort every child again.
    pub fn invalidate_sort(&self) {
        self.imp().apply_sort_all();
    }

    pub(crate) fn child_changed(&self, item: &AnimatedLayoutItem) {
        if self.imp().index_of(item.upcast_ref()).is_some() {
            self.imp().child_changed(item);
        }
    }

    /// The child being dragged to a new place (`reorderable`), once the drag started.
    pub fn dragged_child(&self) -> Option<AnimatedLayoutItem> {
        self.imp().reorder_drag.borrow().as_ref().filter(|d| d.active).map(|d| d.item.clone())
    }

    /// Where a child is drawn right now.
    pub fn position_of(&self, widget: &impl IsA<gtk::Widget>) -> Option<(f64, f64)> {
        let widget = widget.as_ref();
        self.imp().slots.borrow().iter().find(|s| s.matches(widget)).map(|s| (s.current.x, s.current.y))
    }

    /// Scroll the nearest scrollable ancestor so that the child's final place is in view.
    pub fn scroll_to(&self, widget: &impl IsA<gtk::Widget>) {
        if let Some(item) = self.item_for(widget) {
            self.imp().scroll_to_item(&item);
        }
    }

    /// Average time (ms) per animated frame spent snapshotting the children.
    pub fn avg_snapshot_ms(&self) -> f64 {
        let (us, n) = self.imp().snapshot_us.get();
        if n == 0 { 0.0 } else { us as f64 / n as f64 / 1000.0 }
    }

    pub fn is_animating(&self) -> bool {
        self.imp().moving.get()
    }

    /// Children being drawn as they fade out after removal.
    pub fn n_fading(&self) -> usize {
        self.imp().ghosts.borrow().len()
    }

    /// `reorder`: keyboard reordering asks to move `item` to `position`; return true if
    /// the handler did it (otherwise the container does).
    pub fn connect_reorder<F: Fn(&Self, &AnimatedLayoutItem, u32) -> bool + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "reorder",
            false,
            glib::closure_local!(move |layout: &Self, item: &AnimatedLayoutItem, position: u32| f(layout, item, position)),
        )
    }

    pub fn connect_child_activated<F: Fn(&Self, &AnimatedLayoutItem) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "child-activated",
            false,
            glib::closure_local!(move |layout: &Self, item: &AnimatedLayoutItem| f(layout, item)),
        )
    }

    // Selection (like GtkFlowBox).

    pub fn connect_selected_children_changed<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure("selected-children-changed", false, glib::closure_local!(move |layout: &Self| f(layout)))
    }

    /// The selected items, in child order (hidden ones included, as in GtkFlowBox).
    pub fn selected_children(&self) -> Vec<AnimatedLayoutItem> {
        self.imp().items().into_iter().filter(|i| i.is_selected()).collect()
    }

    /// Select a child (the app's widget or its item); in single and browse mode the
    /// others are unselected.
    pub fn select_child(&self, widget: &impl IsA<gtk::Widget>) {
        if let Some(item) = self.item_for(widget) {
            self.imp().select_child_internal(&item);
        }
    }

    pub fn unselect_child(&self, widget: &impl IsA<gtk::Widget>) {
        if let Some(item) = self.item_for(widget) {
            self.imp().unselect_child_internal(&item);
        }
    }

    /// Select every shown child (multiple mode only).
    pub fn select_all(&self) {
        let imp = self.imp();
        if imp.selection_mode.get() == gtk::SelectionMode::Multiple && imp.select_all_between(None, None, false) {
            imp.selection_changed();
        }
    }

    /// Unselect every child (not in browse mode, which always keeps one).
    pub fn unselect_all(&self) {
        let imp = self.imp();
        if imp.selection_mode.get() != gtk::SelectionMode::Browse && imp.unselect_all_internal() {
            imp.selection_changed();
        }
    }

    /// Items in child order.
    pub fn layout_children_items(&self) -> Vec<AnimatedLayoutItem> {
        self.imp().items()
    }

    /// Activation of an item (its `activate` signal: Enter, Space): select it, focus it,
    /// emit `child-activated`.
    pub(crate) fn activate_item(&self, item: &AnimatedLayoutItem) {
        if self.imp().index_of(item.upcast_ref()).is_some() {
            self.imp().select_and_activate(item);
        }
    }

    // List model.

    /// Fill the container from `model` and keep it in sync, like `GtkFlowBox::bind_model`:
    /// `create_widget_func` makes the widget for an item (return an `AnimatedLayoutItem`
    /// to set its span). The current children are removed; `None` unbinds. While bound,
    /// change the model rather than the container (the mutators refuse).
    pub fn bind_model<F: Fn(&glib::Object) -> gtk::Widget + 'static>(&self, model: Option<&impl IsA<gio::ListModel>>, create_widget_func: F) {
        let model = model.map(|m| m.as_ref().clone());
        let create: CreateWidget = Rc::new(create_widget_func);
        self.imp().bind_model(model, Some(create));
    }

    /// Unbind the model (the children are removed), like `bind_model(NULL, ...)`.
    pub fn unbind_model(&self) {
        self.imp().bind_model(None, None);
    }

    pub fn model(&self) -> Option<gio::ListModel> {
        self.imp().binding.borrow().as_ref().map(|b| b.model.clone())
    }

    /// Ask for `widget` to move to `position`, through the `reorder` signal, as keyboard
    /// reordering does: for an app's own drag to reorder, so a bound model (or a handler
    /// that keeps the order elsewhere) is updated the same way. True if someone moved it.
    pub fn request_reorder(&self, widget: &impl IsA<gtk::Widget>, position: u32) -> bool {
        match self.item_for(widget) {
            Some(item) => self.emit_by_name::<bool>("reorder", &[&item, &position]),
            None => false,
        }
    }

    // Scripted runs and tests: the same paths as the gestures, without input devices.

    /// A click at a point (container coordinates), as the click gesture handles it.
    #[doc(hidden)]
    pub fn script_click(&self, x: f64, y: f64, n_press: i32, modifiers: gdk::ModifierType) {
        let imp = self.imp();
        imp.press(n_press, x, y);
        if let Some(item) = imp.release_target(x, y) {
            imp.click(&item, modifiers.contains(gdk::ModifierType::CONTROL_MASK), modifiers.contains(gdk::ModifierType::SHIFT_MASK));
        }
        imp.pressed.take();
    }

    /// A rubber band from `from`: `script_rubberband_to` moves its end, `script_rubberband_end`
    /// lets go (or cancels, like Escape).
    #[doc(hidden)]
    pub fn script_rubberband_begin(&self, from: (f64, f64), modifiers: gdk::ModifierType) {
        if self.selection_mode() == gtk::SelectionMode::Multiple {
            self.imp().rubberband_begin(
                from.0,
                from.1,
                modifiers.contains(gdk::ModifierType::CONTROL_MASK),
                modifiers.contains(gdk::ModifierType::SHIFT_MASK),
            );
        }
    }

    #[doc(hidden)]
    pub fn script_rubberband_to(&self, to: (f64, f64)) {
        self.imp().rubberband_update(to.0, to.1);
    }

    #[doc(hidden)]
    pub fn script_rubberband_end(&self, apply: bool) {
        self.imp().rubberband_end(apply);
    }

    /// A press for a drag to reorder at `from` (container coordinates): true if it is on
    /// a child of a `reorderable` container. `script_drag_to` moves the pointer,
    /// `script_drag_end` lets go (`drop`) or cancels like Escape.
    #[doc(hidden)]
    pub fn script_drag_begin(&self, from: (f64, f64)) -> bool {
        self.imp().reorder_drag_begin(from.0, from.1)
    }

    #[doc(hidden)]
    pub fn script_drag_to(&self, to: (f64, f64)) {
        self.imp().reorder_drag_update(to.0, to.1);
    }

    #[doc(hidden)]
    pub fn script_drag_end(&self, drop: bool) {
        self.imp().reorder_drag_end(drop);
    }

    /// The rubber band's rectangle while one is dragged.
    pub fn rubberband_rect(&self) -> Option<Rect> {
        self.imp().rubberband.borrow().as_ref().map(|b| b.rect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64) -> Option<Rect> {
        Some(Rect { x, y, w: 100.0, h: 100.0 })
    }

    /// A 3-column grid: 0 1 2 / 3 (hidden) 5 / 6
    fn grid() -> Vec<Option<Rect>> {
        vec![r(0.0, 0.0), r(110.0, 0.0), r(220.0, 0.0), r(0.0, 110.0), None, r(110.0, 110.0), r(0.0, 220.0)]
    }

    #[test]
    fn left_and_right_step_through_the_order_and_mirror_for_rtl() {
        let g = grid();
        assert_eq!(reorder_target(&g, 1, Move::Right, false), Some(2));
        assert_eq!(reorder_target(&g, 1, Move::Left, false), Some(0));
        // Hidden children are skipped.
        assert_eq!(reorder_target(&g, 3, Move::Right, false), Some(5));
        assert_eq!(reorder_target(&g, 5, Move::Left, false), Some(3));
        // In right-to-left, the order runs leftwards: Left goes forward.
        assert_eq!(reorder_target(&g, 1, Move::Left, true), Some(2));
        assert_eq!(reorder_target(&g, 1, Move::Right, true), Some(0));
        // At the ends there is nowhere to go.
        assert_eq!(reorder_target(&g, 0, Move::Left, false), None);
        assert_eq!(reorder_target(&g, 6, Move::Right, false), None);
    }

    #[test]
    fn up_and_down_go_to_the_child_above_or_below() {
        let g = grid();
        assert_eq!(reorder_target(&g, 5, Move::Up, false), Some(1));
        assert_eq!(reorder_target(&g, 1, Move::Down, false), Some(5));
        assert_eq!(reorder_target(&g, 0, Move::Down, false), Some(3));
        assert_eq!(reorder_target(&g, 3, Move::Down, false), Some(6));
        // Nothing below column 3: the nearest row below, closest column.
        assert_eq!(reorder_target(&g, 2, Move::Down, false), Some(5));
        assert_eq!(reorder_target(&g, 0, Move::Up, false), None);
        assert_eq!(reorder_target(&g, 6, Move::Down, false), None);
    }

    #[test]
    fn start_and_end() {
        let g = grid();
        assert_eq!(reorder_target(&g, 5, Move::Start, false), Some(0));
        assert_eq!(reorder_target(&g, 5, Move::End, false), Some(6));
        assert_eq!(reorder_target(&g, 0, Move::Start, false), None);
    }

    #[test]
    fn cursor_moves_like_flowbox() {
        use gtk::MovementStep as Step;
        let g = grid();
        // Positions: through the order, skipping hidden children, mirrored for RTL.
        assert_eq!(cursor_target(&g, 3, Step::VisualPositions, 1, false, 100.0), Some(5));
        assert_eq!(cursor_target(&g, 3, Step::VisualPositions, 1, true, 100.0), Some(2));
        assert_eq!(cursor_target(&g, 0, Step::VisualPositions, 2, false, 100.0), Some(2));
        assert_eq!(cursor_target(&g, 0, Step::VisualPositions, -1, false, 100.0), None);
        // Lines: the child above or below.
        assert_eq!(cursor_target(&g, 5, Step::DisplayLines, -1, false, 100.0), Some(1));
        assert_eq!(cursor_target(&g, 0, Step::DisplayLines, 2, false, 100.0), Some(6));
        // Buffer ends: first and last shown child.
        assert_eq!(cursor_target(&g, 5, Step::BufferEnds, -1, false, 100.0), Some(0));
        assert_eq!(cursor_target(&g, 0, Step::BufferEnds, 1, false, 100.0), Some(6));
        // Pages: as far as a page goes, at least one line.
        assert_eq!(cursor_target(&g, 6, Step::Pages, -1, false, 250.0), Some(0));
        assert_eq!(cursor_target(&g, 6, Step::Pages, -1, false, 50.0), Some(3));
        assert_eq!(cursor_target(&g, 1, Step::Pages, 1, false, 500.0), Some(6));
        assert_eq!(cursor_target(&[], 0, Step::BufferEnds, 1, false, 100.0), None);
    }

    #[test]
    fn rubberband_selects_like_flowbox() {
        let before = [true, false, true, false];
        let under = [false, true, true, false];
        // No modifier: the band's children replace the selection.
        assert_eq!(rubberband_result(&before, &under, false, false), [false, true, true, false]);
        // Shift adds them.
        assert_eq!(rubberband_result(&before, &under, false, true), [true, true, true, false]);
        // Ctrl toggles them (with or without Shift).
        assert_eq!(rubberband_result(&before, &under, true, false), [true, true, false, false]);
        assert_eq!(rubberband_result(&before, &under, true, true), [true, true, false, false]);
    }

    #[test]
    fn ranges_run_either_way() {
        assert_eq!(range_between(5, Some(3), Some(1)), 1..=3);
        assert_eq!(range_between(5, None, None), 0..=4);
        assert_eq!(range_between(5, Some(2), None), 2..=4);
    }

    #[test]
    fn fade_goes_from_shown_to_gone() {
        assert_eq!(fade(SHOWN), (1.0, 1.0));
        assert_eq!(fade(0.0), (0.0, EXIT_SCALE));
        // Overshoot never draws past fully shown or below gone.
        assert_eq!(fade(120.0), (1.0, 1.0));
        assert_eq!(fade(-5.0), (0.0, EXIT_SCALE));
    }
}
