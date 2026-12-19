//! `AnimatedContainer`: a container that animates its children to wherever its layout puts
//! them, and retargets smoothly if the layout changes again mid-flight.
//!
//! The arrangement is a separate, public object, the container's `layout` (an
//! `AnimatedLayoutManager`, see `layout_manager.rs`): the built-in `GridLayout` (the
//! default), `FlowLayout`, `ListLayout`, `MasonryLayout`, `FeaturedLayout` and
//! `PaneLayout`, or an app's own subclass. It can be swapped at run time, and the swap
//! animates like any other change. The layout measures (both orientations), places each
//! child with a box, a transform, an opacity and a drawing order, answers keyboard
//! navigation and the accessible roles, and says which tile features it wants
//! (selection, rubber band, reordering, list semantics). Settings that belong to one
//! layout (columns, homogeneous, spacing, ...) are properties of that layout object;
//! per-child data the tile layouts read (`column-span`, `row-span`, `featured`) stays on
//! each `AnimatedContainerItem`, which wraps every child like `GtkFlowBoxChild` does.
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
//! Size: the container measures like a stock container, through its layout (the tile
//! layouts are height-for-width: the minimum width gives every child at least its
//! minimum width in its cell, the height at a width is the layout's height there). It
//! works in a `GtkScrolledWindow` (scrolling either way) as well as directly in a box, a
//! window or a pane. A resize the layout doesn't decide itself (the width, for
//! height-for-width) puts children in their new places without animating, like any stock
//! container, unless the layout's arrangement changes with it.
//!
//! Sticky children (a layout's `ChildPlacement::sticky`) stay in view while a scrolled
//! window scrolls: their offset from the scroll position is added at draw time and moved
//! into the animation when their place changes, so scrolling never animates but a new
//! place does, from where they were drawn. Overlays (`add_overlay`) are drawn above the
//! children over the visible part. A child dragged in from outside (`begin_drop`) makes
//! room where it would land and follows the pointer until it is dropped or leaves.
//!
//! Removal: a removed child is unparented right away, like in any stock container (the app
//! can put it somewhere else at once), but the container keeps drawing a still image of
//! it (a "ghost", from `GtkWidgetPaintable`) that shrinks and fades away where it was,
//! while the others close the gap. If the same widget is added back before it is gone, it
//! continues from where the ghost is, with the ghost's speed.
//!
//! Hiding (`animate-hiding`, on by default): a child the app hides (its `visible`, or the
//! item's) leaves the layout, keyboard navigation and the accessibility tree at once, as in
//! any stock container, and focus in it moves to the next shown child as in `GtkFlowBox`.
//! GTK unmaps it at once, so there is nothing left to draw; the container keeps each
//! child's last drawing (recorded again only when GTK drew the child anew, which costs
//! next to nothing while it doesn't change) and makes the same ghost from it, from where
//! the child was drawn and with its motion. Shown again while the ghost fades, it carries
//! on from the ghost; otherwise it grows in like a new child. A child never drawn leaves
//! nothing. The filter and the layout's `hides_child` animate the same way.
//!
//! Reduced motion (`motion::level` is `Reduced`): nothing moves. A child that changes place,
//! size or transform leaves a ghost where it was (fading out, not shrinking) and fades in at
//! its new place, already laid out there; new children fade in, removed and filtered-out
//! ones fade out. Ghosts are textures rendered once, and only for children in view. A
//! re-layout caused only by a resize (a grid that gets another column count as the window
//! narrows) changes at once instead: crossfading every child on screen for a window drag
//! is more motion, not less. With animations off everything changes at once.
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
//! - `Scale`: laid out once at its final size and scaled into the box it is drawn in now
//!   (Compose's `sharedBounds` resize mode `ScaleToBounds`): `scale-fit` (fill width, the
//!   default, fill height, contain, cover, or stretch) and `scale-xalign` / `scale-yalign`
//!   (the top by default) say how; what sticks out of the box is clipped to it. The scale
//!   is part of the child's allocation transform, so the child stays live: input, focus
//!   and accessibility see where it is drawn, and GTK neither measures nor lays it out
//!   again while it moves (the text never re-wraps mid-flight). For children whose layout
//!   is expensive: a long document, markdown rendered into many labels, a big grid. A
//!   child can have its own mode (the item's `size-mode`, `scale-fit`). While it is
//!   scaled it is drawn from a texture of its drawing, rendered again in the frame the
//!   drawing changes (GTK's renderers would rasterize every glyph again at each new
//!   scale), and live again once it settles: as a layer on other platforms, its text
//!   is a little softer on the way and sharp at rest.
//!
//! `move-as-picture` (container or item): a child moving in the `Scale` or `Clip` mode is
//! drawn as a texture, rendered once from its drawing in the frame its move starts (not
//! `GtkWidgetPaintable`'s, which lags a frame and is empty at opacity 0), only the part that
//! can be seen on the way, sharp at the largest scale it is drawn at, for children too
//! expensive to render even once per change, or whose content may be frozen while they
//! move. The child stays in the tree for input and accessibility; what
//! changes inside it while it moves shows only when it settles, unless `content-fade` is
//! set: then new content crossfades from the picture to a new one (and to the live child
//! if it changes again during that crossfade).
//!
//! `content-fade` (container or item, `ContentFade`): a child whose content changes while
//! it moves crossfades from its old look (a texture of its last drawing, fitted into the
//! moving box like the child) to how its size mode draws it now: on a move that changes
//! its size (`clip` then lays it out at its final size from the start), on new content as
//! a picture, and on `crossfade_content`. A change mid-crossfade starts from the mix as
//! drawn.
//!
//! Software rendering (GTK's Cairo renderer): a child that only moves (its size has
//! stopped animating, no scale or rotation) is drawn from an image of its drawing,
//! rendered once it has drawn the same twice and is in view, and put on whole device
//! pixels so it looks the same as the child drawn live. Blurred shadows, text and rounded
//! corners cost Cairo far more each frame than copying the image. The child's own render
//! node is the image's key: GTK keeps a widget's node until the widget draws again, so any
//! change inside it (text, state, an animation of its own) gives a new node, and the child
//! is drawn live from that frame on. It stays in the tree for input and accessibility; GPU
//! renderers draw every child live.
//!
//! Only a child allocated bigger than it is drawn goes through the clip. A clip also cuts
//! off what the child draws outside its bounds, like the `.card` shadow, which would then
//! pop in on the settle frame. In `ReflowAll` a child is allocated at its drawn size, so it
//! is drawn unclipped, shadow included (except while a new child is still smaller than its
//! minimum size).
//!
//! Moving between containers: a child removed from one `AnimatedContainer` and added to
//! another in the same main loop turn (`move_child_to`, or `remove` then `append`), or a
//! model item removed from one bound model and inserted into another (the same object),
//! flies from where it was drawn to its new place instead of fading out there and growing
//! in here. Where it was is taken before it leaves (a `Departure`: its box in the window,
//! its speed, the layout's transform and opacity), and resolved here in the first layout
//! pass while mapped, the first moment this container's own place in the window is known.
//! It keeps its speed, so a child sent on mid-flight turns smoothly. It is drawn above
//! everything while it flies, through the `TransitionLayer` above the container (outside
//! the clips of scrolled windows and pages on the way; without a layer, on top of this
//! container's children), and the picture the old container would leave goes. From a
//! plain GTK container: `Departure::remember` before removing it; from anything else (a
//! relm4 factory making a new widget): `insert_from` or `arrive_with` with a departure. At
//! reduced motion it fades in at its new place while the old place fades out; with
//! animations off it is just there; where the old place can't be seen from here (another
//! window, or this container shows only later) it fades in. Out of sight where it was
//! (scrolled away), it grows in like a new child. Flying is on by default and the
//! receiving container decides: with `accept-arrivals` off, children that come from
//! another container in the same turn grow in like new ones while the old container's
//! picture fades out there (explicit `insert_from` / `arrive_with` still fly); one move
//! opts out with `Departure::forget` between the removal and the insertion.
//!
//! Accessibility and keyboard: the roles come from the layout (default `list` and
//! `list-item`, with their position in the set). GTK fixes a widget's role once screen
//! readers have seen it, so when a swap changes a role on a shown container, the
//! container and its items get a new accessible object with the new role (the old one is
//! announced as gone, the new one as added; see `a11y.rs`). Alt+Shift+arrow keys (and Alt+Shift+Home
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
//! Escape cancels, wherever the focus is) and scrolls the view when dragged past its edge. Unlike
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
//! container moves the item in the store. A child dragged in from outside (`begin_drop`)
//! makes room with a stand-in the model doesn't count, and on the drop the app inserts the
//! item into its model at the position the drop made (`finish_drop_with`); the new child
//! takes over the stand-in's place and motion.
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
//! (`animatedcontainer { padding: 12px; }` at the lowest priority, so themes override it).
//!
//! Drag to reorder (`reorderable`, off by default): a drag on a child lifts it (style
//! class `dragging`), it follows the pointer, and the child it hovers over makes room;
//! each change goes through `reorder` like keyboard reordering, so a handler, a bound
//! `GListStore` (also behind `GtkFilterListModel` / `GtkSortListModel` without a sorter) or
//! the container itself moves it. Past the view's edge it scrolls, it mirrors for right to
//! left, Escape puts the child back (wherever the keyboard focus is in the window, as for a
//! stock drag), and a drag from a gap still draws the rubber band. On
//! a touchscreen the scrolled window's long press starts it (a plain swipe scrolls). With
//! `can-drag-out` (kept across layout swaps) a drag well past the container (where the
//! layout says "out") ends in `drag-out`, for the app's drag and drop; another container
//! makes room for it with `begin_drop` (its stand-in is hidden from screen readers), and a
//! cancelled one flies back with [`DragReturn`](crate::DragReturn).
//!
//! Profiling showed the cost of reflowing is painting, not layout: a child whose size
//! changes is re-snapshotted completely, while a child that only moves or is clipped
//! keeps its cached render nodes. With `gtk::Label` most of that is Pango re-shaping the
//! text at every new width; see `FastLabel`.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;

use gtk::{gdk, gio, glib, graphene, gsk, prelude::*, subclass::prelude::*};

pub use crate::animated_container_item::AnimatedContainerItem;
pub use crate::layout_manager::Rect;
use crate::layout_manager::{
    AnimatedLayoutManager, AnimatedLayoutManagerExt, Arrangement, ChildPlacement, ChildTransform, DecorationContext, DragPosition,
    LayoutChildren, LayoutFeatures, LayoutMotion, Navigation, NavigationContext, ReorderContext, ReorderKind, Sticky,
};
use crate::channel::Channel;
use crate::content_fade::ContentFade;
use crate::fit::{Fitted, ScaleFit};
use crate::flight::{BoxChannels, TransformChannels};
use crate::picture::{self, Picture};
use crate::scaled_cache::{self, ScaledCache};
use crate::departure::Departure;
use crate::transition_layer::TransitionLayer;
use crate::motion::{AnimationClock, Curve, EasingPreset, MotionLevel};
use crate::spring::{Spring, SpringParams};
use crate::tile_layouts::GridLayout;
use crate::timed::{Easing, TimedParams};

pub use crate::layouts::ChildLayout;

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
pub(crate) const REORDER_SHORTCUTS: &str =
    "Alt+Shift+ArrowLeft Alt+Shift+ArrowRight Alt+Shift+ArrowUp Alt+Shift+ArrowDown Alt+Shift+Home Alt+Shift+End";

/// How a child's size is drawn while it animates (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, glib::Enum)]
#[enum_type(name = "SmthAnimatedContainerSizeMode")]
pub enum SizeMode {
    /// Allocated once at the final size (the larger of old and new while shrinking); the
    /// size animates as a rounded clip. Cheapest: no layout inside the child per frame,
    /// but text doesn't re-wrap until the child settles.
    Clip,
    /// The in-between width every frame (in 12 px steps, so text re-wraps), the height as
    /// a clip. Right- and bottom-aligned content can jump a little when the child settles.
    ReflowWidth,
    /// The exact in-between width and height every frame, like Jetpack Compose. The only
    /// mode without a jump when a child settles. The default.
    #[default]
    ReflowAll,
    /// Laid out once at its final size and scaled into the animated box (Jetpack Compose's
    /// `sharedBounds` resize mode `ScaleToBounds`), with the container's `scale-fit` and
    /// alignment: the child is never measured or laid out again while it moves, so text
    /// doesn't re-wrap mid-flight, and GTK reuses its drawing (only the transform
    /// changes). For children whose layout is expensive (long rich text, many labels).
    /// What sticks out of the box (`FillWidth` with another aspect ratio, `Cover`) is
    /// clipped to it. The child sits at the top of its box by default (`scale-yalign` 0),
    /// so text reads from its first line. It stays live (input, focus, accessibility and
    /// its own animations keep working); `Scale` doesn't imply `move-as-picture`.
    ///
    /// While it is scaled it is drawn from a texture of its drawing, not live: GTK's
    /// renderers keep glyphs for the exact scale they are drawn at, so live text would be
    /// rasterized again in every frame. The texture is rendered at a few fixed zooms
    /// (drawn at between three quarters of its size and its size) and again in the frame
    /// the child draws anew, so what changes inside shows at once (with the Cairo renderer
    /// a new drawing is drawn live for that frame and rendered when it holds still). Once
    /// settled the child is drawn live, as sharp as at rest; on the way its text is a
    /// little softer than drawn at that scale, as a layer scaled on other platforms (a
    /// view's hardware layer on Android, a layer's contents in Core Animation).
    /// `move-as-picture` is for children whose content may be frozen while they move (a
    /// texture taken once; what changes inside shows when it settles, or crossfades in
    /// with `content-fade`, see [`ContentFade`](crate::ContentFade)).
    Scale,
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
    item: AnimatedContainerItem,
    /// The widget the app added: the item's child if the container wrapped it, or the item.
    widget: gtk::Widget,
    /// The container made the item, so it lets go of the child on removal.
    wrapped: bool,
    /// Its box in the content, animated.
    geo: BoxChannels,
    /// Visibility in percent (see `SHOWN`): below 100 while a child fades in (reduced
    /// motion), or is added back while its ghost was fading out.
    shown: Channel,
    /// Whether it grows as it is shown (full motion) or only fades (reduced motion).
    shrink: bool,
    /// The layout's transform and opacity.
    tf: TransformChannels,
    /// The transform's pivot, and the drawing order (neither animated).
    origin: (f64, f64),
    z: i32,
    /// Allocation size used in transform + clip mode.
    alloc_w: f64,
    alloc_h: f64,
    /// Where the child is drawn right now (parent coordinates), and how visible.
    current: Rect,
    current_shown: f64,
    /// The layout's transform and opacity right now.
    current_tf: ChildTransform,
    current_opacity: f64,
    /// The whole transform from the item to the container when it isn't a plain move
    /// (then `current` alone says where the child is), for hit testing.
    hit: Option<gsk::Transform>,
    settled: bool,
    /// Allocated bigger than `current` (cheaper size modes, or a child's minimum size),
    /// so it is drawn through a clip. A clip also cuts off the child's shadow, so it is
    /// only used when needed.
    clipped: bool,
    placed: bool,
    /// While dragged: drawn at this position, on top, instead of its slot.
    pinned: Option<(f64, f64)>,
    /// Moving with a dragged child in a run: where it is drawn from that child (pinned
    /// there), heading for the distance between their places.
    follow: Option<[Channel; 2]>,
    /// Dragged (pinned) and not yet settled back into its slot: drawn above everything,
    /// through the `TransitionLayer` if there is one (not under the containers next to
    /// this one, nor cut off by a scrolled window on the way).
    lifted: bool,
    /// The model item it shows, with a bound model.
    model_item: Option<glib::Object>,
    /// Placed by the scroll position (the layout's, mirrored; none while dragged), and how
    /// far that moves it from its place in the content now.
    sticky: Option<Sticky>,
    offset: (f64, f64),
    /// Partly hidden under a sticky child that covers: the pointer can't reach it (its
    /// `can-target` before, to put back).
    covered: Option<bool>,
    /// Making room for a child dragged in from outside (`begin_drop`): not drawn, and no
    /// picture of it when it goes.
    placeholder: bool,
    /// The transform it was last allocated with (its box, the layout's transform, and in
    /// the `Scale` size mode the content scale).
    alloc_transform: Option<gsk::Transform>,
    /// Drawn as a texture while it moves (`move-as-picture`), and the texture once taken:
    /// with the box it covers in the child's coordinates and the allocation it was taken
    /// at.
    picture_mode: bool,
    picture: RefCell<Option<Picture>>,
    /// With software rendering: an image of its drawing while it moves (see
    /// `draw_cached`).
    raster: RefCell<Raster>,
    /// While it is drawn live and scaled (`scale`, moving): a texture of its drawing (see
    /// `draw_scaled`).
    scaled_cache: RefCell<ScaledCache>,
    /// Its allocated size is not animating any more (it may still move): only then is a
    /// texture of it worth rendering.
    size_steady: bool,
    /// Came from another container: where it left, until the first layout pass that can
    /// resolve it (mapped).
    arrival: Option<Departure>,
    /// The picture of its row a list it left gave (`content-fade` crossfades from it: the
    /// row is another widget, which looks different).
    arrival_picture: Option<gdk::Paintable>,
    /// The place it came from stopped drawing it (`take_source_picture`), when it came
    /// in or when the first mapped layout pass flew it.
    source_taken: bool,
    /// Flying in from another container: drawn above everything (through the
    /// `TransitionLayer`, if there is one) until it settles, clipped to the box from where
    /// it left to the visible part of this container (container coordinates).
    flying: Option<Rect>,
    /// Its drawing as last drawn here (`animate-hiding`): GTK unmaps a child the moment
    /// it hides, so the picture that fades out is made from this.
    drawing: RefCell<Option<Drawing>>,
    /// Its content crossfading from an old look to the new one (`content-fade`).
    crossfade: RefCell<Option<Crossfade>>,
    /// The transform of its box (its place, the layout's transform, the shrink of a
    /// fade), without the `Scale` size mode's fit; and that fit (none in other modes).
    box_transform: Option<gsk::Transform>,
    content_fitted: Fitted,
    /// In the `Scale` size mode while it moves: the fit, the alignment and the size it
    /// is laid out at, to tell where it is drawn a moment from now (`transform_at`).
    scaled: Option<Scaled>,
    /// Whether it is laid out at the width and the height of its box while it moves (the
    /// reflowing size modes): its content's size changes with the box.
    follows_size: (bool, bool),
    /// How an old look is fitted into its box: like the child in the `Scale` and reflowing
    /// size modes (its fit and alignment), unscaled in `Clip`.
    look_fit: Option<(ScaleFit, (f64, f64))>,
    /// The item's `redraws` when its picture was taken: a new drawing while it moves as a
    /// picture is new content (`content-fade`).
    picture_redraws: Cell<u64>,
    /// Its content changed again while it crossfaded as a picture: drawn live until it
    /// settles.
    live_until_settled: Cell<bool>,
    /// The opacities its old and new look were drawn with in the last frame, and how many
    /// crossfades of its content began (for tests and the demos' checks).
    drawn_fade: Cell<Option<(f64, f64)>>,
    fades_begun: Cell<u32>,
}

/// A child's content crossfading (`content-fade`): its old look, a picture fitted into the
/// box it is drawn in now, fades into what the child draws now.
struct Crossfade {
    /// The old look, in its own coordinates (its size is the box it was drawn in).
    old: Picture,
    mode: ContentFade,
    /// From 0 to `SHOWN`, on the curve for fading.
    progress: Channel,
    /// How far it is in this frame (0 to 1), and where the old look goes in the box.
    fraction: f64,
    fitted: Fitted,
}

/// No fit: content as it is, at the box's origin.
/// How a child is scaled into its box in the `Scale` size mode while it moves: the fit,
/// the alignment and the size it is laid out at.
#[derive(Clone, Copy, Debug)]
struct Scaled {
    fit: ScaleFit,
    align: (f64, f64),
    size: (f64, f64),
}

const UNFITTED: Fitted = Fitted { sx: 1.0, sy: 1.0, dx: 0.0, dy: 0.0 };

/// A child's own drawing (its coordinates) as the container last drew it.
struct Drawing {
    node: gsk::RenderNode,
    /// The item's allocated size then.
    size: (f64, f64),
    /// The item's `redraws` then: while it is the same, so is the drawing.
    redraws: u64,
}

/// With software rendering, a moving child is drawn from an image of its drawing while
/// that drawing stays the same: rasterizing a card (its blurred shadows above all) every
/// frame costs far more than copying it. The child's own render node is the key: GTK keeps
/// a widget's node until the widget draws again, so a new node means new content (text,
/// state, size) and the child is drawn live again.
///
/// The image is a Cairo image surface in a Cairo node, which the Cairo renderer paints
/// as it is; a texture node would be copied into a new surface on every draw.
#[derive(Default)]
enum Raster {
    #[default]
    None,
    /// The node drawn live last frame; rasterized if the next frame draws it again.
    Seen(gsk::RenderNode),
    Ready {
        node: gsk::RenderNode,
        /// The image, in the child's coordinates, on the device pixel grid.
        image: gsk::RenderNode,
        /// The surface scale it was rendered at.
        scale: f64,
    },
}

/// Whether moving children are cached as images with software rendering; off only for
/// measuring.
static RASTER_CACHE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub(crate) fn set_raster_cache(on: bool) {
    RASTER_CACHE.store(on, std::sync::atomic::Ordering::Relaxed);
}

impl Slot {
    fn new(item: AnimatedContainerItem, widget: gtk::Widget, wrapped: bool) -> Self {
        Self {
            item,
            widget,
            wrapped,
            geo: BoxChannels::at_rest(Rect::default()),
            shown: Channel::at_rest(SHOWN),
            shrink: true,
            tf: TransformChannels::identity(),
            origin: (0.5, 0.5),
            z: 0,
            alloc_w: 0.0,
            alloc_h: 0.0,
            current: Rect::default(),
            current_shown: SHOWN,
            current_tf: ChildTransform::IDENTITY,
            current_opacity: 1.0,
            hit: None,
            settled: true,
            clipped: false,
            placed: false,
            pinned: None,
            follow: None,
            lifted: false,
            model_item: None,
            sticky: None,
            offset: (0.0, 0.0),
            covered: None,
            placeholder: false,
            alloc_transform: None,
            picture_mode: false,
            picture: RefCell::new(None),
            raster: RefCell::new(Raster::None),
            scaled_cache: RefCell::default(),
            size_steady: true,
            arrival: None,
            arrival_picture: None,
            source_taken: false,
            flying: None,
            drawing: RefCell::new(None),
            crossfade: RefCell::new(None),
            box_transform: None,
            content_fitted: UNFITTED,
            scaled: None,
            follows_size: (false, false),
            look_fit: None,
            picture_redraws: Cell::new(0),
            live_until_settled: Cell::new(false),
            drawn_fade: Cell::new(None),
            fades_begun: Cell::new(0),
        }
    }

    /// Where a look of `size` goes in the box it is drawn in now.
    fn fit_look(&self, size: (f64, f64)) -> Fitted {
        match self.look_fit {
            Some((fit, align)) => fit.place(size, (self.current.w, self.current.h), align),
            None => UNFITTED,
        }
    }

    /// The transform from its item to the container at `at` on the clock (its box, the
    /// layout's transform, the grow of a fade and the `Scale` size mode's fit, at the
    /// size it is laid out at now), and its box then: where it is drawn then, as long as
    /// nothing changes.
    /// `None` when its animations don't place it: at rest, dragged, following a dragged
    /// child, not placed.
    fn transform_at(&self, at: f64) -> Option<(gsk::Transform, Rect)> {
        if self.settled || !self.placed || self.placeholder || self.pinned.is_some() || self.follow.is_some() {
            return None;
        }
        let mut cur = self.rect_at(at);
        cur.x += self.offset.0;
        cur.y += self.offset.1;
        let (layout_tf, _) = self.tf.at(at, self.origin);
        let (_, scale) = fade(self.shown.value(at));
        let grow = (self.shrink && scale < 1.0).then_some(scale);
        let fitted = self.scaled.map(|s| s.fit.place(s.size, (cur.w, cur.h), s.align));
        Some((item_transform(cur, &layout_tf, grow, fitted).0, cur))
    }

    fn springs_mut(&mut self) -> impl Iterator<Item = &mut Channel> {
        self.geo.iter_mut().chain(std::iter::once(&mut self.shown)).chain(self.tf.iter_mut())
    }

    fn rect_at(&self, now: f64) -> Rect {
        self.geo.rect_at(now)
    }

    fn target(&self) -> Rect {
        self.geo.target()
    }

    fn snap_to(&mut self, p: &ChildPlacement) {
        let t = p.rect;
        self.geo = BoxChannels::at_rest(t);
        self.tf = TransformChannels::at_rest(p);
        self.alloc_w = t.w;
        self.alloc_h = t.h;
    }

    /// Head for the transform and opacity of `p` (true if anything changed).
    fn retarget_tf(&mut self, curve: Curve, now: f64, p: &ChildPlacement) -> bool {
        self.tf.retarget(curve, now, p)
    }

    /// Whether the layout's transform or opacity for it is not `p`'s.
    fn tf_differs(&self, p: &ChildPlacement) -> bool {
        self.tf.differs(p)
    }

    fn matches(&self, widget: &gtk::Widget) -> bool {
        &self.widget == widget || self.item.upcast_ref::<gtk::Widget>() == widget
    }

    /// Where the child is drawn, as a box in the container (the bounds of its transformed
    /// box when it has a transform).
    fn drawn_bounds(&self) -> Rect {
        match &self.hit {
            None => self.current,
            Some(t) => {
                let b = t.transform_bounds(&graphene::Rect::new(0.0, 0.0, self.current.w as f32, self.current.h as f32));
                Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
            }
        }
    }

    /// Whether the child is drawn at a point of the container.
    fn drawn_at(&self, x: f64, y: f64) -> bool {
        match &self.hit {
            None => self.current.contains(x, y),
            Some(t) => t.clone().invert().ok().is_some_and(|inv| {
                let p = inv.transform_point(&graphene::Point::new(x as f32, y as f32));
                Rect::new(0.0, 0.0, self.current.w, self.current.h).contains(p.x() as f64, p.y() as f64)
            }),
        }
    }
}

/// The children as drawn now, for the layout's decorations.
struct SlotsDrawn<'a>(&'a [Slot]);

impl crate::layout_manager::DrawnChildren for SlotsDrawn<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn item(&self, k: usize) -> &AnimatedContainerItem {
        &self.0[k].item
    }

    fn drawn(&self, k: usize) -> Option<ChildPlacement> {
        let s = &self.0[k];
        (s.placed && s.item.is_laid_out()).then(|| ChildPlacement {
            rect: s.current,
            transform: s.current_tf,
            opacity: s.current_opacity * fade(s.current_shown).0,
            z: s.z,
            sticky: s.sticky,
        })
    }
}

/// A removed child, still drawn while it shrinks and fades away.
struct Ghost {
    /// The widget the app removed, to pick up the motion if it is added back.
    widget: glib::WeakRef<gtk::Widget>,
    /// A texture, rendered once (a render-node picture would be replayed every frame).
    image: gdk::Paintable,
    x: Channel,
    y: Channel,
    w: f64,
    h: f64,
    shown: Channel,
    /// Shrinks as it fades (full motion), or only fades (reduced motion).
    shrink: bool,
    /// The layout's transform and opacity when it went (they stay as they were).
    tf: TransformChannels,
    origin: (f64, f64),
    transform: ChildTransform,
    opacity: f64,
    z: i32,
    current: Rect,
    current_shown: f64,
    /// The layout's `exit_rect`: the picture is clipped to a box (x, y, w, h) animating
    /// there, and doesn't fade or shrink.
    clip: Option<BoxChannels>,
    current_clip: Option<Rect>,
    /// It was a sticky child: drawn with them, where it stuck when it went.
    sticky: bool,
    offset: (f64, f64),
    /// The picture a child arriving from elsewhere left where it was (reduced motion):
    /// drawn with the flying children.
    flying: bool,
    /// It went in the middle of a content crossfade (`content-fade`): both looks, which
    /// go on crossfading while the picture goes (`image` is the new one then).
    looks: Option<GhostLooks>,
}

/// The two looks of a child that went in the middle of its content crossfade, in its box's
/// coordinates (their size is the box's, as the picture's), and the crossfade going on.
struct GhostLooks {
    old: Picture,
    new: Picture,
    mode: ContentFade,
    /// From 0 to `SHOWN`, on the curve for fading, as it was in the child.
    progress: Channel,
    fraction: f64,
}

impl Ghost {
    /// The picture a child that moved to this container left where it was (container
    /// coordinates), fading out without shrinking: the old half of a crossfade.
    fn leaving(image: gdk::Paintable, at: Rect, curve: Curve, now: f64) -> Self {
        let mut shown = Channel::at_rest(SHOWN);
        shown.retarget(curve, now, 0.0);
        Ghost {
            widget: glib::WeakRef::new(),
            image,
            x: Channel::at_rest(at.x),
            y: Channel::at_rest(at.y),
            w: at.w,
            h: at.h,
            shown,
            shrink: false,
            tf: TransformChannels::identity(),
            origin: (0.5, 0.5),
            transform: ChildTransform::IDENTITY,
            opacity: 1.0,
            z: 0,
            current: at,
            current_shown: SHOWN,
            clip: None,
            current_clip: None,
            sticky: false,
            offset: (0.0, 0.0),
            flying: true,
            looks: None,
        }
    }

    fn clip_at(&self, now: f64) -> Option<Rect> {
        self.clip.as_ref().map(|c| {
            let r = c.rect_at(now);
            Rect::new(r.x, r.y, r.w.max(0.0), r.h.max(0.0))
        })
    }

    fn settled(&self, now: f64) -> bool {
        self.shown.is_settled(now) && self.clip.as_ref().is_none_or(|c| c.is_settled(now))
    }
}

/// A child taken out by its model in this main loop turn. If the same model item comes
/// back before the turn ends, it is a move: the same item is put back with its selection
/// and focus, and it continues from where it was.
struct Recent {
    model_item: glib::Object,
    item: AnimatedContainerItem,
    widget: gtk::Widget,
    wrapped: bool,
    selected: bool,
    anchor: bool,
    had_focus: bool,
}

/// Makes the widget for a model item (`bind_model`'s function).
type CreateWidget = Rc<dyn Fn(&glib::Object) -> gtk::Widget>;

/// `set_filter_func`'s and `set_sort_func`'s functions.
type FilterFunc = Rc<dyn Fn(&AnimatedContainerItem) -> bool>;
type SortFunc = Rc<dyn Fn(&AnimatedContainerItem, &AnimatedContainerItem) -> Ordering>;

/// A change asked for while the container was busy (see `imp::AnimatedContainer::busy`),
/// made right after.
type Deferred = Box<dyn FnOnce(&AnimatedContainer)>;

/// Where a child added while the container is busy goes, worked out when it is added (the
/// changes asked for before it are made first).
enum At {
    /// At this index (at the end if there are fewer children).
    Index(usize),
    /// After the last child.
    End,
    /// `insert`'s position: at the end if negative.
    Position(i32),
    /// After this child; first if `None` or not a child.
    After(Option<gtk::Widget>),
}

/// Where an item goes among `others` (in order) by `sort`: after every item it doesn't
/// sort before, like `g_sequence_insert_sorted` (ties keep their order).
fn sorted_position(sort: &dyn Fn(&AnimatedContainerItem, &AnimatedContainerItem) -> Ordering, item: &AnimatedContainerItem, others: &[AnimatedContainerItem]) -> usize {
    others.partition_point(|other| sort(item, other) != Ordering::Less)
}

/// A bound list model.
/// A layout's own selection rules for a click: the item, whether it is the press (else
/// the release that makes a click), Ctrl, Shift. True from the release: handled (the
/// container's own rules are skipped; it still gets the keyboard cursor).
pub(crate) type ClickHook = std::rc::Rc<dyn Fn(&AnimatedContainerItem, bool, bool, bool) -> bool>;

/// A layout's word on a drag to reorder that ended: the dragged child, the children of
/// the drag (its run, or the child alone) and whether it was dropped there (else
/// cancelled and put back, or dragged out). Called once the children are let go, so a
/// change of order it makes glides on from where they are drawn (a tab strip puts a
/// browser's selection where it lands).
pub(crate) type DragEndHook = std::rc::Rc<dyn Fn(&AnimatedContainerItem, &[AnimatedContainerItem], bool)>;

/// A layout's own keyboard move of a child one step (a tab strip's moves into and out of
/// groups, as a browser's): the child and the step. `Some` when the layout took it (true:
/// something changed, false: nothing could; the container rings the bell), `None` for
/// the container's own (the layout's `reorder_target`).
pub(crate) type StepHook = std::rc::Rc<dyn Fn(&AnimatedContainerItem, Navigation) -> Option<bool>>;

struct Binding {
    model: gio::ListModel,
    handler: glib::SignalHandlerId,
    create: CreateWidget,
}

/// Children shown in the order the layout needs (`settle_order`) while the order's owner
/// (a bound model, or a `reorder` handler) still has them in its own.
struct Diverged {
    /// The owner's order.
    owner: Vec<AnimatedContainerItem>,
    /// The order shown.
    shown: Vec<AnimatedContainerItem>,
    /// Whether the owner was asked to move them (and is still to do it).
    asked: bool,
}

/// A rubber band being dragged (container coordinates).
struct RubberBand {
    widget: gtk::Widget,
    start: (f64, f64),
    pointer: (f64, f64),
    modify: bool,
    extend: bool,
    /// Items under the band.
    touched: Vec<AnimatedContainerItem>,
    /// Items selected if the band is let go now, marked `:active`.
    preview: Vec<AnimatedContainerItem>,
}

/// A press on a child of a `reorderable` container, which turns into a drag to reorder
/// past the drag threshold (container coordinates).
struct ReorderDrag {
    item: AnimatedContainerItem,
    /// Where the item was drawn at the press.
    item_start: (f64, f64),
    pointer_start: (f64, f64),
    pointer: (f64, f64),
    active: bool,
    /// Its index when the drag started, for Escape.
    from: usize,
    /// The child it last took the place of; no swapping back until the pointer leaves it.
    last_swap: Option<AnimatedContainerItem>,
    /// Its size when the drag started.
    size: (f64, f64),
    /// Driven by a drag and drop from outside (`begin_drop`), not by the container's own
    /// gesture: it can't be dragged out.
    external: bool,
    /// The children moving with it as one run (the layout's `drag_companions`, or the
    /// stand-ins of `begin_drop_many`), in order, `item` among them; empty when it moves
    /// alone.
    run: Vec<AnimatedContainerItem>,
    /// Every child in order when the drag started: where Escape puts a run back.
    origin: Vec<AnimatedContainerItem>,
}

/// Autoscroll while a rubber band or a drag is past the view's edge: pixels per frame
/// (negative: up), and its tick.
#[derive(Default)]
struct Autoscroll {
    /// Horizontal and vertical.
    speed: (f64, f64),
    tick: Option<gtk::TickCallbackId>,
}

/// A smooth scroll: the adjustment, its value on the container's curve (on its own
/// frame-paced clock), the value last set, and the tick. `value` and `set` count from the
/// end (`upper - page - value`) for a right-to-left viewport's horizontal adjustment: when
/// the content's width changes such a viewport keeps the distance from the right edge (the
/// content's start), so the animation does too, instead of taking the change for the user
/// scrolling.
pub(super) struct ScrollAnimation {
    adjustment: gtk::Adjustment,
    value: Channel,
    clock: AnimationClock,
    set: f64,
    tick: gtk::TickCallbackId,
    from_end: bool,
}

impl ScrollAnimation {
    /// A value of the adjustment as the animation counts it, or back (the same either way).
    fn counted(&self, value: f64) -> f64 {
        counted(&self.adjustment, self.from_end, value)
    }

    /// Where it is heading, as a value of the adjustment.
    pub(super) fn heading(&self) -> f64 {
        self.counted(self.value.target())
    }
}

fn counted(adjustment: &gtk::Adjustment, from_end: bool, value: f64) -> f64 {
    if from_end { adjustment.upper() - adjustment.page_size() - value } else { value }
}

/// An adjustment the container follows, with its signal handlers.
type ScrollWatch = (gtk::Adjustment, Vec<glib::SignalHandlerId>);

/// What the container does when the view scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScrollFollow {
    /// Nothing (GTK moves the container as a whole).
    None,
    /// Draw again (the layout's drawing depends on the scroll position).
    Draw,
    /// Place again (sticky children, overlays).
    Place,
}

/// Snap scrolling: the adjustment watched, a pending check after scrolling stops, and a
/// running settle animation.
#[derive(Default)]
pub(super) struct SnapState {
    /// The direction and the children's start edges in it (container coordinates; the
    /// end edges in right to left).
    axis: Option<gtk::Orientation>,
    edges: Vec<f64>,
    watched: Option<(gtk::Adjustment, glib::SignalHandlerId)>,
    timeout: Option<glib::SourceId>,
    anim: Option<(Spring, gtk::TickCallbackId)>,
    /// The value the animation last set (its own value changes don't restart the wait).
    setting: Option<f64>,
    /// Watches presses on the scrolled window (its scrollbars too): no snapping while a
    /// button or finger is down, even when the view stands still under it. (The scrolled
    /// window weakly: it owns this container, which would then never be freed.)
    held: Option<(glib::WeakRef<gtk::Widget>, gtk::EventController)>,
    /// Buttons and touches down now.
    pressed: u32,
}

impl RubberBand {
    fn rect(&self) -> Rect {
        let (x0, y0) = self.start;
        let (x1, y1) = self.pointer;
        Rect { x: x0.min(x1), y: y0.min(y1), w: (x1 - x0).abs(), h: (y1 - y0).abs() }
    }
}

/// How long scrolling has to stop before a snapping layout settles on a child.
const SNAP_DELAY_MS: u64 = 150;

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
        const NAME: &'static str = "SmthAnimatedContainerRubberband";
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

/// Keyboard reordering: the action names, the steps, the keys (with Alt+Shift).
const REORDER_MOVES: [(&str, Navigation, [gdk::Key; 2]); 6] = [
    ("left", Navigation::Left, [gdk::Key::Left, gdk::Key::KP_Left]),
    ("right", Navigation::Right, [gdk::Key::Right, gdk::Key::KP_Right]),
    ("up", Navigation::Up, [gdk::Key::Up, gdk::Key::KP_Up]),
    ("down", Navigation::Down, [gdk::Key::Down, gdk::Key::KP_Down]),
    ("start", Navigation::Start, [gdk::Key::Home, gdk::Key::KP_Home]),
    ("end", Navigation::End, [gdk::Key::End, gdk::Key::KP_End]),
];

/// How far a sticky child with box `r` is moved by the scroll position (see `Sticky`),
/// with the view's sticky edges `edges` (left, top, right, bottom).
fn sticky_offset(sticky: Option<&Sticky>, r: Rect, edges: Option<[f64; 4]>) -> (f64, f64) {
    match (sticky, edges) {
        (Some(s), Some(e)) => match s.orientation {
            gtk::Orientation::Horizontal => (s.offset(r, e[0], e[2]), 0.0),
            _ => (0.0, s.offset(r, e[1], e[3])),
        },
        _ => (0.0, 0.0),
    }
}

/// Opacity and scale for a visibility in percent.
/// The child's own drawing in what `snapshot_child` drew under its allocation
/// transform `t`: GTK wraps it in a transform node for any transform but the identity,
/// where the drawing is appended as it is (and may be a transform node of its own).
/// `None` when it isn't what GTK draws.
fn own_drawing(drawn: &gsk::RenderNode, t: &gsk::Transform) -> Option<gsk::RenderNode> {
    if t.category() == gsk::TransformCategory::Identity {
        return Some(drawn.clone());
    }
    drawn.downcast_ref::<gsk::TransformNode>().map(|n| n.child())
}

/// A texture of `node` (a widget's own drawing, in its coordinates) over its `w` × `h`
/// box, rendered with `widget`'s window's renderer at the surface scale times `zoom`.
fn node_texture(node: &gsk::RenderNode, w: f64, h: f64, zoom: f64, widget: &gtk::Widget) -> Option<gdk::Paintable> {
    if w < 1.0 || h < 1.0 {
        return None;
    }
    let native = widget.native()?;
    let renderer = native.renderer()?;
    let scale = (native.surface().map_or(1.0, |s| s.scale()) * zoom) as f32;
    let snapshot = gtk::Snapshot::new();
    snapshot.scale(scale, scale);
    snapshot.append_node(node);
    let node = snapshot.to_node()?;
    let bounds = graphene::Rect::new(0.0, 0.0, (w as f32 * scale).ceil(), (h as f32 * scale).ceil());
    Some(renderer.render_texture(node, Some(&bounds)).upcast())
}

/// Draw `look` placed by `fitted` (in the coordinates of the box it is drawn in) at
/// `opacity`.
fn draw_look(look: &Picture, fitted: Fitted, opacity: f64, snapshot: &gtk::Snapshot) {
    if opacity <= 0.0 {
        return;
    }
    if opacity < 1.0 {
        snapshot.push_opacity(opacity);
    }
    snapshot.save();
    if !fitted.is_identity() {
        snapshot.translate(&graphene::Point::new(fitted.dx as f32, fitted.dy as f32));
        snapshot.scale(fitted.sx as f32, fitted.sy as f32);
    }
    look.snapshot(snapshot);
    snapshot.restore();
    if opacity < 1.0 {
        snapshot.pop();
    }
}

/// The transform from a child's item to the container: its box `cur`, the layout's
/// transform, the grow of a fade coming back (`grow`, below 1) and the `Scale` size mode's
/// fit. Also the transform of the box alone (without the fit), and whether that is a
/// plain move.
fn item_transform(cur: Rect, layout_tf: &ChildTransform, grow: Option<f64>, fitted: Option<Fitted>) -> (gsk::Transform, gsk::Transform, bool) {
    let mut transform = gsk::Transform::new().translate(&graphene::Point::new(cur.x as f32, cur.y as f32));
    let mut plain = true;
    if !layout_tf.is_identity() {
        transform = transform.transform(Some(&layout_tf.to_gsk(cur.w, cur.h)));
        plain = false;
    }
    if let Some(scale) = grow {
        // Coming back from a fade: grow around the centre.
        let (cx, cy) = ((cur.w / 2.0) as f32, (cur.h / 2.0) as f32);
        transform = transform
            .translate(&graphene::Point::new(cx, cy))
            .scale(scale as f32, scale as f32)
            .translate(&graphene::Point::new(-cx, -cy));
        plain = false;
    }
    let box_transform = transform.clone();
    if let Some(f) = fitted
        && !f.is_identity()
    {
        transform = transform.translate(&graphene::Point::new(f.dx as f32, f.dy as f32)).scale(f.sx as f32, f.sy as f32);
    }
    (transform, box_transform, plain)
}

fn fade(shown: f64) -> (f64, f64) {
    let p = (shown / SHOWN).clamp(0.0, 1.0);
    (p, EXIT_SCALE + (1.0 - EXIT_SCALE) * p)
}

/// A child to take a picture of as it is drawn now (`fade_out`): it draws itself for it,
/// so it is taken with the slots let go.
struct LivePicture {
    item: AnimatedContainerItem,
    size: (f64, f64),
    scale: f64,
}

impl LivePicture {
    fn picture(&self) -> gdk::Paintable {
        let (w, h) = self.size;
        let picture = gtk::WidgetPaintable::new(Some(&self.item)).current_image();
        crate::list_animator::to_texture(&picture, w, h, self.scale, self.item.upcast_ref()).unwrap_or(picture)
    }
}

/// What the children drawn in one frame share (the same for each of them): the visible
/// part of the container, the scale of its coordinates on the surface and what a scaled
/// child's texture needs of it (see [`scaled_cache::frame_of`]).
#[derive(Default)]
struct DrawingFrame {
    visible: Option<Rect>,
    scale: Option<(f64, f64)>,
    scaled: Option<Rc<scaled_cache::Frame>>,
}

mod imp {
    use std::sync::OnceLock;

    use glib::subclass::Signal;
    use glib::translate::IntoGlib;

    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::AnimatedContainer)]
    pub struct AnimatedContainer {
        pub(super) slots: RefCell<Vec<Slot>>,
        pub(super) ghosts: RefCell<Vec<Ghost>>,
        /// The arrangement: a built-in layout (`GridLayout` by default) or an app's own
        /// `AnimatedLayoutManager`. Swapping it animates.
        #[property(get, set = Self::set_layout, explicit_notify)]
        pub(super) layout: RefCell<AnimatedLayoutManager>,
        /// A child can be dragged to a new place (through `reorder`).
        #[property(get, set = Self::set_reorderable, default = false, explicit_notify)]
        pub(super) reorderable: Cell<bool>,
        /// A child dragged well out of the container (where the layout says "out") ends
        /// the drag in `drag-out`, for the app to start a drag and drop. Kept across layout
        /// swaps; the layout decides where "out" is and may refuse a child.
        #[property(get, set = Self::set_can_drag_out, default = false, explicit_notify)]
        pub(super) can_drag_out: Cell<bool>,
        /// Damping ratio of the spring for children moving while a child is dragged, and
        /// for the drop: by default SwiftUI's `spring(duration: 0.4, bounce: 0.05)`
        /// ([`Preset::Reorder`](crate::motion::Preset::Reorder)). At least 0.01: a spring
        /// without damping never settles.
        #[property(get, set = Self::set_reorder_spring_damping_ratio, minimum = 0.01, maximum = 100.0, default = 0.95, explicit_notify)]
        pub(super) reorder_spring_damping_ratio: Cell<f64>,
        /// Mass of the reorder spring.
        #[property(get, set = Self::set_reorder_spring_mass, minimum = 0.001, maximum = 10000.0, default = 1.0, explicit_notify)]
        pub(super) reorder_spring_mass: Cell<f64>,
        /// Stiffness of the reorder spring.
        #[property(get, set = Self::set_reorder_spring_stiffness, minimum = 0.001, maximum = 1e6, default = 246.740_110_027_233_96, explicit_notify)]
        pub(super) reorder_spring_stiffness: Cell<f64>,
        /// How a child's size is drawn while it animates.
        #[property(get, set = Self::set_size_mode, explicit_notify, builder(SizeMode::ReflowAll))]
        pub(super) size_mode: Cell<SizeMode>,
        /// How the old look of a child and its new look fade into each other when its
        /// content changes while it moves (its size, its look at another size, new content
        /// while it moves as a picture), or when the app asks with `crossfade_content`.
        /// `none` (the default): no crossfade. See [`ContentFade`](crate::ContentFade); an
        /// item's own `content-fade` overrides it.
        #[property(get, set = Self::set_content_fade, explicit_notify, builder(ContentFade::None))]
        pub(super) content_fade: Cell<ContentFade>,
        /// How a child in the `scale` size mode is fitted into its animated box.
        #[property(get, set = Self::set_scale_fit, explicit_notify, builder(ScaleFit::FillWidth))]
        pub(super) scale_fit: Cell<ScaleFit>,
        /// Where a scaled child sits in its box across (0 = the start edge, so the left in
        /// left to right and the right in right to left; 1 = the end), in the `scale` size
        /// mode.
        #[property(get, set = Self::set_scale_xalign, minimum = 0.0, maximum = 1.0, default = 0.5, explicit_notify)]
        pub(super) scale_xalign: Cell<f64>,
        /// Where a scaled child sits in its box down (0 = top, 1 = bottom), in the `scale`
        /// size mode. The top by default (Compose centres): text reads from the top, and a
        /// card whose height doesn't fit its box while it moves keeps its title in view.
        #[property(get, set = Self::set_scale_yalign, minimum = 0.0, maximum = 1.0, default = 0.0, explicit_notify)]
        pub(super) scale_yalign: Cell<f64>,
        /// A moving child (in the `scale` or `clip` size mode) is drawn as a texture,
        /// rendered once when it starts to move, instead of its live drawing: for children
        /// too expensive even to draw every frame (hundreds of labels with software
        /// rendering), whose content may be frozen while they move. The
        /// child stays in place for input and accessibility; what changes inside it while
        /// it moves shows when it settles, or crossfades into a new picture with
        /// `content-fade`. Off by default, also with `scale`.
        #[property(get, set = Self::set_move_as_picture, default = false, explicit_notify)]
        pub(super) move_as_picture: Cell<bool>,
        /// A child that left another `AnimatedContainer` (or a `Departure::remember`) in
        /// the same main loop turn flies in from where it was (on by default). Off: it
        /// grows in like any new child while the old container's picture of it fades out
        /// there, as if the two moves had nothing to do with each other. The receiving
        /// side decides, because the arrival is drawn here (above this container, in its
        /// `TransitionLayer`) and only here can it be told whether the old place is
        /// visible. An explicit departure (`insert_from`, `arrive_with`) still flies: the
        /// app asked for that move.
        #[property(get, set = Self::set_accept_arrivals, default = true, explicit_notify)]
        pub(super) accept_arrivals: Cell<bool>,
        /// A child the app hides (its `visible`, or the item's) fades and shrinks away
        /// where it was, like a removed one, while the others close the gap; shown again,
        /// it grows in (turning around if its picture is still fading). On by default.
        /// GTK unmaps a hidden child at once, so the container keeps each child's last
        /// drawing for the picture; off, it keeps none and a hidden child is gone at once.
        /// The filter and the layout's own hiding (`hides_child`) always animate.
        #[property(get, set = Self::set_animate_hiding, default = true, explicit_notify)]
        pub(super) animate_hiding: Cell<bool>,
        /// Damping ratio of the spring for changes from now on (springs already running
        /// keep theirs), as in `AdwSpringParams`. At least 0.01: a spring without damping
        /// never settles.
        #[property(get, set = Self::set_spring_damping_ratio, minimum = 0.01, maximum = 100.0, default = 0.75, explicit_notify)]
        pub(super) spring_damping_ratio: Cell<f64>,
        /// Mass of the spring for changes.
        #[property(get, set = Self::set_spring_mass, minimum = 0.001, maximum = 10000.0, default = 1.0, explicit_notify)]
        pub(super) spring_mass: Cell<f64>,
        /// Stiffness of the spring for changes.
        #[property(get, set = Self::set_spring_stiffness, minimum = 0.001, maximum = 1e6, default = 300.0, explicit_notify)]
        pub(super) spring_stiffness: Cell<f64>,
        /// Speed of the animation clock (1 = real time; 0.2 = slow motion).
        #[property(get, set = Self::set_time_scale, minimum = 0.0, maximum = 100.0, default = 1.0, explicit_notify)]
        pub(super) time_scale: Cell<f64>,
        /// Duration in milliseconds of a timed curve for changes from now on, instead of
        /// the spring (like `AdwTimedAnimation:duration`); 0 (the default) uses the spring.
        /// Drag to reorder keeps the reorder spring. Setting it turns `layout-motion` off.
        #[property(get, set = Self::set_timed_duration, maximum = 60_000, default = 0, explicit_notify)]
        pub(super) timed_duration: Cell<u32>,
        /// The easing of the timed curve (`timed-duration` above 0). Reads `custom` for a
        /// curve set from code that isn't a preset (read only: setting `custom` keeps the
        /// curve).
        #[property(get = Self::timed_easing_preset, set = Self::set_timed_easing_preset, name = "timed-easing", type = EasingPreset, explicit_notify, builder(EasingPreset::Emphasized))]
        pub(super) timed_easing: Cell<Easing>,
        /// Use the layout's own timing when it has one (`AnimatedLayoutManagerImpl::motion`;
        /// `TabStripLayout` times its animations like libadwaita's tab bar). Setting the
        /// spring, the reorder spring or a timed curve on the container turns it off: the
        /// app's choice wins.
        #[property(get, set = Self::set_layout_motion, default = true, explicit_notify)]
        pub(super) layout_motion: Cell<bool>,
        /// How children can be selected, like `GtkFlowBox:selection-mode`.
        #[property(get, set = Self::set_selection_mode, explicit_notify, builder(gtk::SelectionMode::Single))]
        pub(super) selection_mode: Cell<gtk::SelectionMode>,
        /// A single click activates (and selects) a child; otherwise a click selects and a
        /// double click activates. Like `GtkFlowBox:activate-on-single-click`.
        #[property(get, set = Self::set_activate_on_single_click, default = true, explicit_notify)]
        pub(super) activate_on_single_click: Cell<bool>,
        /// The last child selected by itself: where Shift extends from.
        pub(super) anchor: RefCell<Option<AnimatedContainerItem>>,
        /// The keyboard cursor (the last child clicked or moved to).
        pub(super) cursor: RefCell<Option<AnimatedContainerItem>>,
        /// The child under a press, until the release.
        pub(super) pressed: RefCell<Option<AnimatedContainerItem>>,
        /// A layout's own selection rules for clicks (a tab strip's multiple selection).
        pub(super) click_hook: RefCell<Option<ClickHook>>,
        /// A layout's word on a drag that ended (see `DragEndHook`).
        pub(super) drag_end_hook: RefCell<Option<DragEndHook>>,
        pub(super) step_hook: RefCell<Option<StepHook>>,
        /// A drag to reorder is ending because it was dragged out (not dropped).
        pub(super) ending_out: Cell<bool>,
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
        /// The key controller on the root that ends a drag to reorder or a rubber band on
        /// Escape, while one is on (see `update_escape_watch`).
        escape_watch: RefCell<Option<(glib::WeakRef<gtk::Widget>, gtk::EventControllerKey)>>,
        pub(super) click_gesture: RefCell<Option<gtk::GestureClick>>,
        /// Selection changes are being collected (model updates): emit once at the end.
        pub(super) batch: Cell<Option<bool>>,
        pub(super) binding: RefCell<Option<Binding>>,
        pub(super) recent: RefCell<Vec<Recent>>,
        /// `finish_drop_with` is waiting for the app to add the dropped children: the
        /// children that joined since.
        pub(super) handover: RefCell<Option<Vec<AnimatedContainerItem>>>,
        /// What the layout wants (cached when it is set or says it changed).
        pub(super) features: Cell<LayoutFeatures>,
        /// The roles applied to the container and the items.
        pub(super) role: Cell<gtk::AccessibleRole>,
        pub(super) child_role: Cell<gtk::AccessibleRole>,
        /// Something in the content changed since the last layout pass (children, order,
        /// spans, the layout's settings), as opposed to only the size.
        pub(super) content_dirty: Cell<bool>,
        /// The children or their order changed since the layout last settled the order
        /// (`settle_order`), and the tick that settles it before the next layout pass.
        pub(super) order_check: Cell<bool>,
        settle_tick: RefCell<Option<gtk::TickCallbackId>>,
        settling: Cell<bool>,
        /// Shown in the layout's order, the owner's still to follow.
        diverged: RefCell<Option<Diverged>>,
        /// The layout object was swapped since the last layout pass.
        pub(super) layout_swapped: Cell<bool>,
        /// The last arrangement's key, and whether a change of arrangement is still
        /// animating (resizes keep animating until it settles).
        pub(super) arrangement_key: Cell<Option<u64>>,
        pub(super) resize_animating: Cell<bool>,
        /// What the scrolling view showed when the layout last measured (horizontal,
        /// vertical), for layouts that size by it.
        pub(super) measure_extent: Cell<[Option<f64>; 2]>,
        pub(super) measuring: Cell<bool>,
        /// The scrolling view's adjustments, watched for a new page size while the layout
        /// sizes by the view (GTK doesn't measure or allocate a child again when only its
        /// parent's size changes and its own allocation stays the same).
        pub(super) extent_watch: RefCell<Vec<(gtk::Adjustment, glib::SignalHandlerId)>>,
        /// Snap scrolling (see `Arrangement::snap`).
        pub(super) snap: RefCell<SnapState>,
        /// A smooth scroll to a child (the layout's `scroll_animated`).
        pub(super) scroll_anim: RefCell<Option<ScrollAnimation>>,
        /// Widgets drawn above the children that stay in view (`add_overlay`).
        pub(super) overlays: RefCell<Vec<gtk::Widget>>,
        /// What scrolling the view does to us, and the adjustments watched for it.
        pub(super) scroll_watch: RefCell<(ScrollFollow, Vec<ScrollWatch>)>,
        /// Animation clock. Advances only while something moves.
        pub(super) clock: RefCell<AnimationClock>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) moving: Cell<bool>,
        /// The last layout left every child at rest: only removed children's pictures
        /// may still fade, which needs a redraw, not a layout.
        only_ghosts: Cell<bool>,
        /// The content box size at the last layout pass.
        pub(super) last_size: Cell<Option<(i32, i32)>>,
        /// Items as last told to accessibility, and their position in the set and set
        /// size.
        pub(super) a11y_items: RefCell<Vec<AnimatedContainerItem>>,
        pub(super) a11y_positions: RefCell<Vec<Option<(i32, i32)>>>,
        /// Item moved with the keyboard, to announce once it is in its new place.
        pub(super) pending_move: RefCell<Option<(AnimatedContainerItem, usize)>>,
        /// Time spent building child render nodes (snapshot) while animating, and frames.
        pub(super) snapshot_us: Cell<(u64, u64)>,
        /// For this frame's drawing with software rendering: the container's origin on
        /// the surface and the surface scale, to put cached images on whole device
        /// pixels. `None` with a GPU renderer.
        pub(super) software: Cell<Option<(f64, f64, f64)>>,
        /// What the children share while a frame is drawn (`snapshot_children`), each
        /// worked out when first needed; `None` outside it.
        pub(super) drawing_frame: RefCell<Option<DrawingFrame>>,
        /// A layout pass (`size_allocate`) is measuring and placing the children; and the
        /// children (with the overlays) are being drawn. See `busy`.
        pub(super) placing: Cell<bool>,
        pub(super) drawing: Cell<bool>,
        /// Changes asked for while busy, made in order right after (see `later`).
        pub(super) deferred: RefCell<Vec<Deferred>>,
        /// Moving children drawn from a cached image, and images rendered.
        pub(super) raster_counts: Cell<(u64, u64)>,
        /// Scaled children drawn from a texture kept, textures rendered for that, and
        /// scaled children drawn live (`draw_scaled`).
        pub(super) scaled_counts: Cell<(u64, u64, u64)>,
        /// `arrive_with` / `insert_from`: the departure for the next child that joins, and
        /// the child that took it.
        pub(super) arriving: RefCell<Option<Departure>>,
        pub(super) arrived: RefCell<Option<AnimatedContainerItem>>,
        /// The layer flying children were last handed to.
        pub(super) flight_layer: RefCell<Option<glib::WeakRef<TransitionLayer>>>,
        /// The child whose `drag-out` is being emitted: taken away in the handler, it
        /// leaves no picture (the drag icon carries it on).
        pub(super) dragged_out: RefCell<Option<AnimatedContainerItem>>,
        /// And every child of its run (itself too), in order.
        pub(super) dragged_out_run: RefCell<Vec<AnimatedContainerItem>>,
        /// While `drag-out` is emitted: where the pointer held the child when the drag
        /// started, from its top left corner.
        pub(super) dragged_out_hotspot: Cell<Option<(f64, f64)>>,
        /// `begin_drop` is adding its stand-in: mark it before it joins, so screen
        /// readers never hear of it.
        pub(super) adding_stand_in: Cell<bool>,
    }

    impl Default for AnimatedContainer {
        fn default() -> Self {
            Self {
                slots: RefCell::default(),
                ghosts: RefCell::default(),
                layout: RefCell::new(GridLayout::new().upcast()),
                reorderable: Cell::new(false),
                can_drag_out: Cell::new(false),
                reorder_spring_damping_ratio: Cell::new(0.95),
                reorder_spring_mass: Cell::new(1.0),
                reorder_spring_stiffness: Cell::new(246.740_110_027_233_96),
                size_mode: Cell::new(SizeMode::default()),
                content_fade: Cell::new(ContentFade::None),
                scale_fit: Cell::new(ScaleFit::default()),
                scale_xalign: Cell::new(0.5),
                scale_yalign: Cell::new(0.0),
                move_as_picture: Cell::new(false),
                accept_arrivals: Cell::new(true),
                animate_hiding: Cell::new(true),
                spring_damping_ratio: Cell::new(0.75),
                spring_mass: Cell::new(1.0),
                spring_stiffness: Cell::new(300.0),
                time_scale: Cell::new(1.0),
                timed_duration: Cell::new(0),
                timed_easing: Cell::new(Easing::EMPHASIZED),
                layout_motion: Cell::new(true),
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
                escape_watch: RefCell::default(),
                click_gesture: RefCell::default(),
                batch: Cell::new(None),
                binding: RefCell::default(),
                recent: RefCell::default(),
                handover: RefCell::default(),
                features: Cell::new(LayoutFeatures::all()),
                role: Cell::new(gtk::AccessibleRole::List),
                child_role: Cell::new(gtk::AccessibleRole::ListItem),
                content_dirty: Cell::new(false),
                order_check: Cell::new(false),
                settle_tick: RefCell::default(),
                settling: Cell::new(false),
                diverged: RefCell::default(),
                layout_swapped: Cell::new(false),
                arrangement_key: Cell::new(None),
                resize_animating: Cell::new(false),
                measure_extent: Cell::new([None, None]),
                measuring: Cell::new(false),
                extent_watch: RefCell::default(),
                snap: RefCell::default(),
                scroll_anim: RefCell::default(),
                overlays: RefCell::default(),
                scroll_watch: RefCell::new((ScrollFollow::None, Vec::new())),
                clock: RefCell::new(AnimationClock::new()),
                tick: RefCell::default(),
                moving: Cell::new(false),
                only_ghosts: Cell::new(false),
                last_size: Cell::new(None),
                a11y_items: RefCell::default(),
                a11y_positions: RefCell::default(),
                pending_move: RefCell::default(),
                snapshot_us: Cell::new((0, 0)),
                software: Cell::new(None),
                drawing_frame: RefCell::default(),
                placing: Cell::new(false),
                drawing: Cell::new(false),
                deferred: RefCell::default(),
                raster_counts: Cell::new((0, 0)),
                scaled_counts: Cell::new((0, 0, 0)),
                arriving: RefCell::default(),
                arrived: RefCell::default(),
                flight_layer: RefCell::default(),
                dragged_out: RefCell::default(),
                dragged_out_run: RefCell::default(),
                click_hook: RefCell::default(),
                drag_end_hook: RefCell::default(),
                step_hook: RefCell::default(),
                ending_out: Cell::new(false),
                dragged_out_hotspot: Cell::new(None),
                adding_stand_in: Cell::new(false),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AnimatedContainer {
        const NAME: &'static str = "SmthAnimatedContainer";
        type Type = super::AnimatedContainer;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Buildable, gtk::Accessible);

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("animatedcontainer");
            klass.set_accessible_role(gtk::AccessibleRole::List);
            for (name, direction, keys) in REORDER_MOVES {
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
    impl ObjectImpl for AnimatedContainer {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // Keyboard reordering asks to move `item` to `position` (an index among
                    // all children). Return true from a handler to say the app did it (for
                    // example in its model); otherwise the container moves the item itself.
                    // Like `GtkLabel::activate-link`.
                    Signal::builder("reorder")
                        .param_types([AnimatedContainerItem::static_type(), u32::static_type()])
                        .return_type::<bool>()
                        .run_last()
                        .class_handler(|args| {
                            let layout = args[0].get::<super::AnimatedContainer>().expect("layout");
                            let item = args[1].get::<AnimatedContainerItem>().expect("item");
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
                        .param_types([AnimatedContainerItem::static_type()])
                        .run_last()
                        .build(),
                    // The set of selected children changed.
                    Signal::builder("selected-children-changed").run_first().build(),
                    // A dragged child was dragged out of the container (the layout's
                    // `drag_position` said so): the drag has ended and the child is back in
                    // its place. The app can start a drag and drop from here, or move the
                    // child elsewhere. Arguments: the item, the pointer (container
                    // coordinates).
                    Signal::builder("drag-out")
                        .param_types([AnimatedContainerItem::static_type(), f64::static_type(), f64::static_type()])
                        .run_last()
                        .build(),
                    // Keybinding signals, like `GtkFlowBox`'s.
                    Signal::builder("move-cursor")
                        .param_types([gtk::MovementStep::static_type(), i32::static_type(), bool::static_type(), bool::static_type()])
                        .return_type::<bool>()
                        .run_last()
                        .action()
                        .class_handler(|args| {
                            let layout = args[0].get::<super::AnimatedContainer>().expect("layout");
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
                            args[0].get::<super::AnimatedContainer>().expect("layout").imp().toggle_cursor_child();
                            None
                        })
                        .build(),
                    Signal::builder("activate-cursor-child")
                        .run_last()
                        .action()
                        .class_handler(|args| {
                            let layout = args[0].get::<super::AnimatedContainer>().expect("layout");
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
                            args[0].get::<super::AnimatedContainer>().expect("layout").select_all();
                            None
                        })
                        .build(),
                    Signal::builder("unselect-all")
                        .run_last()
                        .action()
                        .class_handler(|args| {
                            args[0].get::<super::AnimatedContainer>().expect("layout").unselect_all();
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
            // Leaving the window: GTK unrealizes the widget's own accessible context after
            // the `unroot` virtual method, before notifying `root`; only then can the role
            // go back on it.
            obj.connect_notify_local(Some("root"), |obj, _| {
                if obj.root().is_none() {
                    crate::a11y::unrooted(obj.upcast_ref(), obj.imp().role.get());
                }
            });
            if let Some(display) = gdk::Display::default() {
                crate::animated_container_item::ensure_css(&display);
            }
            // The default layout (a `.ui` file or the constructor may set another).
            let layout = self.layout.borrow().clone();
            self.attach_layout(&layout);

            // Click: select and activate, like `GtkFlowBox` (primary button, bubble phase).
            let click = gtk::GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            click.connect_pressed(glib::clone!(#[weak] obj, move |g, n, x, y| {
                if obj.imp().press(n, x, y, g.current_event_state()) {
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
                if !imp.rubberband_allowed() {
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
                // (A mouse's sequence is none, as in GtkFlowBox: `handles_sequence` takes it.)
                let handled = g.handles_sequence(g.current_sequence().as_ref());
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
            // puts the child back where it started), wherever the focus is in the window:
            // see `update_escape_watch`.
        }

        fn dispose(&self) {
            if let Some(id) = self.tick.take() {
                id.remove();
            }
            if let Some(id) = self.settle_tick.take() {
                id.remove();
            }
            self.stop_scroll_animation();
            self.set_snap(None, Vec::new());
            for (adjustment, handler) in self.extent_watch.take() {
                adjustment.disconnect(handler);
            }
            let layout = self.layout.borrow().clone();
            layout.detached(&self.obj());
            layout.set_container(None);
            crate::a11y::forget(self.obj().upcast_ref());
            // A rubber band or a drag ends without a word: no allocation, no signal, no
            // stand-in taken away as a departure.
            self.stop_autoscroll();
            if let Some(band) = self.rubberband.take() {
                band.widget.unparent();
            }
            self.reorder_drag.take();
            self.update_escape_watch();
            self.land_flights();
            self.filter.take();
            self.sort.take();
            if let Some(binding) = self.binding.take() {
                binding.model.disconnect(binding.handler);
            }
            self.drop_recent();
            self.ghosts.borrow_mut().clear();
            for overlay in self.overlays.take() {
                overlay.unparent();
            }
            self.follow_scroll(ScrollFollow::None);
            for slot in self.slots.take() {
                slot.item.unparent();
                if slot.wrapped {
                    slot.item.set_child(None::<&gtk::Widget>);
                }
            }
        }
    }

    impl WidgetImpl for AnimatedContainer {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.layout.borrow().request_mode()
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.settle(true);
            let layout = self.layout.borrow().clone();
            self.measuring.set(true);
            let (min, nat) = self.with_children(|children| layout.measure(children, orientation, for_size));
            self.measuring.set(false);
            (min.max(0), nat.max(min).max(0), -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            self.settle(true);
            let was = self.placing.replace(true);
            self.layout_and_place(width, height);
            self.placing.set(was);
            self.check_measure_extent();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let started = std::time::Instant::now();
            let was = self.drawing.replace(true);
            self.snapshot_children(snapshot);
            self.drawing.set(was);
            if self.moving.get() {
                let (us, n) = self.snapshot_us.get();
                self.snapshot_us.set((us + started.elapsed().as_micros() as u64, n + 1));
            }
        }

        fn set_focus_child(&self, child: Option<&gtk::Widget>) {
            self.parent_set_focus_child(child);
            if let Some(item) = child.and_then(|c| c.downcast_ref::<AnimatedContainerItem>()) {
                self.cursor.replace(Some(item.clone()));
                self.scroll_to_item_later(item);
            }
        }

        /// Focus coming in from outside lands on the selected child, like in `GtkFlowBox`.
        /// From a focused child that has just hidden (GTK's window moves the focus on with
        /// Tab), it goes to the next shown child after it (the one before it backwards),
        /// as `gtk_flow_box_focus` does from its focus child; none there, it leaves.
        fn focus(&self, direction: gtk::DirectionType) -> bool {
            if let Some(hidden) = self.obj().focus_child().and_downcast::<AnimatedContainerItem>().filter(|i| !i.is_laid_out())
                && let Some(index) = self.index_of(hidden.upcast_ref())
            {
                use gtk::DirectionType::{Left, TabBackward, Up};
                let back = matches!(direction, TabBackward | Left | Up);
                let next = {
                    let slots = self.slots.borrow();
                    let can = |s: &&Slot| s.item.is_laid_out() && s.item.is_sensitive() && !s.placeholder;
                    if back { slots[..index].iter().rev().find(can) } else { slots[index + 1..].iter().find(can) }.map(|s| s.item.clone())
                };
                return next.is_some_and(|n| n.child_focus(direction) || n.grab_focus());
            }
            if self.obj().focus_child().is_none() {
                let anchor = self.anchor.borrow().clone();
                if let Some(anchor) = anchor.filter(|a| a.is_selected() && a.is_laid_out() && a.is_sensitive()) {
                    return anchor.child_focus(direction) || anchor.grab_focus();
                }
            }
            self.parent_focus(direction)
        }

        fn map(&self) {
            self.parent_map();
            // Hidden while it waited to snap (or snapped): it settles on a child now.
            let mut snap = self.snap.borrow_mut();
            if snap.watched.is_some() {
                self.schedule_snap(&mut snap);
            }
        }

        fn root(&self) {
            self.parent_root();
            self.update_escape_watch();
        }

        fn unroot(&self) {
            // Off the old window: a drag that goes on with the container is watched on
            // its new one (`root`).
            if let Some((on_root, keys)) = self.escape_watch.take()
                && let Some(on_root) = on_root.upgrade()
            {
                on_root.remove_controller(&keys);
            }
            self.parent_unroot();
        }

        fn unmap(&self) {
            self.stop_autoscroll();
            self.land_flights();
            // Nothing scrolls a view that isn't shown; it may snap again once it is.
            self.stop_scroll_animation();
            self.stop_snapping();
            self.finish_motion();
            self.parent_unmap();
        }

    }

    impl AccessibleImpl for AnimatedContainer {
        fn at_context(&self) -> Option<gtk::ATContext> {
            crate::a11y::context_override(self.obj().upcast_ref()).or_else(|| self.parent_at_context())
        }
    }

    impl BuildableImpl for AnimatedContainer {
        fn add_child(&self, builder: &gtk::Builder, child: &glib::Object, type_: Option<&str>) {
            match child.downcast_ref::<gtk::Widget>() {
                // An `AnimatedContainerItem` keeps the span set on it in the .ui file.
                Some(widget) => {
                    let at = self.slots.borrow().len();
                    self.insert(widget, None, at);
                }
                None => self.parent_add_child(builder, child, type_),
            }
        }
    }

    impl AnimatedContainer {
        fn set_layout(&self, layout: AnimatedLayoutManager) {
            if *self.layout.borrow() == layout {
                return;
            }
            // From inside a layout pass or a drawing: right after (see `busy`), when
            // `layout` is set and notified.
            if self.must_wait() {
                self.later(move |c| c.set_layout(&layout));
                return;
            }
            if layout.container().is_some_and(|c| c != *self.obj()) {
                glib::g_critical!("AnimatedContainer", "A layout serves one AnimatedContainer; this one is set on another");
                return;
            }
            // Gestures the new layout may not want end here (a drag drops in place).
            self.rubberband_end(false);
            self.reorder_drag_end(true);
            let old = self.layout.replace(layout.clone());
            old.detached(&self.obj());
            old.set_container(None);
            self.measure_extent.set([None, None]);
            self.attach_layout(&layout);
            self.layout_swapped.set(true);
            self.content_changed();
            self.obj().notify_layout();
        }

        /// `layout` serves this container now: apply what it wants.
        pub(super) fn attach_layout(&self, layout: &AnimatedLayoutManager) {
            layout.set_container(Some(&self.obj()));
            layout.attached(&self.obj());
            self.apply_layout_features();
        }

        /// The selection mode in effect: none when the layout doesn't want selection.
        pub(super) fn effective_selection_mode(&self) -> gtk::SelectionMode {
            if self.features.get().contains(LayoutFeatures::SELECTION) {
                self.selection_mode.get()
            } else {
                gtk::SelectionMode::None
            }
        }

        pub(super) fn rubberband_allowed(&self) -> bool {
            self.features.get().contains(LayoutFeatures::RUBBERBAND) && self.effective_selection_mode() == gtk::SelectionMode::Multiple
        }

        /// Apply the layout's features and accessible roles (when it is set, or says they
        /// changed).
        pub(super) fn apply_layout_features(&self) {
            let layout = self.layout.borrow().clone();
            let features = layout.features();
            let old = self.features.replace(features);
            let obj = self.obj();
            if old.contains(LayoutFeatures::SELECTION) && !features.contains(LayoutFeatures::SELECTION) {
                // As when the selection mode goes to none: the selection is cleared.
                let dirty = self.items().iter().fold(false, |dirty, item| item.set_selected(false) | dirty);
                self.anchor.take();
                if dirty {
                    self.selection_changed();
                }
            }
            if !self.rubberband_allowed() {
                self.rubberband_end(false);
            }
            let reorder = features.contains(LayoutFeatures::REORDER);
            if !reorder {
                self.reorder_drag_end(false);
            }
            for (name, _, _) in REORDER_MOVES {
                obj.action_set_enabled(&format!("animated-layout.move-{name}"), reorder);
            }
            obj.update_property(&[gtk::accessible::Property::MultiSelectable(self.effective_selection_mode() == gtk::SelectionMode::Multiple)]);

            let role = layout.accessible_role();
            if self.role.replace(role) != role {
                crate::a11y::set_role(obj.upcast_ref(), role, obj.is_visible(), &|| self.reapply_accessible());
            }
            self.child_role.set(layout.child_accessible_role());
            for item in self.items() {
                item.set_layout_features(features);
                item.apply_role(layout.child_accessible_role_for(&item));
            }
            self.apply_layout_hidden();
            // Positions in the set are told again on the next layout pass.
            self.a11y_items.borrow_mut().clear();
            self.content_changed();
        }

        /// The container's own accessible state, on a new accessible object.
        fn reapply_accessible(&self) {
            let obj = self.obj();
            obj.update_property(&[gtk::accessible::Property::MultiSelectable(self.effective_selection_mode() == gtk::SelectionMode::Multiple)]);
            obj.update_state(&[gtk::accessible::State::Disabled(!obj.is_sensitive())]);
        }

        /// Something the layout depends on changed besides the size: lay out again, and
        /// animate even if the size changes with it.
        pub(super) fn content_changed(&self) {
            self.content_dirty.set(true);
            self.queue_settle();
            self.obj().queue_resize();
        }

        /// Have the layout settle the order (`settle_order`) before the next layout pass:
        /// in a tick, which runs before it in the frame, so the order's owner can be asked
        /// first. (A layout pass settles it too, for changes that come later.)
        fn queue_settle(&self) {
            self.order_check.set(true);
            if self.settle_tick.borrow().is_some() {
                return;
            }
            let id = self.obj().add_tick_callback(|obj, _| {
                let imp = obj.imp();
                imp.settle_tick.take();
                imp.settle(false);
                glib::ControlFlow::Break
            });
            self.settle_tick.replace(Some(id));
        }

        /// Put the children in the order the layout needs (`settle_order`), if it changed
        /// since the last time. Outside a layout pass the order's owner (a bound model or a
        /// `reorder` handler) is asked through `reorder` and follows at once (a refused
        /// move leaves the order to the layout's own state); inside one, or while the owner
        /// is still to move them, the children are shown in the new order now and the
        /// owner asked in the next tick. Nothing is measured, allocated or drawn in
        /// between.
        pub(super) fn settle(&self, in_layout: bool) {
            // (An owner still to be asked is asked outside a layout pass, changed or not.)
            let ask = !in_layout && self.diverged.borrow().as_ref().is_some_and(|d| !d.asked);
            if self.settling.get() || !(self.order_check.get() || ask) {
                return;
            }
            self.order_check.set(false);
            self.settling.set(true);
            self.settle_now(in_layout);
            self.settling.set(false);
        }

        fn settle_now(&self, in_layout: bool) {
            // An order shown ahead of its owner that the owner wasn't asked about yet: ask
            // now (outside a layout pass), from the owner's order.
            if !in_layout {
                let pending = self.diverged.borrow().as_ref().is_some_and(|d| !d.asked);
                if pending && let Some(d) = self.diverged.take() {
                    let items = self.items();
                    if d.shown == items {
                        self.reorder_quietly(&d.owner);
                        self.ask_owner(&d.shown, None);
                        return;
                    }
                }
            }
            let layout = self.layout.borrow().clone();
            let items = self.items();
            let owned = self.order_owned();
            // A sort function decides the order: the layout makes do.
            if !owned && self.sort.borrow().is_some() {
                layout.settle_order(&items, true);
                return;
            }
            let Some(target) = layout.settle_order(&items, false) else { return };
            if !owned {
                // The order is the container's own.
                self.reorder_quietly(&target);
                return;
            }
            let asked = self.diverged.borrow().as_ref().is_some_and(|d| d.asked);
            if in_layout || asked {
                self.show_ahead(&items, &target, asked);
            } else {
                self.ask_owner(&target, None);
            }
        }

        /// Show `target` now while the owner still has `items`' order (or the order it had
        /// when it was asked), asking it in the next tick unless it was asked already.
        fn show_ahead(&self, items: &[AnimatedContainerItem], target: &[AnimatedContainerItem], asked: bool) {
            let owner = self.diverged.take().map_or_else(|| items.to_vec(), |d| d.owner);
            self.reorder_quietly(target);
            self.diverged.replace(Some(Diverged { owner, shown: target.to_vec(), asked }));
            if !asked {
                self.queue_settle();
            }
        }

        /// Ask the order's owner to put the children in `target`'s order, through `reorder`
        /// (moving only those in `moving`, or as few as possible). If it refuses, the order
        /// stays its own and the layout makes do (`settle_order` with `fixed`); if it moves
        /// them later, they are shown in `target`'s order meanwhile.
        pub(super) fn ask_owner(&self, target: &[AnimatedContainerItem], moving: Option<&[AnimatedContainerItem]>) {
            let items = self.items();
            let moving: Vec<AnimatedContainerItem> = match moving {
                Some(m) => m.to_vec(),
                None => {
                    let still = crate::runs::unmoved(&items, target, &|_| false);
                    (0..items.len()).filter(|&n| !still[n]).map(|n| items[n].clone()).collect()
                }
            };
            let obj = self.obj();
            let mut refused = false;
            for (item, to) in crate::runs::plan_moves(&items, target, &moving) {
                if !obj.emit_by_name::<bool>("reorder", &[&item, &(to as u32)]) {
                    refused = true;
                    break;
                }
            }
            let now = self.items();
            if refused {
                let layout = self.layout.borrow().clone();
                layout.settle_order(&now, true);
            } else if now != target && now.len() == target.len() && now.iter().all(|i| target.contains(i)) {
                // The owner moves them later: show them there now.
                self.show_ahead(&now, target, true);
            }
        }

        /// Whether someone else keeps the order: a bound model, or a `reorder` handler.
        fn order_owned(&self) -> bool {
            if self.binding.borrow().is_some() {
                return true;
            }
            let obj = self.obj();
            glib::subclass::SignalId::lookup("reorder", super::AnimatedContainer::static_type())
                .is_some_and(|id| glib::signal::signal_has_handler_pending(&*obj, id, None, false))
        }

        /// The owner changes the order itself (a model change, a mutator): back to its
        /// order first, the layout settles it again after.
        pub(super) fn back_to_owner_order(&self) {
            if let Some(d) = self.diverged.take() {
                self.reorder_quietly(&d.owner);
                self.order_check.set(true);
            }
        }

        /// Put the children in `order` without asking anyone (the ones it leaves out stay
        /// after the child before them), for the next layout pass: it animates from where
        /// they are drawn.
        fn reorder_quietly(&self, order: &[AnimatedContainerItem]) {
            let items = self.items();
            let mut wanted: Vec<AnimatedContainerItem> = order.iter().filter(|i| items.contains(i)).cloned().collect();
            for (n, item) in items.iter().enumerate() {
                if wanted.contains(item) {
                    continue;
                }
                let at = items[..n].iter().rev().find_map(|p| wanted.iter().position(|w| w == p)).map_or(0, |p| p + 1);
                wanted.insert(at, item.clone());
            }
            if wanted == items {
                return;
            }
            let order: Vec<usize> = wanted.iter().filter_map(|w| items.iter().position(|i| i == w)).collect();
            self.reorder_slots_quietly(&order);
        }

        fn set_reorderable(&self, reorderable: bool) {
            if self.reorderable.replace(reorderable) != reorderable {
                if !reorderable && self.must_wait() {
                    // (A drag ends right after: see `busy`.)
                    self.later(|c| c.imp().reorder_drag_end(false));
                } else if !reorderable {
                    self.reorder_drag_end(false);
                }
                self.obj().notify_reorderable();
            }
        }

        fn set_can_drag_out(&self, on: bool) {
            if self.can_drag_out.replace(on) != on {
                self.obj().notify_can_drag_out();
            }
        }

        fn set_reorder_spring_damping_ratio(&self, value: f64) {
            self.set_layout_motion(false);
            if self.reorder_spring_damping_ratio.replace(value) != value {
                self.obj().notify_reorder_spring_damping_ratio();
            }
        }

        fn set_reorder_spring_mass(&self, value: f64) {
            self.set_layout_motion(false);
            if self.reorder_spring_mass.replace(value) != value {
                self.obj().notify_reorder_spring_mass();
            }
        }

        fn set_reorder_spring_stiffness(&self, value: f64) {
            self.set_layout_motion(false);
            if self.reorder_spring_stiffness.replace(value) != value {
                self.obj().notify_reorder_spring_stiffness();
            }
        }

        fn set_size_mode(&self, mode: SizeMode) {
            if self.size_mode.replace(mode) != mode {
                self.obj().queue_allocate();
                self.obj().notify_size_mode();
            }
        }

        fn set_scale_fit(&self, fit: ScaleFit) {
            if self.scale_fit.replace(fit) != fit {
                self.obj().queue_allocate();
                self.obj().notify_scale_fit();
            }
        }

        fn set_scale_xalign(&self, value: f64) {
            if self.scale_xalign.replace(value) != value {
                self.obj().queue_allocate();
                self.obj().notify_scale_xalign();
            }
        }

        fn set_scale_yalign(&self, value: f64) {
            if self.scale_yalign.replace(value) != value {
                self.obj().queue_allocate();
                self.obj().notify_scale_yalign();
            }
        }

        fn set_content_fade(&self, fade: ContentFade) {
            if self.content_fade.replace(fade) != fade {
                // (The `clip` size mode lays a child out differently with it.)
                self.obj().queue_allocate();
                self.obj().queue_draw();
                self.obj().notify_content_fade();
            }
        }

        fn set_move_as_picture(&self, value: bool) {
            if self.move_as_picture.replace(value) != value {
                self.obj().queue_draw();
                self.obj().notify_move_as_picture();
            }
        }

        fn set_accept_arrivals(&self, value: bool) {
            if self.accept_arrivals.replace(value) != value {
                self.obj().notify_accept_arrivals();
            }
        }

        fn set_animate_hiding(&self, value: bool) {
            if self.animate_hiding.replace(value) != value {
                if !value {
                    for slot in self.slots.borrow().iter() {
                        slot.drawing.take();
                    }
                }
                // Drawn again, so the drawings are there from the next frame on.
                self.obj().queue_draw();
                self.obj().notify_animate_hiding();
            }
        }

        fn set_spring_damping_ratio(&self, value: f64) {
            self.set_layout_motion(false);
            if self.spring_damping_ratio.replace(value) != value {
                self.obj().notify_spring_damping_ratio();
            }
        }

        fn set_spring_mass(&self, value: f64) {
            self.set_layout_motion(false);
            if self.spring_mass.replace(value) != value {
                self.obj().notify_spring_mass();
            }
        }

        fn set_spring_stiffness(&self, value: f64) {
            self.set_layout_motion(false);
            if self.spring_stiffness.replace(value) != value {
                self.obj().notify_spring_stiffness();
            }
        }

        fn set_time_scale(&self, value: f64) {
            if self.time_scale.replace(value) != value {
                self.clock.borrow_mut().set_time_scale(value);
                self.obj().notify_time_scale();
            }
        }

        fn set_timed_duration(&self, ms: u32) {
            self.set_layout_motion(false);
            if self.timed_duration.replace(ms) != ms {
                self.obj().notify_timed_duration();
            }
        }

        fn timed_easing_preset(&self) -> EasingPreset {
            EasingPreset::for_easing(self.timed_easing.get())
        }

        fn set_timed_easing_preset(&self, preset: EasingPreset) {
            if let Some(easing) = preset.easing() {
                self.set_timed_easing(easing);
            }
        }

        pub(super) fn set_timed_easing(&self, easing: Easing) {
            self.set_layout_motion(false);
            if self.timed_easing.replace(easing) != easing {
                self.obj().notify_timed_easing();
            }
        }

        fn set_layout_motion(&self, on: bool) {
            if self.layout_motion.replace(on) != on {
                self.obj().notify_layout_motion();
            }
        }

        /// The layout's own timing, while `layout-motion` is on and it has one.
        pub(super) fn layout_curves(&self) -> Option<LayoutMotion> {
            if !self.layout_motion.get() {
                return None;
            }
            self.layout.borrow().motion()
        }

        /// The timed curve for changes, if one is set.
        pub(super) fn timed(&self) -> Option<TimedParams> {
            let ms = self.timed_duration.get();
            (ms > 0).then(|| TimedParams::new(ms as f64 / 1000.0, self.timed_easing.get()))
        }

        /// The animation clock's time.
        pub(super) fn now(&self) -> f64 {
            self.clock.borrow().now()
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
            if !self.rubberband_allowed() {
                self.rubberband_end(false);
            }
            let obj = self.obj();
            obj.update_property(&[gtk::accessible::Property::MultiSelectable(self.effective_selection_mode() == gtk::SelectionMode::Multiple)]);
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

        /// The curve for changes made now: while a child is dragged (and for the drop) the
        /// layout's reorder curve when `layout-motion` is in use, else the reorder spring;
        /// otherwise the layout's change curve, the timed curve if one is set, or the spring.
        pub(super) fn curve(&self) -> Curve {
            let layout = self.layout_curves();
            if self.reorder_settle.get() || self.reorder_drag.borrow().as_ref().is_some_and(|d| d.active) {
                return layout.map_or(Curve::Spring(self.reorder_params()), |m| m.reorder);
            }
            if let Some(m) = layout {
                return m.change;
            }
            match self.timed() {
                Some(timed) => Curve::Timed(timed),
                None => Curve::Spring(self.params()),
            }
        }

        /// The curve for fading in and out: like `curve`, but without overshoot.
        fn fade_curve(&self) -> Curve {
            self.curve().for_fading()
        }

        fn level(&self) -> MotionLevel {
            crate::motion::level(&*self.obj())
        }

        /// Moves animate only at full motion (`gtk-enable-animations` on, no reduced
        /// motion asked for); at reduced motion children crossfade to their places, with
        /// animations off they go straight there.
        fn animations_enabled(&self) -> bool {
            self.level() == MotionLevel::Full
        }

        /// The part of the container that can be seen (container coordinates): what the
        /// nearest scrolling view shows of it, or all of it.
        fn visible_rect(&self) -> Rect {
            if let Some(v) = self.drawing_frame.borrow().as_ref().and_then(|f| f.visible) {
                return v;
            }
            let v = self.find_visible_rect();
            if let Some(f) = self.drawing_frame.borrow_mut().as_mut() {
                f.visible = Some(v);
            }
            v
        }

        /// The scale of the container's coordinates on the surface (see
        /// [`scaled_cache::scale_of`]), once a frame while it is drawn.
        fn drawing_scale(&self) -> (f64, f64) {
            if let Some(v) = self.drawing_frame.borrow().as_ref().and_then(|f| f.scale) {
                return v;
            }
            let v = scaled_cache::scale_of(self.obj().upcast_ref());
            if let Some(f) = self.drawing_frame.borrow_mut().as_mut() {
                f.scale = Some(v);
            }
            v
        }

        /// What a scaled child's texture needs of the container in the frame drawn (see
        /// [`scaled_cache::frame_of`]), once a frame while it is drawn.
        fn scaled_frame(&self) -> Rc<scaled_cache::Frame> {
            if let Some(v) = self.drawing_frame.borrow().as_ref().and_then(|f| f.scaled.clone()) {
                return v;
            }
            let v = Rc::new(scaled_cache::frame_of(self.obj().upcast_ref()));
            if let Some(f) = self.drawing_frame.borrow_mut().as_mut() {
                f.scaled = Some(v.clone());
            }
            v
        }

        /// See [`visible_rect`](Self::visible_rect).
        fn find_visible_rect(&self) -> Rect {
            let obj = self.obj();
            let all = Rect::new(0.0, 0.0, obj.width() as f64, obj.height() as f64);
            let Some((view, _)) = self.scrollable() else { return all };
            let Some(b) = view.compute_bounds(&*obj) else { return all };
            let (x0, y0) = (all.x.max(b.x() as f64), all.y.max(b.y() as f64));
            let (x1, y1) = ((all.x + all.w).min((b.x() + b.width()) as f64), (all.y + all.h).min((b.y() + b.height()) as f64));
            Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
        }

        /// Whether the container mirrors its layout's result (right to left, and the layout
        /// doesn't mirror itself).
        fn mirrored(&self) -> bool {
            self.obj().direction() == gtk::TextDirection::Rtl && !self.layout.borrow().mirrors_itself()
        }

        pub(super) fn index_of(&self, widget: &gtk::Widget) -> Option<usize> {
            match self.slots.try_borrow() {
                Ok(slots) => slots.iter().position(|s| s.matches(widget)),
                // (Asked by a child while a layout pass places it: see `items`.)
                Err(_) => self.items().iter().position(|i| i.upcast_ref::<gtk::Widget>() == widget || i.child().as_ref() == Some(widget)),
            }
        }

        /// Add `widget` at index `at` (wrapped in an item unless it is one). `layout`
        /// sets the span; `None` keeps an item's own. With a sort function (and no model)
        /// it goes where the sort puts it instead, like `gtk_flow_box_insert`, and the
        /// filter function decides whether it is shown.
        pub(super) fn insert(&self, widget: &gtk::Widget, layout: Option<ChildLayout>, at: usize) -> Option<AnimatedContainerItem> {
            self.insert_full(widget, layout, at, None)
        }

        /// `insert`, for a model item's widget.
        fn insert_full(&self, widget: &gtk::Widget, layout: Option<ChildLayout>, at: usize, model_item: Option<glib::Object>) -> Option<AnimatedContainerItem> {
            if widget.parent().is_some() {
                glib::g_critical!("AnimatedContainer", "Can't add a widget that already has a parent");
                return None;
            }
            let (item, wrapped) = Self::wrap(widget, layout);
            self.insert_item(item.clone(), widget.clone(), wrapped, at, model_item);
            Some(item)
        }

        /// `widget`'s item (made for it unless it is one: then `true`), with `layout`.
        fn wrap(widget: &gtk::Widget, layout: Option<ChildLayout>) -> (AnimatedContainerItem, bool) {
            let (item, wrapped) = match widget.downcast_ref::<AnimatedContainerItem>() {
                Some(item) => (item.clone(), false),
                None => (AnimatedContainerItem::new(Some(widget)), true),
            };
            if let Some(layout) = layout {
                item.set_child_layout(layout);
            }
            (item, wrapped)
        }

        /// `insert_full` for an item made already.
        fn insert_item(&self, item: AnimatedContainerItem, widget: gtk::Widget, wrapped: bool, at: usize, model_item: Option<glib::Object>) {
            let at = match self.active_sort() {
                Some(sort) => sorted_position(&*sort, &item, &self.items()),
                None => at,
            };
            if let Some(filter) = self.active_filter() {
                item.set_filtered(!filter(&item));
            }
            let mut slot = Slot::new(item.clone(), widget, wrapped);
            slot.model_item = model_item;
            if self.adding_stand_in.get() {
                slot.placeholder = true;
                item.set_drop_stand_in(true);
            }
            self.insert_slot(slot, at);
        }

        /// Put a slot's item in at `at`, picking up a fading ghost of its widget.
        fn insert_slot(&self, mut slot: Slot, at: usize) {
            let obj = self.obj();
            let (item, widget) = (slot.item.clone(), slot.widget.clone());
            // What the layout wants, before it joins (its role can still be set then).
            let layout = self.layout.borrow().clone();
            item.set_layout_features(self.features.get());
            item.apply_role(layout.child_accessible_role_for(&item));
            item.set_layout_hidden(layout.hides_child(&item));

            // Added back while its ghost is still fading: carry on from there (unless the
            // filter hides it, then the ghost fades on).
            let mut adopted = false;
            if item.is_laid_out()
                && let Some(ghost) = self.take_ghost(&widget)
            {
                self.adopt_ghost(&mut slot, ghost);
                adopted = true;
            }
            // Coming from another container: start where it was (resolved in the first
            // layout pass). An explicit departure (`arrive_with`, `insert_from`) comes first,
            // then one left for the widget or its model item in this main loop turn.
            // With `accept-arrivals` off it is taken all the same (the move into this
            // container used it up) but not used: the child grows in.
            let by_key = [slot.model_item.clone(), Some(widget.clone().upcast::<glib::Object>())]
                .into_iter()
                .flatten()
                .fold(None, |found, key| found.or(crate::departure::claim(&key)))
                .filter(|_| self.accept_arrivals.get());
            let explicit = self.arriving.take();
            let explicit_taken = explicit.is_some();
            if let Some(departure) = explicit.or(by_key) {
                let from_here = departure.left(obj.upcast_ref());
                if !adopted && !from_here {
                    self.take_source_picture(&mut slot, &departure);
                    slot.arrival = Some(departure);
                }
            }

            let mut slots = self.slots.borrow_mut();
            let at = at.min(slots.len());
            let sibling = at.checked_sub(1).map(|n| slots[n].item.clone());
            slots.insert(at, slot);
            drop(slots);
            item.insert_after(&*obj, sibling.as_ref());
            if explicit_taken {
                self.arrived.replace(Some(item.clone()));
            }
            if let Some(joined) = self.handover.borrow_mut().as_mut() {
                joined.push(item.clone());
            }
            self.content_changed();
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
            self.content_changed();
        }

        /// Take the child at `index` out (it fades away). A child its model took out is
        /// kept until the end of the main loop turn, in case the model puts it back.
        pub(super) fn remove_index(&self, index: usize) {
            let obj = self.obj();
            let mut slot = self.slots.borrow_mut().remove(index);
            let item = slot.item.clone();
            // Partly under a sticky child: it can be targeted as before (put back in this
            // turn, it is covered again by the next layout pass if it still is).
            if let Some(before) = slot.covered.take() {
                item.set_can_target(before);
            }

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
            self.leave_drag(&item);

            // Keep drawing a picture of it while it fades away where it is now; if another
            // container takes it (or its model item) in this main loop turn, it flies from
            // here instead.
            if let Some(departure) = self.departure_of_slot(&slot) {
                let key: glib::Object = slot.model_item.clone().unwrap_or_else(|| slot.widget.clone().upcast());
                crate::departure::register(&key, departure);
            }
            // Dragged out and taken away by the `drag-out` handler: the drag icon under the
            // pointer is the child now (as when `AdwTabBox` detaches a dragged tab: it goes
            // transparent and closes), so nothing is left behind.
            if self.dragged_out.borrow().as_ref() != Some(&item) && !self.dragged_out_run.borrow().contains(&item) {
                self.fade_out(&slot);
                // Hidden by the app and removed before a layout pass saw it hide: the
                // picture it would have left.
                if slot.placed && !item.is_laid_out() && !item.is_filtered_out() && !item.is_hidden_by_layout() {
                    self.fade_out_hidden(&slot);
                }
            }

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
            self.content_changed();
        }

        /// `item` goes (removed or hidden): if it is being dragged to a new place, the drag
        /// ends with it (no autoscroll under the pointer for it any more) and the rest of
        /// its run settles where it is; one of a run goes, the others move on without it.
        fn leave_drag(&self, item: &AnimatedContainerItem) {
            if self.reorder_drag.borrow().as_ref().is_some_and(|d| &d.item == item) {
                let Some(drag) = self.reorder_drag.take() else { return };
                self.update_escape_watch();
                self.stop_autoscroll();
                item.remove_css_class("dragging");
                // The layout's drag end, not dropped (a tab strip opens a group it closed
                // for the drag of its header).
                let ended = (drag.active && !drag.external).then(|| Self::drag_members(&drag));
                for other in &drag.run {
                    if other != item {
                        other.remove_css_class("dragging");
                        self.unpin_run_member(other);
                    }
                }
                let hook = self.drag_end_hook.borrow().clone();
                if let (Some(hook), Some(members)) = (hook, ended) {
                    hook(item, &members, false);
                }
            } else if let Some(drag) = self.reorder_drag.borrow_mut().as_mut()
                && drag.run.contains(item)
            {
                drag.run.retain(|i| i != item);
                drag.origin.retain(|i| i != item);
                item.remove_css_class("dragging");
            }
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
            if let Some(live) = self.fade_out_begin(slot) {
                let image = live.picture();
                self.fade_out_picture(slot, image, live.size, None);
            }
        }

        /// `fade_out` up to the picture of the child as it is drawn now, which is what
        /// it gives back (to take with `LivePicture::picture` and hand to
        /// `fade_out_picture`); `None` when that isn't needed (or done already).
        fn fade_out_begin(&self, slot: &Slot) -> Option<LivePicture> {
            let item = &slot.item;
            if slot.placeholder {
                return None;
            }
            let level = self.level();
            if !(level != MotionLevel::Off && self.obj().is_mapped() && slot.placed && item.is_laid_out() && item.is_mapped()) {
                return None;
            }
            // Out of sight: nothing to fade.
            if !slot.drawn_bounds().intersects(&self.visible_rect()) {
                return None;
            }
            if self.fade_out_crossfading(slot) {
                return None;
            }
            let size = (item.width() as f64, item.height() as f64);
            let scale = slot.current_tf.scale_x.abs().max(slot.current_tf.scale_y.abs()).max(1.0);
            Some(LivePicture { item: item.clone(), size, scale })
        }

        /// A child that goes in the middle of its content crossfade: its picture is both
        /// looks as they are drawn, and they go on crossfading while it shrinks and fades
        /// out (as a child going away in Compose or Android goes on with its animations
        /// while it disappears). False when it isn't crossfading or can't be pictured.
        fn fade_out_crossfading(&self, slot: &Slot) -> bool {
            let Some((old, new)) = self.crossfade_look(slot, true).zip(self.crossfade_look(slot, false)) else { return false };
            let Some((mode, progress)) = slot.crossfade.borrow().as_ref().map(|cf| (cf.mode, cf.progress.clone())) else { return false };
            let size = new.size;
            let snapshot = gtk::Snapshot::new();
            new.snapshot(&snapshot);
            let Some(image) = snapshot.to_paintable(Some(&graphene::Size::new(size.0 as f32, size.1 as f32))) else { return false };
            let fraction = (progress.value(self.now()) / SHOWN).clamp(0.0, 1.0);
            self.fade_out_picture(slot, image, size, Some(GhostLooks { old, new, mode, progress, fraction }));
            true
        }

        /// A child the app hid (`animate-hiding`): a picture of it, made from its last
        /// drawing, shrinks and fades out where it was drawn, like a removed child's. GTK
        /// has unmapped it already (it left focus, keyboard navigation and the
        /// accessibility tree at once, as in any stock container): only the picture is
        /// left. Nothing when it was never drawn, is out of sight, or animations are off.
        fn fade_out_hidden(&self, slot: &Slot) {
            let obj = self.obj();
            if !self.animate_hiding.get() || slot.placeholder || !slot.placed || self.level() == MotionLevel::Off || !obj.is_mapped() {
                return;
            }
            if !slot.drawn_bounds().intersects(&self.visible_rect()) {
                return;
            }
            if self.fade_out_crossfading(slot) {
                return;
            }
            let Some((node, (w, h))) = slot.drawing.borrow().as_ref().map(|d| (d.node.clone(), d.size)) else { return };
            let scale = slot.current_tf.scale_x.abs().max(slot.current_tf.scale_y.abs()).max(1.0);
            let Some(image) = node_texture(&node, w, h, scale, obj.upcast_ref()) else { return };
            self.fade_out_picture(slot, image, (w, h), None);
        }

        /// Draw `image` (the child's picture at its allocated size `w` × `h`) where `slot`
        /// is drawn now, shrinking and fading out (or narrowing to the layout's exit box).
        fn fade_out_picture(&self, slot: &Slot, image: gdk::Paintable, (w, h): (f64, f64), looks: Option<GhostLooks>) {
            let level = self.level();
            let now = self.now();
            let mut shown = slot.shown.clone();
            // The layout may say where the picture goes (clipped to a box animating there,
            // like a closing tab narrowing to nothing); otherwise it fades.
            let clip = (level == MotionLevel::Full)
                .then(|| {
                    let width = self.obj().width() as f64;
                    let mirror = self.mirrored();
                    let flip = |r: Rect| if mirror { Rect { x: width - r.x - r.w, ..r } } else { r };
                    let layout = self.layout.borrow().clone();
                    layout.exit_rect(flip(slot.current)).map(flip)
                })
                .flatten()
                .map(|to| BoxChannels::starting(self.curve(), now, slot.current, to));
            if clip.is_none() {
                shown.retarget(self.fade_curve(), now, 0.0);
            }
            self.ghosts.borrow_mut().push(Ghost {
                widget: slot.widget.downgrade(),
                image,
                x: slot.geo.x.clone(),
                y: slot.geo.y.clone(),
                w,
                h,
                shown,
                shrink: level == MotionLevel::Full,
                tf: slot.tf.clone(),
                origin: slot.origin,
                transform: slot.current_tf,
                opacity: slot.current_opacity,
                z: slot.z,
                current: slot.current,
                current_shown: slot.current_shown,
                current_clip: clip.as_ref().map(|_| slot.current),
                clip,
                sticky: slot.sticky.is_some(),
                offset: slot.offset,
                flying: false,
                looks,
            });
            self.clock.borrow_mut().started();
            self.moving.set(true);
            self.ensure_tick();
        }

        /// Where a child is drawn now, in the window, with its speed, for another container
        /// to start it there (`Departure`). `None` when there is nothing to start from: not
        /// shown, not placed, out of sight, animations off, or a stand-in for a drop.
        pub(super) fn departure_of_slot(&self, slot: &Slot) -> Option<Departure> {
            let obj = self.obj();
            // Still on its way in (moved on before a layout pass here resolved where it
            // came from, as on a busy machine): it was never drawn here, so it is still
            // where it left from; that departure goes on.
            if let Some(arrival) = &slot.arrival {
                return Some(arrival.clone());
            }
            if slot.placeholder || !slot.placed || !slot.item.is_laid_out() || !obj.is_mapped() || self.level() == MotionLevel::Off {
                return None;
            }
            // (One flying in is drawn above everything, in sight outside this container
            // too.)
            if slot.flying.is_none() && !slot.drawn_bounds().intersects(&self.visible_rect()) {
                return None;
            }
            let native = obj.native()?;
            let m = obj.compute_transform(&native)?;
            let r = slot.current;
            let b = m.transform_bounds(&graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32));
            let now = self.now();
            // In the middle of a content crossfade: the receiver goes on with it.
            let look = slot.crossfade.borrow().as_ref().and_then(|cf| {
                Some(crate::departure::CarriedLook {
                    old: self.crossfade_look(slot, true)?,
                    mode: cf.mode,
                    progress: ((cf.progress.value(now) / SHOWN).clamp(0.0, 1.0), cf.progress.velocity(now) / SHOWN),
                    receivers_mode: false,
                })
            });
            // (Its speed and the layout's shift in the window's units: a container drawn
            // scaled moves it faster or slower on screen than in its own coordinates.)
            Some(Departure {
                native: native.downgrade(),
                rect: Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64),
                velocity: crate::departure::velocity_through(&m, r, slot.geo.velocity(now)),
                tf: Some(crate::departure::tf_through(&m, (r.x + r.w / 2.0, r.y + r.h / 2.0), &slot.tf.capture(now))),
                shown: (slot.shown.value(now), slot.shown.velocity(now)),
                picture: None,
                time: glib::monotonic_time(),
                source: Some(crate::departure::Source::Container(obj.upcast_ref::<gtk::Widget>().downgrade(), slot.widget.downgrade())),
                look,
                arrival: crate::ArrivalOptions::default(),
            })
        }

        /// Where the container draws `item` (one of its items) now and `ahead` seconds
        /// later on its animations, as transforms from the item to the container; how
        /// much the size it is laid out at grows meanwhile (width and height, by
        /// factor: in the reflowing size modes it follows the box); and the frame
        /// clock's time of the frame now is (µs). `None` when its animations don't place
        /// it (see `Slot::transform_at`) or the clock doesn't run.
        pub(crate) fn motion_of(&self, item: &gtk::Widget, ahead: f64) -> Option<(gsk::Transform, gsk::Transform, (f64, f64), i64)> {
            let since = self.clock.borrow().last_frame()?;
            if self.level() == MotionLevel::Off {
                return None;
            }
            let slots = self.slots.borrow();
            let slot = slots.iter().find(|s| s.item.upcast_ref::<gtk::Widget>() == item)?;
            let now = self.now();
            let ((now_tf, a), (later_tf, b)) = (slot.transform_at(now)?, slot.transform_at(now + ahead)?);
            let grow = |follows: bool, a: f64, b: f64| if follows && a > 0.5 { b / a } else { 1.0 };
            let grows = (grow(slot.follows_size.0, a.w, b.w), grow(slot.follows_size.1, a.h, b.h));
            Some((now_tf, later_tf, grows, since))
        }

        /// `departure_of_slot` for the slot of `item`.
        pub(crate) fn departure_of(&self, item: &AnimatedContainerItem) -> Option<Departure> {
            let slots = self.slots.borrow();
            let slot = slots.iter().find(|s| &s.item == item)?;
            self.departure_of_slot(slot)
        }

        /// A child arrives from another container or list that left a fading picture of it:
        /// when it will fly from there (full motion, this container can see where it was),
        /// the picture goes, once; otherwise it stays, for the crossfade. A list's picture
        /// of its row is kept for `content-fade`.
        fn take_source_picture(&self, slot: &mut Slot, departure: &Departure) {
            let obj = self.obj();
            if slot.source_taken || self.level() != MotionLevel::Full || !departure.usable_for(obj.upcast_ref()) {
                return;
            }
            slot.source_taken = true;
            let picture = departure.take_source_picture();
            if matches!(departure.source, Some(crate::departure::Source::List(..))) {
                slot.arrival_picture = picture;
            }
        }

        /// Take the fading picture of `widget` away, for a receiver that flies it
        /// instead: the picture (drawn at its box's size).
        pub(crate) fn take_fading_picture(&self, widget: &gtk::Widget) -> Option<gdk::Paintable> {
            self.take_ghost(widget).map(|g| g.image)
        }

        /// Children flying in land where they are, with no layer drawing them any more
        /// (unmapped, disposed).
        fn land_flights(&self) {
            for slot in self.slots.borrow_mut().iter_mut() {
                slot.flying = None;
            }
            self.ghosts.borrow_mut().retain(|g| !g.flying);
            if let Some(layer) = self.flight_layer.take().and_then(|l| l.upgrade()) {
                layer.set_flight(self.obj().upcast_ref(), None);
                layer.queue_draw();
            }
        }

        /// Every motion ends where it is going, and the tick stops (unmapped while it
        /// stays realized: a `GtkStack` page switched away, which isn't allocated again
        /// until it shows, so its tick would run for good). Like a `GtkRevealer` or an
        /// `AdwAnimation` that is unmapped; the next layout pass places the children at
        /// rest.
        fn finish_motion(&self) {
            if !self.moving.get() {
                return;
            }
            for slot in self.slots.borrow_mut().iter_mut() {
                slot.crossfade.take();
                slot.springs_mut().for_each(|s| s.snap());
                if let Some(follow) = slot.follow.as_mut() {
                    follow.iter_mut().for_each(|s| s.snap());
                }
            }
            self.ghosts.borrow_mut().clear();
            self.moving.set(false);
            self.resize_animating.set(false);
            if let Some(id) = self.tick.take() {
                id.remove();
            }
            self.clock.borrow_mut().stopped();
            self.obj().queue_allocate();
        }

        /// Take the fading picture of `widget`, if there is one (it comes back).
        fn take_ghost(&self, widget: &gtk::Widget) -> Option<Ghost> {
            let mut ghosts = self.ghosts.borrow_mut();
            // The latest: at reduced motion a child that changed place may have left an
            // older one where it was.
            let found = ghosts.iter().rposition(|g| g.widget.upgrade().as_ref() == Some(widget));
            found.map(|n| ghosts.remove(n))
        }

        /// Carry on from a fading picture: from where it is drawn, with its speed, growing
        /// back in.
        fn adopt_ghost(&self, slot: &mut Slot, ghost: Ghost) {
            let now = self.now();
            self.clock.borrow_mut().started();
            match ghost.clip {
                // It was narrowing to its exit box: carry on from the box as it is now.
                Some(clip) => slot.geo = clip,
                None => {
                    // Where it is drawn (a sticky child's picture stayed where it stuck);
                    // the next layout pass takes it on from there.
                    slot.geo = BoxChannels { x: ghost.x, y: ghost.y, w: Channel::at_rest(ghost.w), h: Channel::at_rest(ghost.h) };
                    slot.geo.shift(ghost.offset.0, ghost.offset.1);
                }
            }
            slot.shrink = ghost.shrink;
            slot.tf = ghost.tf;
            slot.origin = ghost.origin;
            slot.z = ghost.z;
            slot.alloc_w = ghost.w;
            slot.alloc_h = ghost.h;
            slot.shown = ghost.shown;
            slot.shown.retarget(self.fade_curve(), now, SHOWN);
            slot.current = ghost.current;
            slot.current_shown = ghost.current_shown;
            slot.current_tf = ghost.transform;
            slot.current_opacity = ghost.opacity;
            slot.placed = true;
            slot.settled = false;
            // It went in the middle of a content crossfade: that goes on.
            if let Some(looks) = ghost.looks {
                let fitted = slot.fit_look(looks.old.size);
                slot.crossfade.replace(Some(Crossfade { old: looks.old, mode: looks.mode, progress: looks.progress, fraction: looks.fraction, fitted }));
            }
        }

        fn snapshot_children(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            self.drawing_frame.replace(Some(DrawingFrame::default()));
            self.software.set(self.software_origin());
            let layout = self.layout.borrow().clone();
            // The layout's decorations, under everything else; and its mask over the
            // children that scroll.
            let mask = {
                let slots = self.slots.borrow();
                let drawn = SlotsDrawn(&slots);
                let cx = DecorationContext {
                    children: &drawn,
                    container: &obj,
                    rtl: obj.direction() == gtk::TextDirection::Rtl,
                    width: obj.width() as f64,
                    height: obj.height() as f64,
                };
                layout.snapshot_below(&cx, snapshot);
                layout.children_mask(&cx)
            };
            // Children that scroll don't show where sticky children cover them.
            let b = self.cover_bounds();
            let clip = (!b.iter().all(|v| v.is_infinite())).then(|| {
                let big = 1e7;
                let (x0, x1, y0, y1) = (b[0].max(-big), b[1].min(big), b[2].max(-big), b[3].min(big));
                graphene::Rect::new(x0 as f32, y0 as f32, (x1 - x0).max(0.0) as f32, (y1 - y0).max(0.0) as f32)
            });
            if let Some(clip) = &clip {
                snapshot.push_clip(clip);
            }
            if let Some((node, mode)) = &mask {
                snapshot.push_mask(*mode);
                snapshot.append_node(node);
                snapshot.pop();
            }
            // The pictures of removed children, under the children; then the children in
            // the layout's drawing order, within one level those at rest first, then moving
            // ones, then the dragged one on top. Sticky children (and their pictures) come
            // last, over the ones that scroll; a dragged child isn't masked.
            self.snapshot_ghosts(snapshot, |g| !g.sticky && !g.flying);
            let slots = self.slots.borrow();
            let layer = |s: &Slot| if s.pinned.is_some() { 2 } else if s.settled { 0 } else { 1 };
            let by_order = |mut order: Vec<usize>| {
                if order.iter().any(|&n| slots[n].z != 0 || layer(&slots[n]) != 0) {
                    order.sort_by_key(|&n| (slots[n].z, layer(&slots[n])));
                }
                order
            };
            // A dragged child goes through the layer above us, if there is one, with the
            // children flying in (on top of those). (Looked for only when there is one of
            // them.)
            let flying_ghosts = self.ghosts.borrow().iter().any(|g| g.flying);
            let layer_above = (flying_ghosts || slots.iter().any(|s| s.lifted || s.flying.is_some())).then(|| TransitionLayer::above(obj.upcast_ref())).flatten();
            let lifted = |n: &usize| layer_above.is_some() && slots[*n].lifted && slots[*n].flying.is_none();
            let shown = |n: &usize| slots[*n].item.is_laid_out() && slots[*n].flying.is_none() && !lifted(n);
            let scrolling: Vec<usize> = (0..slots.len()).filter(shown).filter(|&n| slots[n].sticky.is_none()).collect();
            let (under_mask, over_mask): (Vec<usize>, Vec<usize>) =
                if mask.is_some() { scrolling.into_iter().partition(|&n| slots[n].pinned.is_none()) } else { (scrolling, Vec::new()) };
            for n in by_order(under_mask) {
                self.snapshot_slot(&slots[n], snapshot);
            }
            if mask.is_some() {
                snapshot.pop();
            }
            for n in by_order(over_mask) {
                self.snapshot_slot(&slots[n], snapshot);
            }
            if clip.is_some() {
                snapshot.pop();
            }
            self.snapshot_ghosts(snapshot, |g| g.sticky && !g.flying);
            for n in by_order((0..slots.len()).filter(shown).filter(|&n| slots[n].sticky.is_some()).collect()) {
                self.snapshot_slot(&slots[n], snapshot);
            }
            // Children flying in from another container: above everything, through the
            // layer above us if there is one (outside the clips of scrolled windows and
            // pages on the way), otherwise here, on top. A dragged child goes there too,
            // above them.
            let flying: Vec<usize> = (0..slots.len()).filter(|&n| slots[n].item.is_laid_out() && slots[n].flying.is_some()).collect();
            let dragged: Vec<usize> = (0..slots.len()).filter(|&n| slots[n].item.is_laid_out() && lifted(&n)).collect();
            if flying.is_empty() && dragged.is_empty() && !flying_ghosts {
                if let Some(layer) = self.flight_layer.take().and_then(|l| l.upgrade()) {
                    layer.set_flight(obj.upcast_ref(), None);
                }
            } else {
                let layer = layer_above;
                let target = if layer.is_some() { gtk::Snapshot::new() } else { snapshot.clone() };
                // Seen between where they left and this container's visible part: not over
                // what lies past the far edge of a scrolled view.
                let clip = layer.as_ref().map(|_| {
                    let seen = self.visible_rect();
                    let r = flying.iter().filter_map(|&n| slots[n].flying).fold(seen, |a, b| a.union(&b));
                    let r = self.ghosts.borrow().iter().filter(|g| g.flying).fold(r, |a, g| a.union(&g.current));
                    graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
                });
                if let Some(clip) = &clip {
                    target.push_clip(clip);
                }
                self.snapshot_ghosts(&target, |g| g.flying);
                for n in by_order(flying) {
                    self.snapshot_slot(&slots[n], &target);
                }
                if clip.is_some() {
                    target.pop();
                }
                // Held under the pointer: not clipped (like a drag icon).
                for n in by_order(dragged) {
                    self.snapshot_slot(&slots[n], &target);
                }
                if let Some(layer) = layer {
                    layer.set_flight(obj.upcast_ref(), target.to_node());
                    self.flight_layer.replace(Some(layer.downgrade()));
                }
            }
            drop(slots);
            for overlay in self.overlays.borrow().iter() {
                obj.snapshot_child(overlay, snapshot);
            }
            if let Some(band) = self.rubberband.borrow().as_ref() {
                obj.snapshot_child(&band.widget, snapshot);
            }
            self.drawing_frame.replace(None);
        }

        /// Draw the pictures of removed children that `which` picks (those of sticky
        /// children, the others, those of children that flew in).
        fn snapshot_ghosts(&self, snapshot: &gtk::Snapshot, which: impl Fn(&Ghost) -> bool) {
            for ghost in self.ghosts.borrow().iter().filter(|g| which(g)) {
                let (fade_opacity, scale) = fade(ghost.current_shown);
                let scale = if ghost.shrink { scale } else { 1.0 };
                let opacity = fade_opacity * ghost.opacity;
                if opacity <= 0.0 {
                    continue;
                }
                let r = ghost.current;
                if let Some(c) = ghost.current_clip {
                    if c.w <= 0.0 || c.h <= 0.0 {
                        continue;
                    }
                    snapshot.push_clip(&graphene::Rect::new(c.x as f32, c.y as f32, c.w as f32, c.h as f32));
                }
                snapshot.save();
                snapshot.translate(&graphene::Point::new(r.x as f32, r.y as f32));
                if !ghost.transform.is_identity() {
                    snapshot.transform(Some(&ghost.transform.to_gsk(ghost.w, ghost.h)));
                }
                snapshot.translate(&graphene::Point::new((ghost.w / 2.0) as f32, (ghost.h / 2.0) as f32));
                snapshot.scale(scale as f32, scale as f32);
                snapshot.translate(&graphene::Point::new((-ghost.w / 2.0) as f32, (-ghost.h / 2.0) as f32));
                snapshot.push_opacity(opacity);
                match &ghost.looks {
                    Some(looks) => {
                        let (old, new) = looks.mode.opacities(looks.fraction);
                        let (first, second) = if looks.mode.new_on_top() { ((&looks.old, old), (&looks.new, new)) } else { ((&looks.new, new), (&looks.old, old)) };
                        draw_look(first.0, UNFITTED, first.1, snapshot);
                        draw_look(second.0, UNFITTED, second.1, snapshot);
                    }
                    None => ghost.image.snapshot(snapshot, ghost.w, ghost.h),
                }
                snapshot.pop();
                snapshot.restore();
                if ghost.current_clip.is_some() {
                    snapshot.pop();
                }
            }
        }

        /// Draw a child's item: live, or as its picture while it moves (`move-as-picture`),
        /// and its old look while its content crossfades (`content-fade`).
        fn draw_child(&self, slot: &Slot, snapshot: &gtk::Snapshot) {
            if slot.picture_mode {
                self.check_picture_content(slot);
            }
            let crossfade = slot.crossfade.borrow();
            let Some((cf, bt)) = crossfade.as_ref().zip(slot.box_transform.as_ref()) else {
                slot.drawn_fade.set(None);
                self.draw_new_look(slot, snapshot);
                return;
            };
            let (old, new) = cf.mode.opacities(cf.fraction);
            slot.drawn_fade.set(Some((old, new)));
            let draw_old = |snapshot: &gtk::Snapshot| {
                if old > 0.0 {
                    snapshot.save();
                    snapshot.transform(Some(bt));
                    draw_look(&cf.old, cf.fitted, old, snapshot);
                    snapshot.restore();
                }
            };
            let draw_new = |snapshot: &gtk::Snapshot| {
                if new <= 0.0 {
                    // Not drawn yet, but its drawing is kept all the same.
                    self.keep_drawing(slot, None);
                    return;
                }
                if new < 1.0 {
                    snapshot.push_opacity(new);
                }
                self.draw_new_look(slot, snapshot);
                if new < 1.0 {
                    snapshot.pop();
                }
            };
            if cf.mode.new_on_top() {
                draw_old(snapshot);
                draw_new(snapshot);
            } else {
                draw_new(snapshot);
                draw_old(snapshot);
            }
        }

        /// While a child moves as a picture with `content-fade`: if its content changed
        /// (GTK drew it anew), crossfade from its picture to a new one; when it changes
        /// again during that crossfade, from what is drawn (the mix) to the live child,
        /// which it stays until it settles (content that keeps changing would need a new
        /// picture every frame).
        fn check_picture_content(&self, slot: &Slot) {
            let fade = slot.item.content_fade_or(self.content_fade.get());
            if fade == ContentFade::None || slot.picture.borrow().is_none() {
                return;
            }
            // GTK reuses the child's drawing while nothing in it changed: then this costs
            // next to nothing.
            self.obj().snapshot_child(&slot.item, &gtk::Snapshot::new());
            if slot.item.redraws() == slot.picture_redraws.get() {
                return;
            }
            let again = slot.crossfade.borrow().is_some();
            let old = if again { self.drawn_look(slot) } else { slot.picture.borrow().clone() };
            slot.picture.take();
            if again {
                slot.live_until_settled.set(true);
            }
            self.start_crossfade(slot, old, fade, self.now());
        }

        /// Begin crossfading `slot`'s content from the look it was drawn with in the last
        /// frame; false when there is none (never drawn, out of sight).
        fn begin_crossfade(&self, slot: &Slot, fade: ContentFade, now: f64) -> bool {
            let obj = self.obj();
            if !obj.is_mapped() || !slot.placed || !slot.item.is_mapped() || !slot.drawn_bounds().intersects(&self.visible_rect()) {
                return false;
            }
            let old = self.drawn_look(slot);
            self.start_crossfade(slot, old, fade, now)
        }

        fn start_crossfade(&self, slot: &Slot, old: Option<Picture>, mode: ContentFade, now: f64) -> bool {
            let Some(old) = old else { return false };
            let mut progress = Channel::at_rest(0.0);
            progress.retarget(self.fade_curve(), now, SHOWN);
            let fitted = slot.fit_look(old.size);
            slot.crossfade.replace(Some(Crossfade { old, mode, progress, fraction: 0.0, fitted }));
            slot.fades_begun.set(slot.fades_begun.get() + 1);
            true
        }

        /// Move a crossfade on to `now`: how far it is, and where its old look goes in the
        /// box drawn now. Whether the old look sticks out of the box (it is clipped then).
        fn step_crossfade(slot: &Slot, now: f64) -> bool {
            let mut crossfade = slot.crossfade.borrow_mut();
            let Some(cf) = crossfade.as_mut() else { return false };
            cf.fraction = (cf.progress.value(now) / SHOWN).clamp(0.0, 1.0);
            cf.fitted = slot.fit_look(cf.old.size);
            cf.fitted.overflows(cf.old.size, (slot.current.w, slot.current.h))
        }

        /// One look of a crossfading child (`old`, or the new one) as it was drawn in the
        /// last frame, at full opacity, in its box's coordinates (its size is the box's):
        /// what goes on crossfading when the child goes. Rendered once. `None` when it
        /// isn't crossfading or there is no drawing.
        fn crossfade_look(&self, slot: &Slot, old: bool) -> Option<Picture> {
            let obj = self.obj();
            let crossfade = slot.crossfade.borrow();
            let cf = crossfade.as_ref()?;
            let size = (slot.current.w, slot.current.h);
            let t = slot.target();
            let zoom = (t.w / size.0.max(1.0)).max(t.h / size.1.max(1.0)).clamp(1.0, 4.0);
            let snapshot = gtk::Snapshot::new();
            if old {
                draw_look(&cf.old, cf.fitted, 1.0, &snapshot);
            } else {
                let picture = slot.picture.borrow();
                let drawing = slot.drawing.borrow();
                let look = picture.clone().or_else(|| drawing.as_ref().map(|d| Picture::of_drawing(&d.node, d.size)))?;
                draw_look(&look, slot.content_fitted, 1.0, &snapshot);
            }
            picture::of_node_at(obj.upcast_ref(), &snapshot.to_node()?, size, zoom, None)
        }

        /// A picture of `slot` as it was drawn in the last frame, in its box's coordinates
        /// when it was crossfading (both looks as they were mixed), otherwise in the
        /// child's: its picture while it moves as one, else its kept drawing. Sharp at the
        /// size it is heading for. `None` without a drawing.
        fn drawn_look(&self, slot: &Slot) -> Option<Picture> {
            let obj = self.obj();
            let t = slot.target();
            let zoom = |size: (f64, f64)| (t.w / size.0.max(1.0)).max(t.h / size.1.max(1.0)).clamp(1.0, 4.0);
            if let Some(cf) = slot.crossfade.borrow().as_ref() {
                let size = (slot.current.w, slot.current.h);
                let (old, new) = cf.mode.opacities(cf.fraction);
                let snapshot = gtk::Snapshot::new();
                let picture = slot.picture.borrow();
                let drawing = slot.drawing.borrow();
                let draw_new = |snapshot: &gtk::Snapshot| {
                    let new_look = picture.clone().or_else(|| drawing.as_ref().map(|d| Picture::of_drawing(&d.node, d.size)));
                    if let Some(look) = &new_look {
                        draw_look(look, slot.content_fitted, new, snapshot);
                    }
                };
                if cf.mode.new_on_top() {
                    draw_look(&cf.old, cf.fitted, old, &snapshot);
                    draw_new(&snapshot);
                } else {
                    draw_new(&snapshot);
                    draw_look(&cf.old, cf.fitted, old, &snapshot);
                }
                let node = snapshot.to_node()?;
                let seen = slot.box_transform.as_ref().and_then(|bt| self.seen_of(slot, bt));
                return picture::of_node_at(obj.upcast_ref(), &node, size, zoom(size), seen);
            }
            if let Some(p) = slot.picture.borrow().as_ref() {
                return Some(p.clone());
            }
            let drawing = slot.drawing.borrow();
            let d = drawing.as_ref()?;
            let seen = slot.alloc_transform.as_ref().and_then(|at| self.seen_of(slot, at));
            picture::of_node_at(obj.upcast_ref(), &d.node, d.size, zoom(d.size), seen)
        }

        /// Draw a child's item as its size mode draws it now: live, or as its picture while
        /// it moves (`move-as-picture`).
        fn draw_new_look(&self, slot: &Slot, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            if slot.picture_mode
                && !slot.live_until_settled.get()
                && let Some(t) = &slot.alloc_transform
            {
                if slot.picture.borrow().is_none() {
                    let picture = self.take_picture(slot, t);
                    slot.picture.replace(picture);
                    slot.picture_redraws.set(slot.item.redraws());
                }
                if let Some(p) = slot.picture.borrow().as_ref() {
                    snapshot.save();
                    snapshot.transform(Some(t));
                    p.snapshot(snapshot);
                    snapshot.restore();
                    return;
                }
            }
            // (The child's own drawing when one of these took it out: kept from there.)
            let mut own = None;
            if !slot.settled
                && slot.scaled.is_some()
                && let Some(t) = &slot.alloc_transform
                && self.draw_scaled(slot, t, snapshot, &mut own)
            {
                self.keep_drawing(slot, own.as_ref());
                return;
            }
            if !slot.settled
                && let Some(origin) = self.software.get()
                && self.draw_cached(slot, origin, snapshot, &mut own)
            {
                self.keep_drawing(slot, own.as_ref());
                return;
            }
            obj.snapshot_child(&slot.item, snapshot);
            self.keep_drawing(slot, None);
        }

        /// Keep the child's drawing as it was just drawn (`animate-hiding`), for the
        /// picture that fades out if it hides: once hidden, GTK has unmapped it and there
        /// is nothing to draw. GTK reuses a widget's drawing until something in it
        /// changes, so this only records again when the item was drawn anew (a second
        /// `snapshot_child` then costs next to nothing: the drawing is fresh). `own`: its
        /// drawing (under its allocation transform) if it was taken out in this frame.
        fn keep_drawing(&self, slot: &Slot, own: Option<&gsk::RenderNode>) {
            // (A crossfade of its content starts from it as well.)
            if !self.animate_hiding.get() && slot.item.content_fade_or(self.content_fade.get()) == ContentFade::None {
                return;
            }
            let redraws = slot.item.redraws();
            if slot.drawing.borrow().as_ref().is_some_and(|d| d.redraws == redraws) {
                return;
            }
            let Some(t) = &slot.alloc_transform else { return };
            let node = match own {
                Some(node) => Some(node.clone()),
                None => {
                    let own = gtk::Snapshot::new();
                    self.obj().snapshot_child(&slot.item, &own);
                    own.to_node().and_then(|drawn| own_drawing(&drawn, t))
                }
            };
            let size = (slot.item.width() as f64, slot.item.height() as f64);
            slot.drawing.replace(node.map(|node| Drawing { node, size, redraws: slot.item.redraws() }));
        }

        /// With software rendering (and the cache on), the container's origin on the surface
        /// and the surface scale.
        fn software_origin(&self) -> Option<(f64, f64, f64)> {
            if !RASTER_CACHE.load(std::sync::atomic::Ordering::Relaxed) {
                return None;
            }
            let obj = self.obj();
            let native = obj.native()?;
            if !native.renderer()?.is::<gsk::CairoRenderer>() {
                return None;
            }
            let p = obj.compute_point(&native, &graphene::Point::zero())?;
            let (sx, sy) = native.surface_transform();
            let scale = native.surface()?.scale();
            Some((p.x() as f64 + sx, p.y() as f64 + sy, scale))
        }

        /// Draw a moving child from an image of its drawing (see [`Raster`]): when it only
        /// moves (a plain translation), its size has stopped animating, its drawing is the
        /// same as in the last frame and it is in view. The image goes on whole device
        /// pixels, so it is drawn as a copy, as sharp as the child at rest. Returns false to
        /// draw the child as usual.
        /// `own`: the child's own drawing, once taken out (see [`keep_drawing`](Self::keep_drawing)).
        fn draw_cached(&self, slot: &Slot, (ox, oy, scale): (f64, f64, f64), snapshot: &gtk::Snapshot, own: &mut Option<gsk::RenderNode>) -> bool {
            let Some(t) = &slot.alloc_transform else { return false };
            if !matches!(t.category(), gsk::TransformCategory::Identity | gsk::TransformCategory::_2dTranslate) {
                return false;
            }
            let (dx, dy) = t.to_translate();
            // The child's drawing as GTK keeps it, under its allocation transform.
            let own_snapshot = gtk::Snapshot::new();
            self.obj().snapshot_child(&slot.item, &own_snapshot);
            let Some(drawn) = own_snapshot.to_node() else { return true };
            let Some(node) = own_drawing(&drawn, t) else {
                snapshot.append_node(&drawn);
                return true;
            };
            *own = Some(node.clone());
            let mut raster = slot.raster.borrow_mut();
            let ready = matches!(&*raster, Raster::Ready { node: n, scale: s, .. } if n.as_ptr() == node.as_ptr() && *s == scale);
            if !ready {
                let seen = matches!(&*raster, Raster::Seen(n) if n.as_ptr() == node.as_ptr());
                // Out of view it costs next to nothing to draw: an image waits until it shows.
                let in_view = {
                    let b = node.bounds();
                    let v = self.visible_rect();
                    let (x, y) = (b.x() + dx, b.y() + dy);
                    (x as f64) < v.x + v.w && ((x + b.width()) as f64) > v.x && (y as f64) < v.y + v.h && ((y + b.height()) as f64) > v.y
                };
                match (seen && in_view && slot.size_steady).then(|| self.rasterize(&node, scale)).flatten() {
                    Some(r) => {
                        *raster = r;
                        let (hits, renders) = self.raster_counts.get();
                        self.raster_counts.set((hits, renders + 1));
                    }
                    None => {
                        // Live (off the pixel grid: its blurred shadows from images, as
                        // GSK draws them the slow way there).
                        match slot.scaled_cache.borrow_mut().live(&self.scaled_frame(), &node, &node, (1.0, 1.0)) {
                            Some(lite) => {
                                snapshot.save();
                                snapshot.transform(Some(t));
                                snapshot.append_node(&lite);
                                snapshot.restore();
                            }
                            None => snapshot.append_node(&drawn),
                        }
                        *raster = Raster::Seen(node);
                        return true;
                    }
                }
            }
            let Raster::Ready { image, .. } = &*raster else { return false };
            let snap = |o: f64, d: f32| (((o + d as f64) * scale).round() / scale - o) as f32;
            snapshot.save();
            snapshot.translate(&graphene::Point::new(snap(ox, dx), snap(oy, dy)));
            snapshot.append_node(image);
            snapshot.restore();
            let (hits, renders) = self.raster_counts.get();
            self.raster_counts.set((hits + 1, renders));
            true
        }

        /// Draw a child that is scaled while it moves (`scale`) from a texture of its
        /// drawing, rendered again when the drawing changes (see [`ScaledCache`]). Returns
        /// false to draw it as usual (live).
        /// `own`: the child's own drawing, once taken out (see [`keep_drawing`](Self::keep_drawing)).
        fn draw_scaled(&self, slot: &Slot, t: &gsk::Transform, snapshot: &gtk::Snapshot, own_node: &mut Option<gsk::RenderNode>) -> bool {
            let Some((sx, sy)) = scaled_cache::affine(t) else { return false };
            let obj = self.obj();
            let (ax, ay) = self.drawing_scale();
            let scale = (sx * ax, sy * ay);
            let unscaled = scaled_cache::unscaled(scale);
            if unscaled {
                slot.scaled_cache.borrow_mut().clear();
                // Only moved: drawn as any moving child.
                if t.category() != gsk::TransformCategory::_2dAffine {
                    return false;
                }
            }
            // The child's drawing as GTK keeps it, under its allocation transform.
            let own = gtk::Snapshot::new();
            obj.snapshot_child(&slot.item, &own);
            let Some(drawn) = own.to_node() else { return true };
            let Some(node) = own_drawing(&drawn, t) else {
                snapshot.append_node(&drawn);
                return true;
            };
            *own_node = Some(node.clone());
            let frame = self.scaled_frame();
            if unscaled {
                // Scaled within a hair of 1 (settling): live, as sharp as at rest, its
                // shadows from images with Cairo.
                match slot.scaled_cache.borrow_mut().live(&frame, &node, &node, scale) {
                    Some(lite) => {
                        snapshot.save();
                        snapshot.transform(Some(t));
                        snapshot.append_node(&lite);
                        snapshot.restore();
                    }
                    None => snapshot.append_node(&drawn),
                }
                return true;
            }
            let seen = self.seen_of(slot, t);
            let (image, used) = slot.scaled_cache.borrow_mut().image(obj.upcast_ref(), &frame, slot.item.upcast_ref(), &node, &node, scale, seen);
            let (kept, rendered, live) = self.scaled_counts.get();
            self.scaled_counts.set(match used {
                scaled_cache::Use::Kept | scaled_cache::Use::Near => (kept + 1, rendered, live),
                scaled_cache::Use::Rendered => (kept, rendered + 1, live),
                scaled_cache::Use::Ahead => (kept + 1, rendered + 1, live),
                scaled_cache::Use::Live => (kept, rendered, live + 1),
            });
            match image {
                Some(image) => {
                    snapshot.save();
                    snapshot.transform(Some(t));
                    snapshot.append_node(&image);
                    snapshot.restore();
                }
                None => snapshot.append_node(&drawn),
            }
            true
        }

        /// An image of `node` at `scale` on the device pixel grid, drawn the way the Cairo
        /// renderer draws it; `None` when it is bigger than the visible part of the
        /// container (a long document is drawn live rather than kept whole).
        fn rasterize(&self, node: &gsk::RenderNode, scale: f64) -> Option<Raster> {
            let b = node.bounds();
            let s = scale as f32;
            let (x0, y0) = ((b.x() * s).floor(), (b.y() * s).floor());
            let (x1, y1) = (((b.x() + b.width()) * s).ceil(), ((b.y() + b.height()) * s).ceil());
            let (w, h) = (x1 - x0, y1 - y0);
            let seen = self.visible_rect();
            if w < 1.0 || h < 1.0 || (w * h) as f64 > seen.w * seen.h * scale * scale || w > 4096.0 || h > 4096.0 {
                return None;
            }
            let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, w as i32, h as i32).ok()?;
            surface.set_device_scale(scale, scale);
            surface.set_device_offset(-x0 as f64, -y0 as f64);
            {
                let cr = gtk::cairo::Context::new(&surface).ok()?;
                node.draw(&cr);
            }
            surface.flush();
            let bounds = graphene::Rect::new(x0 / s, y0 / s, w / s, h / s);
            let image = gsk::CairoNode::new(&bounds);
            let cr = image.draw_context();
            cr.set_source_surface(&surface, 0.0, 0.0).ok()?;
            cr.paint().ok()?;
            drop(cr);
            Some(Raster::Ready { node: node.clone(), image: image.upcast(), scale })
        }

        /// A texture of a child as it is laid out now (its drawing at its allocation, from
        /// this frame: not `GtkWidgetPaintable`'s, which is a frame behind), sharp at the
        /// largest scale it is drawn at from here on (it only shrinks towards 1 as it
        /// settles). Only the part that can be seen on the way: what the visible part of the
        /// container shows of it where it is now and where it lands (a long document
        /// scrolled partly out of view isn't rendered whole). `None` when it can't be
        /// rendered (no renderer yet, nothing drawn, nothing in view).
        fn take_picture(&self, slot: &Slot, transform: &gsk::Transform) -> Option<Picture> {
            let seen = self.seen_of(slot, transform)?;
            picture::take(self.obj().upcast_ref(), slot.item.upcast_ref(), Some(transform), 1.0, Some(seen))
        }

        /// What can be seen of a child drawn under `transform` (in the coordinates it
        /// maps from): where it is now and where it lands, with a margin.
        fn seen_of(&self, slot: &Slot, transform: &gsk::Transform) -> Option<graphene::Rect> {
            let inverse = transform.clone().invert().ok()?;
            let v = self.visible_rect();
            let v = graphene::Rect::new(v.x as f32, v.y as f32, v.w as f32, v.h as f32);
            let now = inverse.transform_bounds(&v);
            let t = slot.target();
            let end = graphene::Rect::new(v.x() - (t.x + slot.offset.0) as f32, v.y() - (t.y + slot.offset.1) as f32, v.width(), v.height());
            let margin = 32.0;
            let u = now.union(&end);
            Some(graphene::Rect::new(u.x() - margin, u.y() - margin, u.width() + 2.0 * margin, u.height() + 2.0 * margin))
        }

        /// Draw one child where it is now.
        fn snapshot_slot(&self, slot: &Slot, snapshot: &gtk::Snapshot) {
            if slot.placeholder {
                return;
            }
            let (fade_opacity, _) = fade(slot.current_shown);
            let opacity = fade_opacity * slot.current_opacity;
            let faded = opacity < 1.0;
            if faded {
                snapshot.push_opacity(opacity);
            }
            if slot.settled || !slot.clipped {
                self.draw_child(slot, snapshot);
            } else if let Some(t) = &slot.hit {
                // A transformed child is clipped in its own coordinates.
                let r = slot.current;
                let bounds = graphene::Rect::new(0.0, 0.0, r.w.max(0.0) as f32, r.h.max(0.0) as f32);
                snapshot.save();
                snapshot.transform(Some(t));
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, CLIP_RADIUS));
                if let Ok(inverse) = t.clone().invert() {
                    snapshot.save();
                    snapshot.transform(Some(&inverse));
                    self.draw_child(slot, snapshot);
                    snapshot.restore();
                }
                snapshot.pop();
                snapshot.restore();
            } else {
                let r = slot.current;
                let bounds = graphene::Rect::new(r.x as f32, r.y as f32, r.w.max(0.0) as f32, r.h.max(0.0) as f32);
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, CLIP_RADIUS));
                self.draw_child(slot, snapshot);
                snapshot.pop();
            }
            if faded {
                snapshot.pop();
            }
        }

        /// Run `f` with the children the layout sees (those that take space, in order).
        pub(super) fn with_children<R>(&self, f: impl FnOnce(&LayoutChildren) -> R) -> R {
            let items: Vec<AnimatedContainerItem> = self.slots.borrow().iter().filter(|s| s.item.is_laid_out()).map(|s| s.item.clone()).collect();
            let obj = self.obj();
            let children = LayoutChildren::new(&obj, &items);
            f(&children)
        }

        /// Lookahead: every child's final placement in a content box of `width` ×
        /// `height` (in child order; `None` for children that take no space), mirrored for
        /// right to left, each child's minimum width (0 for those without space), and the
        /// arrangement's key and snap direction.
        pub(super) fn arrange(&self, width: i32, height: i32) -> (Vec<Option<ChildPlacement>>, Vec<i32>, Arrangement) {
            let layout = self.layout.borrow().clone();
            let shown: Vec<usize> = {
                let slots = self.slots.borrow();
                (0..slots.len()).filter(|&n| slots[n].item.is_laid_out()).collect()
            };
            let n_slots = self.slots.borrow().len();
            let (mut arrangement, mins) = self.with_children(|children| {
                let arrangement = layout.allocate(children, width, height);
                let mins: Vec<i32> = (0..children.len()).map(|k| children.plain(k, gtk::Orientation::Horizontal).0).collect();
                (arrangement, mins)
            });
            let mirror = self.obj().direction() == gtk::TextDirection::Rtl && !layout.mirrors_itself();
            let mut placements = vec![None; n_slots];
            let mut min_widths = vec![0; n_slots];
            for (k, (&n, p)) in shown.iter().zip(&arrangement.placements).enumerate() {
                let mut p = *p;
                if mirror {
                    p.rect.x = width as f64 - p.rect.x - p.rect.w;
                    p.transform = p.transform.mirrored();
                    p.sticky = p.sticky.map(|s| s.mirrored(width as f64));
                }
                placements[n] = Some(p);
                min_widths[n] = mins[k];
            }
            arrangement.placements.clear();
            (placements, min_widths, arrangement)
        }

        /// Every child's final box at the current size (`None` for those without space);
        /// a sticky child where it sticks at the current scroll position.
        pub(super) fn final_rects(&self) -> Vec<Option<Rect>> {
            let obj = self.obj();
            let placements = self.arrange(obj.width(), obj.height()).0;
            let edges = if placements.iter().flatten().any(|p| p.sticky.is_some()) { self.sticky_edges() } else { None };
            placements
                .into_iter()
                .map(|p| {
                    p.map(|p| {
                        let (dx, dy) = sticky_offset(p.sticky.as_ref(), p.rect, edges);
                        Rect { x: p.rect.x + dx, y: p.rect.y + dy, ..p.rect }
                    })
                })
                .collect()
        }

        /// The scrolling view's edges in container coordinates, moved in by the
        /// container's padding: where sticky children's distances are measured from (left,
        /// top, right, bottom). `None` outside a scrolling view.
        pub(super) fn sticky_edges(&self) -> Option<[f64; 4]> {
            let obj = self.obj();
            let (view, _) = self.scrollable()?;
            let b = view.compute_bounds(&*obj)?;
            let own = obj.compute_bounds(&*obj)?;
            let (left, top) = (-own.x() as f64, -own.y() as f64);
            let right = (own.x() + own.width()) as f64 - obj.width() as f64;
            let bottom = (own.y() + own.height()) as f64 - obj.height() as f64;
            Some([b.x() as f64 + left, b.y() as f64 + top, (b.x() + b.width()) as f64 - right, (b.y() + b.height()) as f64 - bottom])
        }

        /// Where children that scroll show, along each axis (from x, to x, from y, to y):
        /// everything outside is covered by sticky children that cover (see
        /// `Sticky::cover`). Unbounded without such children.
        pub(super) fn cover_bounds(&self) -> [f64; 4] {
            let mut b = [f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY];
            for slot in self.slots.borrow().iter().filter(|s| s.placed && s.item.is_laid_out()) {
                let Some(margin) = slot.sticky.and_then(|s| s.cover) else { continue };
                let r = slot.current;
                // Only while it sticks: then nothing that scrolls shows between the view's
                // edge and it.
                let (offset, lo, hi, start, end) = match slot.sticky.map(|s| s.orientation) {
                    Some(gtk::Orientation::Horizontal) => (slot.offset.0, 0, 1, r.x, r.x + r.w),
                    _ => (slot.offset.1, 2, 3, r.y, r.y + r.h),
                };
                if offset > 0.0 {
                    b[lo] = b[lo].max(end + margin);
                } else if offset < 0.0 {
                    b[hi] = b[hi].min(start - margin);
                }
            }
            b
        }

        /// How much of the view sticky children that cover take at its edges along an axis
        /// (start, end) once they stick, whether they stick now or not.
        pub(super) fn sticky_covers(&self, horizontal: bool) -> (f64, f64) {
            let (Some(edges), Some((view, _))) = (self.sticky_edges(), self.scrollable()) else { return (0.0, 0.0) };
            let Some(b) = view.compute_bounds(&*self.obj()) else { return (0.0, 0.0) };
            let (pad_start, pad_end) = if horizontal {
                (edges[0] - b.x() as f64, (b.x() + b.width()) as f64 - edges[2])
            } else {
                (edges[1] - b.y() as f64, (b.y() + b.height()) as f64 - edges[3])
            };
            let (mut start, mut end) = (0.0_f64, 0.0_f64);
            for slot in self.slots.borrow().iter().filter(|s| s.placed && s.item.is_laid_out()) {
                let Some(sticky) = slot.sticky.filter(|s| (s.orientation == gtk::Orientation::Horizontal) == horizontal) else { continue };
                let Some(margin) = sticky.cover else { continue };
                let t = slot.target();
                let size = if horizontal { t.w } else { t.h };
                if let Some(inset) = sticky.start {
                    start = start.max(pad_start + inset + size + margin);
                }
                if let Some(inset) = sticky.end {
                    end = end.max(pad_end + inset + size + margin);
                }
            }
            (start, end)
        }

        /// Mark the children partly under a sticky child that covers (the pointer can't
        /// reach them; see `layout_and_place`), and let the others be reached again.
        fn update_covered(&self) {
            let b = self.cover_bounds();
            let unbounded = b.iter().all(|v| v.is_infinite());
            let v = self.visible_rect();
            // (Set with the slots let go: `can-target` is notified.)
            let mut targets = Vec::new();
            for slot in self.slots.borrow_mut().iter_mut() {
                let d = slot.drawn_bounds();
                let covered = !unbounded
                    && slot.placed
                    && slot.sticky.is_none()
                    && d.intersects(&v)
                    && (d.x < b[0] || d.x + d.w > b[1] || d.y < b[2] || d.y + d.h > b[3]);
                match (slot.covered, covered) {
                    (None, true) => {
                        slot.covered = Some(slot.item.can_target());
                        targets.push((slot.item.clone(), false));
                    }
                    (Some(before), false) => {
                        slot.covered = None;
                        targets.push((slot.item.clone(), before));
                    }
                    _ => {}
                }
            }
            for (item, on) in targets {
                item.set_can_target(on);
            }
        }

        /// Overlays fill the part of the view where children that scroll show, aligned
        /// there by their `halign` / `valign` and margins (as in `GtkOverlay`).
        fn place_overlays(&self) {
            let overlays = self.overlays.borrow().clone();
            if overlays.is_empty() {
                return;
            }
            let area = self.visible_area(true);
            for overlay in overlays {
                let (min_w, _, _, _) = overlay.measure(gtk::Orientation::Horizontal, -1);
                let w = (area.w.round() as i32).max(min_w);
                let (min_h, _, _, _) = overlay.measure(gtk::Orientation::Vertical, w);
                let h = (area.h.round() as i32).max(min_h);
                let at = gsk::Transform::new().translate(&graphene::Point::new(area.x.round() as f32, area.y.round() as f32));
                overlay.allocate(w, h, -1, Some(at));
            }
        }

        /// Watch the view's scrolling when sticky children, overlays or the layout's
        /// drawing depend on it.
        fn follow_scroll(&self, follow: ScrollFollow) {
            let adjustments: Vec<gtk::Adjustment> = match (follow, self.scrollable()) {
                (ScrollFollow::None, _) | (_, None) => Vec::new(),
                (_, Some((_, s))) => [s.hadjustment(), s.vadjustment()].into_iter().flatten().collect(),
            };
            let mut watch = self.scroll_watch.borrow_mut();
            watch.0 = follow;
            if watch.1.len() == adjustments.len() && watch.1.iter().zip(&adjustments).all(|((a, _), b)| a == b) {
                return;
            }
            for (adjustment, handlers) in watch.1.drain(..) {
                for h in handlers {
                    adjustment.disconnect(h);
                }
            }
            for adjustment in adjustments {
                let weak = self.obj().downgrade();
                let on_scroll = move || {
                    let Some(obj) = weak.upgrade() else { return };
                    match obj.imp().scroll_watch.borrow().0 {
                        ScrollFollow::Place => obj.queue_allocate(),
                        ScrollFollow::Draw => obj.queue_draw(),
                        ScrollFollow::None => {}
                    }
                };
                let f = on_scroll.clone();
                let value = adjustment.connect_value_changed(move |_| f());
                // The page size changes too (sticky to the end edge, overlays).
                let changed = adjustment.connect_changed(move |_| on_scroll());
                watch.1.push((adjustment, vec![value, changed]));
            }
        }

        /// How far the content goes on past the view in `orientation` (before, after).
        pub(crate) fn scrolled_out(&self, orientation: gtk::Orientation) -> (f64, f64) {
            let Some((_, s)) = self.scrollable() else { return (0.0, 0.0) };
            let adjustment = if orientation == gtk::Orientation::Horizontal { s.hadjustment() } else { s.vadjustment() };
            let Some(a) = adjustment else { return (0.0, 0.0) };
            let before = (a.value() - a.lower()).max(0.0);
            let after = (a.upper() - a.value() - a.page_size()).max(0.0);
            // Right to left, a horizontal view's value counts from the left all the same.
            (before, after)
        }

        /// The part of the container the view shows, minus what sticky children cover with
        /// `uncovered`.
        pub(crate) fn visible_area(&self, uncovered: bool) -> Rect {
            let v = self.visible_rect();
            if !uncovered {
                return v;
            }
            let b = self.cover_bounds();
            let (x0, x1) = (v.x.max(b[0]), (v.x + v.w).min(b[1]));
            let (y0, y1) = (v.y.max(b[2]), (v.y + v.h).min(b[3]));
            Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
        }

        /// Approach: retarget springs that got a new target, then place every child.
        fn layout_and_place(&self, width: i32, height: i32) {
            let p = self.curve();
            let fade_curve = p.for_fading();
            // The drop of a drag used the reorder spring; later changes don't.
            self.reorder_settle.set(false);
            let now = self.now();
            let size_mode = self.size_mode.get();
            let scale_fit = self.scale_fit.get();
            let move_as_picture = self.move_as_picture.get();
            let content_fade = self.content_fade.get();
            let scale_align = {
                let x = self.scale_xalign.get();
                (if self.obj().direction() == gtk::TextDirection::Rtl { 1.0 - x } else { x }, self.scale_yalign.get())
            };

            let (targets, min_widths, arrangement) = self.arrange(width, height);

            // A resize alone doesn't animate (as in stock containers): only one in a
            // direction the layout doesn't decide itself (the width for height-for-width).
            // Content changes, a new layout or a new arrangement animate even then.
            let mode = self.layout.borrow().request_mode();
            let last = self.last_size.replace(Some((width, height)));
            let external = match last {
                None => true,
                Some((w, h)) => match mode {
                    gtk::SizeRequestMode::HeightForWidth => w != width,
                    gtk::SizeRequestMode::WidthForHeight => h != height,
                    _ => w != width || h != height,
                },
            };
            let key_changed = self.arrangement_key.replace(Some(arrangement.key)).is_some_and(|k| k != arrangement.key);
            let swapped = self.layout_swapped.take();
            let content = self.content_dirty.take();
            let rearranged = last.is_some() && (key_changed || swapped);
            if rearranged {
                self.resize_animating.set(true);
            }
            // (A content change in the same pass as a width change animates too: a
            // scrollbar that shows up because of it narrows the container right away.)
            let changing = last.is_some() && (!external || rearranged || self.resize_animating.get() || content);
            let level = self.level();
            let animate = level == MotionLevel::Full && changing;
            let layout = self.layout.borrow().clone();
            let mirror = self.mirrored();
            // Reduced motion: nothing moves; what changes place crossfades from a picture of
            // where it was to the child where it is now, new children fade in. Only for a
            // change of the content (children, order, spans, the layout or its settings):
            // a re-layout caused by a resize alone (a grid that gets another column count)
            // switches at once, instead of crossfading every child on screen.
            let size_only = external && !content && !swapped;
            let crossfade = level == MotionLevel::Reduced && changing && !size_only && self.obj().is_mapped();
            let visible = if crossfade { self.visible_rect() } else { Rect::default() };
            let mut started = false;
            // Sticky children are placed by the scroll position.
            let any_sticky = targets.iter().flatten().any(|p| p.sticky.is_some()) || self.slots.borrow().iter().any(|s| s.sticky.is_some());
            let edges = if any_sticky { self.sticky_edges() } else { None };

            let mut any_moving = false;
            let obj = self.obj();
            let mapped = obj.is_mapped();
            let mut landed = false;
            // Dragged children that hid: their drag ends (after this pass).
            let mut hidden_dragged = Vec::new();
            let dragging: Vec<AnimatedContainerItem> =
                self.reorder_drag.borrow().as_ref().map(|d| std::iter::once(d.item.clone()).chain(d.run.iter().cloned()).collect()).unwrap_or_default();
            let mut slots = self.slots.borrow_mut();

            // A run follows its dragged child: each of the others is drawn at that child's
            // place plus a distance, which heads for the distance between their places
            // (they gather when the drag starts, and keep together as widths change).
            let mut following = false;
            let run = self.reorder_drag.borrow().as_ref().filter(|d| d.active && !d.run.is_empty()).map(|d| (d.item.clone(), d.run.clone()));
            if let Some((lead, run)) = run
                && let Some(l) = slots.iter().position(|s| s.item == lead)
                && let (Some(pin), Some(lt)) = (slots[l].pinned, targets[l].as_ref().map(|p| p.rect))
            {
                for n in 0..slots.len() {
                    if n == l || !run.contains(&slots[n].item) {
                        continue;
                    }
                    let Some(t) = targets[n].as_ref().map(|p| p.rect) else { continue };
                    let (dx, dy) = (t.x - lt.x, t.y - lt.y);
                    let slot = &mut slots[n];
                    let follow = slot.follow.get_or_insert_with(|| [Channel::at_rest(dx), Channel::at_rest(dy)]);
                    if level == MotionLevel::Full {
                        follow[0].retarget(p, now, dx);
                        follow[1].retarget(p, now, dy);
                    } else {
                        *follow = [Channel::at_rest(dx), Channel::at_rest(dy)];
                    }
                    following |= !follow.iter().all(|c| c.is_settled(now));
                    slot.pinned = Some((pin.0 + follow[0].value(now), pin.1 + follow[1].value(now)));
                    slot.lifted = true;
                }
            }

            drop(slots);

            // The slots are let go whenever a child is called (its measure, allocation or
            // a picture of its drawing): code of its own may ask the container about it
            // then (see `busy`). Nothing changes them meanwhile: changes wait for the pass.
            for (index, target) in targets.into_iter().enumerate() {
                let mut slots = self.slots.borrow_mut();
                let Some(slot) = slots.get_mut(index) else { break };
                let Some(mut placement) = target else {
                    // Hidden: takes no space. Hidden by the app since the last pass, a
                    // picture of it fades out where it was (the filter and the layout's
                    // hiding made theirs when they hid it). Shown again later, it grows in
                    // like a new child, or turns around from its picture.
                    if slot.placed && !slot.item.is_filtered_out() && !slot.item.is_hidden_by_layout() {
                        self.fade_out_hidden(slot);
                    }
                    if slot.placed && (dragging.contains(&slot.item) || slot.pinned.is_some()) {
                        hidden_dragged.push(slot.item.clone());
                    }
                    slot.placed = false;
                    continue;
                };
                // A dragged child sits where the pointer put it, not in its slot (and doesn't
                // stick). When it is let go, the next layout retargets it from there to its
                // slot.
                if let Some((px, py)) = slot.pinned {
                    slot.geo.x = Channel::at_rest(px);
                    slot.geo.y = Channel::at_rest(py);
                    placement.rect = Rect { x: px, y: py, ..placement.rect };
                    placement.sticky = None;
                }
                let t = placement.rect;
                if level == MotionLevel::Off {
                    // At once: no crossfade either.
                    slot.crossfade.take();
                }
                // A child is drawn at its animated place in the content plus how far sticking
                // moves its final place now. When that changes with the layout (it starts or
                // stops sticking, its final place moves), the motion shifts so that it stays
                // where it is drawn; scrolling alone moves it at once.
                let offset = sticky_offset(placement.sticky.as_ref(), t, edges);
                if slot.placed && (slot.sticky.is_some() || placement.sticky.is_some()) {
                    let before = sticky_offset(slot.sticky.as_ref(), slot.target(), edges);
                    let (dx, dy) = (before.0 - offset.0, before.1 - offset.1);
                    if dx != 0.0 || dy != 0.0 {
                        slot.geo.shift(dx, dy);
                    }
                }
                slot.sticky = placement.sticky;
                slot.offset = offset;
                slot.origin = (placement.transform.origin_x, placement.transform.origin_y);
                slot.z = placement.z;
                // Arriving from another container, resolved in the first pass that is
                // mapped (only then is its place in the window known): fly from where it
                // was, carrying its speed; crossfade at reduced motion; fade in where it
                // can't be seen where it was (another window, too long ago).
                let mut arrived = false;
                if slot.arrival.is_some() && mapped {
                    let departure = slot.arrival.take().expect("checked");
                    let from = departure.usable_for(obj.upcast_ref()).then(|| departure.rect_in(obj.upcast_ref())).flatten();
                    match (level, from) {
                        (MotionLevel::Off, _) => {}
                        (MotionLevel::Full, Some(from)) => {
                            // Hidden when it came in and shown in the same turn: the place
                            // it left stops drawing it only now.
                            self.take_source_picture(slot, &departure);
                            slot.placed = true;
                            slot.snap_to(&placement);
                            let start = Rect { x: from.x - offset.0, y: from.y - offset.1, ..from };
                            // (Its speed in this container's units: through the scale
                            // of the place it left and this one's.)
                            slot.geo = BoxChannels::moving(p, now, t, start, departure.velocity_in(obj.upcast_ref()));
                            if let Some(tf) = departure.tf_in(obj.upcast_ref()) {
                                slot.tf.arrive(p, now, &placement, &tf);
                            }
                            let (shown, speed) = departure.shown;
                            slot.shown = if shown < SHOWN { Channel::moving(fade_curve, now, SHOWN, shown, speed) } else { Channel::at_rest(SHOWN) };
                            slot.shrink = true;
                            // Shrinking: the larger size stays allocated (clip mode).
                            slot.alloc_w = from.w.max(t.w);
                            slot.alloc_h = from.h.max(t.h);
                            let seen = self.visible_rect();
                            slot.flying = Some(from.union(&seen));
                            arrived = true;
                            started = true;
                        }
                        (_, from) => {
                            // Reduced motion (or nowhere to fly from): fade in at the new
                            // place, and the picture taken where it was fades out.
                            slot.placed = true;
                            slot.snap_to(&placement);
                            slot.shown = Channel::at_rest(0.0);
                            slot.shown.retarget(fade_curve, now, SHOWN);
                            slot.shrink = false;
                            if let (Some(from), Some(picture)) = (from, departure.picture.clone()) {
                                self.ghosts.borrow_mut().push(Ghost::leaving(picture, from, fade_curve, now));
                            }
                            arrived = true;
                            started = true;
                        }
                    }
                    // It left in the middle of a content crossfade: that goes on here, from
                    // its old look and how far it was, into the child as it draws here.
                    let picture = slot.arrival_picture.take();
                    if arrived && let Some(look) = &departure.look {
                        let (value, speed) = look.progress;
                        let progress = Channel::moving(fade_curve, now, SHOWN, value * SHOWN, speed * SHOWN);
                        let fitted = slot.fit_look(look.old.size);
                        slot.crossfade.replace(Some(Crossfade { old: look.old.clone(), mode: look.mode, progress, fraction: value, fitted }));
                        slot.fades_begun.set(slot.fades_begun.get() + 1);
                    } else if arrived
                        && level == MotionLevel::Full
                        && let (Some(picture), Some(from)) = (picture, from)
                        && let mode = slot.item.content_fade_or(content_fade)
                        && mode != ContentFade::None
                    {
                        // From a list's row (another widget, which looks different): with
                        // `content-fade`, its look fades into the child's on the way.
                        let snapshot = gtk::Snapshot::new();
                        picture.snapshot(&snapshot, from.w, from.h);
                        if let Some(node) = snapshot.to_node() {
                            let old = Picture::of_drawing(&node, (from.w, from.h));
                            let progress = Channel::moving(fade_curve, now, SHOWN, 0.0, 0.0);
                            let fitted = slot.fit_look(old.size);
                            slot.crossfade.replace(Some(Crossfade { old, mode, progress, fraction: 0.0, fitted }));
                            slot.fades_begun.set(slot.fades_begun.get() + 1);
                        }
                    }
                }
                // Shown again while the picture it left when it hid still fades out: carry
                // on from there, with its speed.
                if !arrived
                    && !slot.placed
                    && level != MotionLevel::Off
                    && let Some(ghost) = self.take_ghost(&slot.widget)
                {
                    self.adopt_ghost(slot, ghost);
                    started = true;
                }
                // Reduced motion, a child that changes place: the picture it leaves where
                // it was (below), taken here.
                let leaves_picture = !arrived
                    && slot.placed
                    && !animate
                    && crossfade
                    && (slot.target() != t || slot.tf_differs(&placement))
                    && slot.pinned.is_none();
                let mut slots = match leaves_picture.then(|| self.fade_out_begin(slot)).flatten() {
                    Some(live) => {
                        drop(slots);
                        let image = live.picture();
                        let slots = self.slots.borrow_mut();
                        self.fade_out_picture(&slots[index], image, live.size, None);
                        slots
                    }
                    None => slots,
                };
                let slot = &mut slots[index];
                if arrived {
                } else if !slot.placed {
                    slot.placed = true;
                    slot.snap_to(&placement);
                    if animate {
                        // New child: from where the layout says new children start (by
                        // default its final spot with no height, so it grows down).
                        let flip = |r: Rect| if mirror { Rect { x: width as f64 - r.x - r.w, ..r } } else { r };
                        let from = flip(layout.enter_rect(flip(t)));
                        slot.geo = BoxChannels::starting(p, now, from, t);
                        started = true;
                    } else if crossfade && t.intersects(&visible) {
                        // Reduced motion: fade in where it is.
                        slot.shown = Channel::at_rest(0.0);
                        slot.shown.retarget(fade_curve, now, SHOWN);
                        slot.shrink = false;
                        started = true;
                    }
                } else if animate {
                    if slot.target() != t {
                        // Its size changes: its content crossfades from the look it has
                        // now (`content-fade`), drawn as it was in the last frame.
                        let was = slot.target();
                        // (Its first frame counts as a start already.)
                        let fade = slot.item.content_fade_or(content_fade);
                        if fade != ContentFade::None && slot.pinned.is_none() && ((was.w - t.w).abs() >= 0.5 || (was.h - t.h).abs() >= 0.5) {
                            self.begin_crossfade(slot, fade, now);
                        }
                        let before = slot.rect_at(now);
                        slot.geo.retarget(p, now, t);
                        // Shrinking: keep the larger size allocated and let the clip shrink.
                        slot.alloc_w = before.w.max(t.w);
                        slot.alloc_h = before.h.max(t.h);
                        started = true;
                    }
                    started |= slot.retarget_tf(p, now, &placement);
                } else if crossfade {
                    if slot.target() != t || slot.tf_differs(&placement) {
                        // A dragged child follows the pointer (direct manipulation, not
                        // motion); anything else leaves a fading picture where it was and
                        // fades in at its new place. A fade-in still running from an
                        // earlier change starts over from nothing there: nothing was shown
                        // at the new place.
                        if slot.pinned.is_none() {
                            // (Its picture: taken above.)
                            if t.intersects(&visible) {
                                slot.shown = Channel::at_rest(0.0);
                                slot.shown.retarget(fade_curve, now, SHOWN);
                                slot.shrink = false;
                                started = true;
                            } else {
                                slot.shown = Channel::at_rest(SHOWN);
                            }
                        }
                        slot.snap_to(&placement);
                    }
                } else {
                    slot.snap_to(&placement);
                    slot.shown = Channel::at_rest(SHOWN);
                }

                // A crossfade that has ended goes; one still running keeps the child
                // moving (also once it is in place).
                let fading = {
                    let mut cf = slot.crossfade.borrow_mut();
                    if cf.as_ref().is_some_and(|c| c.progress.is_settled(now)) {
                        cf.take();
                    }
                    cf.is_some()
                };
                let settled = !fading && slot.springs_mut().all(|s| s.is_settled(now));
                slot.settled = settled;
                if settled {
                    slot.live_until_settled.set(false);
                }
                if settled && slot.pinned.is_none() && slot.lifted {
                    // Back in place after a drag: drawn by the container again.
                    slot.lifted = false;
                    landed = true;
                }
                if settled && slot.flying.take().is_some() {
                    landed = true;
                }
                if slot.settled {
                    slot.springs_mut().for_each(|s| s.snap());
                    slot.alloc_w = t.w;
                    slot.alloc_h = t.h;
                } else {
                    any_moving = true;
                }
                let mut cur = slot.rect_at(now);
                cur.x += slot.offset.0;
                cur.y += slot.offset.1;
                slot.current = cur;
                slot.current_shown = slot.shown.value(now);
                let (layout_tf, layout_opacity) = slot.tf.at(now, slot.origin);
                slot.current_tf = layout_tf;
                slot.current_opacity = layout_opacity;

                let mode = slot.item.size_mode_or(size_mode);
                let content = slot.item.content_fade_or(content_fade);
                let (aw, ah) = match mode {
                    _ if slot.settled => (slot.alloc_w, slot.alloc_h),
                    // Crossfading content: laid out at its final size from the start, also
                    // while it shrinks (the old look fades out over it).
                    SizeMode::Clip if content != ContentFade::None => (t.w, t.h),
                    SizeMode::Clip => (slot.alloc_w, slot.alloc_h),
                    // Laid out once at its final size; the box is drawn by scaling.
                    SizeMode::Scale => (t.w, t.h),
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
                let item = slot.item.clone();
                drop(slots);
                let min_h = item.measure(gtk::Orientation::Vertical, aw as i32).0 as f64;
                let mut slots = self.slots.borrow_mut();
                let slot = &mut slots[index];
                let ah = ah.max(min_h).ceil();
                // Scaled into the box drawn now: what sticks out is clipped to it.
                let scaled = (mode == SizeMode::Scale && !slot.settled).then(|| {
                    let fit = slot.item.scale_fit_or(scale_fit);
                    fit.place((aw, ah), (cur.w, cur.h), scale_align)
                });
                // Allocations are whole pixels; less than one pixel over is not worth a clip.
                slot.clipped = match scaled {
                    Some(fitted) => fitted.overflows((aw, ah), (cur.w, cur.h)),
                    None => aw - cur.w >= 1.0 || ah - cur.h >= 1.0,
                };
                slot.look_fit = (mode != SizeMode::Clip).then(|| (slot.item.scale_fit_or(scale_fit), scale_align));
                slot.content_fitted = scaled.unwrap_or(UNFITTED);
                slot.clipped |= Self::step_crossfade(slot, now);
                slot.picture_mode = !slot.settled
                    && matches!(mode, SizeMode::Scale | SizeMode::Clip)
                    && slot.item.move_as_picture_or(move_as_picture)
                    && !slot.live_until_settled.get();
                if !slot.picture_mode || slot.picture.borrow().as_ref().is_some_and(|p| p.size != (aw, ah)) {
                    slot.picture.take();
                }
                if slot.settled {
                    slot.raster.take();
                }
                if scaled.is_none() {
                    slot.scaled_cache.borrow_mut().clear();
                }
                slot.size_steady = slot.settled || mode == SizeMode::Clip || slot.geo.size_settled(now);
                slot.follows_size = match mode {
                    SizeMode::ReflowAll => (true, true),
                    SizeMode::ReflowWidth => (true, false),
                    _ => (false, false),
                };
                slot.scaled = scaled.map(|_| Scaled { fit: slot.item.scale_fit_or(scale_fit), align: scale_align, size: (aw, ah) });
                let (_, scale) = fade(slot.current_shown);
                let grow = (slot.shrink && scale < 1.0).then_some(scale);
                let (transform, box_transform, plain) = item_transform(cur, &layout_tf, grow, scaled);
                slot.hit = (!plain).then(|| box_transform.clone());
                slot.box_transform = Some(box_transform);
                slot.alloc_transform = Some(transform.clone());
                drop(slots);
                item.allocate(aw as i32, ah as i32, -1, Some(transform));
                let mut slots = self.slots.borrow_mut();
                let slot = &mut slots[index];
                // The app asked for a crossfade (`crossfade_content`), maybe from the
                // child's own allocation just now: from the look drawn in the last frame.
                if slot.item.request_content_fade(false) && level != MotionLevel::Off {
                    let content = if content == ContentFade::None { ContentFade::In } else { content };
                    if self.begin_crossfade(slot, content, now) {
                        slot.clipped |= Self::step_crossfade(slot, now);
                        slot.settled = false;
                        any_moving = true;
                        started = true;
                    }
                }
            }

            // A drop's stand-in isn't there for screen readers: it doesn't count in the
            // positions (the child that replaces it gets its own).
            let slots = self.slots.borrow();
            let laid_out: Vec<AnimatedContainerItem> =
                slots.iter().filter(|s| s.placed && !s.placeholder).map(|s| s.item.clone()).collect();
            if landed {
                // Drawn in place again, from the next frame on.
                obj.queue_draw();
            }
            let any_sticky = slots.iter().any(|s| s.placed && s.sticky.is_some());
            drop(slots);
            if !hidden_dragged.is_empty() {
                // Not during allocation: it lays out again.
                glib::idle_add_local_full(
                    glib::Priority::HIGH_IDLE,
                    glib::clone!(#[weak(rename_to = obj)] self.obj(), #[upgrade_or] glib::ControlFlow::Break, move || {
                        for item in hidden_dragged.iter().filter(|i| !i.is_laid_out()) {
                            let imp = obj.imp();
                            // One of a run hidden by the layout (a tab strip's group collapsed
                            // while its header is dragged) stays in the run, moved with it and
                            // not drawn; the dragged child itself, or one the app hid, leaves.
                            let lead = imp.reorder_drag.borrow().as_ref().is_some_and(|d| &d.item == item);
                            if lead || !item.is_hidden_by_layout() || item.is_filtered_out() {
                                imp.leave_drag(item);
                            }
                            // Still a child: back in its slot when it shows again.
                            imp.unpin_run_member(item);
                            if let Some(slot) = imp.slots.borrow_mut().iter_mut().find(|s| &s.item == item) {
                                slot.lifted = false;
                            }
                        }
                        glib::ControlFlow::Break
                    }),
                );
            }
            // Children partly under a sticky child that covers can't be reached by the
            // pointer there: GTK picks children in child order, not drawing order, so it would
            // find them before the sticky child on top. Clicks on what shows of them reach
            // the container (which knows what is drawn where), like libadwaita's tabs that
            // are not fully visible.
            self.update_covered();
            self.place_overlays();
            self.follow_scroll(if any_sticky || !self.overlays.borrow().is_empty() {
                ScrollFollow::Place
            } else if arrangement.follows_scroll {
                ScrollFollow::Draw
            } else {
                ScrollFollow::None
            });

            // Position in the set, for screen readers, when the order or visibility changed
            // (only for layouts with list semantics).
            if *self.a11y_items.borrow() != laid_out {
                // The layout says which children count and how (a group header among
                // tabs doesn't: "tab 4 of 12").
                let positions = if self.features.get().contains(LayoutFeatures::LIST_SEMANTICS) {
                    layout.accessible_positions(&laid_out)
                } else {
                    vec![None; laid_out.len()]
                };
                for (item, &position) in laid_out.iter().zip(&positions) {
                    match position {
                        Some((pos, size)) => item.update_relation(&[
                            gtk::accessible::Relation::PosInSet(pos),
                            gtk::accessible::Relation::SetSize(size),
                        ]),
                        None => {
                            item.reset_relation(gtk::AccessibleRelation::PosInSet);
                            item.reset_relation(gtk::AccessibleRelation::SetSize);
                        }
                    }
                }
                self.a11y_items.replace(laid_out);
                self.a11y_positions.replace(positions);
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

            if started {
                // The frame that first shows these changes may be slow: it must not count.
                self.clock.borrow_mut().started();
            }
            // (A resize alone doesn't cut the fading of removed children short.)
            if level == MotionLevel::Off {
                self.ghosts.borrow_mut().clear();
            }
            any_moving |= following;
            self.only_ghosts.set(!any_moving);
            any_moving |= self.step_ghosts(now);

            self.moving.set(any_moving);
            if any_moving {
                self.ensure_tick_in_frame();
            } else {
                self.resize_animating.set(false);
            }

            // Snap scrolling, if the arrangement asks for it.
            match arrangement.snap {
                Some(axis) => {
                    let rtl = self.obj().direction() == gtk::TextDirection::Rtl;
                    let slots = self.slots.borrow();
                    let edges = slots
                        .iter()
                        .filter(|s| s.placed)
                        .map(|s| {
                            let t = s.target();
                            match (axis, rtl) {
                                (gtk::Orientation::Horizontal, false) => t.x,
                                (gtk::Orientation::Horizontal, true) => t.x + t.w,
                                _ => t.y,
                            }
                        })
                        .collect();
                    drop(slots);
                    self.set_snap(Some(axis), edges);
                }
                None => self.set_snap(None, Vec::new()),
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

        /// Measure again when the scrolling view's visible size changes (the layout sizes
        /// by it).
        pub(super) fn watch_extent(&self) {
            let Some((_, scrollable)) = self.scrollable() else { return };
            let adjustments: Vec<gtk::Adjustment> = [scrollable.hadjustment(), scrollable.vadjustment()].into_iter().flatten().collect();
            let mut watch = self.extent_watch.borrow_mut();
            if watch.len() == adjustments.len() && watch.iter().zip(&adjustments).all(|((a, _), b)| a == b) {
                return;
            }
            for (adjustment, handler) in watch.drain(..) {
                adjustment.disconnect(handler);
            }
            for adjustment in adjustments {
                let handler = adjustment.connect_page_size_notify(glib::clone!(#[weak(rename_to = obj)] self.obj(), move |_| {
                    if obj.imp().measure_extent.get() != [None, None] {
                        obj.queue_resize();
                    }
                }));
                watch.push((adjustment, handler));
            }
        }

        /// A layout that sized by the scrolling view measured with what the view showed
        /// then; if the view has changed since, measure again (GTK keeps measurements
        /// until a resize is queued).
        fn check_measure_extent(&self) {
            let seen = self.measure_extent.get();
            if seen == [None, None] {
                return;
            }
            let obj = self.obj();
            let now = [gtk::Orientation::Horizontal, gtk::Orientation::Vertical].map(|o| {
                let was = self.measuring.replace(false);
                let v = obj.scroll_extent(o);
                self.measuring.set(was);
                v
            });
            let stale = seen.iter().zip(&now).any(|(a, b)| a.is_some() && a != b);
            if stale {
                self.measure_extent.set([None, None]);
                // Not from inside the allocation.
                glib::idle_add_local_once(glib::clone!(#[weak] obj, move || obj.queue_resize()));
            }
        }

        /// Snap scrolling along `axis` to the children's start `edges` (or none).
        pub(super) fn set_snap(&self, axis: Option<gtk::Orientation>, edges: Vec<f64>) {
            let adjustment = axis.and_then(|axis| {
                let (_, scrollable) = self.scrollable()?;
                if axis == gtk::Orientation::Horizontal { scrollable.hadjustment() } else { scrollable.vadjustment() }
            });
            let mut snap = self.snap.borrow_mut();
            snap.axis = axis;
            snap.edges = edges;
            let same = match (&snap.watched, &adjustment) {
                (Some((a, _)), Some(b)) => a == b,
                (None, None) => true,
                _ => false,
            };
            if same {
                return;
            }
            if let Some((old, handler)) = snap.watched.take() {
                old.disconnect(handler);
            }
            if let Some((widget, controller)) = snap.held.take()
                && let Some(widget) = widget.upgrade()
            {
                widget.remove_controller(&controller);
            }
            snap.pressed = 0;
            if let Some(id) = snap.timeout.take() {
                id.remove();
            }
            if let Some((_, tick)) = snap.anim.take() {
                tick.remove();
            }
            if let Some(adjustment) = adjustment {
                let handler = adjustment.connect_value_changed(glib::clone!(#[weak(rename_to = obj)] self.obj(), move |a| {
                    obj.imp().snap_value_changed(a);
                }));
                snap.watched = Some((adjustment, handler));
                // Presses anywhere on the scrolled window, seen before its children (the
                // scrollbars) and never claimed, so nothing else changes.
                if let Some((view, _)) = self.scrollable() {
                    let mut target = view.clone();
                    let mut ancestor = view.parent();
                    while let Some(widget) = ancestor {
                        if widget.is::<gtk::ScrolledWindow>() {
                            target = widget;
                            break;
                        }
                        ancestor = widget.parent();
                    }
                    let legacy = gtk::EventControllerLegacy::new();
                    legacy.set_propagation_phase(gtk::PropagationPhase::Capture);
                    legacy.connect_event(glib::clone!(
                        #[weak(rename_to = obj)]
                        self.obj(),
                        #[upgrade_or]
                        glib::Propagation::Proceed,
                        move |_, event| {
                            obj.imp().snap_press(event);
                            glib::Propagation::Proceed
                        }
                    ));
                    target.add_controller(legacy.clone());
                    snap.held = Some((target.downgrade(), legacy.upcast()));
                }
            }
        }

        /// A button or finger went down or up on the scrolled window. (A release that
        /// never comes, because a grab took the pointer, isn't waited for: a grab broken,
        /// or the pointer moving with no button down, ends the hold.)
        fn snap_press(&self, event: &gdk::Event) {
            let mut snap = self.snap.borrow_mut();
            let buttons = gdk::ModifierType::BUTTON1_MASK
                | gdk::ModifierType::BUTTON2_MASK
                | gdk::ModifierType::BUTTON3_MASK
                | gdk::ModifierType::BUTTON4_MASK
                | gdk::ModifierType::BUTTON5_MASK;
            match event.event_type() {
                gdk::EventType::GrabBroken if snap.pressed > 0 => {
                    snap.pressed = 0;
                    self.schedule_snap(&mut snap);
                }
                gdk::EventType::MotionNotify if snap.pressed > 0 && !event.modifier_state().intersects(buttons) => {
                    snap.pressed = 0;
                    self.schedule_snap(&mut snap);
                }
                gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => {
                    snap.pressed += 1;
                    // The user takes hold: stop settling, and don't start while held.
                    if let Some((_, tick)) = snap.anim.take() {
                        tick.remove();
                    }
                    snap.setting = None;
                    if let Some(id) = snap.timeout.take() {
                        id.remove();
                    }
                }
                gdk::EventType::ButtonRelease | gdk::EventType::TouchEnd | gdk::EventType::TouchCancel if snap.pressed > 0 => {
                    snap.pressed -= 1;
                    if snap.pressed == 0 {
                        self.schedule_snap(&mut snap);
                    }
                }
                _ => {}
            }
        }

        /// Stop waiting to snap and settling (the view goes out of sight): no press is
        /// held any more either.
        fn stop_snapping(&self) {
            let mut snap = self.snap.borrow_mut();
            snap.pressed = 0;
            snap.setting = None;
            if let Some(id) = snap.timeout.take() {
                id.remove();
            }
            if let Some((_, tick)) = snap.anim.take() {
                tick.remove();
            }
        }

        /// Snap once the view has stood still for a moment.
        fn schedule_snap(&self, snap: &mut SnapState) {
            if let Some(id) = snap.timeout.take() {
                id.remove();
            }
            let id = glib::timeout_add_local_once(
                std::time::Duration::from_millis(SNAP_DELAY_MS),
                glib::clone!(#[weak(rename_to = obj)] self.obj(), move || {
                    obj.imp().snap.borrow_mut().timeout = None;
                    obj.imp().snap_now();
                }),
            );
            snap.timeout = Some(id);
        }

        /// The view scrolled: unless it was the snap animation, wait for scrolling to stop
        /// (kinetic scrolling keeps changing the value), then settle on a child.
        fn snap_value_changed(&self, adjustment: &gtk::Adjustment) {
            let mut snap = self.snap.borrow_mut();
            if snap.setting.is_some_and(|v| (v - adjustment.value()).abs() < 0.5) {
                return;
            }
            // The user scrolls: stop settling, and wait again.
            if let Some((_, tick)) = snap.anim.take() {
                tick.remove();
            }
            snap.setting = None;
            if let Some(id) = snap.timeout.take() {
                id.remove();
            }
            // Held (a scrollbar, a finger): wait for the release.
            if snap.pressed == 0 {
                self.schedule_snap(&mut snap);
            }
        }

        /// The scroll value that puts the nearest child's start edge on the view's start
        /// edge (end edges in right to left), if it isn't there already.
        pub(super) fn snap_target(&self) -> Option<f64> {
            let snap = self.snap.borrow();
            let (axis, (adjustment, _)) = (snap.axis?, snap.watched.as_ref()?);
            let (view, _) = self.scrollable()?;
            let obj = self.obj();
            let horizontal = axis == gtk::Orientation::Horizontal;
            let rtl = horizontal && obj.direction() == gtk::TextDirection::Rtl;
            let value = adjustment.value();
            let page = adjustment.page_size();
            let best = snap
                .edges
                .iter()
                .filter_map(|&e| {
                    let point = if horizontal { graphene::Point::new(e as f32, 0.0) } else { graphene::Point::new(0.0, e as f32) };
                    let p = obj.compute_point(&view, &point)?;
                    let at = if horizontal { p.x() } else { p.y() } as f64;
                    // Where the view's start (or end) edge is in the view: 0 (or the page).
                    let delta = if rtl { at - page } else { at };
                    Some(value + delta)
                })
                .map(|v| v.clamp(adjustment.lower(), adjustment.upper() - page))
                .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))?;
            ((best - value).abs() >= 0.5).then_some(best)
        }

        /// Settle on the nearest child with a spring (no overshoot), or at once without
        /// animations.
        fn snap_now(&self) {
            let Some(target) = self.snap_target() else { return };
            let Some(adjustment) = self.snap.borrow().watched.as_ref().map(|(a, _)| a.clone()) else { return };
            if !self.animations_enabled() {
                self.snap.borrow_mut().setting = Some(target);
                adjustment.set_value(target);
                return;
            }
            let (_, mass, stiffness) = self.params().parts();
            let mut spring = Spring::at_rest(adjustment.value());
            spring.retarget(SpringParams::new(1.0, mass, stiffness), 0.0, target);
            // On frame time, as every animation of the container (a slow first frame
            // doesn't skip the start).
            let clock = RefCell::new(AnimationClock::new());
            clock.borrow_mut().started();
            let tick = self.obj().add_tick_callback(move |obj, frame_clock| {
                let imp = obj.imp();
                let t = {
                    let mut clock = clock.borrow_mut();
                    clock.set_time_scale(imp.time_scale.get());
                    clock.tick(frame_clock)
                };
                let Some(adjustment) = imp.snap.borrow().watched.as_ref().map(|(a, _)| a.clone()) else {
                    imp.snap.borrow_mut().anim = None;
                    return glib::ControlFlow::Break;
                };
                let done = spring.is_settled(t);
                // (What the adjustment will hold: one that got shorter on the way doesn't
                // look like the user scrolling.)
                let value = if done { spring.target() } else { spring.value(t) };
                let value = value.clamp(adjustment.lower(), (adjustment.upper() - adjustment.page_size()).max(adjustment.lower()));
                imp.snap.borrow_mut().setting = Some(value);
                adjustment.set_value(value);
                if done {
                    let mut snap = imp.snap.borrow_mut();
                    snap.anim = None;
                    snap.setting = None;
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
            if let Some((_, old)) = self.snap.borrow_mut().anim.replace((spring, tick)) {
                old.remove();
            }
        }

        fn ensure_tick(&self) {
            if self.tick.borrow().is_some() {
                return;
            }
            self.clock.borrow_mut().stopped();
            let id = self.obj().add_tick_callback(|layout, clock| layout.imp().on_tick(clock));
            self.tick.replace(Some(id));
        }

        /// `ensure_tick` from a layout pass: this frame is the first to show the change,
        /// so time starts at its frame time (the next frame is one frame further, not a
        /// repeat of this one).
        fn ensure_tick_in_frame(&self) {
            let fresh = self.tick.borrow().is_none();
            self.ensure_tick();
            if let (true, Some(frame_clock)) = (fresh, self.obj().frame_clock()) {
                self.clock.borrow_mut().tick(&frame_clock);
            }
        }

        fn on_tick(&self, clock: &gdk::FrameClock) -> glib::ControlFlow {
            if !self.moving.get() {
                self.tick.take();
                self.clock.borrow_mut().stopped();
                return glib::ControlFlow::Break;
            }
            let now = self.clock.borrow_mut().tick(clock);

            // Ghosts are drawn by the container itself, so they need a redraw; done
            // ones go.
            let mut ghosts = self.ghosts.borrow_mut();
            ghosts.retain(|g| !g.settled(now));
            let any_ghosts = !ghosts.is_empty();
            drop(ghosts);
            if any_ghosts {
                self.obj().queue_draw();
            }
            // Only removed children's pictures fade: they are drawn where they are, the
            // children stay where the last layout put them.
            if self.only_ghosts.get() && self.rubberband.borrow().is_none() && self.reorder_drag.borrow().is_none() && self.level() != MotionLevel::Off {
                if !self.step_ghosts(now) {
                    self.moving.set(false);
                    self.resize_animating.set(false);
                }
                // (Also when the last one is done: it isn't drawn any more.)
                self.obj().queue_draw();
                return glib::ControlFlow::Continue;
            }
            // Children moving under a rubber band change what it touches.
            self.update_rubberband_touched();
            // Only our own children move; our size is already final.
            self.obj().queue_allocate();
            glib::ControlFlow::Continue
        }

        /// Move the fading pictures of removed children to where they are at `now`;
        /// whether there are any.
        fn step_ghosts(&self, now: f64) -> bool {
            let mut ghosts = self.ghosts.borrow_mut();
            for ghost in ghosts.iter_mut() {
                ghost.current = Rect { x: ghost.x.value(now) + ghost.offset.0, y: ghost.y.value(now) + ghost.offset.1, w: ghost.w, h: ghost.h };
                ghost.current_shown = ghost.shown.value(now);
                ghost.current_clip = ghost.clip_at(now);
                if let Some(looks) = ghost.looks.as_mut() {
                    looks.fraction = (looks.progress.value(now) / SHOWN).clamp(0.0, 1.0);
                }
            }
            !ghosts.is_empty()
        }

        /// The layout's answer to a keyboard step from child `from` (an index among all
        /// children), on the children's final places; `skip` leaves children out as
        /// targets (the cursor skips insensitive ones).
        pub(super) fn navigate(&self, from: usize, step: Navigation, count: u32, skip: &dyn Fn(&AnimatedContainerItem) -> bool) -> Option<usize> {
            let obj = self.obj();
            let layout = self.layout.borrow().clone();
            let all = self.final_rects();
            let items = self.items();
            // The layout sees only the children that take space.
            let shown: Vec<usize> = (0..all.len()).filter(|&n| all[n].is_some()).collect();
            let rects: Vec<Option<Rect>> = shown.iter().map(|&n| all[n].filter(|_| n == from || !skip(&items[n]))).collect();
            let orientation = layout.orientation();
            let page = self
                .scrollable()
                .and_then(|(_, s)| if orientation == gtk::Orientation::Horizontal { s.hadjustment() } else { s.vadjustment() })
                .map_or(100.0, |a| a.page_increment());
            let cx = NavigationContext { rects: &rects, rtl: obj.direction() == gtk::TextDirection::Rtl, page, orientation };
            let mut at = shown.iter().position(|&n| n == from)?;
            for _ in 0..count.max(1) {
                at = layout.navigate(&cx, at, step)?;
            }
            Some(shown[at]).filter(|&to| to != from)
        }

        fn keyboard_move(&self, direction: Navigation) {
            let obj = self.obj();
            if !self.features.get().contains(LayoutFeatures::REORDER) {
                return;
            }
            let Some(item) = obj.focus_child().and_downcast::<AnimatedContainerItem>() else { return };
            if !self.reorder_step(&item, direction) {
                obj.error_bell();
            }
        }

        /// Move `item` one keyboard step (where the layout's `reorder_target` says), through
        /// `reorder`; announced and scrolled to once it lands. False if it can't move.
        pub(super) fn reorder_step(&self, item: &AnimatedContainerItem, direction: Navigation) -> bool {
            let hook = self.step_hook.borrow().clone();
            if let Some(done) = hook.and_then(|hook| hook(item, direction)) {
                return done;
            }
            let obj = self.obj();
            let Some(from) = self.index_of(item.upcast_ref()) else { return false };
            let navigated = self.navigate(from, direction, 1, &|_| false);
            let parts = self.reorder_parts();
            let kind = ReorderKind::Step { step: direction, navigated };
            let target = self.ask_reorder(&parts, from, kind, |layout, cx| layout.reorder_target(cx));
            let Some(to) = target.filter(|&to| to != from) else { return false };
            // Children the layout moves with it go as one run, gathered.
            let run: Vec<AnimatedContainerItem> = self.ask_reorder(&parts, from, kind, |layout, cx| layout.drag_companions(cx)).into_iter().map(|n| parts.0[n].clone()).collect();
            if !run.is_empty() {
                let order = crate::runs::run_moved_to(&parts.0, &run, to);
                if order == parts.0 {
                    return false;
                }
                self.pending_move.replace(Some((item.clone(), from)));
                if !self.apply_order(&order, &run) {
                    self.pending_move.take();
                    return false;
                }
                return true;
            }
            // Announced and scrolled to once the move has landed (checked after the
            // next allocation): the container or a handler may do it right away, an app
            // through its model later (relm4 handles the message after this returns),
            // and by moving other children around it (`set_order`).
            self.pending_move.replace(Some((item.clone(), from)));
            if !obj.emit_by_name::<bool>("reorder", &[item, &(to as u32)]) {
                // Nobody could move it (a sort function decides the order, or a model the
                // container can't change and no handler did).
                self.pending_move.take();
                return false;
            }
            true
        }

        fn announce_position(&self, item: &AnimatedContainerItem) {
            let shown: Vec<AnimatedContainerItem> =
                self.slots.borrow().iter().filter(|s| s.item.is_laid_out() && !s.placeholder).map(|s| s.item.clone()).collect();
            let Some(k) = shown.iter().position(|i| i == item) else { return };
            // In the layout's numbers (a group header among tabs doesn't count).
            let layout = self.layout.borrow().clone();
            let position = if self.features.get().contains(LayoutFeatures::LIST_SEMANTICS) {
                layout.accessible_positions(&shown)[k]
            } else {
                crate::layout_manager::default_accessible_positions(&shown)[k]
            };
            if let Some((pos, size)) = position {
                self.obj().announce(&format!("Moved to position {pos} of {size}"), gtk::AccessibleAnnouncementPriority::Medium);
            }
        }

        /// After focus changes settle (GtkViewport scrolls to the focus widget where it
        /// is drawn now), scroll to where the item ends up.
        fn scroll_to_item_later(&self, item: &AnimatedContainerItem) {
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
        pub(super) fn scroll_to_item(&self, item: &AnimatedContainerItem) {
            let obj = self.obj();
            let Some(index) = self.index_of(item.upcast_ref()) else { return };
            let Some(rect) = self.final_rects()[index] else { return };
            let layout = self.layout.borrow().clone();
            let (margin_x, margin_y) = layout.scroll_margins();
            // A layout that scrolls smoothly asks for `scroll-to-focus` off (so GTK doesn't
            // jump first) and scrolls anyway.
            let animated = layout.scroll_animated();
            let mut ancestor = obj.parent();
            while let Some(widget) = ancestor {
                if let Some(scrollable) = widget.dynamic_cast_ref::<gtk::Scrollable>() {
                    if !animated && widget.downcast_ref::<gtk::Viewport>().is_some_and(|v| !v.is_scroll_to_focus()) {
                        return;
                    }
                    let Some(p) = obj.compute_point(&widget, &graphene::Point::new(rect.x as f32, rect.y as f32)) else {
                        return;
                    };
                    // A child that scrolls has to come out from under sticky children that
                    // cover (as they will be once they stick).
                    let sticky = self.slots.borrow()[index].sticky.is_some();
                    let covers = |horizontal: bool| if sticky { (0.0, 0.0) } else { self.sticky_covers(horizontal) };
                    let ((top, bottom), (left, right)) = (covers(false), covers(true));
                    for (adjustment, start, size, spacing) in [
                        (scrollable.vadjustment(), p.y() as f64 - top, rect.h + top + bottom, margin_y),
                        (scrollable.hadjustment(), p.x() as f64 - left, rect.w + left + right, margin_x),
                    ] {
                        let Some(adjustment) = adjustment else { continue };
                        // With the spacing around it, so it doesn't sit flush on the edge.
                        let margin = spacing.min((adjustment.page_size() - size) / 2.0).max(0.0);
                        if size <= adjustment.page_size() {
                            let start = start + adjustment.value() - margin;
                            if animated {
                                self.scroll_smoothly(&adjustment, start, start + size + 2.0 * margin);
                            } else {
                                adjustment.clamp_page(start, start + size + 2.0 * margin);
                            }
                        }
                    }
                    return;
                }
                ancestor = widget.parent();
            }
        }
    }

    /// Scrolling smoothly (a layout's `scroll_animated`).
    impl AnimatedContainer {
        /// Scroll `adjustment` so that `start..end` is in view, as `clamp_page` does, on the
        /// container's curve at full motion (at once otherwise). A running scroll animation
        /// of the same adjustment is retargeted, keeping its speed.
        pub(super) fn scroll_smoothly(&self, adjustment: &gtk::Adjustment, start: f64, end: f64) {
            let (value, page) = (adjustment.value(), adjustment.page_size());
            // Where a running animation is heading counts as where the view is.
            let heading = self.scroll_anim.borrow().as_ref().filter(|a| &a.adjustment == adjustment).map(ScrollAnimation::heading);
            let base = heading.unwrap_or(value);
            let target = if start < base {
                start
            } else if end > base + page {
                end - page
            } else {
                base
            };
            let target = target.clamp(adjustment.lower(), (adjustment.upper() - page).max(adjustment.lower()));
            self.animate_scroll(adjustment, target);
        }

        /// Animate `adjustment` to `target` (at once below full motion).
        pub(crate) fn animate_scroll(&self, adjustment: &gtk::Adjustment, target: f64) {
            if !self.animations_enabled() || !self.obj().is_mapped() {
                self.stop_scroll_animation();
                adjustment.set_value(target);
                return;
            }
            // The layout's scrolling curve, or the container's without overshoot (a view
            // scrolled past its target and back looks wrong).
            let curve = self.layout_curves().map_or_else(|| self.curve().for_fading(), |m| m.scroll);
            let mut anim = self.scroll_anim.borrow_mut();
            match anim.as_mut().filter(|a| &a.adjustment == adjustment) {
                Some(a) => {
                    let target = a.counted(target);
                    a.value.retarget(curve, a.clock.now(), target);
                    a.clock.started();
                }
                None => {
                    let from_end = self.counts_from_end(adjustment);
                    let start = counted(adjustment, from_end, adjustment.value());
                    let mut value = Channel::at_rest(start);
                    value.retarget(curve, 0.0, counted(adjustment, from_end, target));
                    if let Some(old) = anim.take() {
                        old.tick.remove();
                    }
                    // Time starts with the first frame that shows the scroll (frame pacing).
                    let mut clock = AnimationClock::new();
                    clock.set_time_scale(self.time_scale.get());
                    clock.started();
                    let tick = self.obj().add_tick_callback(|obj, frame_clock| obj.imp().scroll_tick(frame_clock));
                    *anim = Some(ScrollAnimation { adjustment: adjustment.clone(), value, clock, set: start, tick, from_end });
                }
            }
        }

        fn scroll_tick(&self, frame_clock: &gdk::FrameClock) -> glib::ControlFlow {
            let mut guard = self.scroll_anim.borrow_mut();
            let Some(anim) = guard.as_mut() else { return glib::ControlFlow::Break };
            // Someone else scrolled (the user): let them.
            if (anim.counted(anim.adjustment.value()) - anim.set).abs() > 0.5 {
                guard.take();
                return glib::ControlFlow::Break;
            }
            let now = anim.clock.tick(frame_clock);
            let done = anim.value.is_settled(now);
            let value = if done { anim.value.target() } else { anim.value.value(now) };
            let adjustment = anim.adjustment.clone();
            // (Right to left `value` counts from the end: the adjustment's value is that.)
            let to = anim.counted(value);
            if done {
                guard.take();
            } else {
                anim.set = value;
            }
            drop(guard);
            adjustment.set_value(to);
            if let Some(anim) = self.scroll_anim.borrow_mut().as_mut() {
                // The adjustment clamps: remember what it took.
                anim.set = anim.counted(adjustment.value());
            }
            if done { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        }

        /// Whether `adjustment` is the horizontal one of a right-to-left `GtkViewport` the
        /// container is in, which keeps the distance from the right edge when the content's
        /// width changes (see [`ScrollAnimation`]).
        fn counts_from_end(&self, adjustment: &gtk::Adjustment) -> bool {
            let mut ancestor = self.obj().parent();
            while let Some(widget) = ancestor {
                if let Some(viewport) = widget.downcast_ref::<gtk::Viewport>()
                    && viewport.hadjustment().as_ref() == Some(adjustment)
                {
                    return viewport.direction() == gtk::TextDirection::Rtl;
                }
                ancestor = widget.parent();
            }
            false
        }

        fn stop_scroll_animation(&self) {
            if let Some(anim) = self.scroll_anim.take() {
                anim.tick.remove();
            }
        }
    }

    /// Selection, rubber band and model binding.
    impl AnimatedContainer {
        /// `selected-children-changed`, or noted for later while a model update runs.
        pub(super) fn selection_changed(&self) {
            match self.batch.get() {
                Some(_) => self.batch.set(Some(true)),
                None => self.obj().emit_by_name::<()>("selected-children-changed", &[]),
            }
        }

        /// Whether a change to the children has to wait: a layout pass is measuring or
        /// placing them, or they are being drawn, and the change comes from inside (a
        /// child's own measure, allocation or drawing, or a handler of something these
        /// do). Changing the children then would pull them out from under the pass (or
        /// the slots it has borrowed); reads are answered all the same, as the pass lets
        /// the slots go whenever it calls into a child.
        pub(super) fn busy(&self) -> bool {
            self.placing.get() || self.measuring.get() || self.drawing.get() || self.slots.try_borrow_mut().is_err()
        }

        /// Whether a change has to wait: busy, or changes asked for while busy are still
        /// to be made (this one goes after them).
        pub(super) fn must_wait(&self) -> bool {
            self.busy() || !self.deferred.borrow().is_empty()
        }

        /// Make a change asked for while busy right after: in order with the others
        /// asked for then, from an idle at high priority, so before anything else
        /// happens and before the next frame (which shows it). As GTK does with a resize
        /// queued from inside a size allocation, the change gets a layout pass of its
        /// own; it isn't made inside the running one.
        pub(super) fn later(&self, f: impl FnOnce(&super::AnimatedContainer) + 'static) {
            let first = {
                let mut deferred = self.deferred.borrow_mut();
                deferred.push(Box::new(f));
                deferred.len() == 1
            };
            if first {
                glib::idle_add_local_full(
                    glib::Priority::HIGH,
                    glib::clone!(#[weak(rename_to = obj)] self.obj(), #[upgrade_or] glib::ControlFlow::Break, move || {
                        obj.imp().run_deferred();
                        glib::ControlFlow::Break
                    }),
                );
            }
        }

        /// The changes asked for while busy, in order (with those they ask for).
        fn run_deferred(&self) {
            let obj = self.obj();
            loop {
                if self.busy() {
                    // (Only from inside a pass or a drawing; but should an idle run there,
                    // the changes wait for the next one.)
                    glib::idle_add_local_full(
                        glib::Priority::HIGH,
                        glib::clone!(#[weak] obj, #[upgrade_or] glib::ControlFlow::Break, move || {
                            obj.imp().run_deferred();
                            glib::ControlFlow::Break
                        }),
                    );
                    return;
                }
                let jobs = std::mem::take(&mut *self.deferred.borrow_mut());
                if jobs.is_empty() {
                    return;
                }
                for job in jobs {
                    job(&obj);
                }
            }
        }

        /// The container `widget` is being taken out of, while that one is busy and has
        /// changes waiting (`a.remove(&w)` from inside `a`'s layout pass, then
        /// `b.append(&w)`): adding it elsewhere waits for those.
        pub(super) fn leaving_busy(widget: &gtk::Widget) -> Option<super::AnimatedContainer> {
            let item = match widget.downcast_ref::<AnimatedContainerItem>() {
                Some(item) => item.clone(),
                None => widget.parent().and_downcast::<AnimatedContainerItem>()?,
            };
            let container = item.parent().and_downcast::<super::AnimatedContainer>()?;
            let waiting = !container.imp().deferred.borrow().is_empty();
            waiting.then_some(container)
        }

        /// Where `at` is now.
        fn resolve(&self, at: At) -> usize {
            let len = self.slots.borrow().len();
            match at {
                At::Index(n) => n.min(len),
                At::End => len,
                At::Position(p) => usize::try_from(p).map_or(len, |p| p.min(len)),
                At::After(sibling) => sibling.and_then(|s| self.index_of(&s)).map_or(0, |n| n + 1),
            }
        }

        /// Add `widget` (wrapped in an item unless it is one) while busy: the item is
        /// made now (and given back), and goes in right after (see `later`), where `at`
        /// is then. An arrival set for it (`arrive_with`, `insert_from`) goes with it.
        /// A widget still in a container that takes it out right after is added after
        /// that, and `None` given back (there is no item for it yet).
        pub(super) fn insert_later(&self, widget: &gtk::Widget, layout: Option<ChildLayout>, at: At) -> Option<AnimatedContainerItem> {
            if let Some(owner) = Self::leaving_busy(widget) {
                let (obj, widget, arriving) = (self.obj().clone(), widget.clone(), self.arriving.take());
                owner.imp().later(move |_| {
                    let imp = obj.imp();
                    imp.arriving.replace(arriving);
                    let at = imp.resolve(at);
                    imp.insert(&widget, layout, at);
                    imp.arriving.take();
                    imp.arrived.take();
                });
                return None;
            }
            if widget.parent().is_some() {
                glib::g_critical!("AnimatedContainer", "Can't add a widget that already has a parent");
                return None;
            }
            let (item, wrapped) = Self::wrap(widget, layout);
            let arriving = self.arriving.take();
            if arriving.is_some() {
                self.arrived.replace(Some(item.clone()));
            }
            let (i, w) = (item.clone(), widget.clone());
            self.later(move |obj| {
                let imp = obj.imp();
                // (Put somewhere else in the meantime.)
                if i.parent().is_some() || imp.bound() {
                    if wrapped && i.parent().is_none() {
                        i.set_child(None::<&gtk::Widget>);
                    }
                    return;
                }
                imp.arriving.replace(arriving);
                let at = imp.resolve(at);
                imp.insert_item(i, w, wrapped, at, None);
                imp.arriving.take();
                imp.arrived.take();
            });
            Some(item)
        }

        pub(super) fn items(&self) -> Vec<AnimatedContainerItem> {
            match self.slots.try_borrow() {
                Ok(slots) => slots.iter().map(|s| s.item.clone()).collect(),
                // A child asks while a layout pass holds the slots (from its own measure,
                // allocation or drawing): the children's order is the slots' order (kept
                // so for focus), so it is read from them.
                Err(_) => {
                    let mut items = Vec::new();
                    let mut child = self.obj().first_child();
                    while let Some(c) = child {
                        child = c.next_sibling();
                        if let Ok(item) = c.downcast::<AnimatedContainerItem>() {
                            items.push(item);
                        }
                    }
                    items
                }
            }
        }

        pub(super) fn unselect_all_internal(&self) -> bool {
            if self.effective_selection_mode() == gtk::SelectionMode::None {
                return false;
            }
            self.items().iter().fold(false, |dirty, item| item.set_selected(false) | dirty)
        }

        pub(super) fn select_child_internal(&self, item: &AnimatedContainerItem) {
            let mode = self.effective_selection_mode();
            if item.is_selected() || mode == gtk::SelectionMode::None || !item.selectable() {
                return;
            }
            if mode != gtk::SelectionMode::Multiple {
                self.unselect_all_internal();
            }
            item.set_selected(true);
            self.anchor.replace(Some(item.clone()));
            self.selection_changed();
        }

        pub(super) fn unselect_child_internal(&self, item: &AnimatedContainerItem) {
            if !item.is_selected() {
                return;
            }
            match self.effective_selection_mode() {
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
        pub(super) fn select_all_between(&self, a: Option<&AnimatedContainerItem>, b: Option<&AnimatedContainerItem>, modify: bool) -> bool {
            let items = self.items();
            if items.is_empty() {
                return false;
            }
            let pos = |i: Option<&AnimatedContainerItem>| i.and_then(|i| items.iter().position(|x| x == i));
            let mut dirty = false;
            for item in &items[range_between(items.len(), pos(a), pos(b))] {
                if item.is_laid_out() {
                    dirty |= item.set_selected(!modify || !item.is_selected());
                }
            }
            dirty
        }

        fn update_cursor(&self, item: &AnimatedContainerItem) {
            self.cursor.replace(Some(item.clone()));
            item.grab_focus();
        }

        /// A click or a cursor move on `item`: `gtk_flow_box_update_selection`.
        pub(super) fn update_selection(&self, item: &AnimatedContainerItem, modify: bool, extend: bool) {
            self.update_cursor(item);
            // An item that isn't selectable gets the cursor, and the selection stays.
            if !item.selectable() {
                return;
            }
            match self.effective_selection_mode() {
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

        pub(super) fn select_and_activate(&self, item: &AnimatedContainerItem) {
            self.select_child_internal(item);
            self.update_cursor(item);
            self.obj().emit_by_name::<()>("child-activated", &[item]);
        }

        /// The keyboard cursor, if it is still a child.
        pub(super) fn cursor_item(&self) -> Option<AnimatedContainerItem> {
            let cursor = self.cursor.borrow().clone();
            cursor.filter(|c| self.index_of(c.upcast_ref()).is_some())
        }

        fn toggle_cursor_child(&self) {
            let Some(item) = self.cursor_item() else { return };
            let mode = self.effective_selection_mode();
            if matches!(mode, gtk::SelectionMode::Single | gtk::SelectionMode::Multiple) && item.is_selected() {
                self.unselect_child_internal(&item);
            } else {
                self.select_and_activate(&item);
            }
        }

        /// The nearest scrollable ancestor (the widget and its interface).
        pub(super) fn scrollable(&self) -> Option<(gtk::Widget, gtk::Scrollable)> {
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
            let back = count < 0;
            let (nav, repeat) = match step {
                gtk::MovementStep::BufferEnds => (if back { Navigation::Start } else { Navigation::End }, 1),
                gtk::MovementStep::DisplayLines => (if back { Navigation::Up } else { Navigation::Down }, count.unsigned_abs()),
                gtk::MovementStep::Pages => (if back { Navigation::PageBackward } else { Navigation::PageForward }, 1),
                // Visual positions are screen directions; the layout mirrors them.
                _ => (if back { Navigation::Left } else { Navigation::Right }, count.unsigned_abs()),
            };
            // Like GtkFlowBox, insensitive children are skipped.
            let skip = |item: &AnimatedContainerItem| !item.is_sensitive();
            // A cursor on a child that is no longer shown (filtered out, hidden) or
            // insensitive counts as none, like a cursor that left.
            let from = self.cursor_item().filter(|c| c.is_laid_out() && c.is_sensitive()).and_then(|c| self.index_of(c.upcast_ref()));
            let target = match from {
                Some(from) => self.navigate(from, nav, repeat, &skip),
                None if step == gtk::MovementStep::BufferEnds => {
                    let items = self.items();
                    items.iter().position(|i| i.is_laid_out()).and_then(|any| {
                        self.navigate(any, nav, 1, &skip).or_else(|| (!skip(&items[any])).then_some(any))
                    })
                }
                None => None,
            };
            let Some(to) = target else {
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
        pub(super) fn press(&self, n_press: i32, x: f64, y: f64, modifiers: gdk::ModifierType) -> bool {
            let obj = self.obj();
            let Some(item) = obj.child_at_pos(x, y) else { return false };
            let hook = self.click_hook.borrow().clone();
            if n_press == 1
                && let Some(hook) = hook
            {
                hook(&item, true, modifiers.contains(gdk::ModifierType::CONTROL_MASK), modifiers.contains(gdk::ModifierType::SHIFT_MASK));
            }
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
        pub(super) fn release_target(&self, x: f64, y: f64) -> Option<AnimatedContainerItem> {
            let pressed = self.pressed.borrow().clone()?;
            (self.obj().child_at_pos(x, y).as_ref() == Some(&pressed)).then_some(pressed)
        }

        pub(super) fn click(&self, item: &AnimatedContainerItem, modify: bool, extend: bool) {
            let hook = self.click_hook.borrow().clone();
            if let Some(hook) = hook
                && hook(item, false, modify, extend)
            {
                self.update_cursor(item);
                return;
            }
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
            // Focus the child under the start (GtkFlowBox does the same; without one, the
            // first child the band touches). Escape ends the band wherever the focus is.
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
            self.update_escape_watch();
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
            let touched: Vec<AnimatedContainerItem> = self
                .slots
                .borrow()
                .iter()
                .filter(|s| s.placed && s.item.is_laid_out() && s.drawn_bounds().intersects(&rect))
                .map(|s| s.item.clone())
                .collect();
            let (old_preview, preview) = {
                let mut band = self.rubberband.borrow_mut();
                let Some(band) = band.as_mut() else { return };
                let items = self.items();
                let selected: Vec<bool> = items.iter().map(|i| i.is_selected()).collect();
                let under: Vec<bool> = items.iter().map(|i| touched.contains(i)).collect();
                let result = rubberband_result(&selected, &under, band.modify, band.extend);
                let preview: Vec<AnimatedContainerItem> = items.into_iter().zip(result).filter(|(_, on)| *on).map(|(i, _)| i).collect();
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
            self.update_escape_watch();
            let obj = self.obj();
            self.stop_autoscroll();
            for item in &band.preview {
                item.unset_state_flags(gtk::StateFlags::ACTIVE);
            }
            band.widget.unparent();
            obj.remove_css_class("rubberband-active");
            if apply && self.effective_selection_mode() == gtk::SelectionMode::Multiple {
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
                    let p = obj.compute_point(&view, &graphene::Point::new(pointer.0 as f32, pointer.1 as f32));
                    let along = |adjustment: Option<gtk::Adjustment>, pos: f64, size: f64| {
                        // Only a view that can scroll that way.
                        let Some(a) = adjustment.filter(|a| a.upper() - a.lower() > a.page_size()) else { return 0.0 };
                        let step = a.step_increment();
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
                    };
                    (
                        along(scrollable.hadjustment(), p.map_or(0.0, |p| p.x() as f64), view.width() as f64),
                        along(scrollable.vadjustment(), p.map_or(0.0, |p| p.y() as f64), view.height() as f64),
                    )
                }
                None => (0.0, 0.0),
            };
            let mut auto = self.autoscroll.borrow_mut();
            auto.speed = speed;
            if speed == (0.0, 0.0) {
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
            let (speed_x, speed_y) = self.autoscroll.borrow().speed;
            let Some((_, scrollable)) = self.scrollable() else { return glib::ControlFlow::Continue };
            let scroll = |adjustment: Option<gtk::Adjustment>, speed: f64| {
                let Some(adjustment) = adjustment.filter(|_| speed != 0.0) else { return 0.0 };
                let before = adjustment.value();
                adjustment.set_value(before + speed);
                adjustment.value() - before
            };
            // The pointer stays put on screen, so it moves through the content.
            let moved = (scroll(scrollable.hadjustment(), speed_x), scroll(scrollable.vadjustment(), speed_y));
            if let Some(band) = self.rubberband.borrow_mut().as_mut() {
                band.pointer.0 += moved.0;
                band.pointer.1 += moved.1;
            }
            let drag = self.reorder_drag.borrow_mut().as_mut().filter(|d| d.active).map(|d| {
                d.pointer.0 += moved.0;
                d.pointer.1 += moved.1;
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
            auto.speed = (0.0, 0.0);
            if let Some(id) = auto.tick.take() {
                id.remove();
            }
        }

        /// `reorder`'s own handler: move the child here, or in the `GListStore` under the
        /// bound model (in one `items-changed`, so it animates as a move). Refused (false)
        /// when a sort function or a sorter decides the order, or the model is one the
        /// container can't change: then it's up to a handler.
        fn default_reorder(&self, item: &AnimatedContainerItem, position: usize) -> bool {
            let model = self.binding.borrow().as_ref().map(|b| b.model.clone());
            let Some(from) = self.index_of(item.upcast_ref()) else { return false };
            let stand_ins: Vec<bool> = self.slots.borrow().iter().map(|s| s.placeholder).collect();
            if model.is_none() || stand_ins[from] {
                // The child making room for a drop isn't in the model: it only moves here.
                if model.is_none() && self.sort.borrow().is_some() {
                    return false;
                }
                self.move_index(from, position);
                return true;
            }
            let Some(model) = model else { return false };
            // Model positions don't count the children making room for a drop.
            // (`position` is an index once the moved child is out.)
            let mut rest = stand_ins.clone();
            rest.remove(from);
            let before = |flags: &[bool], n: usize| flags[..n.min(flags.len())].iter().filter(|&&p| p).count();
            let (from, position) = (from - before(&stand_ins, from), position - before(&rest, position));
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
            self.end_drop(false);
            self.diverged.take();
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
                move |model, position, removed, added| obj.imp().model_changed_or_later(model, position, removed, added)
            ));
            self.binding.replace(Some(Binding { model: model.clone(), handler, create }));
            self.check_model_compat();
            self.model_changed(&model, 0, 0, model.n_items());
        }

        /// Follow `items-changed`. Removed items that come back in the same change move
        /// (their widget stays); the rest fade out, new ones grow in. A child making room
        /// for a drop (`begin_drop`) isn't in the model: it steps out while the model's
        /// positions are followed, and comes back between the same neighbours.
        /// `model_changed`, or while the container is busy (see `must_wait`) right after:
        /// with the items added as they are now (the model may change again before).
        fn model_changed_or_later(&self, model: &gio::ListModel, position: u32, removed: u32, added: u32) {
            if !self.must_wait() {
                self.model_changed(model, position, removed, added);
                return;
            }
            let new: Vec<glib::Object> = (0..added).filter_map(|k| model.item(position + k)).collect();
            let model = model.clone();
            self.later(move |c| {
                let imp = c.imp();
                // (Still bound to it: the binding may have changed meanwhile.)
                if imp.binding.borrow().as_ref().is_some_and(|b| b.model == model) {
                    imp.model_changed_with(position, removed, new);
                }
            });
        }

        fn model_changed(&self, model: &gio::ListModel, position: u32, removed: u32, added: u32) {
            let new: Vec<glib::Object> = (0..added).filter_map(|k| model.item(position + k)).collect();
            self.model_changed_with(position, removed, new);
        }

        /// `model_changed`, with the items added.
        fn model_changed_with(&self, position: u32, removed: u32, new: Vec<glib::Object>) {
            // The model's positions are its own order's.
            self.back_to_owner_order();
            // (Several, for a drop of several children: they sit together.)
            let stand_ins = {
                let mut slots = self.slots.borrow_mut();
                let at: Vec<usize> = (0..slots.len()).filter(|&n| slots[n].placeholder).collect();
                at.first().map(|&p| {
                    let before = (0..p).rev().find(|&n| !slots[n].placeholder).map(|n| slots[n].item.clone());
                    let after = (p..slots.len()).find(|&n| !slots[n].placeholder).map(|n| slots[n].item.clone());
                    let taken: Vec<Slot> = at.iter().rev().map(|&n| slots.remove(n)).collect();
                    (taken.into_iter().rev().collect::<Vec<Slot>>(), p, before, after)
                })
            };
            self.follow_model(position, removed, new);
            if let Some((taken, p, before, after)) = stand_ins {
                let at = match (after.and_then(|a| self.index_of(a.upcast_ref())), before.and_then(|b| self.index_of(b.upcast_ref()))) {
                    (Some(n), _) => n,
                    (None, Some(n)) => n + 1,
                    (None, None) => p.min(self.slots.borrow().len()),
                };
                for (k, slot) in taken.into_iter().enumerate() {
                    let item = slot.item.clone();
                    let mut slots = self.slots.borrow_mut();
                    slots.insert(at + k, slot);
                    let sibling = (at + k).checked_sub(1).map(|n| slots[n].item.clone());
                    drop(slots);
                    item.insert_after(&*self.obj(), sibling.as_ref());
                }
                self.content_changed();
            }
        }

        fn follow_model(&self, position: u32, removed: u32, new: Vec<glib::Object>) {
            let Some(create) = self.binding.borrow().as_ref().map(|b| b.create.clone()) else { return };
            let position = position as usize;
            self.batch.set(Some(false));

            // Pair each re-added model item with a removed child showing it (the first
            // place it is re-added at).
            let mut moved: Vec<Option<AnimatedContainerItem>> = vec![None; new.len()];
            let mut kept: std::collections::HashMap<AnimatedContainerItem, usize> = std::collections::HashMap::new();
            let (start, removed_items): (usize, Vec<AnimatedContainerItem>) = {
                let mut places: std::collections::HashMap<&glib::Object, std::collections::VecDeque<usize>> = std::collections::HashMap::new();
                for (k, object) in new.iter().enumerate() {
                    places.entry(object).or_default().push_back(k);
                }
                let slots = self.slots.borrow();
                let range = position.min(slots.len())..(position + removed as usize).min(slots.len());
                for slot in &slots[range.clone()] {
                    let Some(mi) = slot.model_item.as_ref() else { continue };
                    if let Some(k) = places.get_mut(mi).and_then(|p| p.pop_front()) {
                        moved[k] = Some(slot.item.clone());
                        kept.insert(slot.item.clone(), k);
                    }
                }
                (range.start, slots[range].iter().map(|s| s.item.clone()).collect())
            };
            // (Front to back: each one is where the ones kept before it leave it.)
            let mut at = start;
            for item in &removed_items {
                if kept.contains_key(item) {
                    at += 1;
                    continue;
                }
                let index = if self.slots.borrow().get(at).is_some_and(|s| &s.item == item) { Some(at) } else { self.index_of(item.upcast_ref()) };
                if let Some(index) = index {
                    self.remove_index(index);
                }
            }
            // The children kept are in the order they are re-added in, in one pass; the
            // new ones go in between them.
            if !kept.is_empty() {
                let mut order: Vec<usize> = (0..self.slots.borrow().len()).collect();
                let places: Vec<(usize, usize)> = self.slots.borrow().iter().enumerate().skip(start).filter_map(|(n, s)| Some((*kept.get(&s.item)?, n))).collect();
                let mut by_k = places.clone();
                by_k.sort_unstable();
                for ((_, place), (_, n)) in places.iter().zip(&by_k) {
                    order[*place] = *n;
                }
                if order.iter().enumerate().any(|(k, &n)| k != n) {
                    self.reorder_slots(&order);
                }
            }

            for (k, object) in new.iter().enumerate() {
                if moved[k].is_some() {
                    continue;
                }
                let at = position + k;
                let recent = {
                    let mut recent = self.recent.borrow_mut();
                    recent.iter().position(|r| &r.model_item == object).map(|n| recent.remove(n))
                };
                match recent {
                    Some(recent) => self.put_back(recent, at),
                    None => {
                        let widget = create(object);
                        widget.set_visible(true);
                        self.insert_full(&widget, None, at, Some(object.clone()));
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
            if recent.selected && self.effective_selection_mode() != gtk::SelectionMode::None {
                if self.effective_selection_mode() != gtk::SelectionMode::Multiple {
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
            // (The app's positions are in its own order.)
            self.back_to_owner_order();
            let bound = self.binding.borrow().is_some();
            if bound {
                glib::g_critical!("AnimatedContainer", "The container is bound to a model; change the model instead");
            }
            bound
        }
    }

    /// Filter and sort functions, and dragging a child to a new place.
    impl AnimatedContainer {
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
                glib::g_warning!("AnimatedContainer", "AnimatedContainer with a model will ignore sort and filter functions");
            }
        }

        /// `gtk_flow_box_apply_filter`: show or hide `item` by the filter function.
        pub(super) fn apply_filter(&self, item: &AnimatedContainerItem) {
            let show = self.active_filter().is_none_or(|f| f(item));
            self.set_item_filtered(item, !show);
        }

        pub(super) fn apply_filter_all(&self) {
            for item in self.items() {
                self.apply_filter(&item);
            }
            self.content_changed();
        }

        /// Filter an item out (it fades and shrinks away where it is, the others close the
        /// gap) or back in (it grows in, or turns around if it is still fading). Its
        /// selection stays, as in `GtkFlowBox`; keyboard focus in it moves on, as when it
        /// is removed.
        fn set_item_filtered(&self, item: &AnimatedContainerItem, filtered: bool) {
            if item.is_filtered_out() == filtered {
                return;
            }
            self.set_item_hidden(item, filtered, &|item, hidden| item.set_filtered(hidden));
        }

        /// The layout hides or shows children again (`hides_child`): like the filter.
        pub(super) fn apply_layout_hidden(&self) {
            let layout = self.layout.borrow().clone();
            let mut changed = false;
            for item in self.items() {
                let hidden = layout.hides_child(&item);
                if item.is_hidden_by_layout() != hidden {
                    self.set_item_hidden(&item, hidden, &|item, hidden| item.set_layout_hidden(hidden));
                    changed = true;
                }
            }
            if changed {
                self.content_changed();
            }
        }

        /// Hide an item (filtered out, or by the layout) or show it again; `set` sets the
        /// flag. Hidden, it fades away where it is if it was shown; focus in it moves on.
        fn set_item_hidden(&self, item: &AnimatedContainerItem, hidden: bool, set: &dyn Fn(&AnimatedContainerItem, bool) -> bool) {
            let obj = self.obj();
            let index = self.index_of(item.upcast_ref());
            if hidden {
                if let Some(index) = index {
                    self.fade_out(&self.slots.borrow()[index]);
                }
                let had_focus = obj.focus_child().as_ref() == Some(item.upcast_ref());
                item.unset_state_flags(gtk::StateFlags::ACTIVE);
                set(item, true);
                if let (true, Some(index)) = (had_focus, index) {
                    self.focus_near(index);
                }
            } else {
                set(item, false);
                // Back while its picture still fades out: turn around from there.
                if let (true, Some(index)) = (item.is_laid_out(), index) {
                    let widget = self.slots.borrow()[index].widget.clone();
                    if let Some(ghost) = self.take_ghost(&widget) {
                        self.adopt_ghost(&mut self.slots.borrow_mut()[index], ghost);
                    }
                }
            }
            self.content_changed();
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
            self.reorder_slots(&order);
        }

        /// Put the slots in `order` (their indices now, each once) in one pass. GTK's
        /// sibling order (focus order) follows, like `gtk_flow_box_reorder_foreach`.
        pub(super) fn reorder_slots(&self, order: &[usize]) {
            self.reorder_slots_quietly(order);
            self.content_changed();
        }

        /// `reorder_slots` without queueing a layout pass (from inside one, or before it).
        fn reorder_slots_quietly(&self, order: &[usize]) {
            let items: Vec<AnimatedContainerItem> = {
                let mut slots = self.slots.borrow_mut();
                let mut old: Vec<Option<Slot>> = slots.drain(..).map(Some).collect();
                *slots = order.iter().filter_map(|&n| old[n].take()).collect();
                slots.iter().map(|s| s.item.clone()).collect()
            };
            let obj = self.obj();
            let mut previous: Option<&AnimatedContainerItem> = None;
            for item in &items {
                if item.prev_sibling().as_ref() != previous.map(|p| p.upcast_ref::<gtk::Widget>()) {
                    item.insert_after(&*obj, previous);
                }
                previous = Some(item);
            }
            self.content_dirty.set(true);
        }

        /// `gtk_flow_box_child_changed`: sort and filter one item again.
        pub(super) fn child_changed(&self, item: &AnimatedContainerItem) {
            if let (Some(sort), Some(from)) = (self.active_sort(), self.index_of(item.upcast_ref())) {
                let mut others = self.items();
                others.remove(from);
                self.move_index(from, sorted_position(&*sort, item, &others));
            }
            self.apply_filter(item);
        }

        pub(super) fn set_pinned(&self, item: &AnimatedContainerItem, position: Option<(f64, f64)>) {
            if let Some(slot) = self.slots.borrow_mut().iter_mut().find(|s| &s.item == item) {
                slot.pinned = position;
                slot.lifted |= position.is_some();
            }
            // Only places change, not sizes: no need to measure again.
            self.content_dirty.set(true);
            self.obj().queue_allocate();
        }

        /// What the layout gets to decide a reorder of child `moving` (see
        /// `ReorderContext`): every item and final box, computed once for both questions of
        /// a drag step.
        fn reorder_parts(&self) -> (Vec<AnimatedContainerItem>, Vec<Option<Rect>>) {
            (self.items(), self.final_rects())
        }

        fn ask_reorder<R>(
            &self,
            parts: &(Vec<AnimatedContainerItem>, Vec<Option<Rect>>),
            moving: usize,
            kind: ReorderKind,
            f: impl FnOnce(&AnimatedLayoutManager, &ReorderContext) -> R,
        ) -> R {
            let layout = self.layout.borrow().clone();
            let cx = ReorderContext {
                items: &parts.0,
                rects: &parts.1,
                moving,
                kind,
                rtl: self.obj().direction() == gtk::TextDirection::Rtl,
                visible: self.visible_rect(),
                scroll_area: self.visible_area(true),
                can_drag_out: self.can_drag_out.get(),
            };
            f(&layout, &cx)
        }

        /// The children the layout moves together with `item` (its `drag_companions`), in
        /// order, `item` among them; empty when it moves alone.
        fn run_of(&self, item: &AnimatedContainerItem, kind: ReorderKind) -> Vec<AnimatedContainerItem> {
            let parts = self.reorder_parts();
            let Some(moving) = parts.0.iter().position(|i| i == item) else { return Vec::new() };
            let run = self.ask_reorder(&parts, moving, kind, |layout, cx| layout.drag_companions(cx));
            run.into_iter().map(|n| parts.0[n].clone()).collect()
        }

        /// Put the children in `target`'s order, moving only those in `moving`, through
        /// `reorder`: one signal per move, in turn (planned on the order now, so a handler
        /// that applies them later, in turn, gets the same result). False if one was
        /// refused.
        fn apply_order(&self, target: &[AnimatedContainerItem], moving: &[AnimatedContainerItem]) -> bool {
            let obj = self.obj();
            let moves = crate::runs::plan_moves(&self.items(), target, moving);
            moves.iter().fold(true, |ok, (item, to)| obj.emit_by_name::<bool>("reorder", &[item, &(*to as u32)]) && ok)
        }

        /// A drag got going: the children the layout moves with it gather beside it (in
        /// their order, through `reorder`), lifted, from where they are drawn now.
        fn start_run(&self, item: &AnimatedContainerItem, kind: ReorderKind) {
            let run = self.run_of(item, kind);
            if run.is_empty() {
                return;
            }
            let obj = self.obj();
            let lead = obj.position_of(item).unwrap_or_default();
            let starts: Vec<(f64, f64)> = run.iter().map(|i| obj.position_of(i).unwrap_or(lead)).collect();
            {
                let mut slots = self.slots.borrow_mut();
                for (other, at) in run.iter().zip(starts).filter(|(i, _)| *i != item) {
                    if let Some(slot) = slots.iter_mut().find(|s| &s.item == other) {
                        slot.follow = Some([Channel::at_rest(at.0 - lead.0), Channel::at_rest(at.1 - lead.1)]);
                        slot.lifted = true;
                    }
                }
            }
            for i in &run {
                i.add_css_class("dragging");
            }
            let origin = self.items();
            if let Some(drag) = self.reorder_drag.borrow_mut().as_mut() {
                drag.run = run.clone();
                drag.origin = origin.clone();
            }
            self.apply_order(&crate::runs::gathered(&origin, &run, item), &run);
            self.content_dirty.set(true);
            obj.queue_allocate();
        }

        /// A child of a run that ends settles from where it is drawn into its place.
        fn unpin_run_member(&self, item: &AnimatedContainerItem) {
            if let Some(slot) = self.slots.borrow_mut().iter_mut().find(|s| &s.item == item) {
                slot.pinned = None;
                slot.follow = None;
            }
            self.content_dirty.set(true);
            self.obj().queue_allocate();
        }

        /// The children of the drag (its run, or the dragged child alone).
        pub(super) fn drag_members(drag: &ReorderDrag) -> Vec<AnimatedContainerItem> {
            if drag.run.is_empty() { vec![drag.item.clone()] } else { drag.run.clone() }
        }

        /// A press at (x, y): on a child of a `reorderable` container, it may become a drag
        /// to reorder. True if it may.
        pub(super) fn reorder_drag_begin(&self, x: f64, y: f64) -> bool {
            self.reorder_drag_end(true);
            if !self.reorderable.get() || !self.features.get().contains(LayoutFeatures::REORDER) {
                return false;
            }
            let obj = self.obj();
            let Some(item) = obj.child_at_pos(x, y).filter(|i| i.is_sensitive()) else { return false };
            let Some(from) = self.index_of(item.upcast_ref()) else { return false };
            let item_start = obj.position_of(&item).unwrap_or_default();
            let size = self.slots.borrow().get(from).map_or((0.0, 0.0), |s| (s.current.w, s.current.h));
            let drawn = Rect::new(item_start.0, item_start.1, size.0, size.1);
            let parts = self.reorder_parts();
            let answer = self.ask_reorder(&parts, from, ReorderKind::Drag { drawn, pointer: (x, y), last_swap: None }, |layout, cx| layout.drag_position(cx));
            if answer == DragPosition::Refuse {
                return false;
            }
            self.reorder_drag.replace(Some(ReorderDrag {
                item,
                item_start,
                pointer_start: (x, y),
                pointer: (x, y),
                active: false,
                from,
                last_swap: None,
                size,
                external: false,
                run: Vec::new(),
                origin: Vec::new(),
            }));
            true
        }

        /// The pointer is at (x, y). Past the drag threshold the child follows it (where
        /// the layout's `drag_position` lets it), on top of the others, and the children
        /// the layout moves with it (`drag_companions`) gather beside it and follow; where
        /// the layout's `reorder_target` says it takes another place, it asks (through
        /// `reorder`) to move there (the run as a block), and the others make room.
        /// Dragged out (the layout says so), the drag ends and `drag-out` is emitted. True
        /// once it is a drag.
        pub(super) fn reorder_drag_update(&self, x: f64, y: f64) -> bool {
            let obj = self.obj();
            let (item, proposed, size, started) = {
                let mut guard = self.reorder_drag.borrow_mut();
                let Some(drag) = guard.as_mut() else { return false };
                drag.pointer = (x, y);
                let (dx, dy) = (x - drag.pointer_start.0, y - drag.pointer_start.1);
                let mut started = false;
                if !drag.active {
                    if dx.hypot(dy) < obj.settings().gtk_dnd_drag_threshold() as f64 {
                        return false;
                    }
                    drag.active = true;
                    drag.item.add_css_class("dragging");
                    started = !drag.external;
                }
                (drag.item.clone(), (drag.item_start.0 + dx, drag.item_start.1 + dy), drag.size, started)
            };
            if started {
                self.update_escape_watch();
                let drawn = Rect::new(proposed.0, proposed.1, size.0, size.1);
                self.start_run(&item, ReorderKind::Drag { drawn, pointer: (x, y), last_swap: None });
            }
            let Some(index) = self.index_of(item.upcast_ref()) else { return true };
            let last_swap = self.reorder_drag.borrow().as_ref().and_then(|d| d.last_swap.clone()).and_then(|l| self.index_of(l.upcast_ref()));
            let drawn = Rect::new(proposed.0, proposed.1, size.0, size.1);
            let parts = self.reorder_parts();
            let answer = self.ask_reorder(&parts, index, ReorderKind::Drag { drawn, pointer: (x, y), last_swap }, |layout, cx| layout.drag_position(cx));
            let external = self.reorder_drag.borrow().as_ref().is_some_and(|d| d.external);
            let position = match answer {
                DragPosition::At(px, py) => (px, py),
                DragPosition::Refuse => self.slots.borrow()[index].pinned.unwrap_or(proposed),
                // A drag from outside leaves through the drop target's leave instead, and
                // nothing leaves while `can-drag-out` is off (whatever the layout says).
                DragPosition::Out if external || !self.can_drag_out.get() => self.slots.borrow()[index].pinned.unwrap_or(proposed),
                DragPosition::Out => {
                    // Out of the container: the drag ends here (the children settle in
                    // their places), and the app can take them from there. No rubber band
                    // from this press either.
                    self.rubberband_cancelled.set(true);
                    let (hotspot, members) = {
                        let drag = self.reorder_drag.borrow();
                        let hotspot = drag.as_ref().map(|d| (d.pointer_start.0 - d.item_start.0, d.pointer_start.1 - d.item_start.1));
                        (hotspot, drag.as_ref().map(Self::drag_members).unwrap_or_default())
                    };
                    // (Not a drop: the layout leaves them as they are, for the app.)
                    self.ending_out.set(true);
                    self.reorder_drag_end(true);
                    self.ending_out.set(false);
                    let outer = self.dragged_out.replace(Some(item.clone()));
                    let outer_run = self.dragged_out_run.replace(members);
                    let outer_hotspot = self.dragged_out_hotspot.replace(hotspot);
                    obj.emit_by_name::<()>("drag-out", &[&item, &x, &y]);
                    self.dragged_out.replace(outer);
                    self.dragged_out_run.replace(outer_run);
                    self.dragged_out_hotspot.set(outer_hotspot);
                    return true;
                }
            };
            self.set_pinned(&item, Some(position));
            self.update_autoscroll();

            let drawn = Rect::new(position.0, position.1, size.0, size.1);
            let target = self.ask_reorder(&parts, index, ReorderKind::Drag { drawn, pointer: (x, y), last_swap }, |layout, cx| layout.reorder_target(cx));
            match target {
                None => {
                    if let Some(drag) = self.reorder_drag.borrow_mut().as_mut() {
                        drag.last_swap = None;
                    }
                }
                Some(to) if to == index => {}
                Some(to) => {
                    let swapped = self.slots.borrow().get(to).map(|s| s.item.clone());
                    let run = {
                        let mut guard = self.reorder_drag.borrow_mut();
                        let Some(drag) = guard.as_mut() else { return true };
                        drag.last_swap = swapped;
                        drag.run.clone()
                    };
                    if run.is_empty() {
                        obj.emit_by_name::<bool>("reorder", &[&item, &(to as u32)]);
                    } else {
                        self.apply_order(&crate::runs::run_moved_to(&parts.0, &run, to), &run);
                    }
                }
            }
            true
        }

        /// Escape ends a drag to reorder (the children back where they started) or a
        /// rubber band wherever the keyboard focus is in the window, as a stock drag's
        /// Escape does, without moving the focus: while one is on, a key controller in the
        /// capture phase on the root takes Escape (and only then); it comes off when the
        /// drag or the band ends. Call after any change to either. (A drag from outside is
        /// a real drag and ends with its `gdk::Drag`.)
        fn update_escape_watch(&self) {
            let obj = self.obj();
            let on = self.rubberband.borrow().is_some()
                || self.reorder_drag.borrow().as_ref().is_some_and(|d| d.active && !d.external);
            let root = if on { obj.root().map(|r| r.upcast::<gtk::Widget>()) } else { None };
            let mut watch = self.escape_watch.borrow_mut();
            if let (Some((on_root, _)), Some(root)) = (watch.as_ref(), root.as_ref())
                && on_root.upgrade().as_ref() == Some(root)
            {
                return;
            }
            if let Some((on_root, keys)) = watch.take()
                && let Some(on_root) = on_root.upgrade()
            {
                on_root.remove_controller(&keys);
            }
            let Some(root) = root else { return };
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let weak = obj.downgrade();
            keys.connect_key_pressed(move |_, key, _, _| {
                let Some(obj) = weak.upgrade().filter(|_| key == gdk::Key::Escape) else { return glib::Propagation::Proceed };
                let imp = obj.imp();
                if imp.reorder_drag.borrow().as_ref().is_some_and(|d| d.active && !d.external) {
                    imp.rubberband_cancelled.set(true);
                    imp.reorder_drag_end(false);
                    return glib::Propagation::Stop;
                }
                if imp.rubberband.borrow().is_some() {
                    imp.rubberband_cancelled.set(true);
                    imp.rubberband_end(false);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            root.add_controller(keys.clone());
            watch.replace((root.downgrade(), keys));
        }

        /// Let go (`drop`) or cancel (Escape: back to where they started, through
        /// `reorder`) a drag to reorder. The children settle into their places with the
        /// reorder spring.
        pub(super) fn reorder_drag_end(&self, drop: bool) {
            let Some(drag) = self.reorder_drag.take() else { return };
            self.update_escape_watch();
            if !drag.active {
                return;
            }
            let members = Self::drag_members(&drag);
            self.stop_autoscroll();
            for i in &members {
                i.remove_css_class("dragging");
            }
            if drag.external {
                // A drag from outside that something else ends (a layout swap, a press):
                // it didn't drop here.
                for i in &members {
                    if let Some(n) = self.index_of(i.upcast_ref()) {
                        self.remove_index(n);
                    }
                }
                return;
            }
            self.reorder_settle.set(true);
            let obj = self.obj();
            if !drop {
                if drag.run.is_empty() {
                    if self.index_of(drag.item.upcast_ref()).is_some_and(|n| n != drag.from) {
                        obj.emit_by_name::<bool>("reorder", &[&drag.item, &(drag.from as u32)]);
                    }
                } else {
                    self.apply_order(&drag.origin, &drag.run);
                }
            }
            for i in members.iter().filter(|i| **i != drag.item) {
                self.unpin_run_member(i);
            }
            self.set_pinned(&drag.item, None);
            let hook = self.drag_end_hook.borrow().clone();
            if let Some(hook) = hook {
                hook(&drag.item, &members, drop && !self.ending_out.get());
            }
        }

        /// `begin_drop_many`: add `widgets` as invisible children at the end, then drag
        /// them from the pointer as one run like ours, held by `widgets[lead]`, so the
        /// layout's reorder rule puts them in place.
        pub(super) fn begin_drop_many(&self, widgets: &[gtk::Widget], lead: usize, x: f64, y: f64, hotspot: (f64, f64)) -> Vec<AnimatedContainerItem> {
            self.end_drop(false);
            self.rubberband_end(false);
            self.reorder_drag_end(true);
            let mut items = Vec::new();
            for widget in widgets {
                let at = self.slots.borrow().len();
                self.adding_stand_in.set(true);
                let item = self.insert(widget, None, at);
                self.adding_stand_in.set(false);
                items.extend(item);
            }
            let Some(item) = items.get(lead.min(items.len().saturating_sub(1))).cloned() else { return items };
            let Some(index) = self.index_of(item.upcast_ref()) else { return items };
            let size = self.final_rects()[index].map_or((0.0, 0.0), |r| (r.w, r.h));
            let start = (x - hotspot.0, y - hotspot.1);
            for i in &items {
                i.add_css_class("dragging");
            }
            self.reorder_drag.replace(Some(ReorderDrag {
                item: item.clone(),
                item_start: start,
                pointer_start: (x, y),
                pointer: (x, y),
                active: true,
                from: index,
                last_swap: None,
                size,
                external: true,
                run: if items.len() > 1 { items.clone() } else { Vec::new() },
                origin: Vec::new(),
            }));
            self.reorder_drag_update(x, y);
            items
        }

        /// The stand-ins of a drag from outside (all of its run), in order.
        pub(super) fn drop_members(&self) -> Vec<AnimatedContainerItem> {
            self.reorder_drag.borrow().as_ref().filter(|d| d.external).map(Self::drag_members).unwrap_or_default()
        }

        /// End a drag from outside: dropped (`keep`: the children show and settle into
        /// their places) or gone (their places close, the widgets leave). The dragged
        /// item, if kept.
        pub(super) fn end_drop(&self, keep: bool) -> Option<AnimatedContainerItem> {
            let members = self.drop_members();
            let item = self.reorder_drag.borrow().as_ref().filter(|d| d.external).map(|d| d.item.clone())?;
            if keep {
                for member in &members {
                    if let Some(n) = self.index_of(member.upcast_ref()) {
                        self.slots.borrow_mut()[n].placeholder = false;
                    }
                    // A child now: screen readers meet it (its position comes with the
                    // layout pass the end of the drag queues).
                    member.set_drop_stand_in(false);
                }
                // From here on like the end of one of our own drags.
                if let Some(d) = self.reorder_drag.borrow_mut().as_mut() {
                    d.external = false;
                }
                self.reorder_drag_end(true);
                self.obj().queue_draw();
                Some(item)
            } else {
                self.reorder_drag_end(false);
                None
            }
        }

        /// `finish_drop_with`: the app adds the dropped children itself (to its model, its
        /// relm4 factory, ...) at the place the drop made; the children that join take
        /// over the stand-ins' places and motion, in order, so they settle from where the
        /// pointer let them go. The children that took over.
        /// `finish_drop_with` while busy: the app adds the dropped children now (they
        /// go in right after, where the drop's places are), and the places close then,
        /// as if the drag had left (the children grow in where they were added, instead
        /// of taking the places over).
        pub(super) fn finish_drop_later(&self, insert: Box<dyn FnOnce(u32) + '_>) {
            if !self.reorder_drag.borrow().as_ref().is_some_and(|d| d.external) {
                return;
            }
            let Some(position) = self.drop_members().iter().filter_map(|i| self.index_of(i.upcast_ref())).min() else { return };
            insert(position as u32);
            self.later(|c| {
                c.imp().end_drop(false);
            });
        }

        pub(super) fn finish_drop_with(&self, insert: Box<dyn FnOnce(u32) + '_>) -> Vec<AnimatedContainerItem> {
            let stand_ins = self.drop_members();
            let Some(lead) = self.reorder_drag.borrow().as_ref().filter(|d| d.external).map(|d| d.item.clone()) else { return Vec::new() };
            let lead_k = stand_ins.iter().position(|i| i == &lead).unwrap_or(0);
            let Some(position) = stand_ins.iter().filter_map(|i| self.index_of(i.upcast_ref())).min() else { return Vec::new() };
            self.handover.replace(Some(Vec::new()));
            insert(position as u32);
            let joined = self.handover.take().unwrap_or_default();
            // The drop may have ended meanwhile (the app swapped the layout, say).
            let still = self.reorder_drag.borrow().as_ref().is_some_and(|d| d.external && d.item == lead);
            if still && joined.iter().any(|j| stand_ins.contains(j)) {
                self.end_drop(true);
                return stand_ins;
            }
            let joined: Vec<AnimatedContainerItem> = joined.into_iter().filter(|j| self.index_of(j.upcast_ref()).is_some()).collect();
            if !still || joined.is_empty() {
                // Nothing joined: the places close, as if the drag had left.
                self.end_drop(false);
                return joined;
            }
            let taken = stand_ins.len().min(joined.len());
            for (stand_in, new) in stand_ins.iter().zip(&joined) {
                self.hand_over(stand_in, new);
            }
            // More stand-ins than children: the rest close.
            for stand_in in &stand_ins[taken..] {
                if let Some(n) = self.index_of(stand_in.upcast_ref()) {
                    self.remove_index(n);
                }
            }
            let new_run: Vec<AnimatedContainerItem> = joined[..taken].to_vec();
            if let Some(drag) = self.reorder_drag.borrow_mut().as_mut() {
                drag.item = new_run[lead_k.min(taken - 1)].clone();
                drag.run = if new_run.len() > 1 { new_run.clone() } else { Vec::new() };
                drag.external = false;
            }
            self.reorder_drag_end(true);
            self.obj().queue_draw();
            new_run
        }

        /// The child making room for a drop hands its place, motion and drag over to `new`
        /// and leaves without a picture.
        fn hand_over(&self, placeholder: &AnimatedContainerItem, new: &AnimatedContainerItem) {
            let (old_item, old_wrapped) = {
                let mut slots = self.slots.borrow_mut();
                let Some(p) = slots.iter().position(|s| &s.item == placeholder) else { return };
                let mut merged = slots.remove(p);
                let Some(k) = slots.iter().position(|s| &s.item == new) else {
                    slots.insert(p, merged);
                    return;
                };
                let target = &mut slots[k];
                let old_item = std::mem::replace(&mut merged.item, target.item.clone());
                merged.widget = target.widget.clone();
                let old_wrapped = std::mem::replace(&mut merged.wrapped, target.wrapped);
                merged.model_item = target.model_item.take();
                merged.placeholder = false;
                merged.covered = target.covered.take();
                *target = merged;
                (old_item, old_wrapped)
            };
            for r in [&self.anchor, &self.cursor, &self.pressed] {
                if r.borrow().as_ref() == Some(&old_item) {
                    r.take();
                }
            }
            old_item.remove_css_class("dragging");
            old_item.unparent();
            if old_wrapped {
                old_item.set_child(None::<&gtk::Widget>);
            }
            self.content_changed();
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
    /// A container that animates its children to wherever its layout puts them.
    ///
    /// The arrangement is the `layout` property, an [`AnimatedLayoutManager`]
    /// ([`GridLayout`] by default; [`FlowLayout`](crate::FlowLayout),
    /// [`ListLayout`](crate::ListLayout), [`MasonryLayout`](crate::MasonryLayout),
    /// [`FeaturedLayout`](crate::FeaturedLayout), [`PaneLayout`](crate::PaneLayout) or an
    /// app's own). Inserting, removing, moving, re-spanning, hiding, filtering or sorting
    /// children, changing the layout's settings and swapping the layout all animate on
    /// springs (or a timed curve, [`set_timed`](Self::set_timed)), and a change mid-flight
    /// turns the children towards their new places keeping their speed. It follows
    /// [`motion::level`](crate::motion::level): at reduced motion nothing moves, children
    /// crossfade (a picture of the old place fades out while the child fades in at the new
    /// one; new children fade in, removed and filtered-out ones fade out; a re-layout
    /// caused by a resize alone changes at once); with animations off they go straight to
    /// their places. Time starts with the first frame that shows a
    /// change, so a slow frame (building the new children, say) doesn't skip the start.
    ///
    /// It works like `GtkFlowBox`: every child is wrapped in an [`AnimatedContainerItem`]
    /// (methods take the app's widget or its item); the child order is the layout order and
    /// the focus order; it measures like a stock container (height-for-width for the tile
    /// layouts) and works in a `GtkScrolledWindow`, a box or a window; hidden children take
    /// no space; it mirrors for right to left. Selection (`selection-mode`,
    /// `activate-on-single-click`, clicks with Ctrl and Shift, keyboard, a rubber band in
    /// multiple mode), list models ([`bind_model`](Self::bind_model)), filter and sort
    /// functions, keyboard reordering (Alt+Shift+arrows, through the `reorder` signal), drag
    /// to reorder (`reorderable`) and accessibility (the layout's roles, positions in the
    /// set) are built in. A removed child is unparented at once; a picture of it fades out.
    ///
    /// A child may call into its container from its own measure, allocation or drawing
    /// (or a handler of something these do). Whatever reads (`item_for`,
    /// `child_at_index`, [`AnimatedContainerItem::index`], `drawn_placement`, …) answers
    /// with what is true at that point of the layout pass. What changes the children
    /// (adding, removing, moving, filtering, sorting, a bound model's changes, the
    /// layout and its settings, spans, drops and drags, overlays, scrolling to a child)
    /// isn't made inside the pass or the drawing, which would have them change under it:
    /// it is made right after, in the order asked, before the next frame, as GTK does a
    /// resize queued from inside a size allocation (in a layout pass of its own). Until
    /// then the reads give the order as it was. A child added then gets its item at once
    /// (`append` and the like give it back); what can't be known yet gives nothing back:
    /// `move_child_to` and `begin_drop` give `None`, `reorder_step`, `request_reorder` and
    /// `finish_drop` give `false` or `None`, and `finish_drop_with` has the app add the
    /// dropped children right away while the drop's places close as if the drag had left.
    ///
    /// Properties: `layout`, `reorderable`, `can-drag-out`, `size-mode` ([`SizeMode`]), `spring-damping-ratio`,
    /// `spring-mass`, `spring-stiffness`, `reorder-spring-damping-ratio`,
    /// `reorder-spring-mass`, `reorder-spring-stiffness`, `time-scale`, `selection-mode`,
    /// `activate-on-single-click`. Signals: `child-activated`, `selected-children-changed`,
    /// `reorder(item, position) -> bool` (return true when the app moved the child in its
    /// own model), `drag-out(item, x, y)`, and `GtkFlowBox`'s keybinding signals `move-cursor`,
    /// `toggle-cursor-child`, `activate-cursor-child`, `select-all`, `unselect-all`.
    ///
    /// CSS: the node is `animatedcontainer`, with the padding around the children
    /// (`animatedcontainer { padding: 12px; }` at the lowest priority, so apps and themes set
    /// their own) and the class `rubberband-active` while a rubber band is dragged; items are
    /// `animatedcontaineritem` (`:selected`, `:focus-visible`, the class `dragging` while
    /// dragged); the rubber band is the stock `rubberband` node.
    ///
    /// In a `.ui` file (call [`crate::init`] first), a plain `<child>` is wrapped, and an
    /// item child keeps its span:
    ///
    /// ```xml
    /// <object class="SmthAnimatedContainer">
    ///   <property name="layout">
    ///     <object class="SmthMasonryLayout"><property name="columns">3</property></object>
    ///   </property>
    ///   <child><object class="GtkLabel"><property name="label">One cell</property></object></child>
    ///   <child>
    ///     <object class="SmthAnimatedContainerItem">
    ///       <property name="column-span">2</property>
    ///       <child><object class="GtkLabel"><property name="label">Two cells</property></object></child>
    ///     </object>
    ///   </child>
    /// </object>
    /// ```
    pub struct AnimatedContainer(ObjectSubclass<imp::AnimatedContainer>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for AnimatedContainer {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl AnimatedContainer {
    /// An empty container with a [`GridLayout`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether adding `widget` has to wait (see `imp::AnimatedContainer::must_wait`): this
    /// container is busy, or the one it is in takes it out right after.
    fn waits(&self, widget: &gtk::Widget) -> bool {
        self.imp().must_wait() || (widget.parent().is_some() && imp::AnimatedContainer::leaving_busy(widget).is_some())
    }

    /// Add `widget` at the end. Like every method here that takes a child, `widget` can
    /// be the widget the app added or its `AnimatedContainerItem`.
    pub fn append(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout) -> Option<AnimatedContainerItem> {
        if self.imp().bound() {
            return None;
        }
        if self.waits(widget.as_ref()) {
            return self.imp().insert_later(widget.as_ref(), Some(layout), At::End);
        }
        let at = self.imp().slots.borrow().len();
        self.imp().insert(widget.as_ref(), Some(layout), at)
    }

    /// Add `widget` at the start. Returns its item, or `None` while bound to a model or
    /// when `widget` already has a parent.
    pub fn prepend(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout) -> Option<AnimatedContainerItem> {
        if self.imp().bound() {
            return None;
        }
        if self.waits(widget.as_ref()) {
            return self.imp().insert_later(widget.as_ref(), Some(layout), At::Index(0));
        }
        self.imp().insert(widget.as_ref(), Some(layout), 0)
    }

    /// Add `widget` at `position` (-1 or past the end: at the end).
    pub fn insert(&self, widget: &impl IsA<gtk::Widget>, position: i32, layout: ChildLayout) -> Option<AnimatedContainerItem> {
        if self.imp().bound() {
            return None;
        }
        if self.waits(widget.as_ref()) {
            return self.imp().insert_later(widget.as_ref(), Some(layout), At::Position(position));
        }
        let len = self.imp().slots.borrow().len();
        let at = usize::try_from(position).map_or(len, |p| p.min(len));
        self.imp().insert(widget.as_ref(), Some(layout), at)
    }

    /// Add `widget` at `position` (-1: at the end), starting from where it was somewhere
    /// else: it flies from `departure` (see [`Departure`]) to its place, above both
    /// places while it moves (through a [`TransitionLayer`] above this container, if
    /// there is one). Take the departure with [`Departure::capture`] before the widget
    /// leaves its old parent. At reduced motion it fades in instead (and a picture of the
    /// old place, if the departure has one, fades out); with animations off it is just
    /// added. Where the old place can't be seen from here (another window, or this
    /// container shows up only later) it fades in. It flies even with `accept-arrivals`
    /// off: an explicit departure is this move's own opt-in.
    ///
    /// Moving between two `AnimatedContainer`s needs none of this: see
    /// [`move_child_to`](Self::move_child_to).
    pub fn insert_from(&self, widget: &impl IsA<gtk::Widget>, position: i32, layout: ChildLayout, departure: Departure) -> Option<AnimatedContainerItem> {
        if self.imp().bound() {
            return None;
        }
        self.imp().arriving.replace(Some(departure));
        let item = self.insert(widget, position, layout);
        self.imp().arriving.take();
        self.imp().arrived.take();
        item
    }

    /// Run `insert`, in which the app adds a child itself (to its bound model, its relm4
    /// factory, ...): the first child that joins this container meanwhile starts from
    /// `departure`, as with [`insert_from`](Self::insert_from). Returns that child's item.
    /// For a widget that a model or a factory makes anew in its new place, matched by
    /// the app (a relm4 component moved from one factory to another). Like `insert_from`,
    /// it flies even with `accept-arrivals` off.
    pub fn arrive_with<F: FnOnce()>(&self, departure: Departure, insert: F) -> Option<AnimatedContainerItem> {
        self.imp().arriving.replace(Some(departure));
        self.imp().arrived.take();
        insert();
        self.imp().arriving.take();
        self.imp().arrived.take()
    }

    /// Move `widget` (a child of this container) to `to` at `position` (-1: at the end),
    /// keeping its [`ChildLayout`]: it flies from where it is drawn now, mid-animation
    /// too, with its speed, to its place in `to`, drawn above both containers while it
    /// moves. Keyboard focus in it moves with it. The same as removing it here and adding
    /// it there in one main loop turn, which also flies. With `to`'s `accept-arrivals` off
    /// it fades out here and grows in there instead. Not for a container bound to a
    /// model: move the item from one model to the other (same item object), which flies
    /// as well.
    pub fn move_child_to(&self, widget: &impl IsA<gtk::Widget>, to: &AnimatedContainer, position: i32) -> Option<AnimatedContainerItem> {
        if self.imp().bound() || to.imp().bound() {
            return None;
        }
        let widget = widget.as_ref();
        if self.imp().must_wait() || to.imp().must_wait() {
            let owner = if self.imp().must_wait() { self.clone() } else { to.clone() };
            let (from, to, widget) = (self.clone(), to.clone(), widget.clone());
            owner.imp().later(move |_| {
                from.move_child_to(&widget, &to, position);
            });
            return None;
        }
        let Some(index) = self.imp().index_of(widget) else {
            glib::g_critical!("AnimatedContainer", "Tried to move a widget that isn't a child");
            return None;
        };
        let item = self.imp().slots.borrow()[index].item.clone();
        let layout = item.child_layout();
        let focus = item.root().and_then(|r| r.focus()).filter(|f| f == item.upcast_ref::<gtk::Widget>() || f.is_ancestor(&item));
        let had_focus = focus.is_some();
        self.imp().remove_index(index);
        let moved = to.insert(widget, position, layout)?;
        if had_focus {
            // Back where focus was inside it, or on its item.
            match focus.filter(|f| f.is_ancestor(&moved) && f.is_focusable()) {
                Some(f) => {
                    f.grab_focus();
                }
                None => {
                    moved.grab_focus();
                }
            }
        }
        Some(moved)
    }

    /// Whether `widget` is flying in from another container now (for tests and the
    /// demos' checks).
    #[doc(hidden)]
    pub fn is_flying(&self, widget: &impl IsA<gtk::Widget>) -> bool {
        let imp = self.imp();
        imp.index_of(widget.as_ref()).is_some_and(|n| {
            let slots = imp.slots.borrow();
            slots[n].flying.is_some() || slots[n].arrival.is_some()
        })
    }

    /// Whether `widget` is drawn from a cached image now (software rendering, while it
    /// moves; for tests).
    #[doc(hidden)]
    pub fn is_drawn_from_cache(&self, widget: &impl IsA<gtk::Widget>) -> bool {
        let imp = self.imp();
        imp.index_of(widget.as_ref()).is_some_and(|n| matches!(*imp.slots.borrow()[n].raster.borrow(), Raster::Ready { .. }))
    }

    /// Whether `widget` is drawn as a picture now (`move-as-picture`; for tests).
    #[doc(hidden)]
    pub fn is_drawn_as_picture(&self, widget: &impl IsA<gtk::Widget>) -> bool {
        let imp = self.imp();
        imp.index_of(widget.as_ref()).is_some_and(|n| imp.slots.borrow()[n].picture.borrow().is_some())
    }

    /// Crossfade `widget`'s content (a child of this container, or its item) from how it
    /// was last drawn to how it draws from now on, with its
    /// [`content-fade`](crate::ContentFade) ([`ContentFade::In`](crate::ContentFade::In)
    /// while that is `None`). Call it in the main loop turn in which its content changes
    /// (before or after the change, or from the child's own `size_allocate` while the
    /// container lays it out): for content that changes at a moment the container can't
    /// see, like a card that switches to another look at a width while it reflows, or at
    /// rest. The crossfade runs on the container's curve for fading, also at reduced
    /// motion; with animations off, out of sight, or without a kept drawing of the child
    /// (it was never drawn, or both `animate-hiding` and `content-fade` are off) the new
    /// content just shows.
    pub fn crossfade_content(&self, widget: &impl IsA<gtk::Widget>) {
        // (Through the widget tree: this may be called while the container lays out.)
        let widget = widget.as_ref();
        let item = widget.downcast_ref::<AnimatedContainerItem>().cloned().or_else(|| widget.parent().and_downcast::<AnimatedContainerItem>());
        let Some(item) = item.filter(|i| i.parent().as_ref() == Some(self.upcast_ref())) else {
            glib::g_critical!("AnimatedContainer", "Tried to crossfade a widget that isn't a child");
            return;
        };
        item.request_content_fade(true);
        self.queue_allocate();
    }

    /// The opacities `widget`'s old look and new look were drawn with in the last frame,
    /// while its content crossfades (`content-fade`; for tests and the demos' checks).
    #[doc(hidden)]
    pub fn content_fade_drawn(&self, widget: &impl IsA<gtk::Widget>) -> Option<(f64, f64)> {
        let imp = self.imp();
        imp.index_of(widget.as_ref()).and_then(|n| {
            let slots = imp.slots.borrow();
            slots[n].crossfade.borrow().as_ref().and(slots[n].drawn_fade.get())
        })
    }

    /// How many crossfades of `widget`'s content began (for tests and the demos' checks).
    #[doc(hidden)]
    pub fn content_fades_begun(&self, widget: &impl IsA<gtk::Widget>) -> u32 {
        let imp = self.imp();
        imp.index_of(widget.as_ref()).map_or(0, |n| imp.slots.borrow()[n].fades_begun.get())
    }

    /// Insert `widget` after `sibling` (`None`: at the start).
    pub fn insert_after(
        &self,
        widget: &impl IsA<gtk::Widget>,
        layout: ChildLayout,
        sibling: Option<&impl IsA<gtk::Widget>>,
    ) -> Option<AnimatedContainerItem> {
        if self.imp().bound() {
            return None;
        }
        if self.waits(widget.as_ref()) {
            return self.imp().insert_later(widget.as_ref(), Some(layout), At::After(sibling.map(|s| s.as_ref().clone())));
        }
        let at = sibling.and_then(|s| self.imp().index_of(s.as_ref())).map_or(0, |n| n + 1);
        self.imp().insert(widget.as_ref(), Some(layout), at)
    }

    /// Move `widget` after `sibling` (`None`: to the start); it animates to its new place.
    /// Like every move, it does nothing while a sort function decides the order.
    pub fn move_after(&self, widget: &impl IsA<gtk::Widget>, sibling: Option<&impl IsA<gtk::Widget>>) {
        let imp = self.imp();
        if imp.must_wait() {
            let (widget, sibling) = (widget.as_ref().clone(), sibling.map(|s| s.as_ref().clone()));
            imp.later(move |c| c.move_after(&widget, sibling.as_ref()));
            return;
        }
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
        if self.imp().must_wait() {
            let widget = widget.as_ref().clone();
            self.imp().later(move |c| c.move_to(&widget, position));
            return;
        }
        if self.imp().bound() || self.imp().sort.borrow().is_some() {
            return;
        }
        if let Some(from) = self.imp().index_of(widget.as_ref()) {
            self.imp().move_index(from, position);
        }
    }

    /// Put the children in this order (all must be children already).
    pub fn set_order<'a>(&self, order: impl IntoIterator<Item = &'a gtk::Widget>) {
        if self.imp().must_wait() {
            let order: Vec<gtk::Widget> = order.into_iter().cloned().collect();
            self.imp().later(move |c| c.set_order(&order));
            return;
        }
        if self.imp().bound() || self.imp().sort.borrow().is_some() {
            return;
        }
        let imp = self.imp();
        let order: Vec<&gtk::Widget> = order.into_iter().collect();
        // Every one a child, once: in one pass, the rest after them as they were.
        let index: std::collections::HashMap<gtk::Widget, usize> = imp.slots.borrow().iter().enumerate().flat_map(|(n, s)| [(s.widget.clone(), n), (s.item.clone().upcast(), n)]).collect();
        let n_slots = imp.slots.borrow().len();
        let mut seen = vec![false; n_slots];
        let mut placed: Vec<usize> = Vec::with_capacity(order.len());
        for widget in &order {
            match index.get(*widget) {
                Some(&n) if !seen[n] => {
                    seen[n] = true;
                    placed.push(n);
                }
                _ => {
                    for (to, widget) in order.iter().enumerate() {
                        if let Some(from) = imp.index_of(widget) {
                            imp.move_index(from, to);
                        }
                    }
                    return;
                }
            }
        }
        placed.extend((0..n_slots).filter(|&n| !seen[n]));
        if placed.iter().enumerate().any(|(k, &n)| k != n) {
            imp.reorder_slots(&placed);
        }
    }

    /// The item holding `widget` (or `widget` itself if it is an item of this container).
    pub fn item_for(&self, widget: &impl IsA<gtk::Widget>) -> Option<AnimatedContainerItem> {
        let imp = self.imp();
        imp.index_of(widget.as_ref()).map(|n| imp.slots.borrow()[n].item.clone())
    }

    /// The item at `index` in the child order.
    pub fn child_at_index(&self, index: usize) -> Option<AnimatedContainerItem> {
        self.imp().slots.borrow().get(index).map(|s| s.item.clone())
    }

    /// The item drawn at a point (the topmost, as drawn right now), like
    /// `GtkFlowBox::child_at_pos`.
    pub fn child_at_pos(&self, x: f64, y: f64) -> Option<AnimatedContainerItem> {
        let b = self.imp().cover_bounds();
        // Children that scroll don't show where sticky children cover them.
        let uncovered = x >= b[0] && x <= b[1] && y >= b[2] && y <= b[3];
        let slots = self.imp().slots.borrow();
        let layer = |s: &Slot| if s.pinned.is_some() { 2 } else if s.settled { 0 } else { 1 };
        // Topmost first: sticky ones, then the layout's drawing order, then dragged,
        // moving, at rest; the first in child order among equals, as before.
        slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.item.is_laid_out() && (uncovered || s.sticky.is_some()) && s.drawn_at(x, y))
            .max_by_key(|(n, s)| (s.sticky.is_some(), s.z, layer(s), std::cmp::Reverse(*n)))
            .map(|(_, s)| s.item.clone())
    }

    /// Set a child's span and `featured` (on its item); the others animate out of the way.
    pub fn set_child_layout(&self, widget: &impl IsA<gtk::Widget>, layout: ChildLayout) {
        if let Some(item) = self.item_for(widget) {
            item.set_child_layout(layout);
        }
    }

    /// A child's span and `featured`.
    pub fn child_layout(&self, widget: &impl IsA<gtk::Widget>) -> Option<ChildLayout> {
        self.item_for(widget).map(|i| i.child_layout())
    }

    /// Children in layout order, as added (the app's widgets, not their items).
    pub fn layout_children(&self) -> Vec<gtk::Widget> {
        self.imp().slots.borrow().iter().map(|s| s.widget.clone()).collect()
    }

    /// The child whose final slot (not where it's drawn now) contains the point.
    #[doc(hidden)]
    pub fn child_at_slot(&self, x: f64, y: f64) -> Option<gtk::Widget> {
        let rects = self.imp().final_rects();
        let slots = self.imp().slots.borrow();
        slots.iter().zip(rects).find(|(_, r)| r.is_some_and(|r| r.contains(x, y))).map(|(s, _)| s.widget.clone())
    }

    /// Remove `widget`. It is unparented at once; a picture of it fades away while the
    /// others close the gap.
    pub fn remove(&self, widget: &impl IsA<gtk::Widget>) {
        if self.imp().bound() {
            return;
        }
        if self.imp().must_wait() {
            let widget = widget.as_ref().clone();
            self.imp().later(move |c| c.remove(&widget));
            return;
        }
        match self.imp().index_of(widget.as_ref()) {
            Some(index) => self.imp().remove_index(index),
            None => glib::g_critical!("AnimatedContainer", "Tried to remove a widget that isn't a child"),
        }
    }

    /// Remove every child. Does nothing while bound to a model (as in GtkFlowBox).
    pub fn remove_all(&self) {
        if self.imp().must_wait() {
            self.imp().later(|c| c.remove_all());
            return;
        }
        self.imp().back_to_owner_order();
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
        self.imp().content_changed();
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

    /// The spring for changes made now: the reorder spring while a child is dragged,
    /// otherwise the `spring-*` one.
    pub fn spring(&self) -> SpringParams {
        self.imp().params()
    }

    /// The spring for children moving while a child is dragged, and for the drop. Sets
    /// the three `reorder-spring-*` properties.
    pub fn set_reorder_spring(&self, params: SpringParams) {
        let _guard = self.freeze_notify();
        let (damping, mass, stiffness) = params.parts();
        self.set_reorder_spring_damping_ratio(damping);
        self.set_reorder_spring_mass(mass);
        self.set_reorder_spring_stiffness(stiffness);
    }

    /// The spring for drag to reorder and the drop.
    pub fn reorder_spring(&self) -> SpringParams {
        self.imp().reorder_params()
    }

    /// A timed curve for changes from now on instead of the spring (moves, resizes,
    /// fades, layout swaps), or `None` for the spring again. Drag to reorder keeps the
    /// reorder spring even then: the children making room and the drop follow the
    /// pointer's speed, which a fixed duration can't (set
    /// [`set_reorder_spring`](Self::set_reorder_spring) to change it). A layout with its own
    /// timing (`layout-motion`, as `TabStripLayout` does like libadwaita: 250 ms of `ease`
    /// for a drag) times drags as well, until the app sets a spring or a timed curve, which
    /// turns `layout-motion` off. Running animations keep their curve until they are retargeted; a
    /// retarget from a spring onto a timed curve, or back, keeps the position and speed.
    /// Sets `timed-duration` (whole milliseconds) and the easing behind `timed-easing`.
    ///
    /// ```no_run
    /// # fn f(container: &gtk_smth::AnimatedContainer) {
    /// use gtk_smth::motion::DurationToken;
    /// use gtk_smth::timed::{Easing, TimedParams};
    /// container.set_timed(Some(TimedParams::new(DurationToken::Long2.seconds(), Easing::EMPHASIZED)));
    /// # }
    /// ```
    pub fn set_timed(&self, timed: Option<TimedParams>) {
        let _guard = self.freeze_notify();
        match timed {
            Some(t) => {
                self.imp().set_timed_easing(t.easing());
                self.set_timed_duration(((t.duration() * 1000.0).round() as u32).max(1));
            }
            None => self.set_timed_duration(0),
        }
    }

    /// The timed curve for changes, if one is set (see [`set_timed`](Self::set_timed)).
    pub fn timed(&self) -> Option<TimedParams> {
        self.imp().timed()
    }

    /// The curve changes made now use: during a drag the layout's reorder curve (with
    /// `layout-motion`) or the reorder spring, otherwise the layout's change curve (with
    /// `layout-motion`), the timed curve if one is set, or the spring.
    pub fn curve(&self) -> crate::motion::Curve {
        self.imp().curve()
    }

    /// Pin a child at a position (an app's own drag), or `None` to let it settle into its
    /// slot. With `reorderable` the container does this itself.
    pub fn set_pinned(&self, widget: &impl IsA<gtk::Widget>, position: Option<(f64, f64)>) {
        if self.imp().must_wait() {
            let widget = widget.as_ref().clone();
            self.imp().later(move |c| c.set_pinned(&widget, position));
            return;
        }
        if let Some(item) = self.item_for(widget) {
            self.imp().set_pinned(&item, position);
        }
    }

    /// Scroll `adjustment` by `delta` from where it is heading, on the container's curve
    /// (a tab strip's mouse wheel).
    pub(crate) fn animate_scroll_by(&self, adjustment: &gtk::Adjustment, delta: f64) {
        let imp = self.imp();
        let heading = imp.scroll_anim.borrow().as_ref().filter(|a| &a.adjustment == adjustment).map(ScrollAnimation::heading);
        let base = heading.unwrap_or(adjustment.value());
        let target = (base + delta).clamp(adjustment.lower(), (adjustment.upper() - adjustment.page_size()).max(adjustment.lower()));
        imp.animate_scroll(adjustment, target);
    }

    /// Have the layout settle the order now (`settle_order`), outside a layout pass.
    pub(crate) fn settle_order_now(&self) {
        self.imp().order_check.set(true);
        self.imp().settle(false);
    }

    /// Put the children in `target`'s order through `reorder`, moving those in `moving`
    /// (see `ask_owner`).
    pub(crate) fn move_to_order(&self, target: &[AnimatedContainerItem], moving: &[AnimatedContainerItem]) {
        self.imp().ask_owner(target, Some(moving));
    }

    /// The layout says something it depends on changed (`layout_changed`).
    pub(crate) fn layout_changed(&self) {
        if self.imp().must_wait() {
            self.imp().later(|c| c.layout_changed());
            return;
        }
        self.imp().apply_layout_hidden();
        self.imp().content_changed();
    }

    /// The layout's features or roles changed (`features_changed`).
    pub(crate) fn layout_features_changed(&self) {
        if self.imp().must_wait() {
            self.imp().later(|c| c.layout_features_changed());
            return;
        }
        self.imp().apply_layout_features();
    }

    /// Run `f` with the children as the layout sees them (those that take space, in
    /// order), for code outside the layout pass that asks the layout something.
    pub fn with_layout_children<R>(&self, f: impl FnOnce(&LayoutChildren) -> R) -> R {
        self.imp().with_children(f)
    }

    /// Every child's final box at the current size, in child order (`None` for children
    /// that take no space), where the layout puts it (not where it is drawn mid-flight).
    pub fn final_rects(&self) -> Vec<Option<Rect>> {
        self.imp().final_rects()
    }

    /// Where a child is drawn right now: its box, the layout's transform and opacity.
    pub fn drawn_placement(&self, widget: &impl IsA<gtk::Widget>) -> Option<ChildPlacement> {
        let widget = widget.as_ref();
        let slots = self.imp().slots.borrow();
        slots.iter().find(|s| s.matches(widget)).map(|s| ChildPlacement {
            rect: s.current,
            transform: s.current_tf,
            opacity: s.current_opacity,
            z: s.z,
            sticky: s.sticky,
        })
    }

    /// How much of the container a scrolling ancestor shows in `orientation`, if the
    /// container can scroll that way (see `LayoutChildren::scroll_extent`).
    pub(crate) fn scroll_extent(&self, orientation: gtk::Orientation) -> Option<f64> {
        let imp = self.imp();
        let (view, _) = imp.scrollable()?;
        // Inside a scrolled window, only if its policy lets it scroll that way.
        let mut ancestor = view.parent();
        while let Some(widget) = ancestor {
            if let Some(sw) = widget.downcast_ref::<gtk::ScrolledWindow>() {
                let (h, v) = sw.policy();
                let policy = if orientation == gtk::Orientation::Horizontal { h } else { v };
                if policy == gtk::PolicyType::Never {
                    return None;
                }
                break;
            }
            ancestor = widget.parent();
        }
        let extent = if orientation == gtk::Orientation::Horizontal { view.width() } else { view.height() } as f64;
        if imp.measuring.get() {
            // The first value seen since the last resize: GTK keeps the measurements made
            // with it until a resize is queued, even when other measurements see a newer one.
            let mut seen = imp.measure_extent.get();
            seen[(orientation == gtk::Orientation::Vertical) as usize].get_or_insert(extent);
            imp.measure_extent.set(seen);
            imp.watch_extent();
        }
        Some(extent)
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
    pub fn set_filter_func<F: Fn(&AnimatedContainerItem) -> bool + 'static>(&self, filter_func: F) {
        self.imp().filter.replace(Some(Rc::new(filter_func)));
        self.imp().check_model_compat();
        self.apply_filter_all();
    }

    /// Show every child again.
    pub fn unset_filter_func(&self) {
        self.imp().filter.take();
        self.apply_filter_all();
    }

    /// The filter's outcome changed (say, the search text): filter every child again.
    pub fn invalidate_filter(&self) {
        if self.imp().filter.borrow().is_some() {
            self.apply_filter_all();
        }
    }

    /// The filter again for every child; right after when busy (with the filter then).
    fn apply_filter_all(&self) {
        if self.imp().must_wait() {
            self.imp().later(|c| c.apply_filter_all());
            return;
        }
        self.imp().apply_filter_all();
    }

    /// The sort again for every child; right after when busy (with the sort then).
    fn apply_sort_all(&self) {
        if self.imp().must_wait() {
            self.imp().later(|c| c.apply_sort_all());
            return;
        }
        self.imp().apply_sort_all();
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
    pub fn set_sort_func<F: Fn(&AnimatedContainerItem, &AnimatedContainerItem) -> Ordering + 'static>(&self, sort_func: F) {
        self.imp().sort.replace(Some(Rc::new(sort_func)));
        self.imp().check_model_compat();
        self.apply_sort_all();
    }

    /// Stop sorting; the children stay in their current order.
    pub fn unset_sort_func(&self) {
        self.imp().sort.take();
    }

    /// What the sort compares changed: sort every child again.
    pub fn invalidate_sort(&self) {
        self.apply_sort_all();
    }

    pub(crate) fn child_changed(&self, item: &AnimatedContainerItem) {
        if self.imp().must_wait() {
            let item = item.clone();
            self.imp().later(move |c| c.child_changed(&item));
            return;
        }
        if self.imp().index_of(item.upcast_ref()).is_some() {
            self.imp().child_changed(item);
        }
    }

    /// For a layout's own selection rules (see `ClickHook`).
    pub(crate) fn set_click_hook(&self, hook: Option<ClickHook>) {
        self.imp().click_hook.replace(hook);
    }

    /// For a layout's own rules where a drag's children land (see `DragEndHook`).
    pub(crate) fn set_drag_end_hook(&self, hook: Option<DragEndHook>) {
        self.imp().drag_end_hook.replace(hook);
    }

    /// For a layout's own keyboard moves (see `StepHook`).
    pub(crate) fn set_step_hook(&self, hook: Option<StepHook>) {
        self.imp().step_hook.replace(hook);
    }

    /// A layout moved `item` by a keyboard step from index `from` (into all children): it
    /// is announced and scrolled to once it lands, as a step of the container's own.
    pub(crate) fn step_moved(&self, item: &AnimatedContainerItem, from: usize) {
        self.imp().pending_move.replace(Some((item.clone(), from)));
    }

    /// Select exactly `items` (the selectable ones), with `anchor` where Shift extends
    /// from: one `selected-children-changed` if anything changed.
    pub(crate) fn set_selection(&self, items: &[AnimatedContainerItem], anchor: Option<&AnimatedContainerItem>) {
        let imp = self.imp();
        if imp.effective_selection_mode() == gtk::SelectionMode::None {
            return;
        }
        let dirty = imp.items().iter().fold(false, |dirty, i| i.set_selected(i.selectable() && items.contains(i)) | dirty);
        if let Some(anchor) = anchor {
            imp.anchor.replace(Some(anchor.clone()));
        }
        if dirty {
            imp.selection_changed();
        }
    }

    /// The child being dragged to a new place (`reorderable`), once the drag started.
    pub fn dragged_child(&self) -> Option<AnimatedContainerItem> {
        self.imp().reorder_drag.borrow().as_ref().filter(|d| d.active).map(|d| d.item.clone())
    }

    /// Every child moving in the drag to a new place, once it started: the dragged child
    /// and those the layout moves with it (see
    /// [`AnimatedLayoutManagerImpl::drag_companions`](crate::subclass::prelude::AnimatedLayoutManagerImpl::drag_companions)),
    /// in order. Empty without a drag.
    pub fn dragged_children(&self) -> Vec<AnimatedContainerItem> {
        self.imp().reorder_drag.borrow().as_ref().filter(|d| d.active).map(imp::AnimatedContainer::drag_members).unwrap_or_default()
    }

    /// Make room for a child dragged in from outside, while a drag and drop hovers over the
    /// container (a tab from another window's strip, say; call it from a
    /// `GtkDropTarget`'s `enter`): `widget` joins as an invisible child where the layout's
    /// reorder rule puts a child drawn at the pointer `(x, y)` (container coordinates),
    /// held at `hotspot` (where the pointer holds the drag's picture, from its top left
    /// corner). Its place opens like a new child's, the others make room, and it follows
    /// [`drop_motion`](Self::drop_motion) like a dragged child (autoscrolling at the view's
    /// edges). End it with [`finish_drop`](Self::finish_drop) (dropped) or
    /// [`cancel_drop`](Self::cancel_drop) (the drag left), or with
    /// [`finish_drop_with`](Self::finish_drop_with) when the app adds the dropped child
    /// itself (always with a bound model, and with a relm4 factory). Moves go through
    /// `reorder` as usual. With a bound model `widget` is only a stand-in (one made by the
    /// same function, so it has the right size): it isn't in the model, and the model's
    /// positions don't count it. Returns the new item.
    pub fn begin_drop(&self, widget: &impl IsA<gtk::Widget>, x: f64, y: f64, hotspot: (f64, f64)) -> Option<AnimatedContainerItem> {
        if self.imp().must_wait() {
            let widget = widget.as_ref().clone();
            self.imp().later(move |c| {
                c.begin_drop(&widget, x, y, hotspot);
            });
            return None;
        }
        self.imp().begin_drop_many(&[widget.as_ref().clone()], 0, x, y, hotspot).into_iter().next()
    }

    /// [`begin_drop`](Self::begin_drop) for several children dragged in together (a drag
    /// that carries a run, see [`drag_out_children`](Self::drag_out_children)): `widgets`
    /// join as invisible children side by side, in order, and move as one run held at
    /// `hotspot` on `widgets[lead]`. End it as for one child; with a bound model
    /// [`finish_drop_many_with`](Self::finish_drop_many_with) gets the position for all of
    /// them. Returns the new items, in order.
    pub fn begin_drop_many(&self, widgets: &[gtk::Widget], lead: usize, x: f64, y: f64, hotspot: (f64, f64)) -> Vec<AnimatedContainerItem> {
        if self.imp().must_wait() {
            let widgets = widgets.to_vec();
            self.imp().later(move |c| {
                c.begin_drop_many(&widgets, lead, x, y, hotspot);
            });
            return Vec::new();
        }
        self.imp().begin_drop_many(widgets, lead, x, y, hotspot)
    }

    /// The drag from outside moved to `(x, y)` (container coordinates).
    pub fn drop_motion(&self, x: f64, y: f64) {
        if self.imp().must_wait() {
            self.imp().later(move |c| c.drop_motion(x, y));
            return;
        }
        let imp = self.imp();
        if imp.reorder_drag.borrow().as_ref().is_some_and(|d| d.external) {
            imp.reorder_drag_update(x, y);
        }
    }

    /// The drag from outside was dropped here: the child shows and settles into its place
    /// from where the pointer let it go. Returns its item. Not with a bound model (the
    /// child would not be in it): use [`finish_drop_with`](Self::finish_drop_with).
    pub fn finish_drop(&self) -> Option<AnimatedContainerItem> {
        if self.imp().must_wait() {
            self.imp().later(|c| {
                c.finish_drop();
            });
            return None;
        }
        if self.imp().binding.borrow().is_some() && self.drop_child().is_some() {
            glib::g_critical!("AnimatedContainer", "The container is bound to a model; end the drop with finish_drop_with and add the item to the model");
            self.cancel_drop();
            return None;
        }
        self.imp().end_drop(true)
    }

    /// [`finish_drop`](Self::finish_drop) for a drop of several children
    /// ([`begin_drop_many`](Self::begin_drop_many)): they all show and settle into their
    /// places. Returns their items, in order.
    pub fn finish_drop_many(&self) -> Vec<AnimatedContainerItem> {
        let members = self.imp().drop_members();
        match self.finish_drop() {
            Some(_) => members,
            None => Vec::new(),
        }
    }

    /// The drag from outside was dropped here, and the app adds the dropped child itself:
    /// `insert` gets the position the drop made (the index among the children, not
    /// counting the stand-in; with a bound model, the position in that model) and adds
    /// the item there, to the bound model (a `GListStore` insert, say) or through a relm4
    /// `FactoryVecDeque`. The first child that joins while `insert` runs takes over the
    /// stand-in's place and motion, so it settles from where the pointer let it go,
    /// without a jump (also if a sorted model puts it elsewhere); the stand-in leaves
    /// without a picture. If no child joins, the place closes as in
    /// [`cancel_drop`](Self::cancel_drop). Returns the child that took over.
    ///
    /// ```no_run
    /// # use gtk::{gio, prelude::*};
    /// # fn f(container: &gtk_smth::AnimatedContainer, store: &gio::ListStore, dragged: &gtk::glib::Object) {
    /// // In the drop target's `drop` handler, with the dragged item's data at hand:
    /// container.finish_drop_with(|position| store.insert(position, dragged));
    /// # }
    /// ```
    pub fn finish_drop_with<F: FnOnce(u32)>(&self, insert: F) -> Option<AnimatedContainerItem> {
        if self.imp().must_wait() {
            self.imp().finish_drop_later(Box::new(insert));
            return None;
        }
        self.imp().finish_drop_with(Box::new(insert)).into_iter().next()
    }

    /// [`finish_drop_with`](Self::finish_drop_with) for a drop of several children
    /// ([`begin_drop_many`](Self::begin_drop_many)): `insert` adds them all at the position
    /// (a `GListStore` splice, say), and the children that join take over the stand-ins'
    /// places in order. Returns them, in order.
    pub fn finish_drop_many_with<F: FnOnce(u32)>(&self, insert: F) -> Vec<AnimatedContainerItem> {
        if self.imp().must_wait() {
            self.imp().finish_drop_later(Box::new(insert));
            return Vec::new();
        }
        self.imp().finish_drop_with(Box::new(insert))
    }

    /// The drag from outside left (or was cancelled): its place closes and the widget
    /// leaves the container (no picture of it fades, there was nothing to see).
    pub fn cancel_drop(&self) {
        if self.imp().must_wait() {
            self.imp().later(|c| c.cancel_drop());
            return;
        }
        self.imp().end_drop(false);
    }

    /// In a `drag-out` handler: where the pointer held the child when the drag started,
    /// from the child's top left corner: the hotspot for the drag icon, and for
    /// [`DragReturn`](crate::DragReturn). Not the pointer minus the child's drawn box,
    /// which a layout may have kept on a row (a tab strip does). `None` outside the
    /// handler.
    pub fn drag_out_hotspot(&self) -> Option<(f64, f64)> {
        self.imp().dragged_out_hotspot.get()
    }

    /// In a `drag-out` handler: every child dragged out, in order: the signal's child and
    /// those the layout moved with it (a tab strip's joined tabs, the selected tabs; see
    /// [`AnimatedLayoutManagerImpl::drag_companions`](crate::subclass::prelude::AnimatedLayoutManagerImpl::drag_companions)),
    /// or just the signal's child. Taken away in the handler, none of them leaves a
    /// picture. Empty outside the handler.
    pub fn drag_out_children(&self) -> Vec<AnimatedContainerItem> {
        self.imp().dragged_out_run.borrow().clone()
    }

    /// In a `drag-out` handler: the device that drags the child (a mouse or touchpad's
    /// pointer, or a touchscreen), for `gdk::Drag::begin`, as `GtkDragSource` uses its
    /// gesture's device. Not the seat's pointer: on Wayland a drag starts from the press
    /// or touch that holds it, and a touch drag begun with the pointer has no press to
    /// start from (the compositor ignores it: no drag icon, no drop, no cancel). `None`
    /// outside the handler or for a scripted drag.
    pub fn drag_out_device(&self) -> Option<gdk::Device> {
        let imp = self.imp();
        imp.dragged_out.borrow().as_ref()?;
        imp.drag_gesture.borrow().as_ref()?.device()
    }

    /// The children a drag from outside is making room for (several with
    /// [`begin_drop_many`](Self::begin_drop_many)), in order.
    pub fn drop_children(&self) -> Vec<AnimatedContainerItem> {
        self.imp().slots.borrow().iter().filter(|s| s.placeholder).map(|s| s.item.clone()).collect()
    }

    /// The child a drag from outside is making room for, if one is (the one the pointer
    /// holds, of several).
    pub fn drop_child(&self) -> Option<AnimatedContainerItem> {
        // The slot's flag, not the drag: a layout asked about the new child from inside
        // `begin_drop` (its first size) knows it already.
        let imp = self.imp();
        let held = imp.reorder_drag.borrow().as_ref().filter(|d| d.external).map(|d| d.item.clone());
        let slots = imp.slots.borrow();
        held.filter(|h| slots.iter().any(|s| s.placeholder && &s.item == h)).or_else(|| slots.iter().find(|s| s.placeholder).map(|s| s.item.clone()))
    }

    /// Add a widget drawn above the children that stays in view while they scroll (an
    /// indicator at the view's edge, a "back to top" button): it fills the part of the view
    /// where children that scroll show (see [`visible_area`](Self::visible_area)), aligned
    /// there by its `halign`, `valign` and margins, like a `GtkOverlay` overlay. It isn't a
    /// child for the layout, the selection or keyboard navigation. Layouts add theirs in
    /// `attached` and take them away in `detached`.
    pub fn add_overlay(&self, widget: &impl IsA<gtk::Widget>) {
        if self.imp().must_wait() {
            let widget = widget.as_ref().clone();
            self.imp().later(move |c| c.add_overlay(&widget));
            return;
        }
        let widget = widget.as_ref();
        if widget.parent().is_some() {
            glib::g_critical!("AnimatedContainer", "Can't add an overlay that already has a parent");
            return;
        }
        widget.set_parent(self);
        self.imp().overlays.borrow_mut().push(widget.clone());
        self.queue_allocate();
    }

    /// Take away an overlay added with [`add_overlay`](Self::add_overlay).
    pub fn remove_overlay(&self, widget: &impl IsA<gtk::Widget>) {
        if self.imp().must_wait() {
            let widget = widget.as_ref().clone();
            self.imp().later(move |c| c.remove_overlay(&widget));
            return;
        }
        let widget = widget.as_ref();
        let mut overlays = self.imp().overlays.borrow_mut();
        if let Some(n) = overlays.iter().position(|o| o == widget) {
            overlays.remove(n);
            drop(overlays);
            widget.unparent();
            self.queue_allocate();
        }
    }

    /// The part of the container the scrolling view shows where children that scroll can
    /// be seen: what sticky children cover is left out (see
    /// [`Sticky::cover`](crate::Sticky::cover)). All of the container outside a scrolling
    /// view.
    pub fn visible_area(&self) -> Rect {
        self.imp().visible_area(true)
    }

    /// Where a child is drawn right now.
    pub fn position_of(&self, widget: &impl IsA<gtk::Widget>) -> Option<(f64, f64)> {
        let widget = widget.as_ref();
        self.imp().slots.borrow().iter().find(|s| s.matches(widget)).map(|s| (s.current.x, s.current.y))
    }

    /// Scroll the nearest scrollable ancestor so that the child's final place is in view.
    pub fn scroll_to(&self, widget: &impl IsA<gtk::Widget>) {
        if self.imp().must_wait() {
            let widget = widget.as_ref().clone();
            self.imp().later(move |c| c.scroll_to(&widget));
            return;
        }
        if let Some(item) = self.item_for(widget) {
            self.imp().scroll_to_item(&item);
        }
    }

    /// Moving children drawn from a cached image with software rendering, and images
    /// rendered for that, since the container was made.
    #[doc(hidden)]
    pub fn raster_cache_counts(&self) -> (u64, u64) {
        self.imp().raster_counts.get()
    }

    /// Scaled moving children drawn from a texture kept, textures rendered for them (in
    /// the frame, or with Cairo between frames, counted when first drawn), and scaled
    /// children drawn live, since the container was made.
    #[doc(hidden)]
    pub fn scaled_cache_counts(&self) -> (u64, u64, u64) {
        self.imp().scaled_counts.get()
    }

    /// Average time (ms) per animated frame spent snapshotting the children.
    #[doc(hidden)]
    pub fn avg_snapshot_ms(&self) -> f64 {
        let (us, n) = self.imp().snapshot_us.get();
        if n == 0 { 0.0 } else { us as f64 / n as f64 / 1000.0 }
    }

    /// Whether any child (or a removed child's picture) is still moving.
    pub fn is_animating(&self) -> bool {
        self.imp().moving.get()
    }

    /// For tests: the position in the set and set size last told to screen readers for a
    /// child (`None`: none).
    #[doc(hidden)]
    pub fn accessible_position(&self, widget: &impl IsA<gtk::Widget>) -> Option<(i32, i32)> {
        let imp = self.imp();
        let item = self.item_for(widget)?;
        let k = imp.a11y_items.borrow().iter().position(|i| i == &item)?;
        imp.a11y_positions.borrow().get(k).copied().flatten()
    }

    /// For tests: the animation clock's time (seconds).
    #[doc(hidden)]
    pub fn animation_time(&self) -> f64 {
        self.imp().now()
    }

    /// For tests: how far a child has faded in (1 when fully shown).
    #[doc(hidden)]
    pub fn shown_fraction(&self, widget: &impl IsA<gtk::Widget>) -> Option<f64> {
        let widget = widget.as_ref();
        self.imp().slots.borrow().iter().find(|s| s.matches(widget)).map(|s| fade(s.current_shown).0)
    }

    /// Each picture of `widget` fading out (removed, filtered out or hidden): where it is
    /// drawn (before the shrink) and how visible (0 to 1), for scripted checks.
    #[doc(hidden)]
    pub fn fading_of(&self, widget: &impl IsA<gtk::Widget>) -> Vec<(Rect, f64)> {
        let widget = widget.as_ref();
        let item = self.item_for(widget).map(|i| i.upcast::<gtk::Widget>());
        self.imp()
            .ghosts
            .borrow()
            .iter()
            .filter(|g| g.widget.upgrade().is_some_and(|w| &w == widget || Some(&w) == item.as_ref()))
            .map(|g| (g.current, fade(g.current_shown).0 * g.opacity))
            .collect()
    }

    /// Every picture fading out (of a child, or of where an arriving child came from):
    /// where it is drawn and how visible (0 to 1), for scripted checks.
    #[doc(hidden)]
    pub fn fading_pictures(&self) -> Vec<(Rect, f64)> {
        self.imp().ghosts.borrow().iter().map(|g| (g.current, fade(g.current_shown).0 * g.opacity)).collect()
    }

    /// Children being drawn as they fade out after removal.
    #[doc(hidden)]
    pub fn n_fading(&self) -> usize {
        self.imp().ghosts.borrow().len()
    }

    /// `reorder`: keyboard reordering asks to move `item` to `position`; return true if
    /// the handler did it (otherwise the container does).
    pub fn connect_reorder<F: Fn(&Self, &AnimatedContainerItem, u32) -> bool + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "reorder",
            false,
            glib::closure_local!(move |layout: &Self, item: &AnimatedContainerItem, position: u32| f(layout, item, position)),
        )
    }

    /// `drag-out`: a dragged child was dragged out of the container (with `can-drag-out`
    /// on, where the layout's `drag_position` says
    /// [`DragPosition::Out`](crate::DragPosition::Out); with any layout's default, once the
    /// pointer is well past the visible part); the drag has ended. The handler gets the item and the pointer
    /// (container coordinates). It typically starts a drag and drop (`gdk::Drag::begin`,
    /// with a `GtkDragIcon` showing the child) and takes the child away (from the
    /// container or from its model): a child taken away here leaves no fading picture,
    /// since the drag icon carries it on. Wherever it is dropped, a container's
    /// `GtkDropTarget` makes room for it with [`begin_drop`](Self::begin_drop).
    ///
    /// Give the drag a content type of the app's own (a boxed type or a GObject
    /// subclass, `gdk::ContentProvider::for_value`) and have the drop targets ask for
    /// that type. Such a type has no serializer, so it never becomes a mime type on the
    /// drag offer: other apps can't accept the drag (a string would let any app that
    /// takes text end it as a successful move, and the child would be gone), while a drop
    /// in the same process, in any of its windows, gets the value directly on Wayland and
    /// X11. Offer text only as an extra format, if the app really wants to export the
    /// child, and then as a copy rather than a move.
    pub fn connect_drag_out<F: Fn(&Self, &AnimatedContainerItem, f64, f64) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "drag-out",
            false,
            glib::closure_local!(move |container: &Self, item: &AnimatedContainerItem, x: f64, y: f64| f(container, item, x, y)),
        )
    }

    /// Move a child one keyboard step, as Alt+Shift+arrows do for the focused child: to
    /// where the layout's `reorder_target` says, through the `reorder` signal, announced
    /// to screen readers once it lands. For a layout's or app's own keys (a tab strip
    /// moves the selected tab with Ctrl+Shift+Page Up). True if it moved (or will, through
    /// a handler).
    pub fn reorder_step(&self, widget: &impl IsA<gtk::Widget>, step: Navigation) -> bool {
        if self.imp().must_wait() {
            let widget = widget.as_ref().clone();
            self.imp().later(move |c| {
                c.reorder_step(&widget, step);
            });
            return false;
        }
        let imp = self.imp();
        if !imp.features.get().contains(LayoutFeatures::REORDER) {
            return false;
        }
        match self.item_for(widget) {
            Some(item) => imp.reorder_step(&item, step),
            None => false,
        }
    }

    /// `child-activated`: a child was activated (click, double click, Enter, Space).
    pub fn connect_child_activated<F: Fn(&Self, &AnimatedContainerItem) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "child-activated",
            false,
            glib::closure_local!(move |layout: &Self, item: &AnimatedContainerItem| f(layout, item)),
        )
    }

    // Selection (like GtkFlowBox).

    /// `selected-children-changed`: the selection changed.
    pub fn connect_selected_children_changed<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure("selected-children-changed", false, glib::closure_local!(move |layout: &Self| f(layout)))
    }

    /// The selected items, in child order (hidden ones included, as in GtkFlowBox).
    pub fn selected_children(&self) -> Vec<AnimatedContainerItem> {
        self.imp().items().into_iter().filter(|i| i.is_selected()).collect()
    }

    /// Select a child (the app's widget or its item); in single and browse mode the
    /// others are unselected.
    pub fn select_child(&self, widget: &impl IsA<gtk::Widget>) {
        if let Some(item) = self.item_for(widget) {
            self.imp().select_child_internal(&item);
        }
    }

    /// Unselect a child (the app's widget or its item).
    pub fn unselect_child(&self, widget: &impl IsA<gtk::Widget>) {
        if let Some(item) = self.item_for(widget) {
            self.imp().unselect_child_internal(&item);
        }
    }

    /// Select every shown child (multiple mode only).
    pub fn select_all(&self) {
        let imp = self.imp();
        if imp.effective_selection_mode() == gtk::SelectionMode::Multiple && imp.select_all_between(None, None, false) {
            imp.selection_changed();
        }
    }

    /// Unselect every child (not in browse mode, which always keeps one).
    pub fn unselect_all(&self) {
        let imp = self.imp();
        if imp.effective_selection_mode() != gtk::SelectionMode::Browse && imp.unselect_all_internal() {
            imp.selection_changed();
        }
    }

    /// Items in child order.
    pub fn layout_children_items(&self) -> Vec<AnimatedContainerItem> {
        self.imp().items()
    }

    /// Activation of an item (its `activate` signal: Enter, Space): select it, focus it,
    /// emit `child-activated`.
    pub(crate) fn activate_item(&self, item: &AnimatedContainerItem) {
        if self.imp().index_of(item.upcast_ref()).is_some() {
            self.imp().select_and_activate(item);
        }
    }

    // List model.

    /// Fill the container from `model` and keep it in sync, like `GtkFlowBox::bind_model`:
    /// `create_widget_func` makes the widget for an item (return an `AnimatedContainerItem`
    /// to set its span). The current children are removed; `None` unbinds. While bound,
    /// change the model rather than the container (the mutators refuse).
    pub fn bind_model<F: Fn(&glib::Object) -> gtk::Widget + 'static>(&self, model: Option<&impl IsA<gio::ListModel>>, create_widget_func: F) {
        if self.imp().must_wait() {
            let model = model.map(|m| m.as_ref().clone());
            self.imp().later(move |c| c.bind_model(model.as_ref(), create_widget_func));
            return;
        }
        let model = model.map(|m| m.as_ref().clone());
        let create: CreateWidget = Rc::new(create_widget_func);
        self.imp().bind_model(model, Some(create));
    }

    /// Unbind the model (the children are removed), like `bind_model(NULL, ...)`.
    pub fn unbind_model(&self) {
        if self.imp().must_wait() {
            self.imp().later(|c| c.unbind_model());
            return;
        }
        self.imp().bind_model(None, None);
    }

    /// The bound model, if any.
    pub fn model(&self) -> Option<gio::ListModel> {
        self.imp().binding.borrow().as_ref().map(|b| b.model.clone())
    }

    /// Ask for `widget` to move to `position`, through the `reorder` signal, as keyboard
    /// reordering does: for an app's own drag to reorder, so a bound model (or a handler
    /// that keeps the order elsewhere) is updated the same way. True if someone moved it.
    pub fn request_reorder(&self, widget: &impl IsA<gtk::Widget>, position: u32) -> bool {
        if self.imp().must_wait() {
            let widget = widget.as_ref().clone();
            self.imp().later(move |c| {
                c.request_reorder(&widget, position);
            });
            return false;
        }
        match self.item_for(widget) {
            Some(item) => self.emit_by_name::<bool>("reorder", &[&item, &position]),
            None => false,
        }
    }

    // Scripted runs and tests: the same paths as the gestures, without input devices.

    /// A click at a point (container coordinates), as the click gesture handles it.
    #[doc(hidden)]
    pub fn script_click(&self, x: f64, y: f64, n_press: i32, modifiers: gdk::ModifierType) {
        if self.imp().must_wait() {
            self.imp().later(move |c| c.script_click(x, y, n_press, modifiers));
            return;
        }
        let imp = self.imp();
        imp.press(n_press, x, y, modifiers);
        if let Some(item) = imp.release_target(x, y) {
            imp.click(&item, modifiers.contains(gdk::ModifierType::CONTROL_MASK), modifiers.contains(gdk::ModifierType::SHIFT_MASK));
        }
        imp.pressed.take();
    }

    /// A rubber band from `from`: `script_rubberband_to` moves its end, `script_rubberband_end`
    /// lets go (or cancels, like Escape).
    #[doc(hidden)]
    pub fn script_rubberband_begin(&self, from: (f64, f64), modifiers: gdk::ModifierType) {
        if self.imp().must_wait() {
            self.imp().later(move |c| c.script_rubberband_begin(from, modifiers));
            return;
        }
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
        if self.imp().must_wait() {
            self.imp().later(move |c| c.script_rubberband_to(to));
            return;
        }
        self.imp().rubberband_update(to.0, to.1);
    }

    #[doc(hidden)]
    pub fn script_rubberband_end(&self, apply: bool) {
        if self.imp().must_wait() {
            self.imp().later(move |c| c.script_rubberband_end(apply));
            return;
        }
        self.imp().rubberband_end(apply);
    }

    /// A press for a drag to reorder at `from` (container coordinates): true if it is on
    /// a child of a `reorderable` container. `script_drag_to` moves the pointer,
    /// `script_drag_end` lets go (`drop`) or cancels like Escape.
    #[doc(hidden)]
    pub fn script_drag_begin(&self, from: (f64, f64)) -> bool {
        if self.imp().must_wait() {
            self.imp().later(move |c| {
                c.script_drag_begin(from);
            });
            return false;
        }
        self.imp().reorder_drag_begin(from.0, from.1)
    }

    #[doc(hidden)]
    pub fn script_drag_to(&self, to: (f64, f64)) {
        if self.imp().must_wait() {
            self.imp().later(move |c| c.script_drag_to(to));
            return;
        }
        self.imp().reorder_drag_update(to.0, to.1);
    }

    #[doc(hidden)]
    pub fn script_drag_end(&self, drop: bool) {
        if self.imp().must_wait() {
            self.imp().later(move |c| c.script_drag_end(drop));
            return;
        }
        self.imp().reorder_drag_end(drop);
    }

    /// The rubber band's rectangle while one is dragged.
    #[doc(hidden)]
    pub fn rubberband_rect(&self) -> Option<Rect> {
        self.imp().rubberband.borrow().as_ref().map(|b| b.rect())
    }
}

/// What `introspect` reads of a container (feature `introspect`).
#[cfg(feature = "introspect")]
impl AnimatedContainer {
    /// Anything moving, fading or held under the pointer.
    pub(crate) fn introspect_busy(&self) -> bool {
        let imp = self.imp();
        imp.moving.get() || !imp.ghosts.borrow().is_empty() || imp.slots.borrow().iter().any(|s| !s.settled || s.pinned.is_some() || s.follow.is_some())
    }

    /// Its moving children and the pictures of removed ones, in `root`'s coordinates.
    pub(crate) fn introspect_motions(&self, root: &gtk::Widget, out: &mut Vec<crate::introspect::Motion>) {
        use crate::introspect::{Motion, MotionKind, to_root};
        let imp = self.imp();
        let me = self.upcast_ref::<gtk::Widget>();
        let now = imp.now();
        for s in imp.slots.borrow().iter() {
            let held = s.pinned.is_some() || s.follow.is_some() || s.placeholder;
            if s.settled && !held {
                continue;
            }
            let kind = if held {
                MotionKind::Dragged
            } else if s.flying.is_some() || s.arrival.is_some() {
                MotionKind::Arrive
            } else if s.current_shown < SHOWN - 1e-6 {
                MotionKind::Enter
            } else if s.geo.is_settled(now) && s.crossfade.borrow().is_some() {
                MotionKind::ContentFade
            } else {
                MotionKind::Glide
            };
            let mut m = Motion::new(kind, self);
            // (The container's child: the item, which is the widget the app added unless
            // the container wrapped that.)
            m.widget = Some(s.item.clone().upcast());
            m.model_item = s.model_item.clone();
            if !s.placeholder {
                m.drawn = to_root(me, root, s.drawn_bounds());
            }
            let t = s.target();
            m.target = to_root(me, root, Rect { x: t.x + s.offset.0, y: t.y + s.offset.1, ..t });
            m.opacity = s.current_opacity * fade(s.current_shown).0;
            out.push(m);
        }
        for g in imp.ghosts.borrow().iter() {
            let mut m = Motion::new(MotionKind::Leave, self);
            m.widget = g.widget.upgrade();
            m.drawn = to_root(me, root, g.current);
            m.opacity = fade(g.current_shown).0 * g.opacity;
            out.push(m);
        }
    }

    /// The model item a bound container's child shows, and its position in the model.
    pub(crate) fn introspect_model_item(&self, item: &AnimatedContainerItem) -> Option<(glib::Object, u32)> {
        let object = self.imp().slots.borrow().iter().find(|s| &s.item == item)?.model_item.clone()?;
        let model = self.model()?;
        let position = (0..model.n_items()).find(|&k| model.item(k).as_ref() == Some(&object))?;
        Some((object, position))
    }
}

#[cfg(test)]
mod tests {
    /// A drawing at the container's origin (no allocation transform, so GTK adds no
    /// transform node) keeps a transform of its own; elsewhere GTK's is taken off.
    #[test]
    fn own_drawing_under_the_allocation() {
        use gtk::{gdk, graphene, gsk};
        let color: gsk::RenderNode = gsk::ColorNode::new(&gdk::RGBA::RED, &graphene::Rect::new(0.0, 0.0, 10.0, 10.0)).upcast();
        let rotated = gsk::Transform::new().rotate(30.0);
        let own: gsk::RenderNode = gsk::TransformNode::new(&color, Some(&rotated)).upcast();
        let identity = gsk::Transform::new().translate(&graphene::Point::new(0.0, 0.0));
        assert_eq!(super::own_drawing(&own, &identity).map(|n| n.as_ptr()), Some(own.as_ptr()), "kept with its own transform");
        let moved = gsk::Transform::new().translate(&graphene::Point::new(4.0, 5.0));
        let by_gtk: gsk::RenderNode = gsk::TransformNode::new(&own, Some(&moved)).upcast();
        assert_eq!(super::own_drawing(&by_gtk, &moved).map(|n| n.as_ptr()), Some(own.as_ptr()), "GTK's transform taken off");
        assert!(super::own_drawing(&color, &moved).is_none());
    }

    use super::*;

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
