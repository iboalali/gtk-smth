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

use gtk::{gdk, gio, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::channel::Channel;
use crate::animated_container::SizeMode;
use crate::arrival_options::ArrivalOptions;
use crate::content_fade::ContentFade;
use crate::fit::{Fitted, ScaleFit};
use crate::departure::{Departure, Source};
use crate::flight::BoxChannels;
use crate::layout_manager::Rect;
use crate::list_animator_model::{Change, InnerItems, Join, ListAnimatorModel};
use crate::resolve::edge_place;
use crate::scaled_cache::{self, ScaledCache};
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

/// What decides where a drop's gap opens over a list whose model sorts (the
/// `drop-order` property of a [`ListAnimator`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthDropOrder")]
#[non_exhaustive]
pub enum DropOrder {
    /// The model's sorter: the gap opens where the sorter puts the dropped item, which
    /// is where it lands, and doesn't follow the pointer. The default.
    #[default]
    Sorter,
    /// The pointer, as in a list that doesn't sort: the app sorts by a rule of its own (a
    /// position it keeps for each item) and, on the drop, gives the item the sort key
    /// that puts it at the position it gets (and its section,
    /// [`ListAnimator::drop_section`]).
    Pointer,
}

/// How a drop's gap meets the section headers of a list with sections, where the pointer
/// places it (the `drop-sections` property of a [`ListAnimator`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthDropSections")]
#[non_exhaustive]
pub enum DropSections {
    /// The gap joins the section of the item before it, the first section at the start
    /// of the list. The default.
    #[default]
    Join,
    /// The headers are passed like rows: between two sections, the gap is at the end of
    /// the section before while the middle of the box the pointer holds is before the
    /// next section's header's middle, and at the start of that section once past it.
    /// At the start of the list it joins the first section.
    Headers,
    /// As `Headers`, and the gap opens a section of its own, with its header: before
    /// the first header's middle, and between two sections once the box's middle is
    /// past the last row of the section before (but not past the next header's middle).
    Open,
}

/// Which section a drop's gap is in, in a list with sections
/// ([`ListAnimator::drop_section`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthDropSection")]
#[non_exhaustive]
pub enum DropSection {
    /// The section of the item before it.
    Previous,
    /// The section of the item after it (at the start of the list: the first section).
    Next,
    /// A section of its own, with its own header.
    Own,
}

impl From<Join> for DropSection {
    fn from(join: Join) -> Self {
        match join {
            Join::Prev => DropSection::Previous,
            Join::Next => DropSection::Next,
            Join::Own => DropSection::Own,
        }
    }
}

/// `set_arrival_options_func`'s function.
type ArrivalOptionsFunc = Rc<dyn Fn(&ListAnimator, &glib::Object) -> ArrivalOptions>;
/// Width step for a row flying in with `SizeMode::ReflowWidth`, as in a container.
const REFLOW_STEP: f64 = 12.0;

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
    /// How far GTK puts the row's origin from where we place it (its CSS margin, border
    /// and padding), as of when we last moved it.
    inset: (f64, f64),
    /// We changed its transform or opacity.
    touched: bool,
    /// The list view's row widget, once found (it owns the list item, so it never
    /// changes).
    row: OnceCell<glib::WeakRef<gtk::Widget>>,
    /// It shows a stand-in of a drop (kept empty): the list item's own settings, to put
    /// back, and whether its widget is kept empty yet (not in `bind`: the list view makes
    /// the widget, binds it and only then takes it, and a new reference to a widget not
    /// taken yet would be the only one).
    stand_in: Option<(Kept, bool)>,
}

/// A list item's settings while its row holds the gap for a drop: focusable, selectable,
/// activatable.
#[derive(Clone, Copy)]
struct Kept(bool, bool, bool);

/// One of the list view's factories (`name`) wrapped while a stand-in factory is set:
/// `ours` is the list view's now, and hands every row that isn't a stand-in's to the
/// app's `app` (a factory delegating to another, as a `GtkColumnView` wraps its
/// columns' factories).
struct Wrapped {
    name: &'static str,
    app: gtk::SignalListItemFactory,
    ours: gtk::SignalListItemFactory,
}

/// A list item (or header) showing a stand-in through a stand-in factory: the factory
/// that set it up, the app's widget put aside meanwhile, and the list item's own
/// settings, all given back when the stand-in goes.
struct Swapped {
    object: glib::Object,
    factory: gtk::ListItemFactory,
    app_child: Option<gtk::Widget>,
    settings: Option<ItemSettings>,
}

/// What a stand-in factory may change on a `GtkListItem` (a `.ui` template sets any).
struct ItemSettings {
    focusable: bool,
    selectable: bool,
    activatable: bool,
    label: Option<glib::GString>,
    description: Option<glib::GString>,
}

impl ItemSettings {
    fn of(object: &glib::Object) -> Option<Self> {
        let item = object.downcast_ref::<gtk::ListItem>()?;
        Some(Self {
            focusable: item.is_focusable(),
            selectable: item.is_selectable(),
            activatable: item.is_activatable(),
            // (Read as properties: unset, they are NULL, which the getters' bindings
            // don't allow.)
            label: item.property("accessible-label"),
            description: item.property("accessible-description"),
        })
    }

    fn restore(&self, object: &glib::Object) {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else { return };
        item.set_focusable(self.focusable);
        item.set_selectable(self.selectable);
        item.set_activatable(self.activatable);
        // (Only if changed: setting one tells the row's accessible.)
        for (name, value) in [("accessible-label", &self.label), ("accessible-description", &self.description)] {
            if item.property::<Option<glib::GString>>(name) != *value {
                item.set_property(name, value);
            }
        }
    }
}

/// The list view's factory properties: `factory`, and a list view's `header-factory`.
fn factory_names(list: &gtk::Widget) -> Vec<&'static str> {
    let mut names = vec!["factory"];
    if list.find_property("header-factory").is_some() {
        names.push("header-factory");
    }
    names
}

/// The child of a `GtkListItem` or `GtkListHeader`.
fn child_of(object: &glib::Object) -> Option<gtk::Widget> {
    match object.downcast_ref::<gtk::ListItem>() {
        Some(item) => item.child(),
        None => object.downcast_ref::<gtk::ListHeader>()?.child(),
    }
}

fn set_child_of(object: &glib::Object, child: Option<&gtk::Widget>) {
    if let Some(item) = object.downcast_ref::<gtk::ListItem>() {
        item.set_child(child);
    } else if let Some(header) = object.downcast_ref::<gtk::ListHeader>() {
        header.set_child(child);
    }
}

/// A factory a stand-in factory can be: one whose work we can do on a list item
/// ourselves.
fn is_stand_in_factory(factory: &gtk::ListItemFactory) -> bool {
    factory.is::<gtk::SignalListItemFactory>() || factory.is::<gtk::BuilderListItemFactory>()
}

/// Do stand-in factory `factory`'s `step` (`setup`, `bind`, `unbind`, `teardown`) on
/// `object`, as the list view would: a signal factory's signal, or a builder factory's
/// template built onto the list item at setup (as `GtkBuilderListItemFactory` does; its
/// expressions follow the item, so it has nothing to bind).
fn stand_in_step(factory: &gtk::ListItemFactory, step: &str, object: &glib::Object) {
    if let Some(signals) = factory.downcast_ref::<gtk::SignalListItemFactory>() {
        signals.emit_by_name::<()>(step, &[object]);
        return;
    }
    let Some(template) = factory.downcast_ref::<gtk::BuilderListItemFactory>() else { return };
    match step {
        "setup" => {
            let builder = gtk::Builder::new();
            builder.set_current_object(Some(object));
            if let Some(scope) = template.scope() {
                builder.set_scope(Some(&scope));
            }
            let bytes = template.bytes();
            let result = std::str::from_utf8(&bytes)
                .map_err(|e| e.to_string())
                .and_then(|text| builder.extend_with_template(object, object.type_(), text).map_err(|e| e.to_string()));
            if let Err(e) = result {
                glib::g_critical!("ListAnimator", "the stand-in factory's template: {e}");
            }
        }
        "teardown" => set_child_of(object, None),
        _ => {}
    }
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
    /// That picture's size (where it left, or its row's allocation).
    picture_size: (f64, f64),
    /// The item's position in the model, for where its row is when it has none.
    position: Option<u32>,
    /// Heading for its row (it has one, laid out), not for the edge of the list.
    to_row: bool,
    /// Only a picture fading out where it left (reduced motion).
    leaving: bool,
    /// Its old look fading into the row: it left an `AnimatedContainer` in the middle of
    /// a content crossfade, it was dropped with a drag icon, or (`content-fade`) the look
    /// it had where it left.
    look: Option<ArrivalLook>,
    /// `move-as-picture`: the texture its row is drawn from while it flies, and the
    /// drawing of the row it was taken from (to see new content).
    frozen: Option<Frozen>,
    /// `move-as-picture` given up: its row's content changed again in the middle of a
    /// crossfade to new content; drawn live until it lands.
    live: bool,
    /// Drawn live and scaled (`scale`): a texture of its row's drawing, rendered again
    /// when the drawing changes, and the one to draw this frame (`None`: live).
    scaled: ScaledCache,
    scaled_image: Option<gsk::RenderNode>,
    /// What was drawn in the last frame (for tests and the demos' checks).
    seen: Option<crate::__private::ArrivalDrawn>,
    /// Where its row is laid out while it flies (put aside; list coordinates): its whole
    /// allocation, margins included, which is what lands in the row's box.
    placed: Option<Rect>,
    /// Its own options, where they differ from the animator's (from
    /// `set_arrival_options_func` and its departure), kept until it lands.
    options: ArrivalOptions,
}

/// The texture a row flying in is drawn from (`move-as-picture`).
struct Frozen {
    texture: gdk::Paintable,
    /// Its size (the row's allocation when it was taken).
    size: (f64, f64),
    /// The row's own drawing it was taken from: GTK keeps it while nothing in the row
    /// changes.
    drawing: Option<gsk::RenderNode>,
}

/// The old look of an item that left in the middle of a content crossfade, and the
/// crossfade going on into its row.
struct ArrivalLook {
    /// As it was drawn in its box when it left (its size is that box's).
    old: crate::picture::Picture,
    mode: crate::ContentFade,
    /// From 0 to `SHOWN`, on the curve for fading.
    progress: Channel,
    /// Fitted into the box as the size mode fits the row (`content-fade` set);
    /// otherwise stretched to the box (a look carried from a container, a drop icon).
    fitted: bool,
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

/// A drag and drop hovering over the list: the stand-ins holding the gap (rows the list
/// view makes for items put into the list's model next to the app's, kept empty).
struct DropGap {
    stand_ins: Vec<glib::Object>,
    lead: usize,
    /// The pointer, in the animator's coordinates.
    pointer: (f64, f64),
    hotspot: (f64, f64),
    /// The model's sorter decides where they go: the gap stays there.
    order: Order,
    /// A look at where the gap goes after the list was laid out again.
    refresh: Option<glib::SourceId>,
}

/// What decides where an item goes in a list's model: the sorters and filters of the
/// selection, filter and sort models it is made of.
#[derive(Default)]
struct Order {
    sorter: Option<gtk::Sorter>,
    section_sorter: Option<gtk::Sorter>,
    filters: Vec<gtk::Filter>,
}

impl Order {
    fn of(model: Option<gio::ListModel>) -> Self {
        let mut order = Order::default();
        let mut next = model;
        while let Some(m) = next {
            next = if let Some(x) = m.downcast_ref::<gtk::SingleSelection>() {
                x.model()
            } else if let Some(x) = m.downcast_ref::<gtk::MultiSelection>() {
                x.model()
            } else if let Some(x) = m.downcast_ref::<gtk::NoSelection>() {
                x.model()
            } else if let Some(x) = m.downcast_ref::<gtk::FilterListModel>() {
                order.filters.extend(x.filter());
                x.model()
            } else if let Some(x) = m.downcast_ref::<gtk::SortListModel>() {
                // The outermost one that sorts decides the order.
                if order.sorter.is_none() && order.section_sorter.is_none() {
                    order.sorter = x.sorter();
                    order.section_sorter = x.section_sorter();
                }
                x.model()
            } else {
                // (Anything else, a map model, say, may hold other items.)
                None
            };
        }
        order
    }

    fn sorted(&self) -> bool {
        self.sorter.is_some() || self.section_sorter.is_some()
    }

    fn compare(&self, a: &glib::Object, b: &glib::Object) -> gtk::Ordering {
        if let Some(s) = &self.section_sorter {
            let o = s.compare(a, b);
            if o != gtk::Ordering::Equal {
                return o;
            }
        }
        self.sorter.as_ref().map_or(gtk::Ordering::Equal, |s| s.compare(a, b))
    }

    /// Whether the filters let `item` in.
    fn shows(&self, item: &glib::Object) -> bool {
        self.filters.iter().all(|f| f.match_(item))
    }

    /// Where the sorters put `item` among `items` (sorted): after its equals, as a sorted
    /// model puts an item added last.
    fn place(&self, items: InnerItems, item: &glib::Object) -> u32 {
        items.partition_point(|i| self.compare(i, item) != gtk::Ordering::Larger) as u32
    }

    /// The section of stand-ins at `at` among `items`: the one of the item before or
    /// after it the section sorter puts them in (`by_sorter`), or one of their own;
    /// otherwise the one before, the first at the start.
    fn join(&self, items: InnerItems, at: u32, item: &glib::Object, by_sorter: bool) -> Join {
        let at = at as usize;
        match self.section_sorter.as_ref().filter(|_| by_sorter) {
            Some(s) => {
                if at > 0 && s.compare(items.get(at - 1), item) == gtk::Ordering::Equal {
                    Join::Prev
                } else if at < items.len() && s.compare(item, items.get(at)) == gtk::Ordering::Equal {
                    Join::Next
                } else {
                    Join::Own
                }
            }
            None if at > 0 => Join::Prev,
            None => Join::Next,
        }
    }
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

/// Content drawn as it is, in the box's top left corner.
const AS_IT_IS: Fitted = Fitted { sx: 1.0, sy: 1.0, dx: 0.0, dy: 0.0 };

/// How rows flying in are drawn: the animator's options, read once a frame.
#[derive(Clone, Copy)]
pub(crate) struct FlightLook {
    mode: SizeMode,
    fit: ScaleFit,
    /// `scale-xalign` (mirrored right to left) and `scale-yalign`.
    align: (f64, f64),
    /// `move-as-picture`, in a mode that draws a picture (`scale`, `clip`).
    picture: bool,
    fade: ContentFade,
}

impl FlightLook {
    /// Where the row's look (or its picture, `row` false) of `size` goes in a box of
    /// `bounds`: scaled by the fit in `scale`, as it is otherwise (laid out at the box's
    /// size in the `reflow` modes); a picture with no row stretched to the box.
    fn place_new(&self, size: (f64, f64), bounds: (f64, f64), row: bool) -> Fitted {
        match (self.mode, row) {
            (SizeMode::Scale, _) => self.fit.place(size, bounds, self.align),
            (_, true) => AS_IT_IS,
            (_, false) => ScaleFit::Fill.place(size, bounds, (0.0, 0.0)),
        }
    }

    /// Where an old look of `size` goes in a box of `bounds`: as the row is fitted
    /// (`content-fade`: unscaled in `clip`, by the fit otherwise, as a container fits a
    /// child's old look), or stretched to the box (a look carried from elsewhere without
    /// `content-fade`).
    fn place_old(&self, size: (f64, f64), bounds: (f64, f64), fitted: bool) -> Fitted {
        match (fitted, self.mode) {
            (false, _) => ScaleFit::Fill.place(size, bounds, (0.0, 0.0)),
            (true, SizeMode::Clip) => AS_IT_IS,
            (true, _) => self.fit.place(size, bounds, self.align),
        }
    }
}

/// A row's own drawing in a recording of it: under the transforms (and single-child
/// containers) put around it, the node GTK keeps for the row while nothing in it changes.
fn innermost(node: &gsk::RenderNode) -> gsk::RenderNode {
    let mut node = node.clone();
    loop {
        let next = if let Some(t) = node.downcast_ref::<gsk::TransformNode>() {
            t.child()
        } else if let Some(c) = node.downcast_ref::<gsk::ContainerNode>()
            && c.n_children() == 1
        {
            c.child(0)
        } else {
            return node;
        };
        node = next;
    }
}

/// A picture (not rendered) of `paintable` drawn at `size`, for an old look.
fn picture_of(paintable: &gdk::Paintable, size: (f64, f64)) -> Option<crate::picture::Picture> {
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, size.0, size.1);
    snapshot.to_node().map(|node| crate::picture::Picture::of_drawing(&node, size))
}

/// Draw `content` of `size`, placed by `fitted` in a box of `bounds` (clipped to it
/// where it sticks out), at `opacity`.
fn draw_fitted(target: &gtk::Snapshot, bounds: (f64, f64), size: (f64, f64), fitted: Fitted, opacity: f64, content: impl FnOnce(&gtk::Snapshot)) {
    if opacity <= 0.0 {
        return;
    }
    if opacity < 1.0 {
        target.push_opacity(opacity);
    }
    let clipped = fitted.overflows(size, bounds);
    if clipped {
        target.push_clip(&graphene::Rect::new(0.0, 0.0, bounds.0 as f32, bounds.1 as f32));
    }
    target.save();
    if !fitted.is_identity() {
        target.translate(&graphene::Point::new(fitted.dx as f32, fitted.dy as f32));
        target.scale(fitted.sx as f32, fitted.sy as f32);
    }
    content(target);
    target.restore();
    if clipped {
        target.pop();
    }
    if opacity < 1.0 {
        target.pop();
    }
}

/// Draw a row flying in, in its box of `bounds` (the snapshot's origin is the box's
/// corner): its old look, if it has one, and the row (or its texture, or a picture with
/// no row), each with its opacity. `rect` is the box for the record of what was drawn.
fn draw_arrival(target: &gtk::Snapshot, a: &Arrival, bounds: (f64, f64), row_drawn: bool, look: &FlightLook, now: f64, rect: Rect) -> crate::__private::ArrivalDrawn {
    let (old_opacity, new_opacity) = a.look.as_ref().map_or((0.0, 1.0), |l| l.mode.opacities((l.progress.value(now) / SHOWN).clamp(0.0, 1.0)));
    let frozen = a.frozen.as_ref().filter(|_| row_drawn && look.picture && !a.live);
    let new = match frozen {
        Some(f) => Some((f.texture.clone(), f.size)),
        None => a.picture.clone().map(|p| (p, a.picture_size)),
    };
    // Scaled live: the texture of the row's drawing (`ScaledCache`).
    let texture = a.scaled_image.as_ref().filter(|_| frozen.is_none() && row_drawn);
    let new_fitted = new.as_ref().map_or(AS_IT_IS, |(_, size)| look.place_new(*size, bounds, row_drawn));
    let old_fitted = a.look.as_ref().map(|l| look.place_old(l.old.size, bounds, l.fitted));
    let draw_new = |target: &gtk::Snapshot| {
        if let Some((paintable, size)) = &new {
            draw_fitted(target, bounds, *size, new_fitted, new_opacity, |t| match texture {
                Some(image) => t.append_node(image),
                None => paintable.snapshot(t, size.0, size.1),
            });
        }
    };
    let draw_old = |target: &gtk::Snapshot| {
        if let (Some(l), Some(fitted)) = (&a.look, old_fitted) {
            draw_fitted(target, bounds, l.old.size, fitted, old_opacity, |t| l.old.snapshot(t));
        }
    };
    if a.look.as_ref().is_none_or(|l| l.mode.new_on_top()) {
        draw_old(target);
        draw_new(target);
    } else {
        draw_new(target);
        draw_old(target);
    }
    crate::__private::ArrivalDrawn {
        rect,
        content: new.as_ref().map_or((0.0, 0.0), |(_, size)| *size),
        scale: (new_fitted.sx, new_fitted.sy),
        offset: (new_fitted.dx, new_fitted.dy),
        row: row_drawn,
        picture: frozen.is_some(),
        texture: texture.is_some(),
        opacities: (old_opacity, if new.is_some() { new_opacity } else { 0.0 }),
        old: a.look.as_ref().zip(old_fitted).map(|(l, f)| (l.old.size, (f.sx, f.sy))),
    }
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
        /// `arrive_with` (and the end of a drop): the departures for the first items put
        /// in during it, in order, and the items that took them.
        pub(super) arriving: RefCell<Vec<Departure>>,
        pub(super) arrived: RefCell<Vec<glib::Object>>,
        /// A drag and drop hovering over the list.
        pub(super) dropping: RefCell<Option<DropGap>>,
        /// What the pointer holds in a drop when it isn't drawn like the row
        /// (`set_drop_icon`): a texture of it and its size.
        pub(super) drop_icon: RefCell<Option<(gdk::Paintable, (f64, f64))>>,
        /// Whether the pointer or the model's sorter places a drop's gap over a sorted
        /// model (`drop-order`).
        pub(super) drop_order: Cell<DropOrder>,
        /// How the gap meets section headers (`drop-sections`).
        pub(super) drop_sections: Cell<DropSections>,
        /// While `finish_drop_with`'s `insert` runs: where the gap was, and its section.
        pub(super) landing: Cell<Option<(u32, Option<DropSection>)>>,
        pub(super) incoming: RefCell<Vec<Incoming>>,
        pub(super) arrivals: RefCell<Vec<Arrival>>,
        /// Rows flying in scaled, drawn from a texture kept, textures rendered for them,
        /// and drawn live (`ScaledCache`).
        pub(super) scaled_counts: Cell<(u64, u64, u64)>,
        /// Items taken out here that fly on elsewhere: no picture of them is left.
        pub(super) flown: RefCell<Vec<glib::WeakRef<glib::Object>>>,
        /// The layer the flights are drawn in.
        pub(super) flight_layer: RefCell<Option<glib::WeakRef<TransitionLayer>>>,
        /// How a row flying in is sized and drawn (`size-mode`, `scale-fit`,
        /// `scale-xalign`, `scale-yalign`, `move-as-picture`, `content-fade`).
        pub(super) size_mode: Cell<SizeMode>,
        pub(super) scale_fit: Cell<ScaleFit>,
        pub(super) scale_xalign: Cell<f64>,
        pub(super) scale_yalign: Cell<f64>,
        pub(super) move_as_picture: Cell<bool>,
        pub(super) content_fade: Cell<ContentFade>,
        /// Asked for each item's own options when its flight in starts.
        pub(super) arrival_options_func: RefCell<Option<ArrivalOptionsFunc>>,
        /// The factories of the animator's own for the rows (`stand-in-factory`) and
        /// headers (`stand-in-header-factory`) of a drop's stand-ins.
        pub(super) stand_in_factory: RefCell<Option<gtk::ListItemFactory>>,
        pub(super) stand_in_header_factory: RefCell<Option<gtk::ListItemFactory>>,
        /// The list view's factories we wrap now, so the stand-ins go to ours.
        pub(super) wrapped: RefCell<Vec<Wrapped>>,
        /// List items and headers showing a stand-in through a stand-in factory, by
        /// pointer.
        pub(super) swapped: RefCell<HashMap<Ptr, Swapped>>,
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
                dropping: RefCell::default(),
                drop_icon: RefCell::default(),
                drop_order: Cell::new(DropOrder::Sorter),
                drop_sections: Cell::new(DropSections::Join),
                landing: Cell::new(None),
                incoming: RefCell::default(),
                arrivals: RefCell::default(),
                scaled_counts: Cell::new((0, 0, 0)),
                flown: RefCell::default(),
                flight_layer: RefCell::default(),
                size_mode: Cell::new(SizeMode::Clip),
                scale_fit: Cell::new(ScaleFit::FillWidth),
                scale_xalign: Cell::new(0.5),
                scale_yalign: Cell::new(0.0),
                move_as_picture: Cell::new(false),
                content_fade: Cell::new(ContentFade::None),
                arrival_options_func: RefCell::default(),
                stand_in_factory: RefCell::default(),
                stand_in_header_factory: RefCell::default(),
                wrapped: RefCell::default(),
                swapped: RefCell::default(),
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
                    glib::ParamSpecEnum::builder_with_default("size-mode", SizeMode::Clip).explicit_notify().build(),
                    glib::ParamSpecEnum::builder_with_default("scale-fit", ScaleFit::FillWidth).explicit_notify().build(),
                    glib::ParamSpecDouble::builder("scale-xalign").minimum(0.0).maximum(1.0).default_value(0.5).explicit_notify().build(),
                    glib::ParamSpecDouble::builder("scale-yalign").minimum(0.0).maximum(1.0).default_value(0.0).explicit_notify().build(),
                    glib::ParamSpecBoolean::builder("move-as-picture").default_value(false).explicit_notify().build(),
                    glib::ParamSpecEnum::builder_with_default("content-fade", ContentFade::None).explicit_notify().build(),
                    glib::ParamSpecObject::builder::<gtk::ListItemFactory>("stand-in-factory").explicit_notify().build(),
                    glib::ParamSpecObject::builder::<gtk::ListItemFactory>("stand-in-header-factory").explicit_notify().build(),
                    glib::ParamSpecEnum::builder_with_default("drop-order", DropOrder::Sorter).explicit_notify().build(),
                    glib::ParamSpecEnum::builder_with_default("drop-sections", DropSections::Join).explicit_notify().build(),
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
                "size-mode" => self.set_flight_option(&self.size_mode, value.get().unwrap(), "size-mode"),
                "scale-fit" => self.set_flight_option(&self.scale_fit, value.get().unwrap(), "scale-fit"),
                "scale-xalign" => self.set_flight_option(&self.scale_xalign, value.get().unwrap(), "scale-xalign"),
                "scale-yalign" => self.set_flight_option(&self.scale_yalign, value.get().unwrap(), "scale-yalign"),
                "move-as-picture" => self.set_flight_option(&self.move_as_picture, value.get().unwrap(), "move-as-picture"),
                "content-fade" => self.set_flight_option(&self.content_fade, value.get().unwrap(), "content-fade"),
                "stand-in-factory" => self.set_stand_in_factory(false, value.get().unwrap()),
                "stand-in-header-factory" => self.set_stand_in_factory(true, value.get().unwrap()),
                "drop-order" => {
                    let order: DropOrder = value.get().unwrap();
                    if self.drop_order.replace(order) != order {
                        self.update_drop();
                        self.obj().notify("drop-order");
                    }
                }
                "drop-sections" => {
                    let sections: DropSections = value.get().unwrap();
                    if self.drop_sections.replace(sections) != sections {
                        self.update_drop();
                        self.obj().notify("drop-sections");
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
                "size-mode" => self.size_mode.get().to_value(),
                "scale-fit" => self.scale_fit.get().to_value(),
                "scale-xalign" => self.scale_xalign.get().to_value(),
                "scale-yalign" => self.scale_yalign.get().to_value(),
                "move-as-picture" => self.move_as_picture.get().to_value(),
                "content-fade" => self.content_fade.get().to_value(),
                "stand-in-factory" => self.stand_in_factory.borrow().to_value(),
                "stand-in-header-factory" => self.stand_in_header_factory.borrow().to_value(),
                "drop-order" => self.drop_order.get().to_value(),
                "drop-sections" => self.drop_sections.get().to_value(),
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
        /// list draws nothing at its place) as the size mode says: at its own size and cut
        /// to the box in flight (`clip`), laid out at the box's size (`reflow-*`, see
        /// `apply`), or scaled into the box (`scale`); live, or from a texture taken once
        /// (`move-as-picture`). Without a row, the picture of it. An old look
        /// (`content-fade`, a look carried from elsewhere) fades into it.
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
            let mut ancestors = None;
            let mut scaled_frame = None;
            for a in arrivals.iter_mut() {
                let look = self.flight_look(&list, &a.options);
                let opacity = fade(a.shown.value(now));
                let r = shift(a.drawn(now, scroll), (ox, oy));
                // The row as the list view would draw it, from its own drawing.
                let mut own_drawing = None;
                let mut own_node = None;
                let mut own_row = None;
                if a.to_row
                    && let Some(row) = rows.get(&a.key)
                    && let Some(placed) = a.placed
                {
                    // Its whole allocation (the outer box, margins included, which is
                    // what lands in the row's box), from where it was put aside.
                    let own = gtk::Snapshot::new();
                    own.translate(&graphene::Point::new(-placed.x as f32, -placed.y as f32));
                    list.snapshot_child(row, &own);
                    let size = graphene::Size::new(placed.w as f32, placed.h as f32);
                    if let Some(node) = own.to_node() {
                        let again = gtk::Snapshot::new();
                        again.append_node(&node);
                        a.picture = again.to_paintable(Some(&size));
                        a.picture_size = (placed.w, placed.h);
                        own_drawing = Some(innermost(&node));
                        own_node = Some(node);
                        own_row = Some(row.clone());
                    }
                }
                let row_drawn = a.to_row && !a.leaving && own_drawing.is_some();
                if row_drawn && look.picture && !a.live {
                    self.update_frozen(a, own_drawing.as_ref(), &look, &list, (r.w, r.h), now);
                } else if !row_drawn || a.live {
                    a.frozen = None;
                }
                // Scaled live: from a texture of its drawing while that is the same.
                a.scaled_image = None;
                let frozen = row_drawn && look.picture && !a.live && a.frozen.is_some();
                match (&own_node, &own_drawing, &own_row) {
                    (Some(node), Some(key), Some(row)) if row_drawn && !frozen && look.mode == SizeMode::Scale => {
                        let f = look.place_new(a.picture_size, (r.w, r.h), true);
                        let (ax, ay) = ancestors.get_or_insert_with(|| scaled_cache::scale_of(obj.upcast_ref()));
                        let frame = scaled_frame.get_or_insert_with(|| scaled_cache::frame_of(obj.upcast_ref()));
                        let (image, used) = a.scaled.image(obj.upcast_ref(), frame, row.upcast_ref(), key, node, (f.sx * *ax, f.sy * *ay), None);
                        a.scaled_image = image;
                        let (kept, rendered, live) = self.scaled_counts.get();
                        self.scaled_counts.set(match used {
                            scaled_cache::Use::Kept | scaled_cache::Use::Near => (kept + 1, rendered, live),
                            scaled_cache::Use::Rendered => (kept, rendered + 1, live),
                            scaled_cache::Use::Ahead => (kept + 1, rendered + 1, live),
                            scaled_cache::Use::Live => (kept, rendered, live + 1),
                        });
                    }
                    _ => a.scaled.clear(),
                }
                if (a.picture.is_none() && a.look.is_none()) || opacity <= 0.0 {
                    a.seen = None;
                    continue;
                }
                let from = shift(Rect::new(a.from.x - scroll.0, a.from.y - scroll.1, a.from.w, a.from.h), (ox, oy));
                let clip = from.union(&seen);
                target.push_clip(&graphene::Rect::new(clip.x as f32, clip.y as f32, clip.w as f32, clip.h as f32));
                target.save();
                target.translate(&graphene::Point::new(r.x as f32, r.y as f32));
                target.push_opacity(opacity);
                a.seen = Some(draw_arrival(&target, a, (r.w, r.h), row_drawn, &look, now, Rect::new(r.x - ox, r.y - oy, r.w, r.h)));
                target.pop();
                target.restore();
                target.pop();
            }
            if let Some(layer) = layer {
                layer.set_flight(obj.upcast_ref(), target.to_node());
                self.flight_layer.replace(Some(layer.downgrade()));
            }
        }

        /// The options a row flying in with its own `options` is drawn with, now (each
        /// one not set is the animator's: `size-mode`, `scale-fit` and its alignment
        /// mirrored right to left, `move-as-picture`, `content-fade`).
        pub(super) fn flight_look(&self, list: &gtk::Widget, options: &ArrivalOptions) -> FlightLook {
            let mode = options.size_mode.unwrap_or(self.size_mode.get());
            let x = options.scale_xalign.unwrap_or(self.scale_xalign.get());
            let x = if list.direction() == gtk::TextDirection::Rtl { 1.0 - x } else { x };
            FlightLook {
                mode,
                fit: options.scale_fit.unwrap_or(self.scale_fit.get()),
                align: (x, options.scale_yalign.unwrap_or(self.scale_yalign.get())),
                picture: options.move_as_picture.unwrap_or(self.move_as_picture.get()) && matches!(mode, SizeMode::Scale | SizeMode::Clip),
                fade: self.content_fade_for(options),
            }
        }

        /// The `content-fade` of a row flying in with its own `options`.
        fn content_fade_for(&self, options: &ArrivalOptions) -> ContentFade {
            options.content_fade.unwrap_or(self.content_fade.get())
        }

        /// `move-as-picture`: the texture a row flying in is drawn from, taken from its
        /// drawing the first time it is drawn in flight. When GTK draws the row anew (new
        /// content) with `content-fade` set, the texture crossfades into a new one; anew in
        /// the middle of that crossfade, what is drawn fades into the live row, which it
        /// stays until it lands. Without `content-fade` the new content shows when it lands.
        fn update_frozen(&self, a: &mut Arrival, drawing: Option<&gsk::RenderNode>, look: &FlightLook, list: &gtk::Widget, bounds: (f64, f64), now: f64) {
            let Some(picture) = a.picture.clone() else { return };
            let size = (picture.intrinsic_width() as f64, picture.intrinsic_height() as f64);
            // Sharp at the largest scale it is drawn at (where it left, in `scale`).
            let zoom = match look.mode {
                SizeMode::Scale => {
                    let f = look.fit.place(size, (a.from.w, a.from.h), look.align);
                    f.sx.max(f.sy).clamp(1.0, 4.0)
                }
                _ => 1.0,
            };
            let take = |picture: &gdk::Paintable| Frozen {
                texture: to_texture(picture, size.0, size.1, zoom, list).unwrap_or_else(|| picture.clone()),
                size,
                drawing: drawing.cloned(),
            };
            let same = |f: &Frozen| match (&f.drawing, drawing) {
                (Some(a), Some(b)) => a.as_ptr() == b.as_ptr(),
                _ => true,
            };
            match &a.frozen {
                None => a.frozen = Some(take(&picture)),
                Some(f) if same(f) => {}
                // New content, but no crossfade: frozen until it lands.
                Some(_) if look.fade == ContentFade::None => {}
                Some(f) => {
                    let again = a.look.as_ref().is_some_and(|l| !l.progress.is_settled(now));
                    let old = if again {
                        // The mix as it is drawn: it fades into the live row.
                        let mix = gtk::Snapshot::new();
                        draw_arrival(&mix, a, bounds, true, look, now, Rect::new(0.0, 0.0, bounds.0, bounds.1));
                        mix.to_node().map(|node| crate::picture::Picture::of_drawing(&node, bounds))
                    } else {
                        picture_of(&f.texture, f.size)
                    };
                    let Some(old) = old else { return };
                    if again {
                        a.live = true;
                        a.frozen = None;
                    } else {
                        a.frozen = Some(take(&picture));
                    }
                    a.look = Some(ArrivalLook { old, mode: look.fade, progress: Channel::moving(self.fade_curve(), now, SHOWN, 0.0, 0.0), fitted: true });
                }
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

        /// Set one of the options for rows flying in, notifying a change. Flights under
        /// way take it from their next frame on.
        fn set_flight_option<T: Copy + PartialEq>(&self, cell: &Cell<T>, value: T, name: &str) {
            if cell.replace(value) != value {
                self.obj().notify(name);
                self.obj().queue_allocate();
            }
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
            self.cancel_drop();
            self.finish();
            if let Some(old) = self.list.take() {
                for id in self.list_handlers.take() {
                    old.disconnect(id);
                }
                self.unwrap_factories(&old);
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
            // (A drop's stand-ins are in the old one.)
            self.cancel_drop();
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
            let names = factory_names(list);
            // A stand-in factory: the list view's factories are wrapped (not from inside
            // the list view's setter: see below). The ones wrapped just now have bound
            // their rows through us.
            let fresh = if from_notify { Vec::new() } else { self.wrap_factories(list) };
            let wrap_later = from_notify && self.needs_wrapping(list);
            let mut rebind = Vec::new();
            for &name in &names {
                let Some(factory) = list.property::<Option<gtk::ListItemFactory>>(name) else { continue };
                // (Ours tells us of its rows itself.)
                if self.wrapped.borrow().iter().any(|w| w.name == name && w.ours.upcast_ref::<gtk::ListItemFactory>() == &factory) {
                    if !fresh.contains(&name) {
                        rebind.push(name);
                    }
                    continue;
                }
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
                rebind.push(name);
            }
            // Rows and headers bound before we listened: have the list view bind them
            // again.
            if !from_notify {
                if !rebind.is_empty() && list.first_child().is_some() {
                    self.rebind(list, &rebind);
                }
                return;
            }
            if !wrap_later && (rebind.is_empty() || list.first_child().is_none()) {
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
                    if wrap_later {
                        imp.connect_factories(&list, false);
                    } else {
                        imp.rebind(&list, &rebind);
                    }
                }
                glib::ControlFlow::Break
            });
            if let Some(old) = self.pending_rebind.replace(Some(id)) {
                old.remove();
            }
        }

        /// The stand-in factory for rows, or for headers.
        fn stand_in_factory_for(&self, header: bool) -> Option<gtk::ListItemFactory> {
            if header { self.stand_in_header_factory.borrow().clone() } else { self.stand_in_factory.borrow().clone() }
        }

        /// `set_stand_in_factory` and `set_stand_in_header_factory`.
        pub(super) fn set_stand_in_factory(&self, header: bool, factory: Option<gtk::ListItemFactory>) {
            if let Some(f) = &factory
                && !is_stand_in_factory(f)
            {
                glib::g_critical!("ListAnimator", "a stand-in factory is a GtkSignalListItemFactory or a GtkBuilderListItemFactory, not a {}", f.type_().name());
                return;
            }
            let cell = if header { &self.stand_in_header_factory } else { &self.stand_in_factory };
            if *cell.borrow() == factory {
                return;
            }
            cell.replace(factory);
            if let Some(list) = self.list.borrow().clone() {
                self.connect_factories(&list, false);
            }
            self.obj().notify(if header { "stand-in-header-factory" } else { "stand-in-factory" });
        }

        /// Whether a factory of the list view is the one we wrap for `name`.
        fn is_ours(&self, name: &str, factory: Option<&gtk::ListItemFactory>) -> bool {
            factory.is_some_and(|f| self.wrapped.borrow().iter().any(|w| w.name == name && w.ours.upcast_ref::<gtk::ListItemFactory>() == f))
        }

        /// Whether the list view's factories are wrapped as the stand-in factories say.
        fn needs_wrapping(&self, list: &gtk::Widget) -> bool {
            factory_names(list).into_iter().any(|name| {
                let current = list.property::<Option<gtk::ListItemFactory>>(name);
                let want = self.stand_in_factory_for(name == "header-factory").is_some();
                let ours = self.is_ours(name, current.as_ref());
                if want { !ours && current.is_some_and(|f| f.is::<gtk::SignalListItemFactory>()) } else { ours }
            })
        }

        /// Wrap the list view's factories for which a stand-in factory is set (and give
        /// the app's back for which none is): returns the names set just now (their rows
        /// are set up and bound again by the list view).
        fn wrap_factories(&self, list: &gtk::Widget) -> Vec<&'static str> {
            let mut changed = Vec::new();
            self.rebinding.set(true);
            for name in factory_names(list) {
                let header = name == "header-factory";
                let current = list.property::<Option<gtk::ListItemFactory>>(name);
                let want = self.stand_in_factory_for(header).is_some();
                if self.is_ours(name, current.as_ref()) {
                    if !want {
                        let app = self.wrapped.borrow().iter().find(|w| w.name == name).map(|w| w.app.clone());
                        list.set_property(name, app);
                        self.wrapped.borrow_mut().retain(|w| w.name != name);
                        changed.push(name);
                    }
                    continue;
                }
                // (The app set a factory of its own since.)
                self.wrapped.borrow_mut().retain(|w| w.name != name);
                let Some(app) = current.and_then(|f| f.downcast::<gtk::SignalListItemFactory>().ok()) else { continue };
                if !want {
                    continue;
                }
                let ours = self.wrapper(&app, header);
                self.wrapped.borrow_mut().push(Wrapped { name, app, ours: ours.clone() });
                list.set_property(name, &ours);
                changed.push(name);
            }
            self.rebinding.set(false);
            changed
        }

        /// Give the list view the app's factories back.
        fn unwrap_factories(&self, list: &gtk::Widget) {
            let wrapped = self.wrapped.take();
            self.rebinding.set(true);
            for w in wrapped {
                if list.property::<Option<gtk::ListItemFactory>>(w.name).as_ref() == Some(w.ours.upcast_ref()) {
                    list.set_property(w.name, &w.app);
                }
            }
            self.rebinding.set(false);
        }

        /// A factory for the list view that hands every row to `app` (its signals, in
        /// the list view's order), except a stand-in's, which the stand-in factory gets.
        fn wrapper(&self, app: &gtk::SignalListItemFactory, header: bool) -> gtk::SignalListItemFactory {
            let ours = gtk::SignalListItemFactory::new();
            let a = app.clone();
            ours.connect_setup(move |_, object| a.emit_by_name::<()>("setup", &[object]));
            let a = app.clone();
            ours.connect_teardown(move |_, object| a.emit_by_name::<()>("teardown", &[object]));
            let (a, weak) = (app.clone(), self.obj().downgrade());
            ours.connect_bind(move |_, object| {
                let obj = weak.upgrade();
                if obj.as_ref().is_some_and(|o| o.imp().bind_stand_in(object, header)) {
                    return;
                }
                a.emit_by_name::<()>("bind", &[object]);
                if let Some(obj) = obj {
                    obj.imp().bind(object, header);
                }
            });
            let (a, weak) = (app.clone(), self.obj().downgrade());
            ours.connect_unbind(move |_, object| {
                let obj = weak.upgrade();
                if obj.as_ref().is_some_and(|o| o.imp().unbind_stand_in(object)) {
                    return;
                }
                a.emit_by_name::<()>("unbind", &[object]);
                if let Some(obj) = obj {
                    obj.imp().unbind(object);
                }
            });
            ours
        }

        /// A wrapped factory binds `object`: if it shows a stand-in and a stand-in factory
        /// is set for it, the app's widget is put aside and the stand-in factory sets up
        /// and binds the list item instead (the row kept empty as any stand-in's).
        fn bind_stand_in(&self, object: &glib::Object, header: bool) -> bool {
            let Some(factory) = self.stand_in_factory_for(header) else { return false };
            let item = object.property::<Option<glib::Object>>("item");
            if !item.is_some_and(|i| self.is_stand_in(&i)) {
                return false;
            }
            // (First: the list item's own settings are noted before the stand-in
            // factory may change them.)
            self.bind(object, header);
            let settings = ItemSettings::of(object);
            let app_child = child_of(object);
            set_child_of(object, None);
            stand_in_step(&factory, "setup", object);
            stand_in_step(&factory, "bind", object);
            if let Some(item) = object.downcast_ref::<gtk::ListItem>() {
                item.set_focusable(false);
                item.set_selectable(false);
                item.set_activatable(false);
            }
            self.swapped.borrow_mut().insert(ptr(object), Swapped { object: object.clone(), factory, app_child, settings });
            true
        }

        /// A wrapped factory unbinds `object`: if a stand-in factory showed it, that
        /// factory unbinds and tears it down, and the app's widget and settings are back
        /// (for the app's next bind of the recycled row).
        fn unbind_stand_in(&self, object: &glib::Object) -> bool {
            let Some(s) = self.swapped.borrow_mut().remove(&ptr(object)) else { return false };
            self.give_back(&s);
            self.unbind(object);
            true
        }

        fn give_back(&self, s: &Swapped) {
            stand_in_step(&s.factory, "unbind", &s.object);
            stand_in_step(&s.factory, "teardown", &s.object);
            set_child_of(&s.object, s.app_child.as_ref());
            if let Some(settings) = &s.settings {
                settings.restore(&s.object);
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
                        && (obj.imp().is_animating()
                            || !obj.imp().ghosts.borrow().is_empty()
                            || !obj.imp().arrivals.borrow().is_empty()
                            || obj.imp().dropping.borrow().is_some())
                    {
                        obj.queue_allocate();
                        obj.queue_draw();
                    }
                });
                handlers.push((adj, id));
            }
        }

        fn bind(&self, object: &glib::Object, header: bool) {
            // (A row the factory builds off the screen to be measured is no row of ours.
            // It may be bound before it is put in the list it is built in.)
            if crate::resolve::probing() && !child_of(object).is_some_and(|c| self.list.borrow().as_ref().is_some_and(|l| c.is_ancestor(l))) {
                return;
            }
            let item = object.property::<Option<glib::Object>>("item");
            let stand_in = !header && item.as_ref().is_some_and(|i| self.is_stand_in(i));
            {
                let mut bound = self.bound.borrow_mut();
                let entry = bound.entry(ptr(object)).or_insert_with(|| Bound {
                    object: object.clone(),
                    item: None,
                    header,
                    seen: 0,
                    base: None,
                    applied: None,
                    inset: (0.0, 0.0),
                    touched: false,
                    row: OnceCell::new(),
                    stand_in: None,
                });
                entry.item = item;
                entry.seen = 0;
                entry.applied = None;
            }
            self.mark_stand_in(object, stand_in);
        }

        fn unbind(&self, object: &glib::Object) {
            self.mark_stand_in(object, false);
            let removed = self.bound.borrow_mut().remove(&ptr(object));
            if let Some(b) = removed
                && b.touched
                && let Some(widget) = b.widget()
            {
                widget.set_opacity(1.0);
            }
        }

        /// Whether `item` is a stand-in of the drop hovering over the list.
        fn is_stand_in(&self, item: &glib::Object) -> bool {
            self.dropping.borrow().as_ref().is_some_and(|d| d.stand_ins.contains(item))
        }

        fn is_stand_in_key(&self, key: Key) -> bool {
            matches!(key, Key::Row(p) if self.dropping.borrow().as_ref().is_some_and(|d| d.stand_ins.iter().any(|i| ptr(i) == p)))
        }

        /// The row of list item `object` holds the gap for a drop (`on`), or no longer:
        /// its list item not focusable, selectable or activatable, and its widget (once
        /// the list view has it, see [`hide_stand_in_rows`](Self::hide_stand_in_rows))
        /// drawn empty, not under the pointer, left out for screen readers (as the
        /// container's stand-in is); then all as it was.
        fn mark_stand_in(&self, object: &glib::Object, on: bool) {
            let (widget, was) = {
                let mut bound = self.bound.borrow_mut();
                let Some(b) = bound.get_mut(&ptr(object)) else { return };
                if b.stand_in.is_some() == on {
                    return;
                }
                let item = object.downcast_ref::<gtk::ListItem>();
                let was = b.stand_in.take();
                if on {
                    b.stand_in = Some((item.map_or(Kept(true, true, true), |i| Kept(i.is_focusable(), i.is_selectable(), i.is_activatable())), false));
                }
                // (Its widget only if it was kept empty: the list view has it then.)
                (was.filter(|w| w.1).and_then(|_| b.widget()), was)
            };
            if let Some(item) = object.downcast_ref::<gtk::ListItem>() {
                let Kept(focusable, selectable, activatable) = was.map_or(Kept(false, false, false), |w| w.0);
                item.set_focusable(focusable);
                item.set_selectable(selectable);
                item.set_activatable(activatable);
            }
            if let Some(widget) = widget {
                widget.set_opacity(1.0);
                widget.set_can_target(true);
                widget.reset_state(gtk::AccessibleState::Hidden);
            }
        }

        /// Keep the rows of a drop's stand-ins empty, once the list view has laid them out.
        fn hide_stand_in_rows(&self, list: &gtk::Widget) {
            let rows: Vec<gtk::Widget> = self
                .bound
                .borrow_mut()
                .values_mut()
                .filter_map(|b| {
                    let s = b.stand_in.as_mut().filter(|s| !s.1)?;
                    let widget = b.row.get().and_then(|w| w.upgrade()).or_else(|| {
                        // (Only a widget the list view has: see `Bound::stand_in`.)
                        let item = b.object.downcast_ref::<gtk::ListItem>()?;
                        let row = item.child()?.parent()?;
                        Some(row)
                    })?;
                    if widget.parent().as_ref() != Some(list) {
                        return None;
                    }
                    let _ = b.row.set(widget.downgrade());
                    s.1 = true;
                    Some(widget)
                })
                .collect();
            for widget in rows {
                widget.set_opacity(0.0);
                widget.set_can_target(false);
                widget.update_state(&[gtk::accessible::State::Hidden(true)]);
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
                // (The gap of a drop: nothing to see, nothing leaves from there.)
                if !widget.is_mapped() || b.stand_in.is_some() || self.is_stand_in_key(key) {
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
            // (The stand-ins of a drop come from nowhere.)
            let added: Vec<glib::Object> = added.iter().filter(|i| !self.is_stand_in(i)).cloned().collect();
            let mut claimed = Vec::new();
            {
                let mut arriving = self.arriving.borrow_mut();
                for item in &added {
                    if arriving.is_empty() {
                        break;
                    }
                    self.arrived.borrow_mut().push(item.clone());
                    claimed.push((item.clone(), arriving.remove(0)));
                }
            }
            // (With `accept-arrivals` off they are taken all the same, and not used.)
            let by_key = crate::departure::claim_any(&added);
            if self.accept_arrivals.get() {
                let explicit: Vec<glib::Object> = claimed.iter().map(|(i, _)| i.clone()).collect();
                claimed.extend(by_key.into_iter().filter(|(item, _)| !explicit.contains(item)));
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
                // (A departure without a source, a drop's, has its own picture: for a row not
                // laid out.)
                let picture = if fly { departure.take_source_picture().or_else(|| departure.picture.clone()) } else { departure.picture.clone() };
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
            let mut carried = None;
            let mut options = ArrivalOptions::default();
            let arrival = self.arrivals.borrow().iter().find(|a| a.key == key && !a.leaving).map(|a| {
                let r = a.drawn(now, scroll);
                // (Its own options go on with it.)
                options = a.options;
                let flight_look = self.flight_look(&list, &a.options);
                // In the middle of a crossfade into its row: the receiver goes on with it,
                // from the old look as it is drawn in the box now.
                carried = a.look.as_ref().filter(|l| !l.progress.is_settled(now)).and_then(|l| {
                    let bounds = (r.w, r.h);
                    let fitted = flight_look.place_old(l.old.size, bounds, l.fitted);
                    let snapshot = gtk::Snapshot::new();
                    draw_fitted(&snapshot, bounds, l.old.size, fitted, 1.0, |t| l.old.snapshot(t));
                    Some(crate::departure::CarriedLook {
                        old: crate::picture::Picture::of_drawing(&snapshot.to_node()?, bounds),
                        receivers_mode: false,
                        mode: l.mode,
                        progress: ((l.progress.value(now) / SHOWN).clamp(0.0, 1.0), l.progress.velocity(now) / SHOWN),
                    })
                });
                (r, a.geo.velocity(now), (a.shown.value(now), a.shown.velocity(now)))
            });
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
                // (In the window's units: a list drawn scaled moves it faster or slower on
                // screen than in its own coordinates.)
                velocity: crate::departure::velocity_through(&m, rect, velocity),
                tf: None,
                shown,
                // (The list leaves its own picture where it was, for the crossfade.)
                picture: None,
                time: glib::monotonic_time(),
                source: Some(Source::List(obj.downgrade(), item.downgrade())),
                look: carried,
                arrival: options,
            })
        }

        /// Where the animator draws `row` (a row widget of its list view) now and `ahead`
        /// seconds later on its animations, as transforms from the row to the list view;
        /// how much the size it is laid out at grows meanwhile (width and height, by
        /// factor: flying in in a `reflow` mode it follows its box); and the frame
        /// clock's time of the frame now is (µs). A row gliding (making room, closing a
        /// gap, moving with its item) is laid out where it is drawn; one flying in is
        /// laid out out of sight and drawn in flight, as the size mode says (unscaled, or
        /// scaled by the fit in `scale`). `None` when its animations don't move it, or
        /// the clock doesn't run.
        pub(crate) fn motion_of(&self, row: &gtk::Widget, ahead: f64) -> Option<(gsk::Transform, gsk::Transform, (f64, f64), i64)> {
            let since = self.clock.borrow().last_frame()?;
            let list = self.list.borrow().clone()?;
            if row.parent().as_ref() != Some(&list) || motion::level(&*self.obj()) == MotionLevel::Off {
                return None;
            }
            let (key, base, inset) = {
                let bound = self.bound.borrow();
                let b = bound.values().find(|b| b.widget().as_ref() == Some(row))?;
                (b.key()?, b.base?, b.inset)
            };
            let now = self.now();
            let later = now + ahead;
            let arrivals = self.arrivals.borrow();
            if let Some(a) = arrivals.iter().find(|a| a.key == key && a.to_row && !a.leaving) {
                let placed = a.placed?;
                let scroll = scroll_of(&list);
                let look = self.flight_look(&list, &a.options);
                // (Drawn from a picture of the row at the size it was taken at, or from
                // the row at the size it is laid out at.)
                let size = a.frozen.as_ref().filter(|_| look.picture && !a.live).map_or((placed.w, placed.h), |f| f.size);
                let at = |t: f64| {
                    let r = a.drawn(t, scroll);
                    let f = look.place_new(size, (r.w, r.h), true);
                    let tf = gsk::Transform::new().translate(&graphene::Point::new((r.x + f.dx) as f32, (r.y + f.dy) as f32)).scale(f.sx as f32, f.sy as f32);
                    (tf, r)
                };
                let ((now_tf, r0), (later_tf, r1)) = (at(now), at(later));
                let follows = match look.mode {
                    SizeMode::ReflowAll => (true, true),
                    SizeMode::ReflowWidth => (true, false),
                    _ => (false, false),
                };
                let grow = |follows: bool, a: f64, b: f64| if follows && a > 0.5 { b / a } else { 1.0 };
                return Some((now_tf, later_tf, (grow(follows.0, r0.w, r1.w), grow(follows.1, r0.h, r1.h)), since));
            }
            drop(arrivals);
            let anims = self.anims.borrow();
            let anim = anims.get(&key)?;
            if anim.dx.is_settled(now) && anim.dy.is_settled(now) {
                return None;
            }
            let at = |t: f64| {
                let (dx, dy) = anim.offset(t);
                gsk::Transform::new().translate(&graphene::Point::new((base.x + dx + inset.0) as f32, (base.y + dy + inset.1) as f32))
            };
            Some((at(now), at(later), (1.0, 1.0), since))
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
            self.hide_stand_in_rows(&list);
            self.queue_drop_refresh();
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
            // (Leaving arrivals too: at reduced motion a picture fades out where its item
            // was, with nothing else moving.)
            if self.is_animating() || !self.ghosts.borrow().is_empty() || !self.arrivals.borrow().is_empty() {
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
                if self.is_stand_in_key(*key) {
                    // The gap of a drop: kept empty, it only takes room.
                    self.anims.borrow_mut().remove(key);
                    continue;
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
                            picture_size: (from.w, from.h),
                            position: None,
                            to_row: false,
                            leaving: true,
                            look: None,
                            frozen: None,
                            live: false,
                            scaled: ScaledCache::default(),
                            scaled_image: None,
                            seen: None,
                            placed: None,
                            options: ArrivalOptions::default(),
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
                // Its old look: carried from where it left (in the middle of a crossfade
                // there, or a drop's icon), or with `content-fade` the look it had there,
                // fading into the row's.
                // Its own options: the app's function's, then its departure's.
                let func = self.arrival_options_func.borrow().clone();
                let options = func.map_or(ArrivalOptions::default(), |f| f(&obj, &inc.item)).or(inc.departure.arrival);
                let content_fade = self.content_fade_for(&options);
                let look = match (&inc.departure.look, &inc.picture) {
                    (Some(l), _) => Some(ArrivalLook {
                        old: l.old.clone(),
                        mode: match (l.receivers_mode, content_fade) {
                            (false, _) => l.mode,
                            (true, ContentFade::None) => ContentFade::Cross,
                            (true, mode) => mode,
                        },
                        progress: Channel::moving(fade, now, SHOWN, l.progress.0 * SHOWN, l.progress.1 * SHOWN),
                        fitted: content_fade != ContentFade::None,
                    }),
                    (None, Some(picture)) if content_fade != ContentFade::None => picture_of(picture, (from.w, from.h)).map(|old| ArrivalLook {
                        old,
                        mode: content_fade,
                        progress: Channel::moving(fade, now, SHOWN, 0.0, 0.0),
                        fitted: true,
                    }),
                    _ => None,
                };
                let mut arrival = Arrival {
                    key,
                    item: inc.item.downgrade(),
                    geo: BoxChannels::moving(curve, now, target.unwrap_or(from), from, inc.departure.velocity_in(list)),
                    shown: if shown < SHOWN { Channel::moving(fade, now, SHOWN, shown, speed) } else { Channel::at_rest(SHOWN) },
                    from,
                    picture: inc.picture,
                    picture_size: (from.w, from.h),
                    position,
                    to_row,
                    leaving: false,
                    look,
                    frozen: None,
                    live: false,
                    scaled: ScaledCache::default(),
                    scaled_image: None,
                    seen: None,
                    placed: None,
                    options,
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
                        a.placed = None;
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
                if self.anims.borrow().contains_key(&key) || self.arrivals.borrow().iter().any(|a| a.key == key && !a.leaving) || self.is_stand_in_key(key) {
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
            let scroll = scroll_of(list);
            let anims = self.anims.borrow();
            for b in self.bound.borrow_mut().values_mut() {
                let Some(widget) = b.widget() else { continue };
                if widget.parent().as_ref() != Some(list) {
                    continue;
                }
                if b.stand_in.is_some() {
                    // The gap of a drop: where the list view put it, drawn empty.
                    if b.touched {
                        b.touched = false;
                        b.applied = None;
                        if let Some(base) = b.base {
                            place(&widget, base, 0.0, 0.0);
                        }
                    }
                    widget.set_opacity(0.0);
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
                let key = b.key();
                let flying = key.and_then(|key| {
                    self.arrivals.borrow().iter().find(|a| a.key == key && a.to_row && !a.leaving).map(|a| (a.drawn(now, scroll), a.options.size_mode.unwrap_or(self.size_mode.get())))
                });
                if let Some((drawn, mode)) = flying {
                    // Flying in: drawn in flight by us; the list view draws nothing here.
                    // In a `reflow` mode laid out at the size of its box in flight.
                    let (w, h) = Self::flight_size(&widget, mode, base, drawn);
                    place_sized(&widget, base, -PARK, 0.0, w, h);
                    if let Some(a) = self.arrivals.borrow_mut().iter_mut().find(|a| Some(a.key) == key && !a.leaving) {
                        a.placed = Some(Rect::new(base.x - PARK, base.y, w, h));
                    }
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
                        if let Some(p) = b.applied {
                            b.inset = (p[0] as f64 - (base.x + dx), p[1] as f64 - (base.y + dy));
                        }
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

        /// The size a row flying in (in its size `mode`) is laid out at while its box in
        /// flight is `drawn`: the list view's (`base`) in `clip` and `scale`; the box's in
        /// `reflow-all`; the box's width in steps and the row's height in `reflow-width`
        /// (as a container's child); never less than the row can take.
        fn flight_size(widget: &gtk::Widget, mode: SizeMode, base: Rect, drawn: Rect) -> (f64, f64) {
            let (w, h) = match mode {
                SizeMode::Clip | SizeMode::Scale => return (base.w, base.h),
                SizeMode::ReflowAll => (drawn.w, drawn.h),
                SizeMode::ReflowWidth => (((drawn.w / REFLOW_STEP).ceil() * REFLOW_STEP).max(drawn.w), base.h),
            };
            let w = w.max(widget.measure(gtk::Orientation::Horizontal, -1).0 as f64).ceil();
            let h = h.max(widget.measure(gtk::Orientation::Vertical, w as i32).0 as f64).ceil();
            (w, h)
        }

        // A drag and drop over the list. The gap is made of stand-in items the list's
        // model (our `ListAnimatorModel`) holds next to the app's: the list view lays
        // their rows out as any (in a grid, in sections, at the end, scrolled), the rows
        // around glide apart as for an insert, and we keep the stand-ins' rows empty.

        /// `begin_drop_many`.
        pub(super) fn begin_drop(&self, stand_ins: &[glib::Object], lead: usize, x: f64, y: f64, hotspot: (f64, f64)) -> bool {
            self.cancel_drop();
            let (Some(model), Some(list)) = (self.model.borrow().clone(), self.list.borrow().clone()) else { return false };
            if stand_ins.is_empty() {
                return false;
            }
            if model.with_inner_items(|items| stand_ins.iter().any(|s| items.contains(s))) || (1..stand_ins.len()).any(|i| stand_ins[..i].contains(&stand_ins[i])) {
                glib::g_critical!("ListAnimator", "a stand-in for a drop must be an item that isn't in the list's model (a new one, or the dragged one once it left)");
                return false;
            }
            if !list.is_mapped() {
                return false;
            }
            self.dropping.replace(Some(DropGap {
                stand_ins: stand_ins.to_vec(),
                lead: lead.min(stand_ins.len() - 1),
                pointer: (x, y),
                hotspot,
                order: Order::of(model.model()),
                refresh: None,
            }));
            self.update_drop();
            true
        }

        /// `drop_motion`.
        pub(super) fn drop_motion(&self, x: f64, y: f64) {
            match self.dropping.borrow_mut().as_mut() {
                Some(d) => d.pointer = (x, y),
                None => return,
            }
            self.update_drop();
        }

        /// Put the gap where the drop would land now (the pointer, or the model's sorter).
        pub(super) fn update_drop(&self) {
            let Some(model) = self.model.borrow().clone() else { return };
            let target = {
                let drop = self.dropping.borrow();
                let Some(drop) = drop.as_ref() else { return };
                let lead = &drop.stand_ins[drop.lead];
                if !drop.order.shows(lead) {
                    None
                } else if drop.order.sorted() && self.drop_order.get() == DropOrder::Sorter {
                    Some(model.with_inner_items(|items| {
                        let at = drop.order.place(items, lead);
                        (at, drop.order.join(items, at, lead, true))
                    }))
                } else {
                    // (The app's own order: the pointer decides, as without a sorter.)
                    let place = self.drop_place(&model, drop);
                    Some(model.with_inner_items(|items| {
                        let (at, join) = place.unwrap_or_else(|| (model.gap_at().unwrap_or(items.len() as u32), None));
                        (at, join.unwrap_or_else(|| drop.order.join(items, at, lead, false)))
                    }))
                }
            };
            let Some(stand_ins) = self.dropping.borrow().as_ref().map(|d| d.stand_ins.clone()) else { return };
            model.set_gap(target.map(|(at, join)| (at, stand_ins, join)));
        }

        /// Where the pointer puts the drop among the rows laid out (the wrapped model's
        /// position): before the first row its box's centre is before (an earlier line,
        /// or the near half of the row in its line), after the last one otherwise. With
        /// `drop-sections` other than `Join`, also its section at a section's start (by
        /// the section's header); `None` there for the usual one.
        fn drop_place(&self, model: &ListAnimatorModel, drop: &DropGap) -> Option<(u32, Option<Join>)> {
            let obj = self.obj();
            let list = self.list.borrow().clone()?;
            let p = obj.compute_point(&list, &graphene::Point::new(drop.pointer.0 as f32, drop.pointer.1 as f32))?;
            let vertical = self.vertical(&list);
            let rtl = list.direction() == gtk::TextDirection::Rtl;
            let width = list.width() as f64;
            // Rows by the wrapped model's position, in logical coordinates: main and
            // cross start and end (the list view mirrors x right to left).
            let lead = &drop.stand_ins[drop.lead];
            let mut lead_size = None;
            let mut rows: Vec<(u32, [f64; 4])> = Vec::new();
            for b in self.bound.borrow().values() {
                let (Some(item), false) = (b.item.as_ref(), b.header) else { continue };
                let Some(widget) = b.widget() else { continue };
                let Some(base) = self.current_base(b, &widget, &list) else { continue };
                if item == lead {
                    lead_size = Some((base.w, base.h));
                }
                if b.stand_in.is_some() || drop.stand_ins.contains(item) {
                    continue;
                }
                let Some(inner) = model.inner_position(b.position()) else { continue };
                let x = if rtl { width - base.x - base.w } else { base.x };
                let r = if vertical { [base.y, base.y + base.h, x, x + base.w] } else { [x, x + base.w, base.y, base.y + base.h] };
                rows.push((inner, r));
            }
            if rows.is_empty() {
                return (model.n_inner() == 0).then_some((0, None));
            }
            rows.sort_by_key(|r| r.0);
            let icon = self.drop_icon.borrow().as_ref().map(|i| i.1);
            let size = icon.or(lead_size).unwrap_or_else(|| {
                let r = rows[0].1;
                if vertical { (r[3] - r[2], r[1] - r[0]) } else { (r[1] - r[0], r[3] - r[2]) }
            });
            // The centre of the box the pointer holds.
            let cx = p.x() as f64 - drop.hotspot.0 + size.0 / 2.0;
            let cy = p.y() as f64 - drop.hotspot.1 + size.1 / 2.0;
            let cx = if rtl { width - cx } else { cx };
            let (main, cross) = if vertical { (cy, cx) } else { (cx, cy) };
            // One row per line (a list view, a grid of one column): by the main direction.
            let crosses = {
                let mut c: Vec<f64> = rows.iter().map(|r| r.1[2]).collect();
                c.sort_by(f64::total_cmp);
                c.dedup_by(|a, b| (*a - *b).abs() < 1.0);
                c.len()
            };
            let lines = list.is::<gtk::ListView>() || crosses < 2;
            let before = |r: &[f64; 4]| {
                if main < r[0] {
                    true
                } else if main >= r[1] {
                    false
                } else if lines {
                    main < (r[0] + r[1]) / 2.0
                } else {
                    cross < (r[2] + r[3]) / 2.0
                }
            };
            let at = rows.iter().find(|r| before(&r.1)).map_or(rows[rows.len() - 1].0 + 1, |r| r.0);
            let sections = self.drop_sections.get();
            let join = if sections == DropSections::Join || !lines {
                None
            } else {
                // The header of the section starting with the wrapped model's `at`, as the
                // list has it now: by its item (the first stand-in when they start the
                // section), or by its start (GTK 4.22 leaves a header's start as it was
                // after a change before it, and its item when the first one goes).
                let header = model.model().and_then(|m| m.downcast::<gtk::SectionModel>().ok()).filter(|s| at < model.n_inner() && s.section(at).0 == at).and_then(|s| {
                    let first = if model.gap_at() == Some(at) && model.gap_join() == Some(Join::Next) { drop.stand_ins.first().cloned() } else { s.item(at) };
                    let start = model.section(model.outer_position(at)).0;
                    let bound = self.bound.borrow();
                    let b = bound.values().filter(|b| b.header).find(|b| b.item.is_some() && b.item == first).or_else(|| bound.values().find(|b| b.header && b.position() == start))?;
                    let base = self.current_base(b, &b.widget()?, &list)?;
                    let x = if rtl { width - base.x - base.w } else { base.x };
                    Some(if vertical { [base.y, base.y + base.h] } else { [x, x + base.w] })
                });
                header.map(|h| {
                    // (A row's middle and its far end, as for rows; positions as laid out
                    // now, so the header moving away as the gap goes in keeps it there.)
                    if main >= (h[0] + h[1]) / 2.0 {
                        Join::Next
                    } else if at == 0 {
                        if sections == DropSections::Open { Join::Own } else { Join::Next }
                    } else if sections == DropSections::Open && rows.iter().find(|r| r.0 == at - 1).is_some_and(|r| main >= r.1[1]) {
                        Join::Own
                    } else {
                        Join::Prev
                    }
                })
            };
            Some((at, join))
        }

        /// Look again where the gap goes once the list view has laid its rows out again
        /// (it scrolled, the model changed).
        fn queue_drop_refresh(&self) {
            let mut drop = self.dropping.borrow_mut();
            let Some(drop) = drop.as_mut() else { return };
            if drop.refresh.is_some() {
                return;
            }
            let weak = self.obj().downgrade();
            drop.refresh = Some(glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                if let Some(obj) = weak.upgrade() {
                    let imp = obj.imp();
                    if let Some(d) = imp.dropping.borrow_mut().as_mut() {
                        d.refresh = None;
                    }
                    imp.update_drop();
                }
                glib::ControlFlow::Break
            }));
        }

        /// The drop is over: the stand-ins leave the list (the gap closes unless the app
        /// puts its items there in the same main loop turn), the rows are as before.
        fn end_drop_gap(&self) {
            if let Some(id) = self.dropping.borrow_mut().as_mut().and_then(|d| d.refresh.take()) {
                id.remove();
            }
            // (Still a drop while they leave: their rows leave no picture.)
            if let Some(model) = self.model.borrow().clone() {
                model.set_gap(None);
            }
        }

        fn forget_drop(&self) {
            self.dropping.take();
            self.drop_icon.take();
            let marked: Vec<glib::Object> = self.bound.borrow().values().filter(|b| b.stand_in.is_some()).map(|b| b.object.clone()).collect();
            for object in marked {
                self.mark_stand_in(&object, false);
            }
        }

        /// `cancel_drop`.
        pub(super) fn cancel_drop(&self) {
            if self.dropping.borrow().is_none() {
                return;
            }
            self.end_drop_gap();
            self.forget_drop();
        }

        /// `finish_drop_many_with`: the stand-ins leave and `insert` puts the app's items
        /// where they were; the first items it puts in fly from where the pointer let the
        /// stand-ins go, into their rows.
        pub(super) fn finish_drop(&self, insert: Box<dyn FnOnce(u32) + '_>) -> Vec<glib::Object> {
            let Some(model) = self.model.borrow().clone() else { return Vec::new() };
            let (stand_ins, lead, pointer, hotspot) = {
                let drop = self.dropping.borrow();
                let Some(d) = drop.as_ref() else { return Vec::new() };
                (d.stand_ins.clone(), d.lead, d.pointer, d.hotspot)
            };
            // (Where the gap is now: changes of the model move it.)
            let at = model.gap_at();
            let departures = self.list.borrow().clone().map(|list| self.drop_departures(&list, &stand_ins, lead, pointer, hotspot)).unwrap_or_default();
            let position = at.unwrap_or_else(|| model.n_inner());
            let section = model.gap_join().map(DropSection::from);
            self.end_drop_gap();
            // (The app may put a stand-in itself in: an item like any from here on.)
            self.forget_drop();
            self.arriving.replace(departures);
            self.arrived.take();
            // (`drop_position` and `drop_section` still answer while it runs.)
            let before = self.landing.replace(Some((position, section)));
            insert(position);
            self.landing.set(before);
            self.arriving.take();
            self.arrived.take()
        }

        /// Where the stand-ins are let go: the lead's row box (or the drop icon's) held at
        /// the hotspot under the pointer, the others where their rows are from it; with a
        /// picture of each row (the icon for the lead, which then crossfades into its row).
        fn drop_departures(&self, list: &gtk::Widget, stand_ins: &[glib::Object], lead: usize, pointer: (f64, f64), hotspot: (f64, f64)) -> Vec<Departure> {
            let obj = self.obj();
            let Some(p) = obj.compute_point(list, &graphene::Point::new(pointer.0 as f32, pointer.1 as f32)) else { return Vec::new() };
            let rows: Vec<Option<(Rect, gtk::Widget)>> = stand_ins
                .iter()
                .map(|item| {
                    let bound = self.bound.borrow();
                    // (Only a row laid out and kept empty: not one the list view made in
                    // this main loop turn.)
                    let b = bound.values().find(|b| !b.header && b.item.as_ref() == Some(item) && b.stand_in.is_some_and(|s| s.1))?;
                    let widget = b.widget()?;
                    Some((self.current_base(b, &widget, list)?, widget))
                })
                .collect();
            let fallback = self.bound.borrow().values().find_map(|b| b.base).map_or((0.0, 0.0), |r| (r.w, r.h));
            let lead_row = rows.get(lead).cloned().flatten();
            let icon = self.drop_icon.borrow().clone();
            let lead_size = icon.as_ref().map(|i| i.1).or(lead_row.as_ref().map(|(r, _)| (r.w, r.h))).unwrap_or(fallback);
            let lead_box = Rect::new(p.x() as f64 - hotspot.0, p.y() as f64 - hotspot.1, lead_size.0, lead_size.1);
            rows.into_iter()
                .enumerate()
                .filter_map(|(k, row)| {
                    if k == lead
                        && let Some((picture, size)) = &icon
                    {
                        // The icon: it flies from where it is held and crossfades into the
                        // row on the way (as a child that leaves mid-crossfade does).
                        let mut d = Departure::from_bounds(list, lead_box, Some(picture.clone()))?;
                        let snapshot = gtk::Snapshot::new();
                        picture.snapshot(&snapshot, size.0, size.1);
                        d.look = snapshot.to_node().map(|node| crate::departure::CarriedLook {
                            old: crate::picture::Picture::of_drawing(&node, *size),
                            // (The row's `content-fade`, known once it is put in.)
                            mode: ContentFade::Cross,
                            progress: (0.0, 0.0),
                            receivers_mode: true,
                        });
                        return Some(d);
                    }
                    let (rect, picture) = match (&row, &lead_row) {
                        (Some((r, widget)), Some((l, _))) => (Rect::new(lead_box.x + r.x - l.x, lead_box.y + r.y - l.y, r.w, r.h), row_picture(list, widget)),
                        (Some((r, widget)), None) => (Rect::new(lead_box.x, lead_box.y, r.w, r.h), row_picture(list, widget)),
                        (None, _) => (lead_box, None),
                    };
                    Departure::from_bounds(list, rect, picture)
                })
                .collect()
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
                        widget.set_opacity(if b.stand_in.is_some() { 0.0 } else { 1.0 });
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

/// A picture of a row kept empty (the gap of a drop) as it would be drawn: drawn anew
/// for it (a widget's own picture is its last drawing, none for a row drawn empty).
fn row_picture(list: &gtk::Widget, widget: &gtk::Widget) -> Option<gdk::Paintable> {
    let p = widget.compute_point(list, &graphene::Point::new(0.0, 0.0))?;
    let opacity = widget.opacity();
    widget.set_opacity(1.0);
    let own = gtk::Snapshot::new();
    own.translate(&graphene::Point::new(-p.x(), -p.y()));
    list.snapshot_child(widget, &own);
    widget.set_opacity(opacity);
    let (w, h) = (widget.width() as f64, widget.height() as f64);
    let image = own.to_paintable(Some(&graphene::Size::new(w as f32, h as f32)))?;
    Some(to_texture(&image, w, h, 1.0, widget).unwrap_or(image))
}

/// Lay a row out where the list view put it (`base`), moved by an offset. The list view
/// does the same with no offset whenever it lays out its rows; we do it right after it,
/// from our own allocation.
fn place(widget: &gtk::Widget, base: Rect, dx: f64, dy: f64) {
    place_sized(widget, base, dx, dy, base.w, base.h);
}

/// [`place`] at another size (a row flying in, re-flowed).
fn place_sized(widget: &gtk::Widget, base: Rect, dx: f64, dy: f64, w: f64, h: f64) {
    let t = gsk::Transform::new().translate(&graphene::Point::new((base.x + dx) as f32, (base.y + dy) as f32));
    widget.allocate(w as i32, h as i32, -1, Some(t));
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
    /// (the list view's own widget, put aside meanwhile) is drawn in flight, by default
    /// at its own size, cut to the box growing from where it left; laid out at the box's
    /// size, or scaled, or from a texture, with its old look crossfading in, as
    /// [`set_size_mode`](Self::set_size_mode), [`set_move_as_picture`](Self::set_move_as_picture)
    /// and [`set_content_fade`](Self::set_content_fade) say. A row that isn't laid out (far
    /// down) or goes mid-flight (scrolled away, recycled) is flown to over the list's
    /// edge, drawn from a picture.
    ///
    /// A drag and drop over the list opens a gap where the item would land, and the drop
    /// flies the item into it ([`begin_drop`](Self::begin_drop),
    /// [`drop_motion`](Self::drop_motion), [`finish_drop_with`](Self::finish_drop_with),
    /// [`cancel_drop`](Self::cancel_drop)), as an
    /// [`AnimatedContainer`](crate::AnimatedContainer) makes room for one.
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

    /// How a row flying in (from a container, another list, a drop) is sized while it
    /// flies from the box it left to its row's, as a child moving between
    /// [`AnimatedContainer`](crate::AnimatedContainer)s is (the `size-mode` property):
    ///
    /// - [`SizeMode::Clip`] (the default): at the size the list view gives its row, cut
    ///   to the box growing or shrinking from where it left. Nothing is laid out again.
    /// - [`SizeMode::ReflowAll`]: laid out at the box's size in every frame (text
    ///   re-wraps as a card's width turns into the row's), as in a container. The row
    ///   widget is the list view's, put aside while it flies, so the animator can lay it
    ///   out at any size; never below the row's minimum size (cut to the box then).
    /// - [`SizeMode::ReflowWidth`]: the box's width in 12 px steps, the row's height.
    /// - [`SizeMode::Scale`]: laid out once at its row's size and scaled into the box
    ///   ([`set_scale_fit`](Self::set_scale_fit), `scale-xalign`, `scale-yalign`); what
    ///   sticks out is cut to it.
    ///
    /// A row with no row laid out (far down the list, scrolled away mid-flight) is drawn
    /// from a picture: scaled by the fit in `scale`, stretched to the box otherwise.
    ///
    /// This and the other options for rows flying in (`scale-fit`, `scale-xalign`,
    /// `scale-yalign`, `move-as-picture`, `content-fade`) are the default for every
    /// item; one item can have its own ([`ArrivalOptions`], from
    /// [`set_arrival_options_func`](Self::set_arrival_options_func) or its
    /// [`Departure`](Departure::with_arrival_options)), as an
    /// [`AnimatedContainerItem`](crate::AnimatedContainerItem) can in a container.
    pub fn set_size_mode(&self, mode: SizeMode) {
        self.set_property("size-mode", mode);
    }

    /// How a row flying in is sized ([`set_size_mode`](Self::set_size_mode)).
    pub fn size_mode(&self) -> SizeMode {
        self.imp().size_mode.get()
    }

    /// How a row flying in with [`SizeMode::Scale`] is fitted into its box (the
    /// `scale-fit` property; [`ScaleFit::FillWidth`] by default), placed by `scale-xalign`
    /// (0.5; 0 is the start edge, mirrored right to left) and `scale-yalign` (0, the top),
    /// as in a container. It fits the old look with `content-fade` in the `reflow`
    /// modes as well.
    pub fn set_scale_fit(&self, fit: ScaleFit) {
        self.set_property("scale-fit", fit);
    }

    /// The fit of a scaled row flying in.
    pub fn scale_fit(&self) -> ScaleFit {
        self.imp().scale_fit.get()
    }

    /// Where a scaled row sits in its box across (`scale-xalign`, 0 to 1).
    pub fn set_scale_xalign(&self, align: f64) {
        self.set_property("scale-xalign", align.clamp(0.0, 1.0));
    }

    /// Where a scaled row sits in its box across.
    pub fn scale_xalign(&self) -> f64 {
        self.imp().scale_xalign.get()
    }

    /// Where a scaled row sits in its box down (`scale-yalign`, 0 to 1).
    pub fn set_scale_yalign(&self, align: f64) {
        self.set_property("scale-yalign", align.clamp(0.0, 1.0));
    }

    /// Where a scaled row sits in its box down.
    pub fn scale_yalign(&self) -> f64 {
        self.imp().scale_yalign.get()
    }

    /// A row flying in with [`SizeMode::Scale`] or [`SizeMode::Clip`] is drawn from a
    /// texture of it, taken once from its drawing the first time it is drawn in flight,
    /// instead of its live drawing (the `move-as-picture` property, off by default), as
    /// in a container: for rows whose content may be frozen on the way. What changes in
    /// the row on the way shows when it lands, or with `content-fade` crossfades into a
    /// new texture (and, changed again in the middle of that, into the live row). Ignored
    /// in the `reflow` modes, which lay the row out anew in every frame. Without it, a
    /// row scaled in flight is drawn from a texture of its drawing too, but one rendered
    /// again in the frame the row draws anew (see [`SizeMode::Scale`]).
    pub fn set_move_as_picture(&self, picture: bool) {
        self.set_property("move-as-picture", picture);
    }

    /// Whether a row flying in is drawn from a texture.
    pub fn moves_as_picture(&self) -> bool {
        self.imp().move_as_picture.get()
    }

    /// How the look an item had where it left fades into its row's look while it flies
    /// in (the `content-fade` property; [`ContentFade::None`] by default: the row is
    /// drawn from the first frame on). A card in a column and its row in the list look
    /// different: with a mode set, the card's look (the picture of where it left, fitted
    /// into the box as the row is: unscaled in `clip`, by the fit otherwise) fades into
    /// the row on the fade curve, as a container's `content-fade` does on a resize, and
    /// the drop icon of a drop fades with this mode. A row sent on in the middle of it
    /// carries the crossfade on. With `move-as-picture`, new content in the row on the
    /// way crossfades too.
    pub fn set_content_fade(&self, fade: ContentFade) {
        self.set_property("content-fade", fade);
    }

    /// How an item's old look fades into its row's while it flies in.
    pub fn content_fade(&self) -> ContentFade {
        self.imp().content_fade.get()
    }

    /// Give each item flying in options of its own: `func` is asked once for every item
    /// whose flight into the list starts (from a container, another list, a drop, an
    /// [`arrive_with`](Self::arrive_with)), with the item, and what it sets overrides the
    /// animator's `size-mode`, `scale-fit`, `scale-xalign`, `scale-yalign`,
    /// `move-as-picture` and `content-fade` for that item, as an
    /// [`AnimatedContainerItem`](crate::AnimatedContainerItem)'s own options override its
    /// container's. What it leaves unset comes from the item's
    /// [`Departure`](Departure::with_arrival_options), then from the animator. The item
    /// keeps them until it lands, and takes them on if it is sent on mid-flight (the
    /// departure taken from it carries them). The animator's options changed while it
    /// flies still reach the ones it doesn't set. `func` must not change the list's
    /// model.
    ///
    /// ```no_run
    /// # use gtk::{glib, prelude::*};
    /// # fn f(animator: &gtk_smth::ListAnimator) {
    /// use gtk_smth::{ArrivalOptions, ContentFade, SizeMode};
    /// // Photos scale in from a picture; the other rows re-flow (the animator's
    /// // size mode) and crossfade from the card's look.
    /// animator.set_size_mode(SizeMode::ReflowAll);
    /// animator.set_arrival_options_func(|_, item| {
    ///     if item.downcast_ref::<gtk::StringObject>().is_some_and(|s| s.string().starts_with("photo:")) {
    ///         ArrivalOptions::new().with_size_mode(SizeMode::Scale).with_move_as_picture(true)
    ///     } else {
    ///         ArrivalOptions::new().with_content_fade(ContentFade::Cross)
    ///     }
    /// });
    /// # }
    /// ```
    pub fn set_arrival_options_func<F: Fn(&ListAnimator, &glib::Object) -> ArrivalOptions + 'static>(&self, func: F) {
        self.imp().arrival_options_func.replace(Some(Rc::new(func)));
    }

    /// Stop asking for each item's options: items flying in from now on take their
    /// departure's and the animator's (those already flying keep theirs).
    pub fn unset_arrival_options_func(&self) {
        self.imp().arrival_options_func.take();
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
        imp.arriving.replace(vec![departure]);
        imp.arrived.take();
        insert();
        imp.arriving.take();
        imp.arrived.take().into_iter().next()
    }

    /// Open a gap for an item dragged in from outside, while a drag and drop hovers over
    /// the list (call it from a `GtkDropTarget`'s `enter`), as
    /// [`AnimatedContainer::begin_drop`](crate::AnimatedContainer::begin_drop) does in a
    /// container: the rows part where an item held at `hotspot` (where the pointer holds
    /// the drag's picture, from its top left corner) under the pointer `(x, y)` (the
    /// animator's coordinates) would land, gliding apart as for an insert, and the gap
    /// follows [`drop_motion`](Self::drop_motion). End it with
    /// [`finish_drop_with`](Self::finish_drop_with) (dropped: the app puts its item into
    /// the gap) or [`cancel_drop`](Self::cancel_drop) (the drag left or was cancelled).
    ///
    /// A list view shows its model, so the gap is an item: `stand_in` is put into the
    /// list's model (the [`ListAnimatorModel`] around the app's, never the app's own) for
    /// as long as the drop hovers, and its row is kept empty: not drawn, not under the
    /// pointer, left out for screen readers, not focusable, selectable or activatable.
    /// The app's model, its positions and its selection don't count it. The item factory
    /// binds it like any item, so it must be one the factory can show (the app's item
    /// type; relm4's typed views wrap theirs in a `glib::BoxedAnyObject`), and it gives
    /// the gap its size: the dragged item itself once it has left its list, or a new
    /// item like it. Not an item that is in the list's model. An app whose factory
    /// shouldn't see it sets a factory of the animator's own for its row
    /// ([`set_stand_in_factory`](Self::set_stand_in_factory)); the list's sorters and
    /// filters still judge it.
    ///
    /// Where the gap opens: where the pointer is (in a grid view, the near half of a
    /// cell puts it before the cell); over a model that sorts (a `GtkSortListModel` with
    /// a sorter or a section sorter, under the selection model and filter models), where
    /// the sorter puts the item, which is where it lands (the gap doesn't follow the
    /// pointer then), unless the app sorts by a rule of its own and lets the pointer
    /// decide ([`set_drop_order`](Self::set_drop_order)); over a filter that refuses it,
    /// nowhere. In a list with sections it joins the section it is in (with a section
    /// sorter, the one it belongs to, or one of its own with its header); where the
    /// pointer places it, the section before it, unless headers are passed like rows or
    /// a section of its own can open ([`set_drop_sections`](Self::set_drop_sections)). The list view scrolls itself while a drag hovers
    /// near its edges, and the gap follows the rows under the pointer, as it does when
    /// the model changes meanwhile. With reduced motion the rows go straight to their
    /// places and crossfade there; with animations off they just move.
    ///
    /// False (no gap) without a list shown or a model, or for a stand-in that is in the
    /// list's model.
    ///
    /// ```no_run
    /// # use gtk::{gdk, gio, glib, prelude::*};
    /// # fn f(animator: &gtk_smth::ListAnimator, store: &gio::ListStore, dragged: glib::Object) {
    /// let drop = gtk::DropTarget::new(glib::Object::static_type(), gdk::DragAction::MOVE);
    /// let (a, item) = (animator.clone(), dragged.clone());
    /// // (The hotspot: where the drag icon is held, as the drag source set it.)
    /// drop.connect_enter(move |_, x, y| {
    ///     a.begin_drop(&item, x, y, (20.0, 12.0));
    ///     gdk::DragAction::MOVE
    /// });
    /// let a = animator.clone();
    /// drop.connect_motion(move |_, x, y| {
    ///     a.drop_motion(x, y);
    ///     gdk::DragAction::MOVE
    /// });
    /// let a = animator.clone();
    /// drop.connect_leave(move |_| a.cancel_drop());
    /// let (a, store) = (animator.clone(), store.clone());
    /// drop.connect_drop(move |_, value, _, _| {
    ///     let Ok(item) = value.get::<glib::Object>() else { return false };
    ///     a.finish_drop_with(|position| store.insert(position, &item));
    ///     true
    /// });
    /// animator.add_controller(drop);
    /// # }
    /// ```
    pub fn begin_drop(&self, stand_in: &impl IsA<glib::Object>, x: f64, y: f64, hotspot: (f64, f64)) -> bool {
        self.imp().begin_drop(&[stand_in.as_ref().clone()], 0, x, y, hotspot)
    }

    /// [`begin_drop`](Self::begin_drop) for several items dragged in together:
    /// `stand_ins` take the gap side by side, in order, held at `hotspot` on
    /// `stand_ins[lead]`. End it with [`finish_drop_many_with`](Self::finish_drop_many_with)
    /// or [`cancel_drop`](Self::cancel_drop).
    pub fn begin_drop_many(&self, stand_ins: &[glib::Object], lead: usize, x: f64, y: f64, hotspot: (f64, f64)) -> bool {
        self.imp().begin_drop(stand_ins, lead, x, y, hotspot)
    }

    /// What the pointer holds in a drop over the list, when it isn't drawn like the
    /// list's row: the drag icon (a card dragged in from an
    /// [`AnimatedContainer`](crate::AnimatedContainer), say), as `picture` at `width` ×
    /// `height`. The drop's `hotspot` is then where the pointer holds the icon, the gap
    /// opens where the icon's centre is, and on the drop the item flies from the icon's
    /// box into its row, the icon crossfading into the row as the box takes the row's
    /// size (with reduced motion the icon fades out where it was let go). Without it, the
    /// pointer holds a box the size of the stand-in's row. For the drop going on, or the
    /// next one if none is (call it before [`begin_drop`](Self::begin_drop)); forgotten
    /// when that drop ends.
    pub fn set_drop_icon(&self, picture: &impl IsA<gdk::Paintable>, width: f64, height: f64) {
        let imp = self.imp();
        let picture = picture.as_ref().clone();
        // (Drawn every frame of the flight: a texture, once.)
        let texture = imp.list.borrow().as_ref().and_then(|l| to_texture(&picture, width, height, 1.0, l)).unwrap_or(picture);
        imp.drop_icon.replace(Some((texture, (width.max(1.0), height.max(1.0)))));
        if imp.dropping.borrow().is_some() {
            imp.update_drop();
        }
    }

    /// What places a drop's gap over a list whose model sorts (a `GtkSortListModel` with
    /// a sorter or a section sorter; the `drop-order` property):
    ///
    /// - [`DropOrder::Sorter`] (the default): the gap opens where the sorter puts the
    ///   item and stays there. A drop can't change the order a sorter makes (by name, by
    ///   date), so that is where the item lands.
    /// - [`DropOrder::Pointer`]: the gap follows the pointer, as over a list that doesn't
    ///   sort, and joins the section it is in (as without a section sorter). For a list
    ///   sorted by the app's own rule, a position it keeps for each item: on the drop,
    ///   [`finish_drop_with`](Self::finish_drop_with) gives the position in the sorted
    ///   model the item should get, and the app gives it the sort key that puts it there
    ///   (between the items now at `position - 1` and `position`) and the section
    ///   [`drop_section`](Self::drop_section) says, then puts it into its store. The
    ///   sorted model puts it into the gap. An item given another key flies to where its
    ///   row ends up. As a `RecyclerView`'s `ItemTouchHelper` hands its adapter the target
    ///   position to move its data to.
    ///
    /// ```no_run
    /// # use gtk::{gio, glib, prelude::*};
    /// # fn f(animator: &gtk_smth::ListAnimator, sorted: &gtk::SortListModel, store: &gio::ListStore, item: glib::Object) {
    /// // Items with a "rank" (f64) the app's sorter orders by.
    /// animator.set_drop_order(gtk_smth::DropOrder::Pointer);
    /// // ... on the drop:
    /// animator.finish_drop_with(|position| {
    ///     let rank = |p: u32| sorted.item(p).map(|i| i.property::<f64>("rank"));
    ///     let r = match (position.checked_sub(1).and_then(rank), rank(position)) {
    ///         (Some(a), Some(b)) => (a + b) / 2.0,
    ///         (Some(a), None) => a + 1.0,
    ///         (None, Some(b)) => b - 1.0,
    ///         (None, None) => 0.0,
    ///     };
    ///     item.set_property("rank", r);
    ///     store.append(&item);
    /// });
    /// # }
    /// ```
    pub fn set_drop_order(&self, order: DropOrder) {
        self.set_property("drop-order", order);
    }

    /// What places a drop's gap over a sorted list ([`set_drop_order`](Self::set_drop_order)).
    pub fn drop_order(&self) -> DropOrder {
        self.imp().drop_order.get()
    }

    /// How a drop's gap meets the section headers of a list view with sections, where
    /// the pointer places it (a model without a sorter, a section model of the app's own
    /// such as a `GtkFlattenListModel`, or [`DropOrder::Pointer`]; with a sorter deciding,
    /// the gap is in the section the sorter puts the item in). The `drop-sections`
    /// property:
    ///
    /// - [`DropSections::Join`] (the default): the gap joins the section of the item
    ///   before it, at the start of the list the first section.
    /// - [`DropSections::Headers`]: a header is passed like a row. Between two sections
    ///   the gap is at the end of the section before until the middle of the box the
    ///   pointer holds is past the next header's middle, then at the start of that
    ///   section, as in a list whose headers are items (a `RecyclerView`'s).
    /// - [`DropSections::Open`]: as `Headers`, and the gap opens a section of its own,
    ///   with a header of its own (the list's header factory's, or
    ///   [`set_stand_in_header_factory`](Self::set_stand_in_header_factory)'s): before the
    ///   first header's middle, and between two sections once the box's middle is past
    ///   the last row of the section before (over that row's far half it is still at the
    ///   end of its section).
    ///
    /// [`drop_section`](Self::drop_section) says which the gap is in; on the drop the
    /// app puts the item there: for [`DropSection::Own`] into a new section of its model
    /// (a new list in a `GtkFlattenListModel`, a new section key), and the new section's
    /// header takes the place of the gap's. Grid views have no headers (GTK 4.22), nor
    /// has a list view without a header factory, and a header out of view can't be
    /// passed: the gap joins as with `Join` there.
    pub fn set_drop_sections(&self, sections: DropSections) {
        self.set_property("drop-sections", sections);
    }

    /// How a drop's gap meets section headers ([`set_drop_sections`](Self::set_drop_sections)).
    pub fn drop_sections(&self) -> DropSections {
        self.imp().drop_sections.get()
    }

    /// The drag from outside moved to `(x, y)` (the animator's coordinates): the gap
    /// follows.
    pub fn drop_motion(&self, x: f64, y: f64) {
        self.imp().drop_motion(x, y);
    }

    /// Where a drop would land now: the position in the list's own model (the one the
    /// animator wraps, without the stand-ins), or `None` without a drop or while a filter
    /// keeps the item out of the list.
    ///
    /// Inside [`finish_drop_with`](Self::finish_drop_with)'s `insert`, the position it
    /// gets.
    pub fn drop_position(&self) -> Option<u32> {
        let imp = self.imp();
        if imp.dropping.borrow().is_none() {
            return imp.landing.get().map(|l| l.0);
        }
        imp.model.borrow().as_ref()?.gap_at()
    }

    /// Which section a drop's gap is in, in a list with sections: the section of the item
    /// before it ([`DropSection::Previous`]), of the item after it
    /// ([`DropSection::Next`]: at the start of the list, the first section) or one of its
    /// own ([`DropSection::Own`]). A list without sections is one section: `Previous`,
    /// `Next` at the start. `None` without a drop, or while a filter keeps the item out. Inside [`finish_drop_with`](Self::finish_drop_with)'s
    /// `insert`, the gap's section as it was let go: an app that sorts by a rule of its
    /// own ([`DropOrder::Pointer`]) puts the item in that section.
    pub fn drop_section(&self) -> Option<DropSection> {
        let imp = self.imp();
        if imp.dropping.borrow().is_none() {
            return imp.landing.get().and_then(|l| l.1);
        }
        imp.model.borrow().as_ref()?.gap_join().map(DropSection::from)
    }

    /// The stand-ins holding the gap of the drop hovering over the list, in order (empty
    /// without one).
    pub fn drop_stand_ins(&self) -> Vec<glib::Object> {
        self.imp().dropping.borrow().as_ref().map(|d| d.stand_ins.clone()).unwrap_or_default()
    }

    /// The drag from outside was dropped here: the stand-in leaves and `insert` puts the
    /// app's item where it was, at the position it gets (in the list's own model: the
    /// one the animator wraps, a selection model's positions; over a filter or sort model
    /// the app finds the place in its store, and a sorted model puts the item where the
    /// gap was anyway; with [`DropOrder::Pointer`] the app gives the item the sort key for
    /// that position). The first item put into the list while `insert` runs flies from
    /// where the pointer let the drag go (the stand-in's row box held at the hotspot)
    /// into its row, which takes the gap's place: the rows around stay where they are.
    /// It is drawn as its own row on the way, once in every frame, through the
    /// [`TransitionLayer`] above the animator if there is one (see
    /// [`arrive_with`](Self::arrive_with)); with reduced motion it fades in at its place
    /// while a picture of it fades out where it was let go. If nothing is put in, the gap
    /// closes as in [`cancel_drop`](Self::cancel_drop). Returns the item that took the
    /// gap. Without a drop going on, `insert` isn't called.
    pub fn finish_drop_with<F: FnOnce(u32)>(&self, insert: F) -> Option<glib::Object> {
        self.imp().finish_drop(Box::new(insert)).into_iter().next()
    }

    /// [`finish_drop_with`](Self::finish_drop_with) for a drop of several items
    /// ([`begin_drop_many`](Self::begin_drop_many)): `insert` puts them all in at the
    /// position (a `GListStore` splice, say), and they fly into their rows in order,
    /// each from where its stand-in was held in the drag. Returns them, in order.
    pub fn finish_drop_many_with<F: FnOnce(u32)>(&self, insert: F) -> Vec<glib::Object> {
        self.imp().finish_drop(Box::new(insert))
    }

    /// The drag from outside left (or was cancelled): the gap closes, the rows glide back
    /// and the stand-ins leave the list's model.
    pub fn cancel_drop(&self) {
        self.imp().cancel_drop();
    }

    /// A factory of the animator's own for the rows of a drop's stand-ins
    /// ([`begin_drop`](Self::begin_drop)), so the list's factory never sees one: its
    /// `setup`, `bind`, `unbind` and `teardown` go to the app's factory for every other
    /// row, and the stand-in can be any object (one the list's sorters and filters can
    /// judge, as they place it). A `GtkSignalListItemFactory` or a
    /// `GtkBuilderListItemFactory` (a `.ui` template for a `GtkListItem`, the
    /// `stand-in-factory` property in a `.ui` file).
    ///
    /// Its row gives the gap its size, as the app's would, and is kept empty all the
    /// same (not drawn, not under the pointer, left out for screen readers, its list
    /// item not focusable, selectable or activatable); on a drop without
    /// [`set_drop_icon`](Self::set_drop_icon) it is the picture the item flies from (and
    /// fades out with reduced motion). The list view recycles its row widgets: a row
    /// that showed one of the app's items and then a stand-in has the app's widget put
    /// aside while this factory sets the list item up and binds it, and gets it back
    /// (as the app's `unbind` left it, the list item's settings as they were) when the
    /// stand-in goes, so the app's factory sees its own `bind` and `unbind` in pairs for
    /// its own items only.
    ///
    /// How: GTK has one item factory per list view and no hook for a row of its own,
    /// so while this is set the list view's `factory` is a `GtkSignalListItemFactory` of
    /// the animator's that hands the rows to the app's (as its `model` is the animator's
    /// [`ListAnimatorModel`]); a factory the app sets on the list view later is wrapped
    /// in turn, and `None` here gives the list view the app's back. Setting it builds
    /// the list view's rows again. A stand-in heading a section (in a list with
    /// sections, a gap at the start of a section) shows the app's header unless
    /// [`set_stand_in_header_factory`](Self::set_stand_in_header_factory) is set too.
    ///
    /// ```no_run
    /// # use gtk::{glib, prelude::*};
    /// # fn f(animator: &gtk_smth::ListAnimator, row_height: i32) {
    /// // A plain box as tall as a row holds the gap; the app's factory only ever binds
    /// // its own items.
    /// let stand_ins = gtk::SignalListItemFactory::new();
    /// stand_ins.connect_setup(move |_, item| {
    ///     let item = item.downcast_ref::<gtk::ListItem>().unwrap();
    ///     item.set_child(Some(&gtk::Box::builder().height_request(row_height).build()));
    /// });
    /// animator.set_stand_in_factory(Some(&stand_ins));
    /// animator.begin_drop(&glib::Object::new::<glib::Object>(), 10.0, 10.0, (0.0, 0.0));
    /// # }
    /// ```
    pub fn set_stand_in_factory(&self, factory: Option<&impl IsA<gtk::ListItemFactory>>) {
        self.imp().set_stand_in_factory(false, factory.map(|f| f.as_ref().clone()));
    }

    /// The factory of the animator's own for the stand-ins' rows, if set.
    pub fn stand_in_factory(&self) -> Option<gtk::ListItemFactory> {
        self.imp().stand_in_factory.borrow().clone()
    }

    /// [`set_stand_in_factory`](Self::set_stand_in_factory) for the header of a section
    /// whose first item is a stand-in (a `GtkListHeader` whose `item` is the stand-in:
    /// the gap at the start of a section, or a section of its own with a section
    /// sorter), so the list view's `header-factory` never sees one either. A list view
    /// only; the header is drawn (it shows the section).
    pub fn set_stand_in_header_factory(&self, factory: Option<&impl IsA<gtk::ListItemFactory>>) {
        self.imp().set_stand_in_factory(true, factory.map(|f| f.as_ref().clone()));
    }

    /// The factory of the animator's own for headers of a stand-in, if set.
    pub fn stand_in_header_factory(&self) -> Option<gtk::ListItemFactory> {
        self.imp().stand_in_header_factory.borrow().clone()
    }

    /// Rows flying in scaled (`scale`) drawn from a texture kept, textures rendered for
    /// them (in the frame, or with Cairo between frames, counted when first drawn), and
    /// drawn live, since the animator was made.
    #[doc(hidden)]
    pub fn scaled_cache_counts(&self) -> (u64, u64, u64) {
        self.imp().scaled_counts.get()
    }

    /// For tests: what was drawn of `item` flying in, in the last frame.
    #[doc(hidden)]
    pub fn arrival_drawn(&self, item: &impl IsA<glib::Object>) -> Option<crate::__private::ArrivalDrawn> {
        let key = Key::Row(ptr(item.upcast_ref()));
        self.imp().arrivals.borrow().iter().find(|a| a.key == key && !a.leaving).and_then(|a| a.seen)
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

/// What `introspect` reads of an animator (feature `introspect`).
#[cfg(feature = "introspect")]
impl ListAnimator {
    /// Rows moving, flying in or fading, or the tick still running.
    pub(crate) fn introspect_busy(&self) -> bool {
        let imp = self.imp();
        imp.is_animating() || !imp.ghosts.borrow().is_empty() || !imp.arrivals.borrow().is_empty() || imp.tick.borrow().is_some()
    }

    /// Its moving rows, rows flying in and pictures of rows gone, in `root`'s coordinates.
    pub(crate) fn introspect_motions(&self, root: &gtk::Widget, out: &mut Vec<crate::introspect::Motion>) {
        use crate::introspect::{Motion, MotionKind, to_root};
        let imp = self.imp();
        let Some(list) = imp.list.borrow().clone() else { return };
        let now = imp.now();
        let scroll = scroll_of(&list);
        let bound = imp.bound.borrow();
        let row_of = |key: Key| bound.values().find(|b| b.key() == Some(key));
        for (&key, anim) in imp.anims.borrow().iter() {
            let Some(b) = row_of(key) else { continue };
            let Some(widget) = b.widget() else { continue };
            let Some(base) = imp.current_base(b, &widget, &list) else { continue };
            let (dx, dy) = anim.offset(now);
            let mut m = Motion::new(MotionKind::Row, self);
            m.widget = Some(widget);
            m.model_item = (!b.header).then(|| b.item.clone()).flatten();
            m.drawn = to_root(&list, root, Rect::new(base.x + dx, base.y + dy, base.w, base.h));
            m.target = to_root(&list, root, base);
            m.opacity = (anim.shown.value(now) / SHOWN).clamp(0.0, 1.0);
            out.push(m);
        }
        for a in imp.arrivals.borrow().iter() {
            let mut m = Motion::new(if a.leaving { MotionKind::Leave } else { MotionKind::RowArrive }, self);
            m.model_item = a.item.upgrade();
            m.widget = row_of(a.key).and_then(Bound::widget).filter(|w| w.parent().as_ref() == Some(&list));
            m.drawn = to_root(&list, root, a.drawn(now, scroll));
            if !a.leaving {
                let t = a.geo.target();
                m.target = to_root(&list, root, Rect::new(t.x - scroll.0, t.y - scroll.1, t.w, t.h));
            }
            m.opacity = (a.shown.value(now) / SHOWN).clamp(0.0, 1.0);
            out.push(m);
        }
        for g in imp.ghosts.borrow().iter() {
            let mut m = Motion::new(MotionKind::Leave, self);
            m.model_item = g.item.upgrade();
            m.drawn = to_root(&list, root, g.drawn(now, scroll));
            m.opacity = (g.shown.value(now) / SHOWN).clamp(0.0, 1.0);
            out.push(m);
        }
    }

    /// The item the list view's row widget `row` shows now, and its position (rows, not
    /// section headers).
    pub(crate) fn introspect_model_item(&self, row: &gtk::Widget) -> Option<(glib::Object, u32)> {
        let bound = self.imp().bound.borrow();
        let b = bound.values().find(|b| !b.header && b.widget().as_ref() == Some(row))?;
        Some((b.item.clone()?, b.position()))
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
