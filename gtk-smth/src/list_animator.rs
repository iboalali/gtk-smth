//! `ListAnimator`: animates a stock `GtkListView` or `GtkGridView` from outside, the way
//! Android's `ItemAnimator` animates a `RecyclerView`.
//!
//! GTK keeps doing everything a list view does: it creates widgets only for the rows near
//! the visible part and recycles them, scrolls, selects (clicks, keyboard, rubber band),
//! moves keyboard focus, draws sections, and gives assistive technologies the list. The
//! animator only changes where rows are *drawn* for a moment after a change:
//!
//! - **Before** the list view hears of a change to its model (the animator puts a
//!   pass-through model, [`ListAnimatorModel`], under it), the animator notes where every
//!   row is drawn, keyed by the row's *item* (rows are recycled, so a row widget says
//!   nothing about which item it shows next), and takes a picture of each row.
//! - **After** the list view has laid the rows out again (the animator is the list view's
//!   ancestor, so its own allocation runs right after the list view's), every row whose
//!   item was drawn somewhere else gets a transform from the old place to the new one,
//!   sprung to zero with the crate's springs. New items grow and fade in. Items that went
//!   away are drawn as their pictures, fading and shrinking on the animator's own layer
//!   above the scrolled window. Items that moved out of view slide out as pictures; items
//!   that come into view from further away slide in from the edge they come from.
//! - Rows the list view creates while an animation runs (scrolling, the gap a removal
//!   leaves) start mid-flight, from where the change would have put them.
//!
//! The transform goes on the list view's own row widget (`GtkListItemWidget`), so the row's
//! selection and hover background, its focus ring and its click area move with it. GTK
//! resets that transform whenever the list view lays its rows out (scrolling does); the
//! animator puts it back in the same frame.
//!
//! What it needs: a `GtkListView` or `GtkGridView` inside the animator (usually in a
//! `GtkScrolledWindow` that is the animator's child), with `GtkSignalListItemFactory`s (the
//! animator connects to their `bind` and `unbind` to learn which row shows which item;
//! relm4's typed views use them too). [`ListAnimator::set_list`] wraps the list view's
//! model; the app keeps its own selection model and items.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::channel::Channel;
use crate::departure::{Departure, Source};
use crate::flight::BoxChannels;
use crate::layout_manager::Rect;
use crate::list_animator_model::{Change, ListAnimatorModel};
use crate::resolve::edge_place;
use crate::transition_layer::TransitionLayer;
use crate::motion::{self, AnimationClock, Curve, EasingPreset, MotionLevel, Preset};
use crate::spring::SpringParams;
use crate::timed::{Easing, TimedParams};

/// `shown` runs from 0 (gone) to this (fully there); percent, so the springs' settle
/// threshold (0.1) is fine-grained enough.
const SHOWN: f64 = 100.0;
/// Offsets below this (pixels) don't animate.
const MIN_MOVE: f64 = 0.5;
/// How far a row flying in is put aside (to the left) while the animator draws it in
/// flight: out of every clip, so the list view draws nothing at its place. A power of
/// two, so moving it back is exact.
const PARK: f64 = 65536.0;

/// Opacity for a `shown` value. Rows only fade in and out, like Android's
/// `DefaultItemAnimator`: scaling a row draws its text anew every frame, which measured as
/// the largest cost in a long list (see the repository's TODO).
fn fade(shown: f64) -> f64 {
    (shown / SHOWN).clamp(0.0, 1.0)
}

/// An object's identity while a reference to it is held somewhere.
type Ptr = usize;

fn ptr(object: &glib::Object) -> Ptr {
    object.as_ptr() as Ptr
}

/// What a row shows: an item, or the header of the section that starts with an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Row(Ptr),
    Header(Ptr),
}

/// A row the list view has bound: a `GtkListItem` (or `GtkListHeader`) and what we know
/// about its widget.
struct Bound {
    /// The `GtkListItem` or `GtkListHeader`.
    object: glib::Object,
    /// What it shows, from `bind`; holds the item.
    item: Option<glib::Object>,
    header: bool,
    /// The last change generation this row was looked at in.
    seen: u64,
    /// Where the list view put the row widget (its allocation in list coordinates).
    base: Option<Rect>,
    /// Where the row's content origin and a second point ended up after we last moved it,
    /// to tell whether the list view has laid it out again since.
    applied: Option<[f32; 4]>,
    /// We changed its transform or opacity.
    touched: bool,
    /// The list view's row widget, once found (it owns the list item, so it never
    /// changes).
    row: OnceCell<glib::WeakRef<gtk::Widget>>,
}

impl Bound {
    fn key(&self) -> Option<Key> {
        let item = ptr(self.item.as_ref()?);
        Some(if self.header { Key::Header(item) } else { Key::Row(item) })
    }

    fn widget(&self) -> Option<gtk::Widget> {
        if let Some(row) = self.row.get() {
            return row.upgrade();
        }
        let child = match self.object.downcast_ref::<gtk::ListItem>() {
            Some(item) => item.child(),
            None => self.object.downcast_ref::<gtk::ListHeader>()?.child(),
        };
        let row = child?.parent()?;
        let _ = self.row.set(row.downgrade());
        Some(row)
    }

    /// The item's position (a header: its section's first item).
    fn position(&self) -> u32 {
        match self.object.downcast_ref::<gtk::ListItem>() {
            Some(item) => item.position(),
            None => self.object.downcast_ref::<gtk::ListHeader>().map_or(0, |h| h.start()),
        }
    }

    /// Whether the list view still has the row (it unparents rows it lets go of; one kept
    /// alive elsewhere is `unbind`ed only when disposed).
    fn alive(&self) -> bool {
        match self.row.get() {
            Some(row) => row.upgrade().is_some_and(|r| r.parent().is_some()),
            None => true,
        }
    }
}

/// A running animation of one item's row, as an offset from where the list view puts it.
#[derive(Clone, Debug)]
struct Anim {
    dx: Channel,
    dy: Channel,
    shown: Channel,
}

impl Anim {
    fn still() -> Self {
        Self { dx: Channel::at_rest(0.0), dy: Channel::at_rest(0.0), shown: Channel::at_rest(SHOWN) }
    }

    fn offset(&self, now: f64) -> (f64, f64) {
        (self.dx.value(now), self.dy.value(now))
    }

    fn settled(&self, now: f64) -> bool {
        self.dx.is_settled(now) && self.dy.is_settled(now) && self.shown.is_settled(now)
    }
}

/// A picture of a row whose item went away or out of view, drawn above the list.
struct Ghost {
    key: Key,
    /// The item it was a row of: the key is its address, which a new item may get once
    /// this one is freed (that one is another item, which doesn't take the ghost over).
    item: glib::WeakRef<glib::Object>,
    /// A texture of the row (drawn once, so a fading picture costs one textured quad).
    image: gdk::Paintable,
    /// Where it was, in list coordinates, at scroll position `scroll`.
    rect: Rect,
    scroll: (f64, f64),
    dx: Channel,
    dy: Channel,
    shown: Channel,
}

impl Ghost {
    fn settled(&self, now: f64) -> bool {
        self.dx.is_settled(now) && self.dy.is_settled(now) && self.shown.is_settled(now)
    }

    /// Where it is drawn now, in list coordinates.
    fn drawn(&self, now: f64, scroll: (f64, f64)) -> Rect {
        Rect::new(
            self.rect.x + self.dx.value(now) - (scroll.0 - self.scroll.0),
            self.rect.y + self.dy.value(now) - (scroll.1 - self.scroll.1),
            self.rect.w,
            self.rect.h,
        )
    }
}

/// An item flying into the list from elsewhere (another list, an `AnimatedContainer`, a
/// `Departure`), drawn above everything (through the `TransitionLayer` above the
/// animator, if there is one) until it lands in its row.
struct Arrival {
    key: Key,
    item: glib::WeakRef<glib::Object>,
    /// The box drawn, in content coordinates (list coordinates plus the scroll position,
    /// so scrolling moves it with the rows).
    geo: BoxChannels,
    shown: Channel,
    /// Where it left from (content coordinates): it is seen between there and the list.
    from: Rect,
    /// What it looks like without a row: the picture of where it left, then the last
    /// drawing of its row.
    picture: Option<gdk::Paintable>,
    /// The item's position in the model, for where its row is when it has none.
    position: Option<u32>,
    /// Heading for its row (it has one, laid out), not for the edge of the list.
    to_row: bool,
    /// Only a picture fading out where it left (reduced motion).
    leaving: bool,
    /// It left an `AnimatedContainer` in the middle of a content crossfade
    /// (`content-fade`): its old look goes on fading into the row here.
    look: Option<ArrivalLook>,
}

/// The old look of an item that left in the middle of a content crossfade, and the
/// crossfade going on into its row.
struct ArrivalLook {
    /// As it was drawn in its box when it left (its size is that box's).
    old: crate::picture::Picture,
    mode: crate::ContentFade,
    /// From 0 to `SHOWN`, on the curve for fading.
    progress: Channel,
}

impl Arrival {
    fn settled(&self, now: f64) -> bool {
        self.geo.is_settled(now) && self.shown.is_settled(now) && self.look.as_ref().is_none_or(|l| l.progress.is_settled(now))
    }

    /// Where it is drawn now, in list coordinates.
    fn drawn(&self, now: f64, scroll: (f64, f64)) -> Rect {
        let r = self.geo.rect_at(now);
        Rect::new(r.x - scroll.0, r.y - scroll.1, r.w, r.h)
    }
}

/// A departure claimed for an item put into the model in this main loop turn, resolved
/// in the next layout pass.
struct Incoming {
    item: glib::Object,
    departure: Departure,
    /// The picture the place it left would have drawn there (taken away: it flies).
    picture: Option<gdk::Paintable>,
    /// Fly it (full motion, and the list can see where it was); otherwise it fades in.
    fly: bool,
}

/// The position after `steps` of `item`, which they put in.
fn added_position(steps: &[Step], item: Ptr) -> Option<u32> {
    let j = steps.iter().rposition(|s| s.added_index(item).is_some())?;
    let q = steps[j].position + steps[j].added_index(item)?;
    new_position(&steps[j + 1..], item, q)
}

fn shift(r: Rect, by: (f64, f64)) -> Rect {
    Rect::new(r.x + by.0, r.y + by.1, r.w, r.h)
}

/// Where rows were drawn just before a change (or a resize).
struct Capture {
    /// Drawn place, position in the model, picture.
    rows: HashMap<Key, (Rect, u32, Option<gdk::Paintable>)>,
    /// The item each row showed.
    items: HashMap<Key, glib::WeakRef<glib::Object>>,
    /// The model's changes since, in order; `None` for a resize.
    steps: Option<Vec<Step>>,
    view: Rect,
}

/// One change of the model: the items it took out at `position` and the ones it put
/// in there. (Holding the ones taken out keeps their addresses from going to new items
/// while they are looked up.)
struct Step {
    position: u32,
    removed: Vec<glib::Object>,
    added: Vec<glib::Object>,
    removed_at: OnceCell<HashMap<Ptr, u32>>,
    added_at: OnceCell<HashMap<Ptr, u32>>,
}

impl Step {
    fn new(change: &Change<'_>) -> Self {
        Self { position: change.position, removed: change.removed.to_vec(), added: change.added.to_vec(), removed_at: OnceCell::new(), added_at: OnceCell::new() }
    }

    fn removed_index(&self, item: Ptr) -> Option<u32> {
        index_in(&self.removed, &self.removed_at, item)
    }

    fn added_index(&self, item: Ptr) -> Option<u32> {
        index_in(&self.added, &self.added_at, item)
    }
}

/// Where `item` is in `items` (the last place if it is there twice), through `index`
/// once `items` is long.
fn index_in(items: &[glib::Object], index: &OnceCell<HashMap<Ptr, u32>>, item: Ptr) -> Option<u32> {
    if items.len() <= 32 {
        return items.iter().rposition(|o| ptr(o) == item).map(|n| n as u32);
    }
    index.get_or_init(|| items.iter().enumerate().map(|(i, o)| (ptr(o), i as u32)).collect()).get(&item).copied()
}

/// The position before `steps` of `item`, at `position` after them; `None` if they put
/// it in new.
fn old_position(steps: &[Step], item: Ptr, position: u32) -> Option<u32> {
    let mut p = position;
    let mut i = steps.len();
    while i > 0 {
        i -= 1;
        let s = &steps[i];
        let (removed, added) = (s.removed.len() as u32, s.added.len() as u32);
        if p < s.position {
            continue;
        }
        if p >= s.position + added {
            p = p - added + removed;
            continue;
        }
        // Put in by this step: back from where this one or an earlier one took it out.
        let (j, k) = (0..=i).rev().find_map(|j| Some((j, steps[j].removed_index(item)?)))?;
        p = steps[j].position + k;
        i = j;
    }
    Some(p)
}

/// The position after `steps` of `item`, at `position` before them; `None` if they took
/// it out.
fn new_position(steps: &[Step], item: Ptr, position: u32) -> Option<u32> {
    let mut q = position;
    let mut i = 0;
    while i < steps.len() {
        let s = &steps[i];
        let (removed, added) = (s.removed.len() as u32, s.added.len() as u32);
        if q < s.position {
            i += 1;
            continue;
        }
        if q >= s.position + removed {
            q = q - removed + added;
            i += 1;
            continue;
        }
        // Taken out by this step: on from where this one or a later one put it back.
        let (j, k) = (i..steps.len()).find_map(|j| Some((j, steps[j].added_index(item)?)))?;
        q = steps[j].position + k;
        i = j + 1;
    }
    Some(q)
}

/// The last change, kept while its animations run, for rows created mid-flight.
struct Record {
    generation: u64,
    start: f64,
    steps: Vec<Step>,
    lattice: Option<Lattice>,
    /// The list's scroll position right after the change was laid out.
    scroll: (f64, f64),
    view: Rect,
}

/// Guesses where an item at a position is (or was) drawn from the rows that are: the rows
/// sit on a grid of `cols` columns (1 in a list view) and lines a fixed distance apart, as
/// in a `GtkGridView`; a `GtkListView` with rows of different heights gets the mean
/// distance. Positions near a known row are guessed best.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Lattice {
    vertical: bool,
    rtl: bool,
    /// The columns' starts across the main direction, smallest first.
    crosses: Vec<f64>,
    /// Main-direction distance from one line to the next (negative when positions run
    /// backwards, as in a horizontal list right to left).
    pitch: f64,
    /// Known positions and their main-direction start, by position.
    known: Vec<(u32, f64)>,
}

impl Lattice {
    /// From rows' positions and outer boxes. `None` without rows.
    pub(crate) fn new(rows: &[(u32, Rect)], vertical: bool, rtl: bool) -> Option<Self> {
        if rows.is_empty() {
            return None;
        }
        let main = |r: &Rect| if vertical { r.y } else { r.x };
        let cross = |r: &Rect| if vertical { r.x } else { r.y };
        let mut crosses: Vec<f64> = Vec::new();
        for (_, r) in rows {
            let c = cross(r);
            if !crosses.iter().any(|&k| (k - c).abs() < 1.0) {
                crosses.push(c);
            }
        }
        crosses.sort_by(f64::total_cmp);
        let cols = crosses.len() as u32;
        let mut known: Vec<(u32, f64)> = rows.iter().map(|(i, r)| (*i, main(r))).collect();
        known.sort_by_key(|k| k.0);
        known.dedup_by_key(|k| k.0);
        let (first, last) = (known[0], known[known.len() - 1]);
        let lines = (last.0 / cols) as f64 - (first.0 / cols) as f64;
        let pitch = if lines > 0.0 {
            (last.1 - first.1) / lines
        } else {
            // One line: a row's own size is the best guess.
            rows.iter().map(|(_, r)| if vertical { r.h } else { r.w }).fold(0.0, f64::max)
        };
        Some(Self { vertical, rtl, crosses, pitch, known })
    }

    pub(crate) fn columns(&self) -> usize {
        self.crosses.len()
    }

    /// The guessed top left corner of the item at `position`.
    pub(crate) fn estimate(&self, position: u32) -> (f64, f64) {
        let cols = self.crosses.len() as u32;
        let near = match self.known.binary_search_by_key(&position, |k| k.0) {
            Ok(n) => self.known[n],
            Err(n) => {
                let below = n.checked_sub(1).map(|k| self.known[k]);
                let above = self.known.get(n).copied();
                match (below, above) {
                    (Some(b), Some(a)) => {
                        if position - b.0 <= a.0 - position {
                            b
                        } else {
                            a
                        }
                    }
                    (Some(b), None) => b,
                    (None, Some(a)) => a,
                    (None, None) => unreachable!("a lattice has known positions"),
                }
            }
        };
        let main = near.1 + ((position / cols) as f64 - (near.0 / cols) as f64) * self.pitch;
        let col = (position % cols) as usize;
        let rank = if self.rtl && self.vertical { self.crosses.len() - 1 - col } else { col };
        let cross = self.crosses[rank];
        if self.vertical { (cross, main) } else { (main, cross) }
    }
}

/// Keep a guessed place within one row's size of the view, so a row coming from far away
/// slides in from the edge instead of racing across thousands of pixels. Returns whether
/// the place is outside the view.
fn clamp_outside(place: &mut (f64, f64), size: (f64, f64), view: Rect, vertical: bool) -> bool {
    let (p, s, len) = if vertical { (&mut place.1, size.1, view.h) } else { (&mut place.0, size.0, view.w) };
    if *p >= len {
        *p = len;
        true
    } else if *p + s <= 0.0 {
        *p = -s;
        true
    } else {
        false
    }
}

mod imp {
    use super::*;

    pub struct ListAnimator {
        /// The widget inside, usually a `GtkScrolledWindow` with the list view.
        pub(super) child: RefCell<Option<gtk::Widget>>,
        /// The `GtkListView` or `GtkGridView` to animate, somewhere inside `child`.
        pub(super) list: RefCell<Option<gtk::Widget>>,
        /// Animation speed: 1 is normal, 0.2 a fifth (to watch), 0 stops them.
        pub(super) time_scale: Cell<f64>,
        pub(super) spring: Cell<SpringParams>,
        /// A timed curve instead of the spring: duration (ms, 0 for the spring) and easing.
        pub(super) timed_duration: Cell<u32>,
        pub(super) timed_easing: Cell<Easing>,
        pub(super) model: RefCell<Option<ListAnimatorModel>>,
        /// Handlers on the list view, and on its factories (with the factory).
        pub(super) list_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) factory_handlers: RefCell<Vec<(glib::Object, Vec<glib::SignalHandlerId>)>>,
        /// `value-changed` handlers on the list view's adjustments.
        pub(super) adjustment_handlers: RefCell<Vec<(gtk::Adjustment, glib::SignalHandlerId)>>,
        pub(super) bound: RefCell<HashMap<Ptr, Bound>>,
        pub(super) anims: RefCell<HashMap<Key, Anim>>,
        pub(super) ghosts: RefCell<Vec<Ghost>>,
        pub(super) capture: RefCell<Option<Capture>>,
        pub(super) record: RefCell<Option<Record>>,
        pub(super) generation: Cell<u64>,
        /// Animation time (frame time scaled by `time_scale`).
        pub(super) clock: RefCell<AnimationClock>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) last_size: Cell<(i32, i32)>,
        pub(super) drawn_size: Cell<(i32, i32)>,
        pub(super) warned: Cell<bool>,
        /// Setting the factory again to have rows bound again (our own notify handler
        /// stays out of it).
        pub(super) rebinding: Cell<bool>,
        /// The rebind after the list view changed a factory, run once its setter has
        /// returned (see `connect_factories`).
        pub(super) pending_rebind: RefCell<Option<glib::SourceId>>,
        /// Items from elsewhere fly in (the `accept-arrivals` property).
        pub(super) accept_arrivals: Cell<bool>,
        /// `arrive_with`: the departure for the first item put in during it.
        pub(super) arriving: RefCell<Option<Departure>>,
        pub(super) arrived: RefCell<Option<glib::Object>>,
        pub(super) incoming: RefCell<Vec<Incoming>>,
        pub(super) arrivals: RefCell<Vec<Arrival>>,
        /// Items taken out here that fly on elsewhere: no picture of them is left.
        pub(super) flown: RefCell<Vec<glib::WeakRef<glib::Object>>>,
        /// The layer the flights are drawn in.
        pub(super) flight_layer: RefCell<Option<glib::WeakRef<TransitionLayer>>>,
    }

    impl Default for ListAnimator {
        fn default() -> Self {
            Self {
                child: RefCell::default(),
                list: RefCell::default(),
                time_scale: Cell::new(1.0),
                spring: Cell::new(Preset::Layout.params()),
                timed_duration: Cell::new(0),
                timed_easing: Cell::new(Easing::EMPHASIZED),
                model: RefCell::default(),
                list_handlers: RefCell::default(),
                factory_handlers: RefCell::default(),
                adjustment_handlers: RefCell::default(),
                bound: RefCell::default(),
                anims: RefCell::default(),
                ghosts: RefCell::default(),
                capture: RefCell::default(),
                record: RefCell::default(),
                generation: Cell::new(0),
                clock: RefCell::new(AnimationClock::new()),
                tick: RefCell::default(),
                last_size: Cell::new((0, 0)),
                drawn_size: Cell::new((-1, -1)),
                warned: Cell::new(false),
                rebinding: Cell::new(false),
                pending_rebind: RefCell::default(),
                accept_arrivals: Cell::new(true),
                arriving: RefCell::default(),
                arrived: RefCell::default(),
                incoming: RefCell::default(),
                arrivals: RefCell::default(),
                flown: RefCell::default(),
                flight_layer: RefCell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ListAnimator {
        const NAME: &'static str = "SmthListAnimator";
        type Type = super::ListAnimator;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Buildable,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("listanimator");
            // Not in the accessibility tree itself: the list view is what matters.
            klass.set_accessible_role(gtk::AccessibleRole::Generic);
        }
    }

    impl ObjectImpl for ListAnimator {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPS: std::sync::OnceLock<Vec<glib::ParamSpec>> = std::sync::OnceLock::new();
            PROPS.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<gtk::Widget>("child").explicit_notify().build(),
                    glib::ParamSpecObject::builder::<gtk::Widget>("list").explicit_notify().build(),
                    glib::ParamSpecDouble::builder("time-scale").minimum(0.0).maximum(100.0).default_value(1.0).explicit_notify().build(),
                    glib::ParamSpecUInt::builder("timed-duration").maximum(60_000).default_value(0).explicit_notify().build(),
                    glib::ParamSpecEnum::builder_with_default("timed-easing", EasingPreset::Emphasized).explicit_notify().build(),
                    glib::ParamSpecBoolean::builder("accept-arrivals").default_value(true).explicit_notify().build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "child" => self.set_child(value.get().unwrap()),
                "list" => self.set_list(value.get().unwrap()),
                "time-scale" => self.set_time_scale(value.get().unwrap()),
                "timed-duration" => self.set_timed_duration(value.get().unwrap()),
                "timed-easing" => {
                    if let Some(easing) = value.get::<EasingPreset>().unwrap().easing() {
                        self.set_timed_easing(easing);
                    }
                }
                "accept-arrivals" => {
                    let value: bool = value.get().unwrap();
                    if self.accept_arrivals.replace(value) != value {
                        self.obj().notify("accept-arrivals");
                    }
                }
                _ => unreachable!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "child" => self.child.borrow().to_value(),
                "list" => self.list.borrow().to_value(),
                "time-scale" => self.time_scale.get().to_value(),
                "timed-duration" => self.timed_duration.get().to_value(),
                "timed-easing" => EasingPreset::for_easing(self.timed_easing.get()).to_value(),
                "accept-arrivals" => self.accept_arrivals.get().to_value(),
                _ => unreachable!(),
            }
        }

        fn dispose(&self) {
            self.set_list(None);
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    // A `<child>` in a `.ui` file is the child, as `set_child` makes it.
    impl BuildableImpl for ListAnimator {
        fn add_child(&self, builder: &gtk::Builder, child: &glib::Object, type_: Option<&str>) {
            match child.downcast_ref::<gtk::Widget>() {
                Some(widget) => self.set_child(Some(widget.clone())),
                None => self.parent_add_child(builder, child, type_),
            }
        }
    }

    impl WidgetImpl for ListAnimator {
        fn compute_expand(&self, hexpand: &mut bool, vexpand: &mut bool) {
            // Like any single-child container: expand as the child does.
            if let Some(child) = self.child.borrow().as_ref() {
                *hexpand = child.compute_expand(gtk::Orientation::Horizontal);
                *vexpand = child.compute_expand(gtk::Orientation::Vertical);
            }
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.child.borrow().as_ref().map_or(gtk::SizeRequestMode::ConstantSize, |c| c.request_mode())
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match self.child.borrow().as_ref() {
                Some(child) if child.should_layout() => child.measure(orientation, for_size),
                _ => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let old_size = self.last_size.replace((width, height));
            // Only a size that was drawn: no animation when the window first opens.
            if old_size != (width, height) && self.drawn_size.get() == old_size && self.capture.borrow().is_none() && self.moves() {
                // A grid view may get another column count: note where rows are. Only at
                // full motion: at reduced motion a re-layout caused by a resize alone
                // switches at once (crossfading every cell for a window drag would be more
                // motion, not less); model changes still crossfade.
                self.capture_rows(None);
            }
            let child = self.child.borrow().clone();
            if let Some(child) = child
                && child.should_layout()
            {
                child.allocate(width, height, baseline, None);
            }
            self.after_layout();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            self.drawn_size.set((obj.width(), obj.height()));
            if let Some(child) = self.child.borrow().as_ref() {
                obj.snapshot_child(child, snapshot);
            }
            self.snapshot_ghosts(snapshot);
            self.snapshot_arrivals(snapshot);
        }

        fn unmap(&self) {
            // Nothing is drawn while unmapped: finish everything.
            self.finish();
            self.parent_unmap();
        }
    }

    impl ListAnimator {
        /// The pictures of removed rows, over the list view.
        fn snapshot_ghosts(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let ghosts = self.ghosts.borrow();
            let list = self.list.borrow().clone();
            let (Some(list), false) = (list, ghosts.is_empty()) else { return };
            let Some(bounds) = list.compute_bounds(&*obj) else { return };
            let Some(origin) = list.compute_point(&*obj, &graphene::Point::new(0.0, 0.0)) else { return };
            let now = self.now();
            let scroll = scroll_of(&list);
            // Above the scrolled window, but only over the list view, as its rows are.
            snapshot.push_clip(&bounds);
            for ghost in ghosts.iter() {
                let opacity = fade(ghost.shown.value(now));
                if opacity <= 0.0 {
                    continue;
                }
                let r = ghost.drawn(now, scroll);
                snapshot.save();
                snapshot.translate(&graphene::Point::new(origin.x() + r.x as f32, origin.y() + r.y as f32));
                snapshot.push_opacity(opacity);
                ghost.image.snapshot(snapshot, r.w, r.h);
                snapshot.pop();
                snapshot.restore();
            }
            snapshot.pop();
        }

        /// Items flying in: above everything, through the layer above us if there is one
        /// (outside the clips of scrolled windows and pages on the way), otherwise here,
        /// on top. A row is drawn as itself (the list view's row widget, put aside so the
        /// list draws nothing at its place), at its own size and cut to the box in
        /// flight; without a row, the picture of it.
        fn snapshot_arrivals(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let list = self.list.borrow().clone();
            let mut arrivals = self.arrivals.borrow_mut();
            let drawn = list.as_ref().filter(|_| !arrivals.is_empty()).and_then(|list| {
                let bounds = list.compute_bounds(&*obj)?;
                let origin = list.compute_point(&*obj, &graphene::Point::new(0.0, 0.0))?;
                Some((list.clone(), bounds, origin))
            });
            let Some((list, bounds, origin)) = drawn else {
                if let Some(layer) = self.flight_layer.take().and_then(|l| l.upgrade()) {
                    layer.set_flight(obj.upcast_ref(), None);
                }
                return;
            };
            let layer = TransitionLayer::above(obj.upcast_ref());
            let target = if layer.is_some() { gtk::Snapshot::new() } else { snapshot.clone() };
            let now = self.now();
            let scroll = scroll_of(&list);
            let (ox, oy) = (origin.x() as f64, origin.y() as f64);
            let seen = Rect::new(bounds.x() as f64, bounds.y() as f64, bounds.width() as f64, bounds.height() as f64);
            let rows = self.arrival_rows(&list, &arrivals.iter().map(|a| a.key).collect());
            for a in arrivals.iter_mut() {
                let opacity = fade(a.shown.value(now));
                if a.to_row
                    && let Some(row) = rows.get(&a.key)
                    && let Some(p) = row.compute_point(&list, &graphene::Point::new(0.0, 0.0))
                {
                    // The row as the list view would draw it, from its own drawing.
                    let own = gtk::Snapshot::new();
                    own.translate(&graphene::Point::new(-p.x(), -p.y()));
                    list.snapshot_child(row, &own);
                    a.picture = own.to_paintable(Some(&graphene::Size::new(row.width() as f32, row.height() as f32)));
                }
                let row_drawn = a.to_row && !a.leaving && rows.contains_key(&a.key);
                if (a.picture.is_none() && a.look.is_none()) || opacity <= 0.0 {
                    continue;
                }
                let r = shift(a.drawn(now, scroll), (ox, oy));
                let from = shift(Rect::new(a.from.x - scroll.0, a.from.y - scroll.1, a.from.w, a.from.h), (ox, oy));
                let clip = from.union(&seen);
                target.push_clip(&graphene::Rect::new(clip.x as f32, clip.y as f32, clip.w as f32, clip.h as f32));
                target.save();
                target.translate(&graphene::Point::new(r.x as f32, r.y as f32));
                target.push_opacity(opacity);
                // In the middle of a content crossfade when it left: its old look goes on
                // fading into the row, scaled to the box as it moves.
                let (old, new) = a.look.as_ref().map_or((0.0, 1.0), |l| l.mode.opacities((l.progress.value(now) / SHOWN).clamp(0.0, 1.0)));
                let draw_new = |target: &gtk::Snapshot| {
                    let Some(picture) = a.picture.as_ref().filter(|_| new > 0.0) else { return };
                    if new < 1.0 {
                        target.push_opacity(new);
                    }
                    if row_drawn {
                        // At its own size, cut to the box.
                        target.push_clip(&graphene::Rect::new(0.0, 0.0, r.w as f32, r.h as f32));
                        picture.snapshot(target, picture.intrinsic_width() as f64, picture.intrinsic_height() as f64);
                        target.pop();
                    } else {
                        picture.snapshot(target, r.w, r.h);
                    }
                    if new < 1.0 {
                        target.pop();
                    }
                };
                let draw_old = |target: &gtk::Snapshot| {
                    let Some(look) = a.look.as_ref().filter(|_| old > 0.0) else { return };
                    target.push_opacity(old);
                    target.save();
                    target.scale((r.w / look.old.size.0.max(1.0)) as f32, (r.h / look.old.size.1.max(1.0)) as f32);
                    look.old.snapshot(target);
                    target.restore();
                    target.pop();
                };
                if a.look.as_ref().is_none_or(|l| l.mode.new_on_top()) {
                    draw_old(&target);
                    draw_new(&target);
                } else {
                    draw_new(&target);
                    draw_old(&target);
                }
                target.pop();
                target.restore();
                target.pop();
            }
            if let Some(layer) = layer {
                layer.set_flight(obj.upcast_ref(), target.to_node());
                self.flight_layer.replace(Some(layer.downgrade()));
            }
        }

        /// The row widgets the list view laid out for items flying in, by key.
        fn arrival_rows(&self, list: &gtk::Widget, keys: &HashSet<Key>) -> HashMap<Key, gtk::Widget> {
            if keys.is_empty() {
                return HashMap::new();
            }
            self.bound
                .borrow()
                .values()
                .filter(|b| b.base.is_some() && b.key().is_some_and(|k| keys.contains(&k)))
                .filter_map(|b| Some((b.key()?, b.widget().filter(|w| w.parent().as_ref() == Some(list))?)))
                .collect()
        }
        pub(super) fn set_child(&self, child: Option<gtk::Widget>) {
            if *self.child.borrow() == child {
                return;
            }
            if let Some(old) = self.child.take() {
                old.unparent();
            }
            if let Some(child) = &child {
                child.set_parent(&*self.obj());
            }
            self.child.replace(child);
            self.obj().notify("child");
        }

        pub(super) fn set_time_scale(&self, value: f64) {
            if self.time_scale.replace(value) != value {
                self.clock.borrow_mut().set_time_scale(value);
                self.obj().notify("time-scale");
            }
        }

        pub(super) fn set_timed_duration(&self, ms: u32) {
            if self.timed_duration.replace(ms) != ms {
                self.obj().notify("timed-duration");
            }
        }

        pub(super) fn set_timed_easing(&self, easing: Easing) {
            if self.timed_easing.replace(easing) != easing {
                self.obj().notify("timed-easing");
            }
        }

        pub(super) fn timed(&self) -> Option<TimedParams> {
            let ms = self.timed_duration.get();
            (ms > 0).then(|| TimedParams::new(ms as f64 / 1000.0, self.timed_easing.get()))
        }

        /// The curve for moves: the timed curve if one is set, otherwise the spring.
        pub(super) fn curve(&self) -> Curve {
            match self.timed() {
                Some(t) => Curve::Timed(t),
                None => Curve::Spring(self.spring.get()),
            }
        }

        pub(super) fn now(&self) -> f64 {
            self.clock.borrow().now()
        }

        pub(super) fn set_list(&self, list: Option<gtk::Widget>) {
            if *self.list.borrow() == list {
                return;
            }
            if let Some(list) = &list
                && !(list.is::<gtk::ListView>() || list.is::<gtk::GridView>())
            {
                glib::g_critical!("ListAnimator", "ListAnimator animates a GtkListView or a GtkGridView, not a {}", list.type_().name());
                return;
            }
            self.finish();
            if let Some(old) = self.list.take() {
                for id in self.list_handlers.take() {
                    old.disconnect(id);
                }
                self.disconnect_factories();
                self.disconnect_adjustments();
                // Give the list view its own model back.
                if let Some(model) = self.model.take() {
                    model.set_hook(None);
                    let inner = model.model().and_then(|m| m.downcast::<gtk::SelectionModel>().ok());
                    if old.property::<Option<gtk::SelectionModel>>("model").as_ref() == Some(model.upcast_ref()) {
                        old.set_property("model", inner);
                    }
                }
            }
            self.bound.borrow_mut().clear();
            self.list.replace(list.clone());
            if let Some(list) = &list {
                self.wrap_model(list);
                self.connect_factories(list, false);
                let weak = self.obj().downgrade();
                let ids = vec![
                    list.connect_notify_local(Some("model"), move |list, _| {
                        if let Some(obj) = weak.upgrade() {
                            obj.imp().wrap_model(list);
                        }
                    }),
                    {
                        let weak = self.obj().downgrade();
                        list.connect_notify_local(Some("factory"), move |list, _| {
                            if let Some(obj) = weak.upgrade() {
                                obj.imp().connect_factories(list, true);
                            }
                        })
                    },
                ];
                let mut ids = ids;
                if list.find_property("header-factory").is_some() {
                    let weak = self.obj().downgrade();
                    ids.push(list.connect_notify_local(Some("header-factory"), move |list, _| {
                        if let Some(obj) = weak.upgrade() {
                            obj.imp().connect_factories(list, true);
                        }
                    }));
                }
                // While rows are moved, the list view lays them out again when it scrolls;
                // put the offsets back in the same frame.
                for name in ["hadjustment", "vadjustment"] {
                    let weak = self.obj().downgrade();
                    ids.push(list.connect_notify_local(Some(name), move |list, _| {
                        if let Some(obj) = weak.upgrade() {
                            obj.imp().watch_adjustments(list);
                        }
                    }));
                }
                self.list_handlers.replace(ids);
                self.watch_adjustments(list);
            }
            self.obj().notify("list");
        }

        /// Put a `ListAnimatorModel` between the list view and its model (again, if the
        /// app set a new one).
        fn wrap_model(&self, list: &gtk::Widget) {
            let current = list.property::<Option<gtk::SelectionModel>>("model");
            if let Some(current) = &current
                && let Some(ours) = current.downcast_ref::<ListAnimatorModel>()
                && self.model.borrow().as_ref() == Some(ours)
            {
                return;
            }
            if let Some(old) = self.model.take() {
                old.set_hook(None);
            }
            let Some(current) = current else { return };
            let model = match current.downcast::<ListAnimatorModel>() {
                Ok(model) => model,
                Err(current) => ListAnimatorModel::new(Some(&current)),
            };
            let weak = self.obj().downgrade();
            model.set_hook(Some(Rc::new(move |change: &Change<'_>| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().before_change(change);
                }
            })));
            self.model.replace(Some(model.clone()));
            if list.property::<Option<gtk::SelectionModel>>("model").as_ref() != Some(model.upcast_ref()) {
                list.set_property("model", &model);
            }
            // GTK announces a list as multiselectable only for a model that *is* a
            // GtkMultiSelection (gtklistview.c, gtkgridview.c): say it for the wrapped one.
            let multi = model.model().is_some_and(|m| m.is::<gtk::MultiSelection>());
            list.update_property(&[gtk::accessible::Property::MultiSelectable(multi)]);
        }

        fn disconnect_factories(&self) {
            if let Some(id) = self.pending_rebind.take() {
                id.remove();
            }
            for (factory, ids) in self.factory_handlers.take() {
                for id in ids {
                    factory.disconnect(id);
                }
            }
        }

        /// Learn which row shows which item from the factories' `bind` and `unbind`.
        ///
        /// `from_notify`: the list view just changed a factory and is still inside its
        /// setter. The rows it bound before we listened are then bound again only once
        /// the setter has returned: setting a factory again from inside its own
        /// notification can make the list view loop forever (GTK 4.22, a header factory
        /// over sections).
        fn connect_factories(&self, list: &gtk::Widget, from_notify: bool) {
            if self.rebinding.get() {
                return;
            }
            self.disconnect_factories();
            self.bound.borrow_mut().clear();
            let mut names = vec!["factory"];
            if list.find_property("header-factory").is_some() {
                names.push("header-factory");
            }
            let mut rebind = false;
            for &name in &names {
                let Some(factory) = list.property::<Option<gtk::ListItemFactory>>(name) else { continue };
                let Some(signals) = factory.downcast_ref::<gtk::SignalListItemFactory>() else {
                    if !self.warned.replace(true) {
                        glib::g_warning!(
                            "ListAnimator",
                            "ListAnimator needs a GtkSignalListItemFactory to know which row shows which item; the list's {name} is a {}",
                            factory.type_().name()
                        );
                    }
                    continue;
                };
                let header = name == "header-factory";
                let weak = self.obj().downgrade();
                let bind = signals.connect_bind(move |_, object| {
                    if let Some(obj) = weak.upgrade() {
                        obj.imp().bind(object, header);
                    }
                });
                let weak = self.obj().downgrade();
                let unbind = signals.connect_unbind(move |_, object| {
                    if let Some(obj) = weak.upgrade() {
                        obj.imp().unbind(object);
                    }
                });
                self.factory_handlers.borrow_mut().push((factory.clone().upcast(), vec![bind, unbind]));
                rebind = true;
            }
            // Rows and headers bound before we listened: have the list view bind them
            // again.
            if !rebind || list.first_child().is_none() {
                return;
            }
            if !from_notify {
                self.rebind(list, &names);
                return;
            }
            // (Before the next frame lays the rows out: the redraw's priority is lower.)
            let weak = self.obj().downgrade();
            let list = list.downgrade();
            let id = glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                let Some(obj) = weak.upgrade() else { return glib::ControlFlow::Break };
                let imp = obj.imp();
                imp.pending_rebind.take();
                if let Some(list) = list.upgrade()
                    && imp.list.borrow().as_ref() == Some(&list)
                {
                    imp.rebind(&list, &names);
                }
                glib::ControlFlow::Break
            });
            if let Some(old) = self.pending_rebind.replace(Some(id)) {
                old.remove();
            }
        }

        /// Set the list view's factories `names` again, so it binds its rows (and
        /// headers) again; our own notify handlers stay out of it.
        fn rebind(&self, list: &gtk::Widget, names: &[&'static str]) {
            self.rebinding.set(true);
            for &name in names {
                let factory = list.property::<Option<gtk::ListItemFactory>>(name);
                if factory.is_some() {
                    list.set_property(name, None::<gtk::ListItemFactory>);
                    list.set_property(name, factory);
                }
            }
            self.rebinding.set(false);
        }

        fn disconnect_adjustments(&self) {
            for (adj, id) in self.adjustment_handlers.take() {
                adj.disconnect(id);
            }
        }

        /// Watch the list view's adjustments (again, when it got others): the ones it
        /// no longer has are let go.
        fn watch_adjustments(&self, list: &gtk::Widget) {
            let current: Vec<gtk::Adjustment> = ["hadjustment", "vadjustment"].iter().filter_map(|name| list.property::<Option<gtk::Adjustment>>(name)).collect();
            let mut handlers = self.adjustment_handlers.borrow_mut();
            let old = std::mem::take(&mut *handlers);
            let (keep, drop): (Vec<_>, Vec<_>) = old.into_iter().partition(|(adj, _)| current.contains(adj));
            for (adj, id) in drop {
                adj.disconnect(id);
            }
            *handlers = keep;
            for adj in current {
                // Once per adjustment (both can be the same).
                if handlers.iter().any(|(a, _)| *a == adj) {
                    continue;
                }
                let weak = self.obj().downgrade();
                let id = adj.connect_value_changed(move |_| {
                    if let Some(obj) = weak.upgrade()
                        && (obj.imp().is_animating() || !obj.imp().ghosts.borrow().is_empty() || !obj.imp().arrivals.borrow().is_empty())
                    {
                        obj.queue_allocate();
                        obj.queue_draw();
                    }
                });
                handlers.push((adj, id));
            }
        }

        fn bind(&self, object: &glib::Object, header: bool) {
            let item = object.property::<Option<glib::Object>>("item");
            let mut bound = self.bound.borrow_mut();
            let entry = bound.entry(ptr(object)).or_insert_with(|| Bound {
                object: object.clone(),
                item: None,
                header,
                seen: 0,
                base: None,
                applied: None,
                touched: false,
                row: OnceCell::new(),
            });
            entry.item = item;
            entry.seen = 0;
            entry.applied = None;
        }

        fn unbind(&self, object: &glib::Object) {
            let removed = self.bound.borrow_mut().remove(&ptr(object));
            if let Some(b) = removed
                && b.touched
                && let Some(widget) = b.widget()
            {
                widget.set_opacity(1.0);
            }
        }

        pub(super) fn moves(&self) -> bool {
            motion::level(&*self.obj()) == MotionLevel::Full
        }

        fn vertical(&self, list: &gtk::Widget) -> bool {
            list.property::<gtk::Orientation>("orientation") == gtk::Orientation::Vertical
        }

        /// The outer box of `b`'s widget as drawn now, in list coordinates.
        fn drawn_rect(&self, b: &Bound, widget: &gtk::Widget, list: &gtk::Widget) -> Option<Rect> {
            let base = self.current_base(b, widget, list)?;
            if let Some(key) = b.key()
                && let Some(a) = self.arrivals.borrow().iter().find(|a| a.key == key && a.to_row && !a.leaving)
            {
                return Some(a.drawn(self.now(), scroll_of(list)));
            }
            let (dx, dy) = b.key().and_then(|k| self.anims.borrow().get(&k).map(|a| a.offset(self.now()))).unwrap_or((0.0, 0.0));
            Some(Rect::new(base.x + dx, base.y + dy, base.w, base.h))
        }

        /// Where the list view put `widget`: what we noted, unless it laid it out again.
        pub(super) fn current_base(&self, b: &Bound, widget: &gtk::Widget, list: &gtk::Widget) -> Option<Rect> {
            // The list view hides rows fully out of view and stops laying them out:
            // their allocation is stale.
            if widget.parent().as_ref() != Some(list) || !widget.is_child_visible() {
                return None;
            }
            if let (Some(base), Some(applied)) = (b.base, b.applied)
                && points(widget, list) == Some(applied)
            {
                return Some(base);
            }
            #[allow(deprecated)]
            let a = widget.allocation();
            Some(Rect::new(a.x() as f64, a.y() as f64, a.width() as f64, a.height() as f64))
        }

        /// Note where every row is drawn (and take its picture, for a model change).
        fn capture_rows(&self, change: Option<&Change<'_>>) {
            let Some(list) = self.list.borrow().clone() else { return };
            if !list.is_mapped() {
                return;
            }
            let mut rows = HashMap::new();
            let mut items = HashMap::new();
            for b in self.bound.borrow().values() {
                let (Some(key), Some(widget)) = (b.key(), b.widget()) else { continue };
                if !widget.is_mapped() {
                    continue;
                }
                let Some(rect) = self.drawn_rect(b, &widget, &list) else { continue };
                let image = change.map(|_| gtk::WidgetPaintable::new(Some(&widget)).current_image());
                rows.insert(key, (rect, b.position(), image));
                if let Some(item) = &b.item {
                    items.insert(key, item.downgrade());
                }
            }
            let view = Rect::new(0.0, 0.0, list.width() as f64, list.height() as f64);
            self.capture.replace(Some(Capture { rows, items, steps: change.map(|c| vec![Step::new(c)]), view }));
        }

        /// The model is about to change: note where rows are drawn, unless this main loop
        /// turn already did (rows then show other items than where they are drawn).
        fn before_change(&self, change: &Change<'_>) {
            if motion::level(&*self.obj()) == MotionLevel::Off {
                return;
            }
            let pending = match self.capture.borrow_mut().as_mut().and_then(|c| c.steps.as_mut()) {
                Some(steps) => {
                    steps.push(Step::new(change));
                    true
                }
                None => false,
            };
            if !pending {
                self.capture_rows(Some(change));
            }
            // Items taken out: another list or container that puts them in during this
            // main loop turn flies them from here. Items put in: from where they left.
            // (Only rows that are drawn: a change may take out thousands of items.)
            let drawn: HashSet<Key> = {
                let capture = self.capture.borrow();
                let arrivals = self.arrivals.borrow();
                capture.iter().flat_map(|c| c.rows.keys().copied()).chain(arrivals.iter().filter(|a| !a.leaving).map(|a| a.key)).collect()
            };
            for item in change.removed.iter().filter(|i| drawn.contains(&Key::Row(ptr(i)))) {
                if let Some(d) = self.departure_of_item(item) {
                    crate::departure::register(item, d);
                }
            }
            self.claim_arrivals(change.added);
            self.obj().queue_allocate();
        }

        /// Take the departures waiting for `added` (and the one `arrive_with` gives).
        fn claim_arrivals(&self, added: &[glib::Object]) {
            let obj = self.obj();
            let mut claimed = Vec::new();
            if let Some(first) = added.first()
                && let Some(d) = self.arriving.take()
            {
                self.arrived.replace(Some(first.clone()));
                claimed.push((first.clone(), d));
            }
            // (With `accept-arrivals` off they are taken all the same, and not used.)
            let by_key = crate::departure::claim_any(added);
            if self.accept_arrivals.get() {
                let explicit = claimed.first().map(|(i, _)| i.clone());
                claimed.extend(by_key.into_iter().filter(|(item, _)| explicit.as_ref() != Some(item)));
            }
            if claimed.is_empty() {
                return;
            }
            let full = self.moves();
            let mut incoming = self.incoming.borrow_mut();
            for (item, departure) in claimed {
                // Moved within this list: its own glide.
                if departure.left(obj.upcast_ref()) {
                    continue;
                }
                let fly = full && departure.usable_for(obj.upcast_ref());
                // It flies: the place it left draws nothing more of it.
                let picture = if fly { departure.take_source_picture() } else { departure.picture.clone() };
                incoming.retain(|i| i.item != item);
                incoming.push(Incoming { item, departure, picture, fly });
            }
        }

        /// Where the row of `item` is drawn now, in the window, with its speed, for
        /// another list or container to start it there. `None` when it isn't drawn (out
        /// of view, not built), the list isn't shown, or animations are off.
        pub(super) fn departure_of_item(&self, item: &glib::Object) -> Option<Departure> {
            let obj = self.obj();
            let list = self.list.borrow().clone()?;
            if !list.is_mapped() || motion::level(&*obj) == MotionLevel::Off {
                return None;
            }
            let key = Key::Row(ptr(item));
            let now = self.now();
            let scroll = scroll_of(&list);
            // Where it is drawn: still flying in, as noted before this turn's change, or
            // its row now.
            let arrival = self.arrivals.borrow().iter().find(|a| a.key == key && !a.leaving).map(|a| (a.drawn(now, scroll), a.geo.velocity(now), (a.shown.value(now), a.shown.velocity(now))));
            let in_flight = arrival.is_some();
            let (rect, velocity, shown) = match arrival {
                Some(found) => found,
                None => {
                    let captured = self.capture.borrow().as_ref().and_then(|c| c.rows.get(&key).map(|r| r.0));
                    let rect = match captured {
                        Some(r) => r,
                        None => {
                            let bound = self.bound.borrow();
                            let b = bound.values().find(|b| b.key() == Some(key) && b.widget().is_some_and(|w| w.is_mapped()))?;
                            self.drawn_rect(b, &b.widget()?, &list)?
                        }
                    };
                    let anims = self.anims.borrow();
                    let anim = anims.get(&key);
                    let velocity = anim.map_or([0.0; 4], |a| [a.dx.velocity(now), a.dy.velocity(now), 0.0, 0.0]);
                    let shown = anim.map_or((SHOWN, 0.0), |a| (a.shown.value(now), a.shown.velocity(now)));
                    (rect, velocity, shown)
                }
            };
            // Out of sight: nothing to start from (one in flight is drawn above
            // everything).
            if !in_flight && !rect.intersects(&Rect::new(0.0, 0.0, list.width() as f64, list.height() as f64)) {
                return None;
            }
            let native = list.native()?;
            let m = list.compute_transform(&native)?;
            let b = m.transform_bounds(&graphene::Rect::new(rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32));
            Some(Departure {
                native: native.downgrade(),
                rect: Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64),
                velocity,
                tf: None,
                shown,
                // (The list leaves its own picture where it was, for the crossfade.)
                picture: None,
                time: glib::monotonic_time(),
                source: Some(Source::List(obj.downgrade(), item.downgrade())),
                look: None,
            })
        }

        /// A list or container flies `item` from here: leave no picture of it, and give
        /// the picture of its row.
        pub(crate) fn hand_over(&self, item: &glib::Object) -> Option<gdk::Paintable> {
            let key = Key::Row(ptr(item));
            let list = self.list.borrow().clone()?;
            {
                let mut flown = self.flown.borrow_mut();
                flown.retain(|i| i.upgrade().is_some_and(|i| &i != item));
                flown.push(item.downgrade());
            }
            // Its picture: still flying in here, as noted before this turn's change, or
            // its row now.
            let now = self.now();
            let scroll = scroll_of(&list);
            let mut arrivals = self.arrivals.borrow_mut();
            if let Some(n) = arrivals.iter().position(|a| a.key == key && !a.leaving) {
                let a = arrivals.remove(n);
                let r = a.drawn(now, scroll);
                self.obj().queue_draw();
                return a.picture.map(|p| to_texture(&p, r.w, r.h, 1.0, &list).unwrap_or(p));
            }
            drop(arrivals);
            let n = self.ghosts.borrow().iter().position(|g| g.key == key && g.item.upgrade().as_ref() == Some(item));
            if let Some(n) = n {
                let ghost = self.ghosts.borrow_mut().remove(n);
                self.obj().queue_draw();
                return Some(ghost.image);
            }
            let captured = self.capture.borrow().as_ref().and_then(|c| c.rows.get(&key).map(|r| (r.0, r.2.clone())));
            let (rect, image) = match captured {
                Some((rect, Some(image))) => (rect, image),
                _ => {
                    let bound = self.bound.borrow();
                    let b = bound.values().find(|b| b.key() == Some(key))?;
                    let widget = b.widget()?;
                    (self.drawn_rect(b, &widget, &list)?, gtk::WidgetPaintable::new(Some(&widget)).current_image())
                }
            };
            Some(to_texture(&image, rect.w, rect.h, 1.0, &list).unwrap_or(image))
        }

        /// Note where the list view put each row, if it laid it out again.
        fn refresh_bases(&self, list: &gtk::Widget, all: bool) {
            if all {
                self.bound.borrow_mut().retain(|_, b| b.alive());
            }
            let generation = self.record.borrow().as_ref().map(|r| r.generation);
            let anims = self.anims.borrow();
            for b in self.bound.borrow_mut().values_mut() {
                // Between changes only rows that move, were moved, or are new to us.
                if !all && !b.touched && generation.is_none_or(|g| b.seen >= g) && !b.key().is_some_and(|k| anims.contains_key(&k)) {
                    continue;
                }
                let Some(widget) = b.widget() else { continue };
                let base = self.current_base(b, &widget, list);
                if base != b.base {
                    b.base = base;
                    b.applied = None;
                }
            }
        }

        /// Start a move of `key`'s row from `from` to `base` (outer boxes, list
        /// coordinates), starting at `start`, keeping a running move's speed.
        fn start_move(&self, key: Key, from: (f64, f64), base: Rect, start: f64) {
            let (ox, oy) = (from.0 - base.x, from.1 - base.y);
            let now = self.now();
            let curve = self.curve();
            let mut anims = self.anims.borrow_mut();
            let anim = anims.entry(key).or_insert_with(Anim::still);
            let (vx, vy) = (anim.dx.velocity(now), anim.dy.velocity(now));
            if ox.abs() < MIN_MOVE && oy.abs() < MIN_MOVE && vx == 0.0 && vy == 0.0 {
                anim.dx = Channel::at_rest(0.0);
                anim.dy = Channel::at_rest(0.0);
                return;
            }
            anim.dx = Channel::moving(curve, start, 0.0, ox, vx);
            anim.dy = Channel::moving(curve, start, 0.0, oy, vy);
            drop(anims);
            self.clock.borrow_mut().started();
        }

        fn start_fade_in(&self, key: Key, start: f64) {
            let mut anims = self.anims.borrow_mut();
            let anim = anims.entry(key).or_insert_with(Anim::still);
            anim.shown = Channel::moving(self.fade_curve(), start, SHOWN, 0.0, 0.0);
            drop(anims);
            self.clock.borrow_mut().started();
        }

        /// The curve for fades: the move curve without overshoot.
        fn fade_curve(&self) -> Curve {
            self.curve().for_fading()
        }

        /// Carry on from a ghost: its row is back. Returns where the ghost is drawn.
        fn take_ghost(&self, key: Key) -> Option<(Rect, Channel)> {
            let mut ghosts = self.ghosts.borrow_mut();
            let n = ghosts.iter().position(|g| g.key == key && g.item.upgrade().is_some())?;
            let ghost = ghosts.remove(n);
            let scroll = self.list.borrow().as_ref().map(scroll_of).unwrap_or_default();
            Some((ghost.drawn(self.now(), scroll), ghost.shown))
        }

        /// Pick up a row from its ghost: from where the ghost is, growing back in.
        fn adopt(&self, key: Key, ghost: (Rect, Channel), base: Rect) {
            let now = self.now();
            if self.moves() {
                self.start_move(key, (ghost.0.x, ghost.0.y), base, now);
            }
            let mut anims = self.anims.borrow_mut();
            let anim = anims.entry(key).or_insert_with(Anim::still);
            let mut shown = ghost.1;
            shown.retarget(self.fade_curve(), now, SHOWN);
            anim.shown = shown;
            drop(anims);
            self.clock.borrow_mut().started();
        }

        /// After the list view laid out its rows: start animations for a change, start
        /// rows created mid-flight, and move every animating row to where it is drawn now.
        fn after_layout(&self) {
            let Some(list) = self.list.borrow().clone() else { return };
            let capture = self.capture.take();
            // Nothing to do between animations (the list view scrolls without us).
            if capture.is_none()
                && self.record.borrow().is_none()
                && self.anims.borrow().is_empty()
                && self.arrivals.borrow().is_empty()
                && self.incoming.borrow().is_empty()
                && !self.bound.borrow().values().any(|b| b.touched)
            {
                return;
            }
            self.refresh_bases(&list, capture.is_some());
            let level = motion::level(&*self.obj());
            if level == MotionLevel::Off || !list.is_mapped() {
                if capture.is_some() || !self.arrivals.borrow().is_empty() {
                    self.finish();
                }
                self.incoming.borrow_mut().clear();
                return;
            }
            let moves = level == MotionLevel::Full;
            let now = self.now();
            let vertical = self.vertical(&list);
            let rtl = list.direction() == gtk::TextDirection::Rtl;
            let scroll = scroll_of(&list);

            if let Some(capture) = capture {
                match capture.steps {
                    Some(steps) => self.animate_change(&list, capture.rows, capture.items, steps, capture.view, vertical, rtl, scroll, moves),
                    None => self.animate_reflow(&list, &capture.rows, vertical, rtl),
                }
            } else {
                self.start_newcomers(&list, vertical, scroll, moves);
            }
            // (Claimed without a change seen: the list wasn't shown then.)
            self.incoming.borrow_mut().clear();
            self.flown.borrow_mut().clear();
            self.update_arrivals(&list, vertical, rtl, scroll);
            let _ = now;
            self.apply(&list);
            if self.is_animating() || !self.ghosts.borrow().is_empty() {
                // This frame is the first to show the change: time starts at its frame
                // time, so the next frame is one frame further, not a repeat.
                let fresh = self.tick.borrow().is_none();
                self.ensure_tick();
                if let (true, Some(frame_clock)) = (fresh, self.obj().frame_clock()) {
                    self.clock.borrow_mut().tick(&frame_clock);
                }
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn animate_change(
            &self,
            list: &gtk::Widget,
            rows: HashMap<Key, (Rect, u32, Option<gdk::Paintable>)>,
            items: HashMap<Key, glib::WeakRef<glib::Object>>,
            steps: Vec<Step>,
            view: Rect,
            vertical: bool,
            rtl: bool,
            scroll: (f64, f64),
            moves: bool,
        ) {
            let generation = self.generation.get() + 1;
            self.generation.set(generation);
            let now = self.now();
            let item_of = |key: Key| items.get(&key).cloned().unwrap_or_default();
            let lattice_before = {
                let points: Vec<(u32, Rect)> =
                    rows.iter().filter(|(k, _)| matches!(k, Key::Row(_))).map(|(_, (r, i, _))| (*i, *r)).collect();
                Lattice::new(&points, vertical, rtl)
            };
            let record = Record {
                generation,
                start: now,
                steps,
                lattice: lattice_before.clone(),
                scroll,
                view,
            };

            // Items flying in from elsewhere: their rows are drawn in flight, not here.
            let flying_in: HashSet<Key> = self.incoming.borrow().iter().filter(|i| i.fly).map(|i| Key::Row(ptr(&i.item))).collect();
            let arriving: HashSet<Key> = self.arrivals.borrow().iter().filter(|a| !a.leaving).map(|a| a.key).collect();

            // Rows there now.
            let mut present: HashSet<Key> = HashSet::new();
            let mut crossfaded: Vec<(Key, Rect, gdk::Paintable)> = Vec::new();
            let mut after_points = Vec::new();
            let now_rows: Vec<(Key, Rect, u32)> = {
                let mut bound = self.bound.borrow_mut();
                bound
                    .values_mut()
                    .filter_map(|b| {
                        let key = b.key()?;
                        let base = b.base?;
                        b.seen = generation;
                        Some((key, base, b.position()))
                    })
                    .collect()
            };
            for (key, base, position) in &now_rows {
                present.insert(*key);
                if matches!(key, Key::Row(_)) {
                    after_points.push((*position, *base));
                }
                if flying_in.contains(key) || arriving.contains(key) {
                    // (Drawn in flight; an arrival heads for wherever its row is now.)
                    continue;
                }
                if let Some((from, _, image)) = rows.get(key) {
                    if moves {
                        self.start_move(*key, (from.x, from.y), *base, now);
                    } else if (from.x - base.x).abs() >= MIN_MOVE || (from.y - base.y).abs() >= MIN_MOVE {
                        // Reduced motion: no movement; a picture of the row fades out where
                        // it was while the row fades in at its new place.
                        if let Some(image) = image {
                            crossfaded.push((*key, *from, image.clone()));
                        }
                        self.start_fade_in(*key, now);
                    }
                    continue;
                }
                if let Some(ghost) = self.take_ghost(*key) {
                    self.adopt(*key, ghost, *base);
                    continue;
                }
                let item = match key {
                    Key::Row(p) | Key::Header(p) => *p,
                };
                match (old_position(&record.steps, item, *position), key) {
                    // In the model before, but not drawn: it comes from out of view.
                    (Some(old), Key::Row(_)) if moves => {
                        if let Some(lattice) = &lattice_before {
                            let mut from = lattice.estimate(old);
                            clamp_outside(&mut from, (base.w, base.h), view, vertical);
                            self.start_move(*key, from, *base, now);
                        }
                    }
                    (Some(_), _) => {}
                    // New: grow in.
                    (None, _) => self.start_fade_in(*key, now),
                }
            }

            if !crossfaded.is_empty() {
                let fade = self.fade_curve();
                let mut ghosts = self.ghosts.borrow_mut();
                for (key, rect, image) in crossfaded {
                    let image = to_texture(&image, rect.w, rect.h, 1.0, list).unwrap_or(image);
                    ghosts.retain(|g| g.key != key || g.item.upgrade().is_none());
                    ghosts.push(Ghost {
                        key,
                        item: item_of(key),
                        image,
                        rect,
                        scroll,
                        dx: Channel::at_rest(0.0),
                        dy: Channel::at_rest(0.0),
                        shown: Channel::moving(fade, now, 0.0, SHOWN, 0.0),
                    });
                }
            }

            // Items that went on to another list or container fly from here: no picture.
            let flown: HashSet<Key> = self.flown.take().iter().filter_map(|i| i.upgrade()).map(|i| Key::Row(ptr(&i))).collect();
            // Items flying in that went again before they landed.
            for a in self.arrivals.borrow_mut().iter_mut().filter(|a| !a.leaving) {
                let Key::Row(item) = a.key else { continue };
                if record.steps.iter().any(|s| s.removed_index(item).is_some()) {
                    // Taken out (and maybe put back somewhere else): its new place.
                    a.position = added_position(&record.steps, item);
                } else if let Some(p) = a.position {
                    a.position = new_position(&record.steps, item, p);
                }
            }
            self.arrivals.borrow_mut().retain(|a| a.leaving || a.position.is_some() || present.contains(&a.key));

            // Rows gone: removed, or moved out of view.
            let gone: Vec<_> = rows.into_iter().filter(|(k, _)| !present.contains(k) && !flown.contains(k)).collect();
            if !gone.is_empty() {
                self.clock.borrow_mut().started();
                let lattice_after = Lattice::new(&after_points, vertical, rtl);
                let fade = self.fade_curve();
                let params = self.curve();
                let mut ghosts = self.ghosts.borrow_mut();
                for (key, (rect, old, image)) in gone {
                    let Some(image) = image else { continue };
                    let image = to_texture(&image, rect.w, rect.h, 1.0, list).unwrap_or(image);
                    self.anims.borrow_mut().remove(&key);
                    ghosts.retain(|g| g.key != key || g.item.upgrade().is_none());
                    let mut ghost = Ghost {
                        key,
                        item: item_of(key),
                        image,
                        rect,
                        scroll,
                        dx: Channel::at_rest(0.0),
                        dy: Channel::at_rest(0.0),
                        shown: Channel::moving(fade, now, 0.0, SHOWN, 0.0),
                    };
                    if let (Key::Row(item), true, Some(lattice)) = (key, moves, &lattice_after)
                        && let Some(index) = new_position(&record.steps, item, old)
                    {
                        // Still there, out of view: slide out towards it.
                        let mut to = lattice.estimate(index);
                        if clamp_outside(&mut to, (rect.w, rect.h), view, vertical) {
                            ghost.dx = Channel::moving(params, now, to.0 - rect.x, 0.0, 0.0);
                            ghost.dy = Channel::moving(params, now, to.1 - rect.y, 0.0, 0.0);
                            ghost.shown = Channel::at_rest(SHOWN);
                        }
                    }
                    ghosts.push(ghost);
                }
            }
            self.start_arrivals(list, &record.steps, &after_points, view, scroll, vertical, rtl);
            self.record.replace(Some(record));
        }

        /// Start the items claimed in this change flying in: from where they left to
        /// their rows, or (no row laid out: far away in the list) to where the row is,
        /// over the list's edge.
        #[allow(clippy::too_many_arguments)]
        fn start_arrivals(&self, list: &gtk::Widget, steps: &[Step], rows: &[(u32, Rect)], view: Rect, scroll: (f64, f64), vertical: bool, rtl: bool) {
            let incoming = self.incoming.take();
            if incoming.is_empty() {
                return;
            }
            let obj = self.obj();
            let now = self.now();
            let curve = self.curve();
            let fade = self.fade_curve();
            for inc in incoming {
                let key = Key::Row(ptr(&inc.item));
                let from = inc.departure.usable_for(obj.upcast_ref()).then(|| inc.departure.rect_in(list)).flatten();
                let Some(from) = from else {
                    // Nowhere to start from: its row grows in, as a new one.
                    if inc.fly {
                        self.start_fade_in(key, now);
                    }
                    continue;
                };
                let from = shift(from, scroll);
                if !inc.fly {
                    // Reduced motion: its row fades in (as a new one); the picture taken
                    // where it was fades out there.
                    if let Some(picture) = inc.picture {
                        self.arrivals.borrow_mut().push(Arrival {
                            key,
                            item: inc.item.downgrade(),
                            geo: BoxChannels::at_rest(from),
                            shown: Channel::moving(fade, now, 0.0, SHOWN, 0.0),
                            from,
                            picture: Some(picture),
                            position: None,
                            to_row: false,
                            leaving: true,
                            look: None,
                        });
                        self.clock.borrow_mut().started();
                    }
                    continue;
                }
                let position = added_position(steps, ptr(&inc.item));
                let base = self.bound.borrow().values().find(|b| b.key() == Some(key)).and_then(|b| b.base);
                let to_row = base.is_some();
                let target = base.or_else(|| edge_place(view, rows, position?, vertical, rtl)).map(|t| shift(t, scroll));
                let (shown, speed) = inc.departure.shown;
                let mut arrival = Arrival {
                    key,
                    item: inc.item.downgrade(),
                    geo: BoxChannels::moving(curve, now, target.unwrap_or(from), from, inc.departure.velocity),
                    shown: if shown < SHOWN { Channel::moving(fade, now, SHOWN, shown, speed) } else { Channel::at_rest(SHOWN) },
                    from,
                    picture: inc.picture,
                    position,
                    to_row,
                    leaving: false,
                    look: inc.departure.look.as_ref().map(|l| ArrivalLook {
                        old: l.old.clone(),
                        mode: l.mode,
                        progress: Channel::moving(fade, now, SHOWN, l.progress.0 * SHOWN, l.progress.1 * SHOWN),
                    }),
                };
                if target.is_none() {
                    // Nowhere to go: it fades out where it is.
                    arrival.shown.retarget(fade, now, 0.0);
                }
                self.anims.borrow_mut().remove(&key);
                let mut arrivals = self.arrivals.borrow_mut();
                arrivals.retain(|a| a.key != key);
                arrivals.push(arrival);
                drop(arrivals);
                self.clock.borrow_mut().started();
            }
        }

        /// Every layout pass: items flying in head for their rows where the list view put
        /// them now, or (their rows went: scrolled away, recycled) over the list's edge
        /// to where they are.
        fn update_arrivals(&self, list: &gtk::Widget, vertical: bool, rtl: bool, scroll: (f64, f64)) {
            let mut arrivals = self.arrivals.borrow_mut();
            // (The key is the item's address, which another item may get once it is gone.)
            arrivals.retain(|a| a.leaving || a.item.upgrade().is_some());
            if arrivals.iter().all(|a| a.leaving) {
                return;
            }
            let now = self.now();
            let curve = self.curve();
            let bound = self.bound.borrow();
            let rows_now: HashMap<Key, (Rect, u32)> = bound
                .values()
                .filter(|b| b.widget().is_some_and(|w| w.parent().as_ref() == Some(list)))
                .filter_map(|b| Some((b.key()?, (b.base?, b.position()))))
                .collect();
            let mut edge_rows: Option<Vec<(u32, Rect)>> = None;
            let view = Rect::new(0.0, 0.0, list.width() as f64, list.height() as f64);
            for a in arrivals.iter_mut().filter(|a| !a.leaving) {
                let target = match rows_now.get(&a.key) {
                    Some((base, position)) => {
                        a.to_row = true;
                        a.position = Some(*position);
                        Some(*base)
                    }
                    None => {
                        a.to_row = false;
                        let rows = edge_rows.get_or_insert_with(|| rows_now.iter().filter(|(k, _)| matches!(k, Key::Row(_))).map(|(_, (r, p))| (*p, *r)).collect());
                        a.position.and_then(|p| edge_place(view, rows, p, vertical, rtl))
                    }
                };
                match target {
                    Some(t) => {
                        a.geo.retarget(curve, now, shift(t, scroll));
                    }
                    None => {
                        if a.shown.target() != 0.0 {
                            a.shown.retarget(self.fade_curve(), now, 0.0);
                        }
                    }
                }
            }
        }

        /// A resize: a grid view that changed its column count moves its rows there.
        fn animate_reflow(&self, list: &gtk::Widget, rows: &HashMap<Key, (Rect, u32, Option<gdk::Paintable>)>, vertical: bool, rtl: bool) {
            let points = |iter: &mut dyn Iterator<Item = (u32, Rect)>| -> Vec<(u32, Rect)> { iter.collect() };
            let before = points(&mut rows.iter().filter(|(k, _)| matches!(k, Key::Row(_))).map(|(_, (r, i, _))| (*i, *r)));
            let now_rows: Vec<(Key, Rect, u32)> =
                self.bound.borrow().values().filter_map(|b| Some((b.key()?, b.base?, b.position()))).collect();
            let after = points(&mut now_rows.iter().filter(|(k, _, _)| matches!(k, Key::Row(_))).map(|(_, r, i)| (*i, *r)));
            let cols = |p: &[(u32, Rect)]| Lattice::new(p, vertical, rtl).map(|l| l.columns());
            if !list.is::<gtk::GridView>() || cols(&before) == cols(&after) {
                return;
            }
            let now = self.now();
            for (key, base, _) in now_rows {
                if let Some((from, _, _)) = rows.get(&key) {
                    self.start_move(key, (from.x, from.y), base, now);
                }
            }
        }

        /// Rows the list view created since the last change while it still animates (by
        /// scrolling, or to fill a gap): start them mid-flight.
        fn start_newcomers(&self, list: &gtk::Widget, vertical: bool, scroll: (f64, f64), moves: bool) {
            let record = self.record.borrow();
            let Some(record) = record.as_ref() else { return };
            let now = self.now();
            let fresh: Vec<(Key, Rect, u32)> = {
                let mut bound = self.bound.borrow_mut();
                bound
                    .values_mut()
                    .filter(|b| b.seen < record.generation)
                    .filter_map(|b| {
                        // Rows the list view hides (out of view) count once it shows them.
                        let base = b.base?;
                        b.seen = record.generation;
                        Some((b.key()?, base, b.position()))
                    })
                    .collect()
            };
            for (key, base, position) in fresh {
                if self.anims.borrow().contains_key(&key) || self.arrivals.borrow().iter().any(|a| a.key == key && !a.leaving) {
                    continue;
                }
                if let Some(ghost) = self.take_ghost(key) {
                    self.adopt(key, ghost, base);
                    continue;
                }
                let Key::Row(item) = key else { continue };
                match old_position(&record.steps, item, position) {
                    None => {
                        // New in that change: growing in.
                        if !Channel::moving(self.fade_curve(), record.start, SHOWN, 0.0, 0.0).is_settled(now) {
                            self.start_fade_in(key, record.start);
                        }
                    }
                    Some(old) if old != position && moves => {
                        let Some(lattice) = &record.lattice else { continue };
                        let from = lattice.estimate(old);
                        // The lattice is in the view as it was right after the change.
                        let from = (from.0 - (scroll.0 - record.scroll.0), from.1 - (scroll.1 - record.scroll.1));
                        // From far away: no further than a view's length.
                        let len = if vertical { record.view.h } else { record.view.w };
                        let (ox, oy) = ((from.0 - base.x).clamp(-len, len), (from.1 - base.y).clamp(-len, len));
                        let probe = Channel::moving(self.curve(), record.start, 0.0, if vertical { oy } else { ox }, 0.0);
                        if !probe.is_settled(now) {
                            self.start_move(key, (base.x + ox, base.y + oy), base, record.start);
                        }
                    }
                    Some(_) => {}
                }
            }
            let _ = list;
        }

        /// Move every animating row to where it is drawn now; put finished ones back.
        fn apply(&self, list: &gtk::Widget) {
            let now = self.now();
            let anims = self.anims.borrow();
            for b in self.bound.borrow_mut().values_mut() {
                let Some(widget) = b.widget() else { continue };
                if widget.parent().as_ref() != Some(list) {
                    continue;
                }
                let Some(base) = b.base else {
                    // Hidden by the list view: it lays it out again when it shows it.
                    if b.touched {
                        widget.set_opacity(1.0);
                        b.touched = false;
                        b.applied = None;
                    }
                    continue;
                };
                if let Some(key) = b.key()
                    && self.arrivals.borrow().iter().any(|a| a.key == key && a.to_row && !a.leaving)
                {
                    // Flying in: drawn in flight by us; the list view draws nothing here.
                    place(&widget, base, -PARK, 0.0);
                    widget.set_opacity(1.0);
                    b.applied = points(&widget, list);
                    b.touched = true;
                    continue;
                }
                let anim = b.key().and_then(|k| anims.get(&k));
                match anim {
                    Some(anim) => {
                        let (dx, dy) = anim.offset(now);
                        place(&widget, base, dx, dy);
                        widget.set_opacity(fade(anim.shown.value(now)));
                        b.applied = points(&widget, list);
                        b.touched = true;
                    }
                    None if b.touched => {
                        place(&widget, base, 0.0, 0.0);
                        widget.set_opacity(1.0);
                        b.applied = None;
                        b.touched = false;
                    }
                    None => {}
                }
            }
        }

        pub(super) fn is_animating(&self) -> bool {
            !self.anims.borrow().is_empty() || self.arrivals.borrow().iter().any(|a| !a.leaving)
        }

        fn ensure_tick(&self) {
            if self.tick.borrow().is_some() {
                return;
            }
            self.clock.borrow_mut().stopped();
            let id = self.obj().add_tick_callback(|obj, clock| obj.imp().on_tick(clock));
            self.tick.replace(Some(id));
        }

        fn on_tick(&self, clock: &gdk::FrameClock) -> glib::ControlFlow {
            let now = self.clock.borrow_mut().tick(clock);
            self.anims.borrow_mut().retain(|_, a| !a.settled(now));
            let had_ghosts = !self.ghosts.borrow().is_empty() || !self.arrivals.borrow().is_empty();
            self.ghosts.borrow_mut().retain(|g| !g.settled(now));
            self.arrivals.borrow_mut().retain(|a| !a.settled(now));
            let touched = self.bound.borrow().values().any(|b| b.touched);
            let obj = self.obj();
            if had_ghosts {
                obj.queue_draw();
            }
            if self.anims.borrow().is_empty() && self.ghosts.borrow().is_empty() && self.arrivals.borrow().is_empty() {
                if touched {
                    // One more layout puts the last rows back.
                    obj.queue_allocate();
                    return glib::ControlFlow::Continue;
                }
                self.record.take();
                self.tick.take();
                self.clock.borrow_mut().stopped();
                return glib::ControlFlow::Break;
            }
            obj.queue_allocate();
            glib::ControlFlow::Continue
        }

        /// Stop every animation: rows to their places, ghosts gone.
        pub(super) fn finish(&self) {
            self.capture.take();
            self.record.take();
            self.anims.borrow_mut().clear();
            self.ghosts.borrow_mut().clear();
            self.arrivals.borrow_mut().clear();
            self.incoming.borrow_mut().clear();
            self.flown.borrow_mut().clear();
            if let Some(layer) = self.flight_layer.take().and_then(|l| l.upgrade()) {
                layer.set_flight(self.obj().upcast_ref(), None);
                layer.queue_draw();
            }
            let list = self.list.borrow().clone();
            if let Some(list) = list {
                for b in self.bound.borrow_mut().values_mut() {
                    if !b.touched {
                        continue;
                    }
                    b.touched = false;
                    b.applied = None;
                    if let (Some(widget), Some(base)) = (b.widget(), b.base)
                        && widget.parent().as_ref() == Some(&list)
                    {
                        widget.set_opacity(1.0);
                        if list.is_mapped() {
                            place(&widget, base, 0.0, 0.0);
                        }
                    }
                }
            }
            if let Some(id) = self.tick.take() {
                id.remove();
            }
            self.clock.borrow_mut().stopped();
            self.obj().queue_draw();
        }
    }
}

/// The list's scroll position.
fn scroll_of(list: &gtk::Widget) -> (f64, f64) {
    let value = |name: &str| list.property::<Option<gtk::Adjustment>>(name).map_or(0.0, |a| a.value());
    (value("hadjustment"), value("vadjustment"))
}

/// Where two points of a row's content ended up in list coordinates: changes whenever its
/// transform does.
fn points(widget: &gtk::Widget, list: &gtk::Widget) -> Option<[f32; 4]> {
    let a = widget.compute_point(list, &graphene::Point::new(0.0, 0.0))?;
    let b = widget.compute_point(list, &graphene::Point::new(100.0, 100.0))?;
    Some([a.x(), a.y(), b.x(), b.y()])
}

/// A picture of a row as a texture, rendered once at the screen's scale: drawing a
/// fading render-node picture every frame replays the row's drawing each time.
/// `zoom` renders it larger, for a picture that is drawn scaled up.
pub(crate) fn to_texture(image: &gdk::Paintable, w: f64, h: f64, zoom: f64, widget: &gtk::Widget) -> Option<gdk::Paintable> {
    if w < 1.0 || h < 1.0 {
        return None;
    }
    let native = widget.native()?;
    let renderer = native.renderer()?;
    let scale = (native.surface().map_or(1.0, |s| s.scale()) * zoom) as f32;
    let snapshot = gtk::Snapshot::new();
    snapshot.scale(scale, scale);
    image.snapshot(&snapshot, w, h);
    let node = snapshot.to_node()?;
    let bounds = graphene::Rect::new(0.0, 0.0, (w as f32 * scale).ceil(), (h as f32 * scale).ceil());
    Some(renderer.render_texture(node, Some(&bounds)).upcast())
}

/// Lay a row out where the list view put it (`base`), moved by an offset. The list view
/// does the same with no offset whenever it lays out its rows; we do it right after it,
/// from our own allocation.
fn place(widget: &gtk::Widget, base: Rect, dx: f64, dy: f64) {
    let t = gsk::Transform::new().translate(&graphene::Point::new((base.x + dx) as f32, (base.y + dy) as f32));
    widget.allocate(base.w as i32, base.h as i32, -1, Some(t));
}

glib::wrapper! {
    /// Animates a stock `GtkListView` or `GtkGridView`: rows glide to new places when the
    /// model changes, new items grow in, removed ones fade out, while GTK keeps doing the
    /// virtualization, recycling, scrolling, selection, keyboard navigation, sections and
    /// accessibility.
    ///
    /// Put the list view (usually in its `GtkScrolledWindow`) into the animator with
    /// [`set_child`](Self::set_child) and tell it which list view to animate with
    /// [`set_list`](Self::set_list). That wraps the list view's model in a pass-through
    /// [`ListAnimatorModel`] which hears of each change before the list view does; the
    /// list view's `model` property then returns it (its `model` is the original). The
    /// item factory (and a list view's header factory) must be
    /// `GtkSignalListItemFactory`s.
    ///
    /// ```no_run
    /// use gtk::{gio, prelude::*};
    /// use gtk_smth::ListAnimator;
    ///
    /// # fn f(store: &gio::ListStore, factory: &gtk::SignalListItemFactory) -> gtk::Widget {
    /// let selection = gtk::MultiSelection::new(Some(store.clone()));
    /// let list = gtk::ListView::new(Some(selection), Some(factory.clone()));
    /// let scrolled = gtk::ScrolledWindow::builder().child(&list).build();
    ///
    /// let animator = ListAnimator::new();
    /// animator.set_child(Some(&scrolled));
    /// animator.set_list(Some(&list));
    /// // Inserts, removals, moves, filter and sort changes in `store` (or in a
    /// // GtkFilterListModel / GtkSortListModel over it) now animate.
    /// # animator.upcast()
    /// # }
    /// ```
    ///
    /// Moves follow [`motion::level`]: at reduced motion rows go straight to their places
    /// and crossfade there (a picture of the old place fades out while the row fades in),
    /// new rows fade in and removed ones fade out; a grid view that gets another column
    /// count from a resize alone switches at once. With animations off nothing animates.
    /// The moves run on a spring ([`set_spring`](Self::set_spring)) or a timed curve
    /// ([`set_timed`](Self::set_timed)); time starts with the first frame that shows a
    /// change.
    ///
    /// How a row is moved: the list view's own row widget gets a transform, so its
    /// selection background, focus ring and click area move with it. Removed rows and rows
    /// that move out of view are drawn as pictures on the animator's own layer, clipped to
    /// the list view. See the repository's TODO for what this approach can't do.
    ///
    /// Items fly in and out: an item removed from this list's model and inserted into a
    /// bound [`AnimatedContainer`](crate::AnimatedContainer)'s model or another
    /// animator's list in the same main loop turn (the same object), or the other way
    /// round, flies from where it was drawn to its new place, above both through the
    /// [`TransitionLayer`] above them (see [`departure`](Self::departure),
    /// [`arrive_with`](Self::arrive_with) and `accept-arrivals`). Into the list, its row
    /// (the list view's own widget, put aside meanwhile) is drawn in flight at its own
    /// size, cut to the box growing from where it left; a row that isn't laid out (far
    /// down) or goes mid-flight (scrolled away, recycled) is flown to over the list's
    /// edge, drawn from a picture.
    pub struct ListAnimator(ObjectSubclass<imp::ListAnimator>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ListAnimator {
    fn default() -> Self {
        Self::new()
    }
}

impl ListAnimator {
    /// An animator without a child or list.
    pub fn new() -> Self {
        glib::Object::new()
    }

    /// The widget inside: usually the `GtkScrolledWindow` holding the list view.
    pub fn set_child(&self, child: Option<&impl IsA<gtk::Widget>>) {
        self.imp().set_child(child.map(|c| c.as_ref().clone()));
    }

    /// The widget inside.
    pub fn child(&self) -> Option<gtk::Widget> {
        self.imp().child.borrow().clone()
    }

    /// The `GtkListView` or `GtkGridView` to animate, somewhere inside the child (or the
    /// child itself). Its model is wrapped in a [`ListAnimatorModel`] (the list view's
    /// `model` property returns the wrapper from then on; a model set later is wrapped
    /// too), and its factories are watched. `None` gives the list view its model back.
    pub fn set_list(&self, list: Option<&impl IsA<gtk::Widget>>) {
        self.imp().set_list(list.map(|l| l.as_ref().clone()));
    }

    /// The list view it animates.
    pub fn list(&self) -> Option<gtk::Widget> {
        self.imp().list.borrow().clone()
    }

    /// Animation speed: 1 is normal, 0.2 a fifth (to watch them), 0 holds them.
    pub fn set_time_scale(&self, scale: f64) {
        self.imp().set_time_scale(scale);
    }

    /// Animation speed.
    pub fn time_scale(&self) -> f64 {
        self.imp().time_scale.get()
    }

    /// The spring for moves (the fades use the same one, critically damped). Default:
    /// [`Preset::Layout`].
    pub fn set_spring(&self, params: impl Into<SpringParams>) {
        self.imp().spring.set(params.into());
    }

    /// The spring for moves.
    pub fn spring(&self) -> SpringParams {
        self.imp().spring.get()
    }

    /// A timed curve for moves and fades instead of the spring, or `None` for the spring
    /// again (see [`AnimatedContainer::set_timed`](crate::AnimatedContainer::set_timed)).
    /// Sets the `timed-duration` (milliseconds) and `timed-easing` properties.
    pub fn set_timed(&self, timed: Option<TimedParams>) {
        let _guard = self.freeze_notify();
        match timed {
            Some(t) => {
                self.imp().set_timed_easing(t.easing());
                self.imp().set_timed_duration(((t.duration() * 1000.0).round() as u32).max(1));
            }
            None => self.imp().set_timed_duration(0),
        }
    }

    /// The timed curve, if one is set.
    pub fn timed(&self) -> Option<TimedParams> {
        self.imp().timed()
    }

    /// Whether rows are moving or fading in (pictures of removed rows aside).
    pub fn is_animating(&self) -> bool {
        self.imp().is_animating()
    }

    /// Jump every animation to its end.
    pub fn finish(&self) {
        self.imp().finish();
        self.queue_allocate();
    }

    /// The wrapped model the list view shows, as the animator set it (`None` without a
    /// list).
    pub fn animator_model(&self) -> Option<ListAnimatorModel> {
        self.imp().model.borrow().clone()
    }

    /// Items from elsewhere fly in: an item removed from another `ListAnimator`'s list
    /// or a bound `AnimatedContainer`'s model and put into this list's model in the same
    /// main loop turn (the same object), or one a [`Departure`] was
    /// [expected](Departure::expect) for, flies from where it was drawn to its row,
    /// above everything (through the [`TransitionLayer`] above the animator, if there is
    /// one). Off: it grows in as a new item, and the place it left keeps its fading
    /// picture. Explicit departures ([`arrive_with`](Self::arrive_with)) still fly. On by
    /// default.
    pub fn set_accept_arrivals(&self, accept: bool) {
        self.set_property("accept-arrivals", accept);
    }

    /// Whether items from elsewhere fly in.
    pub fn accepts_arrivals(&self) -> bool {
        self.imp().accept_arrivals.get()
    }

    /// Where the row of `item` is drawn now, in its window, with its speed: for an item
    /// that leaves this list and appears as a new widget somewhere else (an
    /// `AnimatedContainer` the app fills itself, a relm4 factory, another list whose
    /// model gets a new object for it) to start there, with
    /// [`AnimatedContainer::insert_from`](crate::AnimatedContainer::insert_from),
    /// [`AnimatedContainer::arrive_with`](crate::AnimatedContainer::arrive_with) or
    /// [`arrive_with`](Self::arrive_with). Take it before removing the item. The row
    /// widget is the list view's and is recycled, so this, not
    /// [`Departure::capture`] of a widget in the row, is where a list item leaves
    /// from. `None` when its row isn't drawn (scrolled out of view, not built), the list
    /// isn't shown, or animations are off.
    ///
    /// Moving the same item object to another bound model or list in the same main loop
    /// turn needs none of this: the list leaves a departure for every item it loses
    /// whose row is drawn.
    pub fn departure(&self, item: &impl IsA<glib::Object>) -> Option<Departure> {
        self.imp().departure_of_item(item.upcast_ref())
    }

    /// Run `insert` and start the first item it puts into the list's model from
    /// `departure` (see [`Departure`]): it flies from there to its row, even with
    /// `accept-arrivals` off. For an item that is a new object here (relm4's
    /// `TypedListView` wraps every value it is given anew), or that comes from a place
    /// with no model (a plain widget, a drag). Returns the item that took it.
    ///
    /// ```no_run
    /// # use gtk::{gio, glib, prelude::*};
    /// # fn f(from: &gtk_smth::ListAnimator, to: &gtk_smth::ListAnimator, a: &gio::ListStore, b: &gio::ListStore, n: u32) {
    /// let item = a.item(n).unwrap();
    /// let departure = from.departure(&item);
    /// a.remove(n);
    /// let copy = glib::BoxedAnyObject::new(42); // a new object for the same thing
    /// match departure {
    ///     Some(d) => {
    ///         to.arrive_with(d, || b.insert(0, &copy));
    ///     }
    ///     None => b.insert(0, &copy),
    /// }
    /// # }
    /// ```
    pub fn arrive_with<F: FnOnce()>(&self, departure: Departure, insert: F) -> Option<glib::Object> {
        let imp = self.imp();
        imp.arriving.replace(Some(departure));
        imp.arrived.take();
        insert();
        imp.arriving.take();
        imp.arrived.take()
    }

    #[doc(hidden)]
    pub fn n_arrivals(&self) -> usize {
        self.imp().arrivals.borrow().iter().filter(|a| !a.leaving).count()
    }

    /// For tests: where `item` is drawn flying in (list coordinates), and whether it is
    /// heading for its row (not for the edge).
    #[doc(hidden)]
    pub fn arrival_rect(&self, item: &impl IsA<glib::Object>) -> Option<(Rect, bool)> {
        let imp = self.imp();
        let key = Key::Row(ptr(item.upcast_ref()));
        let list = imp.list.borrow().clone()?;
        imp.arrivals.borrow().iter().find(|a| a.key == key && !a.leaving).map(|a| (a.drawn(imp.now(), scroll_of(&list)), a.to_row))
    }

    #[doc(hidden)]
    pub fn row_widget(&self, item: &impl IsA<glib::Object>) -> Option<gtk::Widget> {
        let key = Key::Row(ptr(item.upcast_ref()));
        let list = self.imp().list.borrow().clone()?;
        self.imp().bound.borrow().values().filter(|b| b.key() == Some(key)).filter_map(Bound::widget).find(|w| w.parent().as_ref() == Some(&list))
    }

    /// For tests: the animation clock's time (seconds).
    #[doc(hidden)]
    pub fn animation_time(&self) -> f64 {
        self.imp().now()
    }

    #[doc(hidden)]
    pub fn n_ghosts(&self) -> usize {
        self.imp().ghosts.borrow().len()
    }

    /// For tests: where the row showing `item` is drawn now (its outer box, in list
    /// coordinates), and where the list view put it.
    #[doc(hidden)]
    pub fn row_rects(&self, item: &impl IsA<glib::Object>) -> Option<(Rect, Rect)> {
        let imp = self.imp();
        let key = Key::Row(ptr(item.upcast_ref()));
        let bound = imp.bound.borrow();
        let list = imp.list.borrow().clone()?;
        let base = bound.values().filter(|b| b.key() == Some(key)).find_map(|b| imp.current_base(b, &b.widget()?, &list))?;
        let (dx, dy) = imp.anims.borrow().get(&key).map_or((0.0, 0.0), |a| a.offset(imp.now()));
        Some((Rect::new(base.x + dx, base.y + dy, base.w, base.h), base))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64) -> Rect {
        Rect::new(x, y, 100.0, 40.0)
    }

    #[test]
    fn lattice_of_a_list() {
        let rows: Vec<(u32, Rect)> = (10..20).map(|i| (i, rect(0.0, (i - 10) as f64 * 40.0 - 15.0))).collect();
        let l = Lattice::new(&rows, true, false).unwrap();
        assert_eq!(l.columns(), 1);
        assert_eq!(l.estimate(12), (0.0, 65.0));
        assert_eq!(l.estimate(25), (0.0, 585.0));
        assert_eq!(l.estimate(5), (0.0, -215.0));
    }

    #[test]
    fn lattice_of_a_grid() {
        // Three columns, 120 px apart, lines 50 px apart, positions 6..14 shown.
        let rows: Vec<(u32, Rect)> = (6..15).map(|i| (i, rect((i % 3) as f64 * 120.0, (i / 3) as f64 * 50.0))).collect();
        let l = Lattice::new(&rows, true, false).unwrap();
        assert_eq!(l.columns(), 3);
        assert_eq!(l.estimate(16), (120.0, 250.0));
        assert_eq!(l.estimate(0), (0.0, 0.0));
        // Right to left: position 0 in the rightmost column.
        let rows: Vec<(u32, Rect)> = (6..15).map(|i| (i, rect((2 - i % 3) as f64 * 120.0, (i / 3) as f64 * 50.0))).collect();
        let l = Lattice::new(&rows, true, true).unwrap();
        assert_eq!(l.estimate(16), (120.0, 250.0));
        assert_eq!(l.estimate(15), (240.0, 250.0));
    }

    #[test]
    fn lattice_of_a_horizontal_list_and_one_line() {
        // Horizontal, right to left: positions run towards smaller x.
        let rows: Vec<(u32, Rect)> = (0..4).map(|i| (i, rect(300.0 - i as f64 * 100.0, 0.0))).collect();
        let l = Lattice::new(&rows, false, true).unwrap();
        assert_eq!(l.estimate(6), (-300.0, 0.0));
        // A single row: its size is the distance.
        let l = Lattice::new(&[(3, rect(0.0, 80.0))], true, false).unwrap();
        assert_eq!(l.estimate(5), (0.0, 160.0));
        assert!(Lattice::new(&[], true, false).is_none());
    }

    #[test]
    fn far_places_are_kept_near_the_view() {
        let view = Rect::new(0.0, 0.0, 300.0, 400.0);
        let mut p = (0.0, 9000.0);
        assert!(clamp_outside(&mut p, (300.0, 40.0), view, true));
        assert_eq!(p, (0.0, 400.0));
        let mut p = (0.0, -9000.0);
        assert!(clamp_outside(&mut p, (300.0, 40.0), view, true));
        assert_eq!(p, (0.0, -40.0));
        let mut p = (0.0, 100.0);
        assert!(!clamp_outside(&mut p, (300.0, 40.0), view, true));
        assert_eq!(p, (0.0, 100.0));
    }

    #[test]
    fn positions_follow_the_changes() {
        // Random splices, some putting back items another one took out: every item's
        // place before and after, as full lookups of the lists find it.
        let mut seed = 11_u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n.max(1)
        };
        for round in 0..200 {
            let len = 1 + next(80);
            let start: Vec<glib::Object> = (0..len).map(|_| glib::Object::new::<glib::Object>()).collect();
            let mut items = start.clone();
            let mut steps = Vec::new();
            let mut out: Vec<glib::Object> = Vec::new();
            for _ in 0..1 + next(4) {
                let position = next(items.len() + 1);
                let removed = next(items.len() - position + 1).min(if round % 3 == 0 { 70 } else { 3 });
                let taken: Vec<glib::Object> = items[position..position + removed].to_vec();
                let mut added: Vec<glib::Object> = Vec::new();
                for _ in 0..next(if round % 3 == 0 { 70 } else { 4 }) {
                    let pool = taken.len() + out.len();
                    let k = next(pool + 2);
                    let o = if k < taken.len() { taken[k].clone() } else if k < pool { out[k - taken.len()].clone() } else { glib::Object::new::<glib::Object>() };
                    if !added.contains(&o) && !items[..position].contains(&o) && !items[position + removed..].contains(&o) {
                        added.push(o);
                    }
                }
                steps.push(Step::new(&Change { position: position as u32, removed: &taken, added: &added }));
                out.extend(taken.iter().filter(|o| !added.contains(o)).cloned());
                out.retain(|o| !added.contains(o));
                items.splice(position..position + removed, added);
            }
            for (i, o) in items.iter().enumerate() {
                let want = start.iter().position(|s| s == o).map(|n| n as u32);
                assert_eq!(old_position(&steps, ptr(o), i as u32), want, "round {round}, now at {i}");
            }
            for (i, o) in start.iter().enumerate() {
                let want = items.iter().position(|s| s == o).map(|n| n as u32);
                assert_eq!(new_position(&steps, ptr(o), i as u32), want, "round {round}, was at {i}");
            }
        }
    }

    #[test]
    fn fades() {
        assert_eq!(fade(SHOWN), 1.0);
        assert_eq!(fade(0.0), 0.0);
        assert_eq!(fade(-3.0), 0.0);
        assert_eq!(fade(120.0), 1.0);
    }
}
