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
//! Profiling showed the cost of reflowing is painting, not layout: a child whose size
//! changes is re-snapshotted completely, while a child that only moves or is clipped
//! keeps its cached render nodes. With `gtk::Label` most of that is Pango re-shaping the
//! text at every new width; see `FastLabel`.

use std::cell::{Cell, RefCell};

use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

pub use crate::animated_layout_item::AnimatedLayoutItem;
use crate::layouts::{self, LayoutKind};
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

/// Opacity and scale for a visibility in percent.
fn fade(shown: f64) -> (f64, f64) {
    let p = (shown / SHOWN).clamp(0.0, 1.0);
    (p, EXIT_SCALE + (1.0 - EXIT_SCALE) * p)
}

mod imp {
    use std::sync::OnceLock;

    use glib::subclass::Signal;

    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::AnimatedLayout)]
    pub struct AnimatedLayout {
        pub(super) slots: RefCell<Vec<Slot>>,
        pub(super) ghosts: RefCell<Vec<Ghost>>,
        /// How children are arranged.
        #[property(get, set = Self::set_layout_kind, explicit_notify, builder(LayoutKind::Grid))]
        pub(super) layout_kind: Cell<LayoutKind>,
        /// Number of columns (Grid, Masonry, Featured).
        #[property(get, set = Self::set_columns, minimum = 1, maximum = 64, default = 4, explicit_notify)]
        pub(super) columns: Cell<u32>,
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
                size_mode: Cell::new(SizeMode::default()),
                spring_damping_ratio: Cell::new(0.75),
                spring_mass: Cell::new(1.0),
                spring_stiffness: Cell::new(300.0),
                time_scale: Cell::new(1.0),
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
                            layout.move_to(&item, position as usize);
                            Some(true.to_value())
                        })
                        .accumulator(|_hint, _acc, value| {
                            if value.get::<bool>().unwrap_or(false) {
                                std::ops::ControlFlow::Break(value.clone())
                            } else {
                                std::ops::ControlFlow::Continue(value.clone())
                            }
                        })
                        .build(),
                    // An item was activated with Enter or Space.
                    Signal::builder("child-activated")
                        .param_types([AnimatedLayoutItem::static_type()])
                        .run_last()
                        .build(),
                ]
            })
        }

        fn dispose(&self) {
            if let Some(id) = self.tick.take() {
                id.remove();
            }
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
                    // No width given: the height at the minimum width as minimum (the
                    // tallest, as children wrap), at the natural width as natural.
                    let min = self.compute_layout(min_w).1.ceil() as i32;
                    let nat = self.compute_layout(nat_w).1.ceil() as i32;
                    (min, nat.max(min), -1, -1)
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
                self.scroll_to_item_later(item);
            }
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
            let columns = columns.max(1);
            if self.columns.replace(columns) != columns {
                self.obj().queue_resize();
                self.obj().notify_columns();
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

        pub(super) fn params(&self) -> SpringParams {
            SpringParams::new(self.spring_damping_ratio.get(), self.spring_mass.get(), self.spring_stiffness.get())
        }

        /// The spring for fading in and out: like `params`, but without overshoot.
        fn fade_params(&self) -> SpringParams {
            SpringParams::new(self.spring_damping_ratio.get().max(1.0), self.spring_mass.get(), self.spring_stiffness.get())
        }

        fn animations_enabled(&self) -> bool {
            self.obj().settings().is_gtk_enable_animations()
        }

        pub(super) fn index_of(&self, widget: &gtk::Widget) -> Option<usize> {
            self.slots.borrow().iter().position(|s| s.matches(widget))
        }

        /// Add `widget` at index `at` (wrapped in an item unless it is one). `layout`
        /// sets the span; `None` keeps an item's own.
        pub(super) fn insert(&self, widget: &gtk::Widget, layout: Option<ChildLayout>, at: usize) -> Option<AnimatedLayoutItem> {
            let obj = self.obj();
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
            item.update_property(&[gtk::accessible::Property::KeyShortcuts(REORDER_SHORTCUTS)]);
            let mut slot = Slot::new(item.clone(), widget.clone(), wrapped);

            // Added back while its ghost is still fading: carry on from there.
            let ghost = {
                let mut ghosts = self.ghosts.borrow_mut();
                let found = ghosts.iter().position(|g| g.widget.upgrade().as_ref() == Some(widget));
                found.map(|n| ghosts.remove(n))
            };
            if let Some(ghost) = ghost {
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

            let mut slots = self.slots.borrow_mut();
            let at = at.min(slots.len());
            let sibling = at.checked_sub(1).map(|n| slots[n].item.clone());
            slots.insert(at, slot);
            drop(slots);
            item.insert_after(&*obj, sibling.as_ref());
            obj.queue_resize();
            Some(item)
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

        pub(super) fn remove_index(&self, index: usize) {
            let obj = self.obj();
            let slot = self.slots.borrow_mut().remove(index);
            let item = slot.item.clone();

            // Keep drawing a picture of it while it fades away where it is now.
            if self.animations_enabled() && obj.is_mapped() && slot.placed && item.is_laid_out() && item.is_mapped() {
                let image = gtk::WidgetPaintable::new(Some(&item)).current_image();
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

            // Focus was in the removed item: keyboard users stay where they were, on
            // the item that takes its place (or the one before it).
            let had_focus = obj.focus_child().as_ref() == Some(item.upcast_ref());
            item.unparent();
            if slot.wrapped {
                item.set_child(None::<&gtk::Widget>);
            }
            if had_focus {
                let slots = self.slots.borrow();
                let next = slots[index.min(slots.len())..].iter().chain(slots[..index.min(slots.len())].iter().rev());
                if let Some(next) = next.map(|s| s.item.clone()).find(|i| i.is_laid_out()) {
                    drop(slots);
                    next.grab_focus();
                }
            }
            obj.queue_resize();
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
            layouts::width_range(self.layout_kind.get(), &infos, self.columns.get(), &widths)
        }

        /// Lookahead: the final rectangle of every child for `width` (in child order;
        /// `None` for hidden children) and the total height.
        pub(super) fn compute_layout(&self, width: f64) -> (Vec<Option<Rect>>, f64) {
            let slots = self.slots.borrow();
            let shown: Vec<usize> = (0..slots.len()).filter(|&n| slots[n].item.is_laid_out()).collect();
            let infos: Vec<ChildLayout> = shown.iter().map(|&n| slots[n].item.child_layout()).collect();
            let height = |k: usize, w: f64| {
                let (min, nat, _, _) = slots[shown[k]].item.measure(gtk::Orientation::Vertical, w as i32);
                (min as f64, nat as f64)
            };
            let (rects, total) = layouts::compute(self.layout_kind.get(), &infos, self.columns.get(), width, &height);
            let rtl = self.obj().direction() == gtk::TextDirection::Rtl;
            let mut result = vec![None; slots.len()];
            for (n, r) in shown.into_iter().zip(rects) {
                result[n] = Some(if rtl { Rect { x: width - r.x - r.w, ..r } } else { r });
            }
            (result, total)
        }

        /// Approach: retarget springs that got a new target, then place every child.
        fn layout_and_place(&self, width: i32) {
            let p = self.params();
            let now = self.now.get();
            let width_changed = self.last_width.replace(width) != width;
            let animate = self.animations_enabled() && !width_changed;
            let size_mode = self.size_mode.get();

            let targets = self.compute_layout(width as f64).0;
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
                let min_w = slot.item.measure(gtk::Orientation::Horizontal, -1).0 as f64;
                let aw = aw.max(min_w).ceil();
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
            obj.emit_by_name::<bool>("reorder", &[&item, &(to as u32)]);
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
                    for (adjustment, start, size) in [
                        (scrollable.vadjustment(), p.y() as f64, rect.h),
                        (scrollable.hadjustment(), p.x() as f64, rect.w),
                    ] {
                        let Some(adjustment) = adjustment else { continue };
                        // With the spacing around it, so it doesn't sit flush on the edge.
                        let margin = layouts::SPACING.min((adjustment.page_size() - size) / 2.0).max(0.0);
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
        let at = self.imp().slots.borrow().len();
        self.imp().insert(widget.as_ref(), Some(layout), at)
    }

    pub fn prepend(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout) -> Option<AnimatedLayoutItem> {
        self.imp().insert(widget.as_ref(), Some(layout), 0)
    }

    /// Add `widget` at `position` (-1 or past the end: at the end).
    pub fn insert(&self, widget: &impl IsA<gtk::Widget>, position: i32, layout: ChildLayout) -> Option<AnimatedLayoutItem> {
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
        let at = sibling.and_then(|s| self.imp().index_of(s.as_ref())).map_or(0, |n| n + 1);
        self.imp().insert(widget.as_ref(), Some(layout), at)
    }

    /// Move `widget` after `sibling` (`None`: to the start); it animates to its new place.
    pub fn move_after(&self, widget: &impl IsA<gtk::Widget>, sibling: Option<&impl IsA<gtk::Widget>>) {
        let imp = self.imp();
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
        if let Some(from) = self.imp().index_of(widget.as_ref()) {
            self.imp().move_index(from, position);
        }
    }

    /// Put the children in this order (all must be children already).
    pub fn set_order<'a>(&self, order: impl IntoIterator<Item = &'a gtk::Widget>) {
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
        match self.imp().index_of(widget.as_ref()) {
            Some(index) => self.imp().remove_index(index),
            None => glib::g_critical!("AnimatedLayout", "Tried to remove a widget that isn't a child"),
        }
    }

    pub fn remove_all(&self) {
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

    /// Pin a child at a position (drag), or `None` to let it settle into its slot.
    pub fn set_pinned(&self, widget: &impl IsA<gtk::Widget>, position: Option<(f64, f64)>) {
        let widget = widget.as_ref();
        if let Some(slot) = self.imp().slots.borrow_mut().iter_mut().find(|s| s.matches(widget)) {
            slot.pinned = position;
        }
        self.queue_allocate();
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
    fn fade_goes_from_shown_to_gone() {
        assert_eq!(fade(SHOWN), (1.0, 1.0));
        assert_eq!(fade(0.0), (0.0, EXIT_SCALE));
        // Overshoot never draws past fully shown or below gone.
        assert_eq!(fade(120.0), (1.0, 1.0));
        assert_eq!(fade(-5.0), (0.0, EXIT_SCALE));
    }
}
