//! `AnimatedLayoutManager`: the public, pluggable layout of an `AnimatedContainer`.
//!
//! `AnimatedContainer` is a container that animates whatever its layout decides. The layout
//! is an object of its own, like `GtkLayoutManager` for GTK widgets or
//! `RecyclerView.LayoutManager` on Android: one container, and the layout can be swapped
//! at run time (`AnimatedContainer:layout`), which animates like any other change. The
//! container keeps the shared machinery (springs and retargeting, size modes, the removal
//! fade, selection, the rubber band, keyboard, drag to reorder, accessibility,
//! `bind_model`, filter and sort); the layout only answers questions:
//!
//! - **Size.** `request_mode` and `measure` in both orientations, minimum and natural,
//!   for a given size or not (height-for-width, width-for-height, constant size).
//! - **Placement.** `allocate` turns the container's size into one `ChildPlacement` per
//!   child: the child's box, a full 2D transform (translation, rotation, scale, skew,
//!   with a pivot) plus a 3D tilt and perspective, its opacity and its drawing order. The
//!   container animates every one of them with its springs and retargets them mid-flight.
//!   The `Arrangement` it returns can also ask for scroll snapping and name the
//!   arrangement, so a switch between two arrangements animates even when it comes with a
//!   resize (a resize alone doesn't animate, like in every stock container). A placement
//!   can be sticky (`Sticky`, like CSS `position: sticky`): it stays in view while the
//!   view scrolls, without animating the scroll.
//! - **Timing.** `motion` can give the layout's own curves (the tab strip times itself
//!   like libadwaita); the app's spring or curve on the container overrides it.
//! - **Drawing.** `snapshot_below` draws decorations at the children's drawn places,
//!   `children_mask` masks the scrolling children (edge fades).
//! - **Keyboard.** `navigate` picks the next child for a direction, Home/End and pages;
//!   the default steps through the order left and right and goes to the nearest child up
//!   and down, on the children's final places.
//! - **Order.** `settle_order` can ask for another order before anything is laid out
//!   (a tab strip keeps its joined tabs together): the container gets there through
//!   `reorder` (a bound model follows) before the frame's layout pass.
//! - **Accessibility.** The container's role and the children's roles, whether children
//!   get a position in a set, and which (`accessible_positions`: a header can stay out).
//! - **Features.** Which tile features the layout wants: selection, the rubber band, drag
//!   and keyboard reordering, spans, list semantics. A layout that leaves one out doesn't
//!   get it.
//! - **Dragging.** `reorder_target` (where a dragged or keyboard-moved child goes) and
//!   `drag_position` (where a dragged child is drawn, or that it left the container).
//!   Whether a child may leave is the container's `can-drag-out` (off by default, kept
//!   across layout swaps, like `reorderable`); where "out" is belongs to the layout: the
//!   default `drag_position` ends a drag that goes well past the container's visible part
//!   (`ReorderContext::is_dragged_out`) in the container's `drag-out` signal, where the
//!   app starts a drag and drop, and a layout's own can move that line or refuse (a tab
//!   strip's pinned tabs never leave). A child dragged in from outside makes room through
//!   the same `reorder_target` (`AnimatedContainer::begin_drop`).
//!
//! A layout sees only the children that take space (hidden and filtered-out children are
//! left out), in order, through `LayoutChildren`, which measures them and hands out the
//! per-child data the container keeps on each `AnimatedContainerItem` (`column-span`,
//! `row-span`, `featured`, or anything the app sets on its own widget). Coordinates are
//! the container's content box; the container mirrors the result for right-to-left
//! unless the layout says it mirrors itself.
//!
//! Writing one in Rust: subclass `AnimatedLayoutManager` and implement
//! `AnimatedLayoutManagerImpl` (see `RadialLayout` in the `tiles-prototype` demo, which
//! uses nothing but this interface). Every built-in layout (`GridLayout`, `FlowLayout`,
//! `ListLayout`, `MasonryLayout`, `FeaturedLayout`, `PaneLayout`) is written the same way.

use std::cell::RefCell;

use gtk::{glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::animated_container::AnimatedContainer;
use crate::animated_container_item::AnimatedContainerItem;
use crate::motion::Curve;

/// A rectangle in the container's content box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

impl Rect {
    /// A rectangle from its left and top edge, width and height.
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// Whether the point is inside (the right and bottom edges are outside).
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// Whether the two overlap.
    pub fn intersects(&self, other: &Rect) -> bool {
        self.x < other.x + other.w && other.x < self.x + self.w && self.y < other.y + other.h && other.y < self.y + self.h
    }

    /// The smallest rectangle around both.
    pub fn union(&self, other: &Rect) -> Rect {
        let (x0, y0) = (self.x.min(other.x), self.y.min(other.y));
        let (x1, y1) = ((self.x + self.w).max(other.x + other.w), (self.y + self.h).max(other.y + other.h));
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

mod features {
    // The items `glib::flags` generates; the type and every flag are documented.
    #![allow(missing_docs)]
    use gtk::glib;

    /// What a layout wants from the container beyond placing children. Built-in tile layouts
    /// want all of it; a layout that leaves something out doesn't get it.
    #[glib::flags(name = "SmthLayoutFeatures")]
    pub enum LayoutFeatures {
        /// Children can be selected (clicks, keyboard, `select_child`, `:selected`, the
        /// accessible `selected` state). Without it the container acts as with
        /// `selection-mode` none; activation still works.
        #[flags_value(name = "selection", nick = "selection")]
        SELECTION = 1 << 0,
        /// A drag from a gap selects by area (with `SELECTION` and multiple selection).
        #[flags_value(name = "rubberband", nick = "rubberband")]
        RUBBERBAND = 1 << 1,
        /// Children can be moved with Alt+Shift+arrows, and dragged (with `reorderable`).
        #[flags_value(name = "reorder", nick = "reorder")]
        REORDER = 1 << 2,
        /// The layout uses the items' `column-span` and `row-span` (and `featured`), so it is
        /// worth showing controls for them. Informational: the container doesn't need it.
        #[flags_value(name = "spans", nick = "spans")]
        SPANS = 1 << 3,
        /// Children get their position in the set and the set size (`posinset` / `setsize`),
        /// as list items and grid cells do.
        #[flags_value(name = "list-semantics", nick = "list-semantics")]
        LIST_SEMANTICS = 1 << 4,
    }
}
/// What a layout wants from the container beyond placing children (a set of flags, the
/// GType `SmthLayoutFeatures`): [`SELECTION`](LayoutFeatures::SELECTION),
/// [`RUBBERBAND`](LayoutFeatures::RUBBERBAND), [`REORDER`](LayoutFeatures::REORDER),
/// [`SPANS`](LayoutFeatures::SPANS) and [`LIST_SEMANTICS`](LayoutFeatures::LIST_SEMANTICS).
/// Built-in tile layouts want all of it; a layout that leaves something out doesn't get it.
pub use features::LayoutFeatures;

impl Default for LayoutFeatures {
    fn default() -> Self {
        LayoutFeatures::all()
    }
}

/// A child's transform on top of its box, applied around `origin` (fractions of the box,
/// 0.5 is the centre) in this order: translate, perspective, tilt (`rotation_x`, then
/// `rotation_y`), rotate, skew, scale. That covers every 2D affine transform
/// (`from_affine`), plus a 3D tilt. Every field is animated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChildTransform {
    /// Horizontal shift, pixels.
    pub translate_x: f64,
    /// Vertical shift, pixels.
    pub translate_y: f64,
    /// Degrees, clockwise.
    pub rotation: f64,
    /// Horizontal scale (1: none).
    pub scale_x: f64,
    /// Vertical scale (1: none).
    pub scale_y: f64,
    /// Horizontal skew, degrees.
    pub skew_x: f64,
    /// Vertical skew, degrees.
    pub skew_y: f64,
    /// Tilt around the horizontal axis (3D), degrees.
    pub rotation_x: f64,
    /// Tilt around the vertical axis (3D), degrees.
    pub rotation_y: f64,
    /// Distance of the viewer for the 3D tilt, in pixels; 0 is none.
    pub perspective: f64,
    /// The pivot's horizontal position, a fraction of the box's width (0.5: the middle).
    pub origin_x: f64,
    /// The pivot's vertical position, a fraction of the box's height (0.5: the middle).
    pub origin_y: f64,
}

impl Default for ChildTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl ChildTransform {
    /// No transform, pivot in the middle.
    pub const IDENTITY: ChildTransform = ChildTransform {
        translate_x: 0.0,
        translate_y: 0.0,
        rotation: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        skew_x: 0.0,
        skew_y: 0.0,
        rotation_x: 0.0,
        rotation_y: 0.0,
        perspective: 0.0,
        origin_x: 0.5,
        origin_y: 0.5,
    };

    /// Turned by `degrees` around the centre.
    pub fn rotated(degrees: f64) -> Self {
        Self { rotation: degrees, ..Self::IDENTITY }
    }

    /// Scaled around the centre.
    pub fn scaled(scale: f64) -> Self {
        Self { scale_x: scale, scale_y: scale, ..Self::IDENTITY }
    }

    /// Nothing but the identity (the pivot doesn't matter then).
    pub fn is_identity(&self) -> bool {
        Self { origin_x: 0.5, origin_y: 0.5, ..*self } == Self::IDENTITY
    }

    /// Any 2D affine transform, as GTK and cairo write it (`x' = xx·x + xy·y + x0`,
    /// `y' = yx·x + yy·y + y0`), relative to the box's top left corner: decomposed into
    /// translation, rotation, skew and scale (the CSS way), so it can be animated.
    pub fn from_affine(xx: f64, yx: f64, xy: f64, yy: f64, x0: f64, y0: f64) -> Self {
        let (mut a, mut b, mut c, mut d) = (xx, yx, xy, yy);
        let mut sx = a.hypot(b);
        if sx != 0.0 {
            a /= sx;
            b /= sx;
        }
        let mut shear = a * c + b * d;
        c -= a * shear;
        d -= b * shear;
        let sy = c.hypot(d);
        if sy != 0.0 {
            shear /= sy;
        }
        // A flip: fold it into the x scale.
        if xx * yy - yx * xy < 0.0 {
            a = -a;
            b = -b;
            shear = -shear;
            sx = -sx;
        }
        Self {
            translate_x: x0,
            translate_y: y0,
            rotation: b.atan2(a).to_degrees(),
            scale_x: sx,
            scale_y: sy,
            skew_x: shear.atan().to_degrees(),
            origin_x: 0.0,
            origin_y: 0.0,
            ..Self::IDENTITY
        }
    }

    /// The transform for a box of `w` × `h` at the origin (the box's own coordinates).
    pub fn to_gsk(&self, w: f64, h: f64) -> gsk::Transform {
        let (ox, oy) = ((self.origin_x * w) as f32, (self.origin_y * h) as f32);
        let mut t = gsk::Transform::new().translate(&graphene::Point::new(ox + self.translate_x as f32, oy + self.translate_y as f32));
        if self.perspective > 0.0 {
            t = t.perspective(self.perspective as f32);
        }
        if self.rotation_x != 0.0 {
            t = t.rotate_3d(self.rotation_x as f32, &graphene::Vec3::x_axis());
        }
        if self.rotation_y != 0.0 {
            t = t.rotate_3d(self.rotation_y as f32, &graphene::Vec3::y_axis());
        }
        if self.rotation != 0.0 {
            t = t.rotate(self.rotation as f32);
        }
        if self.skew_x != 0.0 || self.skew_y != 0.0 {
            t = t.skew(self.skew_x as f32, self.skew_y as f32);
        }
        if self.scale_x != 1.0 || self.scale_y != 1.0 {
            t = t.scale(self.scale_x as f32, self.scale_y as f32);
        }
        t.translate(&graphene::Point::new(-ox, -oy))
    }

    /// The same transform seen in a mirror (right to left).
    pub fn mirrored(&self) -> Self {
        Self {
            translate_x: -self.translate_x,
            rotation: -self.rotation,
            skew_x: -self.skew_x,
            skew_y: -self.skew_y,
            rotation_y: -self.rotation_y,
            origin_x: 1.0 - self.origin_x,
            ..*self
        }
    }
}

/// Placement by the scroll position, like CSS `position: sticky`: a child that would
/// scroll past the view's edge stays at a distance from it instead (pinned tabs, the
/// header of a section). It is not animated: as the view scrolls the child stays put at
/// once, while changes of its place (moves, opening, closing) still animate on top.
///
/// Distances are measured as the child's own position is: from where the content starts
/// when the view is scrolled to its start (the container's padding included), so a child
/// with `start` equal to its own position keeps its place on screen. In layout
/// coordinates, before mirroring (`start` is the left edge; the container mirrors it for
/// right to left). Outside a scrolling view it changes nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sticky {
    /// The direction it sticks in (the view's scrolling direction).
    pub orientation: gtk::Orientation,
    /// Stays at least this far from the view's start edge (CSS `left` / `top`).
    pub start: Option<f64>,
    /// Stays at least this far from the view's end edge (CSS `right` / `bottom`).
    pub end: Option<f64>,
    /// It doesn't leave this span along `orientation` (from, to; layout coordinates), like
    /// a CSS sticky box doesn't leave its containing block: the next section's header
    /// pushes this one out.
    pub within: Option<(f64, f64)>,
    /// Children that scroll are hidden where it covers them, while it sticks: not drawn
    /// under it (it may be see-through) and not hit by the pointer. The number is how far
    /// past its far edge the hidden part reaches (the spacing to the next child, say);
    /// from the view's edge to there nothing that scrolls shows. `None`: they scroll
    /// under it, as in CSS.
    pub cover: Option<f64>,
}

impl Sticky {
    /// Stays at least `inset` from the view's start edge in `orientation`.
    pub fn start(orientation: gtk::Orientation, inset: f64) -> Self {
        Self { orientation, start: Some(inset), end: None, within: None, cover: None }
    }

    /// Stays at least `inset` from the view's end edge in `orientation`.
    pub fn end(orientation: gtk::Orientation, inset: f64) -> Self {
        Self { orientation, start: None, end: Some(inset), within: None, cover: None }
    }

    /// Kept inside a span (see [`within`](Self::within)).
    pub fn within(self, from: f64, to: f64) -> Self {
        Self { within: Some((from, to)), ..self }
    }

    /// Hides the children that scroll where it covers them (see [`cover`](Self::cover)).
    pub fn covering(self, margin: f64) -> Self {
        Self { cover: Some(margin), ..self }
    }

    /// How far a child with box `rect` is moved along its orientation while the view's
    /// sticky edges are `lo` and `hi` (the view's edges, shifted inwards by the container's
    /// padding).
    pub(crate) fn offset(&self, rect: Rect, lo: f64, hi: f64) -> f64 {
        let (pos, size) = match self.orientation {
            gtk::Orientation::Horizontal => (rect.x, rect.w),
            _ => (rect.y, rect.h),
        };
        let mut forward = self.start.map_or(0.0, |inset| (lo + inset - pos).max(0.0));
        let mut back = self.end.map_or(0.0, |inset| (hi - inset - size - pos).min(0.0));
        if let Some((from, to)) = self.within {
            forward = forward.min((to - size - pos).max(0.0));
            back = back.max((from - pos).min(0.0));
        }
        forward + back
    }

    /// The same in a mirror (right to left), for a container `width` wide.
    pub(crate) fn mirrored(&self, width: f64) -> Self {
        if self.orientation != gtk::Orientation::Horizontal {
            return *self;
        }
        Self { start: self.end, end: self.start, within: self.within.map(|(a, b)| (width - b, width - a)), ..*self }
    }
}

/// Where one child goes: its box (the size it is allocated, in the container's content
/// box), a transform on top, its opacity, its drawing order (higher on top; equal ones
/// in child order), and optionally placement by the scroll position ([`Sticky`]; sticky
/// children are drawn above the others). All but the stickiness is animated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChildPlacement {
    /// The child's box (it is allocated this size).
    pub rect: Rect,
    /// Drawn with this transform on top of the box.
    pub transform: ChildTransform,
    /// 0 to 1.
    pub opacity: f64,
    /// Drawing order: higher on top.
    pub z: i32,
    /// Placed by the scroll position (`None`: scrolls with the content).
    pub sticky: Option<Sticky>,
}

impl ChildPlacement {
    /// A plain box: no transform, opaque, drawing order 0, scrolls with the content.
    pub fn new(rect: Rect) -> Self {
        Self { rect, transform: ChildTransform::IDENTITY, opacity: 1.0, z: 0, sticky: None }
    }

    /// Placed by the scroll position.
    pub fn with_sticky(self, sticky: Sticky) -> Self {
        Self { sticky: Some(sticky), ..self }
    }

    /// With this transform.
    pub fn with_transform(self, transform: ChildTransform) -> Self {
        Self { transform, ..self }
    }

    /// With this opacity.
    pub fn with_opacity(self, opacity: f64) -> Self {
        Self { opacity, ..self }
    }

    /// With this drawing order.
    pub fn with_z(self, z: i32) -> Self {
        Self { z, ..self }
    }
}

/// What `allocate` returns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrangement {
    /// One per child, in the order of `LayoutChildren`.
    pub placements: Vec<ChildPlacement>,
    /// Names the arrangement (say, side by side or a scrolling row). When it changes the
    /// change animates even if the container was resized at the same time; a resize
    /// that keeps it doesn't animate, as in stock containers.
    pub key: u64,
    /// Snap scrolling in this direction: when scrolling stops, the view settles with a
    /// child's start edge on its start edge (like CSS `scroll-snap-align: start`).
    pub snap: Option<gtk::Orientation>,
    /// The layout's drawing depends on the scroll position (a mask that fades the
    /// children at the view's edges, decorations that stay in view): the container draws
    /// again whenever the view scrolls. (Sticky children and overlays are placed again
    /// anyway.)
    pub follows_scroll: bool,
}

impl Arrangement {
    /// These placements, key 0, no snapping.
    pub fn new(placements: Vec<ChildPlacement>) -> Self {
        Self { placements, ..Self::default() }
    }

    /// Plain boxes, nothing else.
    pub fn from_rects(rects: impl IntoIterator<Item = Rect>) -> Self {
        Self::new(rects.into_iter().map(ChildPlacement::new).collect())
    }
}

/// A keyboard step the layout answers (the cursor keys move the focus with it, Alt+Shift
/// with them moves the focused child).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Navigation {
    /// Screen directions (the container passes Left and Right as seen; the default
    /// mirrors the order for right to left).
    Left,
    /// The child to the right.
    Right,
    /// The child above.
    Up,
    /// The child below.
    Down,
    /// Home: the first child.
    Start,
    /// End: the last child.
    End,
    /// Page Up, along the layout's orientation.
    PageBackward,
    /// Page Down, along the layout's orientation.
    PageForward,
}

/// What `navigate` gets: the children's final places (in the order of `LayoutChildren`,
/// in the container's content box, mirrored for right to left), `None` for a child that
/// can't take the step's target (an insensitive child, for the cursor).
pub struct NavigationContext<'a> {
    /// The children's final boxes (`None`: can't be a target).
    pub rects: &'a [Option<Rect>],
    /// Right to left.
    pub rtl: bool,
    /// The visible size of the scrolling view along the layout's orientation (a page).
    pub page: f64,
    /// The layout's main direction.
    pub orientation: gtk::Orientation,
}

/// The default navigation: Left and Right step through the order (mirrored for right to
/// left), Up and Down go to the nearest child above or below (preferring one that
/// overlaps it horizontally, then the closest centre), Home and End to the first and
/// last child, a page to the furthest child at most a page away along the orientation
/// (at least one step).
pub fn default_navigate(cx: &NavigationContext, from: usize, step: Navigation) -> Option<usize> {
    let rects = cx.rects;
    let shown: Vec<usize> = (0..rects.len()).filter(|&n| rects[n].is_some()).collect();
    let to = match step {
        Navigation::Start => *shown.first()?,
        Navigation::End => *shown.last()?,
        Navigation::Left | Navigation::Right => {
            let k = shown.iter().position(|&n| n == from)?;
            let back = (step == Navigation::Left) != cx.rtl;
            if back { shown[k.checked_sub(1)?] } else { *shown.get(k + 1)? }
        }
        Navigation::Up | Navigation::Down => nearest_across(rects, &shown, from, step == Navigation::Up, false)?,
        Navigation::PageBackward | Navigation::PageForward => {
            let horizontal = cx.orientation == gtk::Orientation::Horizontal;
            let back = step == Navigation::PageBackward;
            let cur = rects.get(from).copied().flatten()?;
            let along = |r: &Rect| if horizontal { r.x } else { r.y };
            let across = |r: &Rect| if horizontal { r.y + r.h / 2.0 } else { r.x + r.w / 2.0 };
            let within = |r: &Rect| {
                if back {
                    along(r) < along(&cur) - 0.5 && along(r) >= along(&cur) - cx.page
                } else {
                    along(r) > along(&cur) + 0.5 && along(r) <= along(&cur) + cx.page
                }
            };
            let far = shown
                .iter()
                .filter_map(|&n| rects[n].filter(within).map(|r| (n, r)))
                .min_by_key(|(_, r)| ((if back { along(r) } else { -along(r) }).round() as i64, (across(r) - across(&cur)).abs().round() as i64))
                .map(|(n, _)| n);
            far.or_else(|| nearest_across(rects, &shown, from, back, horizontal))?
        }
    };
    (to != from).then_some(to)
}

/// The nearest child before (`back`) or after `from` along an axis (vertical, or
/// horizontal with `horizontal`), preferring one that overlaps it across the axis, then
/// the smallest gap, then the closest centre.
fn nearest_across(rects: &[Option<Rect>], shown: &[usize], from: usize, back: bool, horizontal: bool) -> Option<usize> {
    let cur = rects.get(from).copied().flatten()?;
    // Work in (along, across) terms.
    let flip = |r: &Rect| if horizontal { Rect { x: r.y, y: r.x, w: r.h, h: r.w } } else { *r };
    let c = flip(&cur);
    let overlap = |r: &Rect| r.x < c.x + c.w && c.x < r.x + r.w;
    let center_d = |r: &Rect| ((r.x + r.w / 2.0) - (c.x + c.w / 2.0)).abs();
    shown
        .iter()
        .filter(|&&n| n != from)
        .filter_map(|&n| {
            let r = flip(&rects[n]?);
            let gap = if back { c.y - (r.y + r.h) } else { r.y - (c.y + c.h) };
            (gap > -0.5).then_some((n, (!overlap(&r), gap.round() as i64, center_d(&r).round() as i64)))
        })
        .min_by_key(|(_, key)| *key)
        .map(|(n, _)| n)
}

/// What a reorder asks the layout: where the moving child goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReorderKind {
    /// A drag: the child is drawn at `drawn` (after [`drag_position`](AnimatedLayoutManagerImpl::drag_position)),
    /// the pointer is at `pointer` (container coordinates). `last_swap` is the child it
    /// last took the place of, for the default rule's hysteresis.
    Drag {
        /// Where the dragged child is drawn (or would be, for `drag_position`).
        drawn: Rect,
        /// The pointer.
        pointer: (f64, f64),
        /// The child (an index into all children) it last swapped with, if the pointer
        /// hasn't left it since.
        last_swap: Option<usize>,
    },
    /// A keyboard step (Alt+Shift+arrows, or a layout's own keys). `navigated` is what
    /// [`navigate`](AnimatedLayoutManagerImpl::navigate) answers for it, as an index into
    /// all children: the default target.
    Step {
        /// The step.
        step: Navigation,
        /// The default target.
        navigated: Option<usize>,
    },
}

/// What [`reorder_target`](AnimatedLayoutManagerImpl::reorder_target) and
/// [`drag_position`](AnimatedLayoutManagerImpl::drag_position) get. Unlike
/// [`NavigationContext`], indices are into *all* the container's children, in child order
/// (the `reorder` signal's positions), so a layout can move a child past children it
/// hides (a collapsed group). Rectangles are final places in container coordinates,
/// mirrored for right to left; `None` for children that take no space.
pub struct ReorderContext<'a> {
    /// Every child's item, in child order.
    pub items: &'a [AnimatedContainerItem],
    /// Every child's final box (`None`: takes no space).
    pub rects: &'a [Option<Rect>],
    /// The child being moved.
    pub moving: usize,
    /// A drag or a keyboard step.
    pub kind: ReorderKind,
    /// Right to left.
    pub rtl: bool,
    /// The part of the container the scrolling view shows (all of it outside one).
    pub visible: Rect,
    /// The part of `visible` where children that scroll show: what sticky children cover
    /// is left out (see [`Sticky::cover`]).
    pub scroll_area: Rect,
    /// The container's `can-drag-out`: whether a child may be dragged out at all. While
    /// it is off, [`is_dragged_out`](Self::is_dragged_out) is false and the container
    /// ignores a [`DragPosition::Out`].
    pub can_drag_out: bool,
}

/// How far past the visible part of the container (in multiples of GTK's drag threshold)
/// the pointer has to go before a drag counts as dragged out: four times, as in
/// `AdwTabBox`, so 32 px with GTK's default threshold.
pub(crate) const DRAG_OUT_FACTOR: f64 = 4.0;

impl ReorderContext<'_> {
    /// Whether a drag's pointer is well outside the part of the container the view shows
    /// (more than four times GTK's drag threshold past [`visible`](Self::visible) on any
    /// side): the default rule for [`DragPosition::Out`]. False for a keyboard step, and
    /// while the container's `can-drag-out` is off ([`can_drag_out`](Self::can_drag_out)).
    pub fn is_dragged_out(&self) -> bool {
        if !self.can_drag_out {
            return false;
        }
        let ReorderKind::Drag { pointer, .. } = self.kind else { return false };
        let threshold = gtk::Settings::default().map_or(8, |s| s.gtk_dnd_drag_threshold()) as f64 * DRAG_OUT_FACTOR;
        let v = self.visible;
        pointer.0 < v.x - threshold || pointer.0 > v.x + v.w + threshold || pointer.1 < v.y - threshold || pointer.1 > v.y + v.h + threshold
    }
}

/// The default reorder rule: a drag takes the place of the child whose final box is under
/// the pointer (and not again the one it just swapped with, until the pointer leaves it);
/// a keyboard step goes where `navigate` says.
pub fn default_reorder_target(cx: &ReorderContext) -> Option<usize> {
    match cx.kind {
        ReorderKind::Step { navigated, .. } => navigated,
        ReorderKind::Drag { pointer, last_swap, .. } => {
            let hovered = cx.rects.iter().position(|r| r.is_some_and(|r| r.contains(pointer.0, pointer.1)))?;
            if hovered == cx.moving {
                return None;
            }
            Some(if last_swap == Some(hovered) { cx.moving } else { hovered })
        }
    }
}

/// The default positions in the set: every child the layout places counts, in order
/// (`1 of n` … `n of n`).
pub fn default_accessible_positions(items: &[AnimatedContainerItem]) -> Vec<Option<(i32, i32)>> {
    let n = items.len() as i32;
    (0..n).map(|k| Some((k + 1, n))).collect()
}

/// The timing a layout asks for by default, instead of the container's spring: a tab strip
/// times its animations like libadwaita's (200 ms of `ease`, 250 ms for reordering). The
/// container uses it while its `layout-motion` property is on, which setting the
/// container's spring, reorder spring or timed curve turns off (the app chose).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutMotion {
    /// Changes: children opening, closing, moving and resizing, the layout's settings.
    pub change: Curve,
    /// Children making room while one is dragged, and the drop.
    pub reorder: Curve,
    /// Scrolling a child into view, and the layout's own smooth scrolling.
    pub scroll: Curve,
}

/// Where a dragged child goes, [`drag_position`](AnimatedLayoutManagerImpl::drag_position)'s answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragPosition {
    /// Drawn with its top left corner here (container coordinates).
    At(f64, f64),
    /// Dragged out of the container: the container ends the drag (the child settles in
    /// its place) and emits `drag-out`, where the app can start a drag and drop or move the
    /// child elsewhere.
    Out,
    /// This child can't be dragged (asked when a drag would start).
    Refuse,
}

/// Where the container's children are drawn now, for [`DecorationContext`] (the container
/// answers from its own bookkeeping, so nothing is collected for layouts without
/// decorations).
pub(crate) trait DrawnChildren {
    fn len(&self) -> usize;
    fn item(&self, k: usize) -> &AnimatedContainerItem;
    fn drawn(&self, k: usize) -> Option<ChildPlacement>;
}

/// What [`snapshot_below`](AnimatedLayoutManagerImpl::snapshot_below) gets: where the
/// children are drawn *now* (mid-animation), in container coordinates (mirrored for right
/// to left), for decorations that follow them, like `RecyclerView.ItemDecoration`.
/// Indices are into all children, in child order, as in [`ReorderContext`].
pub struct DecorationContext<'a> {
    pub(crate) children: &'a dyn DrawnChildren,
    pub(crate) container: &'a AnimatedContainer,
    /// Right to left.
    pub rtl: bool,
    /// The container's width.
    pub width: f64,
    /// The container's height.
    pub height: f64,
}

impl DecorationContext<'_> {
    /// How many children the container has (shown or not).
    pub fn len(&self) -> usize {
        self.children.len()
    }

    /// Whether it has none.
    pub fn is_empty(&self) -> bool {
        self.children.len() == 0
    }

    /// Child `k`'s item.
    pub fn item(&self, k: usize) -> &AnimatedContainerItem {
        self.children.item(k)
    }

    /// Where child `k` is drawn now (box, transform, opacity including a fade, and
    /// whether it is sticky), or `None` if it takes no space.
    pub fn drawn(&self, k: usize) -> Option<ChildPlacement> {
        self.children.drawn(k)
    }

    /// The part of the container the scrolling view shows (all of it outside one).
    pub fn visible(&self) -> Rect {
        self.container.imp().visible_area(false)
    }

    /// The part of the view where children that scroll show: [`visible`](Self::visible)
    /// minus what sticky children cover (see [`Sticky::cover`]).
    pub fn scroll_area(&self) -> Rect {
        self.container.imp().visible_area(true)
    }

    /// How far the content goes on past the view (before its start, after its end) in
    /// `orientation`: what is scrolled out of sight. Zero outside a scrolling view.
    pub fn scrolled_out(&self, orientation: gtk::Orientation) -> (f64, f64) {
        self.container.imp().scrolled_out(orientation)
    }
}

/// Minimum and natural size with no size given, per orientation (once measured).
type PlainSizes = [Option<(i32, i32)>; 2];

/// The children a layout places: those that take space (shown and not filtered out), in
/// order. It measures them (never below a child's minimum in the other direction, which
/// GTK would warn about) and gives access to the items and the container.
pub struct LayoutChildren<'a> {
    container: &'a AnimatedContainer,
    items: &'a [AnimatedContainerItem],
    /// Minimum and natural size with no size given, per child and orientation, measured
    /// once per layout pass.
    plain: RefCell<Vec<PlainSizes>>,
}

fn orientation_index(orientation: gtk::Orientation) -> usize {
    match orientation {
        gtk::Orientation::Horizontal => 0,
        _ => 1,
    }
}

fn opposite(orientation: gtk::Orientation) -> gtk::Orientation {
    match orientation {
        gtk::Orientation::Horizontal => gtk::Orientation::Vertical,
        _ => gtk::Orientation::Horizontal,
    }
}

impl<'a> LayoutChildren<'a> {
    pub(crate) fn new(container: &'a AnimatedContainer, items: &'a [AnimatedContainerItem]) -> Self {
        Self { container, items, plain: RefCell::new(vec![[None, None]; items.len()]) }
    }

    /// How many children the layout places.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The item of child `k` (it carries `column-span`, `row-span` and `featured`).
    pub fn item(&self, k: usize) -> &AnimatedContainerItem {
        &self.items[k]
    }

    /// The widget the app added for child `k` (the item's child, or the item if the app
    /// added an item), for layouts that read the app's own per-child data.
    pub fn widget(&self, k: usize) -> gtk::Widget {
        let item = &self.items[k];
        item.child().unwrap_or_else(|| item.clone().upcast())
    }

    /// Child `k`'s `column-span`.
    pub fn column_span(&self, k: usize) -> u32 {
        self.items[k].column_span()
    }

    /// Child `k`'s `row-span`.
    pub fn row_span(&self, k: usize) -> u32 {
        self.items[k].row_span()
    }

    /// Child `k`'s `featured`.
    pub fn featured(&self, k: usize) -> bool {
        self.items[k].is_featured()
    }

    /// Minimum and natural size of child `k` in `orientation`, for a size in the other
    /// orientation (-1: none). A size below the child's minimum there counts as that
    /// minimum.
    pub fn measure(&self, k: usize, orientation: gtk::Orientation, for_size: i32) -> (i32, i32) {
        let for_size = if for_size >= 0 { for_size.max(self.plain(k, opposite(orientation)).0) } else { -1 };
        if for_size < 0 {
            return self.plain(k, orientation);
        }
        let (min, nat, _, _) = self.items[k].measure(orientation, for_size);
        (min, nat)
    }

    /// Minimum and natural size with no size given in the other orientation (cached for
    /// the layout pass).
    pub fn plain(&self, k: usize, orientation: gtk::Orientation) -> (i32, i32) {
        let o = orientation_index(orientation);
        if let Some(v) = self.plain.borrow()[k][o] {
            return v;
        }
        let (min, nat, _, _) = self.items[k].measure(orientation, -1);
        self.plain.borrow_mut()[k][o] = Some((min, nat));
        (min, nat)
    }

    /// The container being laid out.
    pub fn container(&self) -> &AnimatedContainer {
        self.container
    }

    /// The container's text direction (the container mirrors the result for right to
    /// left unless the layout's `mirrors_itself` says otherwise).
    pub fn direction(&self) -> gtk::TextDirection {
        self.container.direction()
    }

    /// How much of the container a scrolling ancestor shows in `orientation`, if the
    /// container can scroll that way (a `GtkScrolledWindow` whose scrollbar policy in that
    /// direction isn't `never`): for layouts that size children by the visible area, like
    /// a row of pages one view wide. `None` outside a scrolled window.
    pub fn scroll_extent(&self, orientation: gtk::Orientation) -> Option<f64> {
        self.container.scroll_extent(orientation)
    }
}

/// The instance struct (for the subclassing machinery).
#[doc(hidden)]
pub mod imp {
    use super::*;

    #[derive(Default)]
    pub struct AnimatedLayoutManager {
        pub(crate) container: glib::WeakRef<AnimatedContainer>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AnimatedLayoutManager {
        const NAME: &'static str = "SmthAnimatedLayoutManager";
        const ABSTRACT: bool = true;
        type Type = super::AnimatedLayoutManager;
        type Class = super::AnimatedLayoutManagerClass;

        fn class_init(klass: &mut Self::Class) {
            Self::class_init_defaults(klass);
        }
    }

    impl ObjectImpl for AnimatedLayoutManager {}

    impl AnimatedLayoutManager {
        pub(super) fn class_init_defaults(klass: &mut super::AnimatedLayoutManagerClass) {
            Self::install_defaults(klass);
        }
    }
}

type MeasureFn = fn(&AnimatedLayoutManager, &LayoutChildren, gtk::Orientation, i32) -> (i32, i32);
type AllocateFn = fn(&AnimatedLayoutManager, &LayoutChildren, i32, i32) -> Arrangement;
type NavigateFn = fn(&AnimatedLayoutManager, &NavigationContext, usize, Navigation) -> Option<usize>;
type MarginsFn = fn(&AnimatedLayoutManager) -> (f64, f64);
type MaskFn = fn(&AnimatedLayoutManager, &DecorationContext) -> Option<(gsk::RenderNode, gsk::MaskMode)>;
type PositionsFn = fn(&AnimatedLayoutManager, &[AnimatedContainerItem]) -> Vec<Option<(i32, i32)>>;
type SettleFn = fn(&AnimatedLayoutManager, &[AnimatedContainerItem], bool) -> Option<Vec<AnimatedContainerItem>>;

/// The class structure of [`AnimatedLayoutManager`]: the virtual methods, filled in
/// for each subclass. Only needed by the subclassing machinery.
#[repr(C)]
pub struct AnimatedLayoutManagerClass {
    parent_class: glib::gobject_ffi::GObjectClass,
    request_mode: Option<fn(&AnimatedLayoutManager) -> gtk::SizeRequestMode>,
    measure: Option<MeasureFn>,
    allocate: Option<AllocateFn>,
    navigate: Option<NavigateFn>,
    orientation: Option<fn(&AnimatedLayoutManager) -> gtk::Orientation>,
    accessible_role: Option<fn(&AnimatedLayoutManager) -> gtk::AccessibleRole>,
    child_accessible_role: Option<fn(&AnimatedLayoutManager) -> gtk::AccessibleRole>,
    features: Option<fn(&AnimatedLayoutManager) -> LayoutFeatures>,
    mirrors_itself: Option<fn(&AnimatedLayoutManager) -> bool>,
    scroll_margins: Option<MarginsFn>,
    attached: Option<fn(&AnimatedLayoutManager, &AnimatedContainer)>,
    detached: Option<fn(&AnimatedLayoutManager, &AnimatedContainer)>,
    hides_child: Option<fn(&AnimatedLayoutManager, &AnimatedContainerItem) -> bool>,
    child_role_for: Option<fn(&AnimatedLayoutManager, &AnimatedContainerItem) -> gtk::AccessibleRole>,
    enter_rect: Option<fn(&AnimatedLayoutManager, Rect) -> Rect>,
    exit_rect: Option<fn(&AnimatedLayoutManager, Rect) -> Option<Rect>>,
    reorder_target: Option<fn(&AnimatedLayoutManager, &ReorderContext) -> Option<usize>>,
    drag_position: Option<fn(&AnimatedLayoutManager, &ReorderContext) -> DragPosition>,
    drag_companions: Option<fn(&AnimatedLayoutManager, &ReorderContext) -> Vec<usize>>,
    snapshot_below: Option<fn(&AnimatedLayoutManager, &DecorationContext, &gtk::Snapshot)>,
    scroll_animated: Option<fn(&AnimatedLayoutManager) -> bool>,
    accessible_positions: Option<PositionsFn>,
    motion: Option<fn(&AnimatedLayoutManager) -> Option<LayoutMotion>>,
    children_mask: Option<MaskFn>,
    settle_order: Option<SettleFn>,
}

unsafe impl ClassStruct for AnimatedLayoutManagerClass {
    type Type = imp::AnimatedLayoutManager;
}

impl std::ops::Deref for AnimatedLayoutManagerClass {
    type Target = glib::Class<glib::Object>;

    fn deref(&self) -> &Self::Target {
        unsafe { &*(&self.parent_class as *const _ as *const _) }
    }
}

glib::wrapper! {
    /// The layout of an `AnimatedContainer` (abstract; see the module docs).
    pub struct AnimatedLayoutManager(ObjectSubclass<imp::AnimatedLayoutManager>);
}

/// The virtual methods. Every one has a default except `measure` and `allocate`.
pub trait AnimatedLayoutManagerImpl: ObjectImpl + ObjectSubclass<Type: IsA<AnimatedLayoutManager>> {
    /// Height-for-width (default), width-for-height, or constant size. A resize in a
    /// direction the layout doesn't decide itself (the width for height-for-width) snaps
    /// children to their new places instead of animating, as stock containers do.
    fn request_mode(&self) -> gtk::SizeRequestMode {
        self.parent_request_mode()
    }

    /// Minimum and natural size of the whole layout in `orientation`, for `for_size` in
    /// the other orientation (-1: none), without the container's CSS padding.
    fn measure(&self, children: &LayoutChildren, orientation: gtk::Orientation, for_size: i32) -> (i32, i32) {
        self.parent_measure(children, orientation, for_size)
    }

    /// Place every child in a content box of `width` × `height`.
    fn allocate(&self, children: &LayoutChildren, width: i32, height: i32) -> Arrangement {
        self.parent_allocate(children, width, height)
    }

    /// The child a keyboard step goes to from `from` (both indices into the children),
    /// or `None` (the container rings the bell or lets focus leave).
    fn navigate(&self, cx: &NavigationContext, from: usize, step: Navigation) -> Option<usize> {
        self.parent_navigate(cx, from, step)
    }

    /// The direction children flow in and the view scrolls (pages go this way). Default
    /// vertical.
    fn orientation(&self) -> gtk::Orientation {
        self.parent_orientation()
    }

    /// The container's accessible role. Default `list`.
    fn accessible_role(&self) -> gtk::AccessibleRole {
        self.parent_accessible_role()
    }

    /// Each child's (each item's) accessible role. Default `list-item`.
    fn child_accessible_role(&self) -> gtk::AccessibleRole {
        self.parent_child_accessible_role()
    }

    /// The tile features the layout wants. Default all of them.
    fn features(&self) -> LayoutFeatures {
        self.parent_features()
    }

    /// True if the layout handles right to left itself; otherwise (default) the
    /// container mirrors the arrangement.
    fn mirrors_itself(&self) -> bool {
        self.parent_mirrors_itself()
    }

    /// Room kept around a child scrolled into view (horizontal, vertical), so it doesn't
    /// sit flush on the view's edge. Default none.
    fn scroll_margins(&self) -> (f64, f64) {
        self.parent_scroll_margins()
    }

    /// The layout was set on `container` (it serves one container at a time): install
    /// what it needs on it, such as event controllers (pointer tracking, keyboard
    /// shortcuts) or signal handlers. Default nothing.
    fn attached(&self, container: &AnimatedContainer) {
        self.parent_attached(container)
    }

    /// The layout was taken off `container` (another layout was set, or the container
    /// went away): remove what `attached` installed. Default nothing.
    fn detached(&self, container: &AnimatedContainer) {
        self.parent_detached(container)
    }

    /// Whether the layout hides this child (a collapsed group, say). A hidden child is
    /// treated like one the filter function filtered out: it fades away, takes no space,
    /// leaves keyboard navigation and the accessibility tree, and focus in it moves on;
    /// shown again it grows back. Asked for every child whenever the layout says
    /// `layout_changed` or `features_changed`, and when a child is added. Default false.
    fn hides_child(&self, item: &AnimatedContainerItem) -> bool {
        self.parent_hides_child(item)
    }

    /// The accessible role of this child; default
    /// [`child_accessible_role`](Self::child_accessible_role). Asked when a child is added
    /// and on `features_changed`.
    fn child_accessible_role_for(&self, item: &AnimatedContainerItem) -> gtk::AccessibleRole {
        self.parent_child_accessible_role_for(item)
    }

    /// Where a new child starts (at full motion), from its final box (layout coordinates,
    /// before mirroring). Default: at its final place with no height, so it grows down.
    /// A row of tabs grows them sideways (no width).
    fn enter_rect(&self, rect: Rect) -> Rect {
        self.parent_enter_rect(rect)
    }

    /// Where a removed (or hidden) child's picture goes while it fades (at full motion),
    /// from where it is drawn (layout coordinates, before mirroring): the picture is
    /// clipped to a box that animates there. `None` (default): it shrinks around its
    /// centre while it fades.
    fn exit_rect(&self, rect: Rect) -> Option<Rect> {
        self.parent_exit_rect(rect)
    }

    /// Where a child being reordered goes (an index into all children, in child order;
    /// `None` or its own index: it stays). Asked on every pointer motion of a drag and for
    /// keyboard steps; the container asks for the move through the `reorder` signal.
    /// Default [`default_reorder_target`].
    fn reorder_target(&self, cx: &ReorderContext) -> Option<usize> {
        self.parent_reorder_target(cx)
    }

    /// Where a dragged child is drawn, from where the pointer puts it
    /// (`ReorderKind::Drag::drawn`): the layout can keep it on an axis or inside an area,
    /// say it was dragged out ([`DragPosition::Out`]), or refuse to drag this child (asked
    /// when a drag would start). Default: where the pointer puts it, or `Out` when the
    /// container's `can-drag-out` is on and the pointer is well past the visible part
    /// ([`ReorderContext::is_dragged_out`]). An `Out` while the container's `can-drag-out`
    /// is off is taken as where the pointer puts it.
    fn drag_position(&self, cx: &ReorderContext) -> DragPosition {
        self.parent_drag_position(cx)
    }

    /// The children that move together with `cx.moving` (a tab strip's joined tabs, or
    /// the selected children dragged together): indices into all children, in the order
    /// they sit side by side, `cx.moving` among them. Asked when a drag starts and for
    /// each keyboard step. The container first gathers them beside the moving child (the
    /// ones before it in this order right before it, the others after it, through
    /// `reorder`), then they move as one run: drawn together, lifted, wherever the drag
    /// puts the moving child, and [`reorder_target`](Self::reorder_target) and
    /// [`drag_position`](Self::drag_position) are asked about the moving child, which
    /// stands for the run (a target past the run's end puts its last child there, one
    /// before its start its first child; the layout keeps the whole run in place). Escape
    /// puts every one back, and `drag-out` hands over all of them
    /// ([`AnimatedContainer::drag_out_children`]). One the layout hides while the drag
    /// goes on ([`hides_child`](Self::hides_child)) stays in the run, not drawn (one
    /// removed or filtered out leaves it). Default: none (an empty list, or just
    /// `cx.moving`, moves the child alone).
    fn drag_companions(&self, cx: &ReorderContext) -> Vec<usize> {
        self.parent_drag_companions(cx)
    }

    /// Draw decorations under the children (separators, a group's colour), where the
    /// children are drawn now. Default nothing. Ask for a redraw with `queue_draw` on the
    /// container when what they depend on changes outside a layout pass.
    fn snapshot_below(&self, cx: &DecorationContext, snapshot: &gtk::Snapshot) {
        self.parent_snapshot_below(cx, snapshot)
    }

    /// Whether scrolling a child into view (focus, `scroll_to`) animates (at full motion).
    /// Default false: it jumps, like stock containers. With true, set the viewport's
    /// `scroll-to-focus` off so GTK doesn't jump first; the container scrolls anyway.
    fn scroll_animated(&self) -> bool {
        self.parent_scroll_animated()
    }

    /// Each child's position in the set and the set's size, for screen readers ("tab 4 of
    /// 12"), with [`LIST_SEMANTICS`](LayoutFeatures::LIST_SEMANTICS): `items` are the
    /// children the layout places, in order; one answer each, `None` for a child that isn't
    /// part of the set (a group header among tabs). Asked when the order or the shown
    /// children change, and on `features_changed`. Default
    /// [`default_accessible_positions`]: every child counts.
    fn accessible_positions(&self, items: &[AnimatedContainerItem]) -> Vec<Option<(i32, i32)>> {
        self.parent_accessible_positions(items)
    }

    /// The timing the layout asks for by default ([`LayoutMotion`]), used while the
    /// container's `layout-motion` is on. Default `None`: the container's own spring (or
    /// timed curve). Call `features_changed` if the answer changes.
    fn motion(&self) -> Option<LayoutMotion> {
        self.parent_motion()
    }

    /// A mask over the children that scroll (not the sticky ones, nor a dragged child),
    /// and how it applies (`gtk::Snapshot::push_mask`): edge fades where the content goes
    /// on past the view, say. In container coordinates; asked for every frame drawn. Set
    /// [`Arrangement::follows_scroll`] when it depends on the scroll position. Default
    /// none.
    fn children_mask(&self, cx: &DecorationContext) -> Option<(gsk::RenderNode, gsk::MaskMode)> {
        self.parent_children_mask(cx)
    }

    /// The order the children have to be in, asked before anything is measured, allocated
    /// or drawn after the children or their order changed (a tab strip keeps its joined
    /// tabs together). `items` are all the children in order, hidden ones too. Return them
    /// in the order they need (the same items), or `None` to keep it.
    ///
    /// The container asks the order's owner first, through `reorder` (so a bound model, or
    /// a handler that keeps the order elsewhere, follows), before the frame's layout pass;
    /// a change that comes in during a layout pass, or an owner that moves them later,
    /// gets the new order on screen at once and the owner asked (or waited for) after.
    /// With `fixed` the order can't change (a sort function decides it, or the owner
    /// refused a move): adjust the layout's own state instead (the answer is ignored).
    /// Don't emit signals from here (it can run inside a layout pass). Default `None`.
    fn settle_order(&self, items: &[AnimatedContainerItem], fixed: bool) -> Option<Vec<AnimatedContainerItem>> {
        self.parent_settle_order(items, fixed)
    }
}

/// Chaining up to the parent class's implementation.
pub trait AnimatedLayoutManagerImplExt: AnimatedLayoutManagerImpl {

    /// The parent class's `request_mode`.
    fn parent_request_mode(&self) -> gtk::SizeRequestMode {
        (parent_class_of::<Self>().request_mode.expect("vfunc"))(&manager_of(self))
    }

    /// The parent class's `measure`.
    fn parent_measure(&self, children: &LayoutChildren, orientation: gtk::Orientation, for_size: i32) -> (i32, i32) {
        (parent_class_of::<Self>().measure.expect("vfunc"))(&manager_of(self), children, orientation, for_size)
    }

    /// The parent class's `allocate`.
    fn parent_allocate(&self, children: &LayoutChildren, width: i32, height: i32) -> Arrangement {
        (parent_class_of::<Self>().allocate.expect("vfunc"))(&manager_of(self), children, width, height)
    }

    /// The parent class's `navigate`.
    fn parent_navigate(&self, cx: &NavigationContext, from: usize, step: Navigation) -> Option<usize> {
        (parent_class_of::<Self>().navigate.expect("vfunc"))(&manager_of(self), cx, from, step)
    }

    /// The parent class's `orientation`.
    fn parent_orientation(&self) -> gtk::Orientation {
        (parent_class_of::<Self>().orientation.expect("vfunc"))(&manager_of(self))
    }

    /// The parent class's `accessible_role`.
    fn parent_accessible_role(&self) -> gtk::AccessibleRole {
        (parent_class_of::<Self>().accessible_role.expect("vfunc"))(&manager_of(self))
    }

    /// The parent class's `child_accessible_role`.
    fn parent_child_accessible_role(&self) -> gtk::AccessibleRole {
        (parent_class_of::<Self>().child_accessible_role.expect("vfunc"))(&manager_of(self))
    }

    /// The parent class's `features`.
    fn parent_features(&self) -> LayoutFeatures {
        (parent_class_of::<Self>().features.expect("vfunc"))(&manager_of(self))
    }

    /// The parent class's `mirrors_itself`.
    fn parent_mirrors_itself(&self) -> bool {
        (parent_class_of::<Self>().mirrors_itself.expect("vfunc"))(&manager_of(self))
    }

    /// The parent class's `scroll_margins`.
    fn parent_scroll_margins(&self) -> (f64, f64) {
        (parent_class_of::<Self>().scroll_margins.expect("vfunc"))(&manager_of(self))
    }

    /// The parent class's `attached`.
    fn parent_attached(&self, container: &AnimatedContainer) {
        (parent_class_of::<Self>().attached.expect("vfunc"))(&manager_of(self), container)
    }

    /// The parent class's `detached`.
    fn parent_detached(&self, container: &AnimatedContainer) {
        (parent_class_of::<Self>().detached.expect("vfunc"))(&manager_of(self), container)
    }

    /// The parent class's `hides_child`.
    fn parent_hides_child(&self, item: &AnimatedContainerItem) -> bool {
        (parent_class_of::<Self>().hides_child.expect("vfunc"))(&manager_of(self), item)
    }

    /// The parent class's `child_accessible_role_for`.
    fn parent_child_accessible_role_for(&self, item: &AnimatedContainerItem) -> gtk::AccessibleRole {
        (parent_class_of::<Self>().child_role_for.expect("vfunc"))(&manager_of(self), item)
    }

    /// The parent class's `enter_rect`.
    fn parent_enter_rect(&self, rect: Rect) -> Rect {
        (parent_class_of::<Self>().enter_rect.expect("vfunc"))(&manager_of(self), rect)
    }

    /// The parent class's `exit_rect`.
    fn parent_exit_rect(&self, rect: Rect) -> Option<Rect> {
        (parent_class_of::<Self>().exit_rect.expect("vfunc"))(&manager_of(self), rect)
    }

    /// The parent class's `reorder_target`.
    fn parent_reorder_target(&self, cx: &ReorderContext) -> Option<usize> {
        (parent_class_of::<Self>().reorder_target.expect("vfunc"))(&manager_of(self), cx)
    }

    /// The parent class's `drag_position`.
    fn parent_drag_position(&self, cx: &ReorderContext) -> DragPosition {
        (parent_class_of::<Self>().drag_position.expect("vfunc"))(&manager_of(self), cx)
    }

    /// The parent class's `drag_companions`.
    fn parent_drag_companions(&self, cx: &ReorderContext) -> Vec<usize> {
        (parent_class_of::<Self>().drag_companions.expect("vfunc"))(&manager_of(self), cx)
    }

    /// The parent class's `snapshot_below`.
    fn parent_snapshot_below(&self, cx: &DecorationContext, snapshot: &gtk::Snapshot) {
        (parent_class_of::<Self>().snapshot_below.expect("vfunc"))(&manager_of(self), cx, snapshot)
    }

    /// The parent class's `scroll_animated`.
    fn parent_scroll_animated(&self) -> bool {
        (parent_class_of::<Self>().scroll_animated.expect("vfunc"))(&manager_of(self))
    }

    /// The parent class's `children_mask`.
    fn parent_children_mask(&self, cx: &DecorationContext) -> Option<(gsk::RenderNode, gsk::MaskMode)> {
        (parent_class_of::<Self>().children_mask.expect("vfunc"))(&manager_of(self), cx)
    }

    /// The parent class's `motion`.
    fn parent_motion(&self) -> Option<LayoutMotion> {
        (parent_class_of::<Self>().motion.expect("vfunc"))(&manager_of(self))
    }

    /// The parent class's `settle_order`.
    fn parent_settle_order(&self, items: &[AnimatedContainerItem], fixed: bool) -> Option<Vec<AnimatedContainerItem>> {
        (parent_class_of::<Self>().settle_order.expect("vfunc"))(&manager_of(self), items, fixed)
    }

    /// The parent class's `accessible_positions`.
    fn parent_accessible_positions(&self, items: &[AnimatedContainerItem]) -> Vec<Option<(i32, i32)>> {
        (parent_class_of::<Self>().accessible_positions.expect("vfunc"))(&manager_of(self), items)
    }
}

/// The parent class of `T`'s class.
fn parent_class_of<T: AnimatedLayoutManagerImpl>() -> &'static AnimatedLayoutManagerClass {
    unsafe {
        let data = T::type_data();
        &*(data.as_ref().parent_class() as *const AnimatedLayoutManagerClass)
    }
}

fn manager_of<T: AnimatedLayoutManagerImpl>(imp: &T) -> AnimatedLayoutManager {
    imp.obj().clone().upcast()
}

impl<T: AnimatedLayoutManagerImpl> AnimatedLayoutManagerImplExt for T {}

fn imp_of<T: AnimatedLayoutManagerImpl>(obj: &AnimatedLayoutManager) -> &T {
    obj.dynamic_cast_ref::<T::Type>().expect("layout manager of its own class").imp()
}

unsafe impl<T: AnimatedLayoutManagerImpl> IsSubclassable<T> for AnimatedLayoutManager {
    fn class_init(class: &mut glib::Class<Self>) {
        Self::parent_class_init::<T>(class.upcast_ref_mut());
        let klass = class.as_mut();
        klass.request_mode = Some(|o| imp_of::<T>(o).request_mode());
        klass.measure = Some(|o, c, orientation, for_size| imp_of::<T>(o).measure(c, orientation, for_size));
        klass.allocate = Some(|o, c, w, h| imp_of::<T>(o).allocate(c, w, h));
        klass.navigate = Some(|o, cx, from, step| imp_of::<T>(o).navigate(cx, from, step));
        klass.orientation = Some(|o| imp_of::<T>(o).orientation());
        klass.accessible_role = Some(|o| imp_of::<T>(o).accessible_role());
        klass.child_accessible_role = Some(|o| imp_of::<T>(o).child_accessible_role());
        klass.features = Some(|o| imp_of::<T>(o).features());
        klass.mirrors_itself = Some(|o| imp_of::<T>(o).mirrors_itself());
        klass.scroll_margins = Some(|o| imp_of::<T>(o).scroll_margins());
        klass.attached = Some(|o, c| imp_of::<T>(o).attached(c));
        klass.detached = Some(|o, c| imp_of::<T>(o).detached(c));
        klass.hides_child = Some(|o, i| imp_of::<T>(o).hides_child(i));
        klass.child_role_for = Some(|o, i| imp_of::<T>(o).child_accessible_role_for(i));
        klass.enter_rect = Some(|o, r| imp_of::<T>(o).enter_rect(r));
        klass.exit_rect = Some(|o, r| imp_of::<T>(o).exit_rect(r));
        klass.reorder_target = Some(|o, cx| imp_of::<T>(o).reorder_target(cx));
        klass.drag_position = Some(|o, cx| imp_of::<T>(o).drag_position(cx));
        klass.drag_companions = Some(|o, cx| imp_of::<T>(o).drag_companions(cx));
        klass.snapshot_below = Some(|o, cx, s| imp_of::<T>(o).snapshot_below(cx, s));
        klass.scroll_animated = Some(|o| imp_of::<T>(o).scroll_animated());
        klass.accessible_positions = Some(|o, items| imp_of::<T>(o).accessible_positions(items));
        klass.motion = Some(|o| imp_of::<T>(o).motion());
        klass.children_mask = Some(|o, cx| imp_of::<T>(o).children_mask(cx));
        klass.settle_order = Some(|o, items, fixed| imp_of::<T>(o).settle_order(items, fixed));
    }
}

/// The base class's own answers (the defaults).
mod defaults {
    use super::*;

    pub(super) fn request_mode(_: &AnimatedLayoutManager) -> gtk::SizeRequestMode {
        gtk::SizeRequestMode::HeightForWidth
    }

    pub(super) fn measure(o: &AnimatedLayoutManager, _: &LayoutChildren, _: gtk::Orientation, _: i32) -> (i32, i32) {
        glib::g_critical!("AnimatedContainer", "{} doesn't implement measure", o.type_().name());
        (0, 0)
    }

    pub(super) fn allocate(o: &AnimatedLayoutManager, c: &LayoutChildren, _: i32, _: i32) -> Arrangement {
        glib::g_critical!("AnimatedContainer", "{} doesn't implement allocate", o.type_().name());
        Arrangement::from_rects(vec![Rect::default(); c.len()])
    }

    pub(super) fn navigate(_: &AnimatedLayoutManager, cx: &NavigationContext, from: usize, step: Navigation) -> Option<usize> {
        default_navigate(cx, from, step)
    }

    pub(super) fn orientation(_: &AnimatedLayoutManager) -> gtk::Orientation {
        gtk::Orientation::Vertical
    }

    pub(super) fn accessible_role(_: &AnimatedLayoutManager) -> gtk::AccessibleRole {
        gtk::AccessibleRole::List
    }

    pub(super) fn child_accessible_role(_: &AnimatedLayoutManager) -> gtk::AccessibleRole {
        gtk::AccessibleRole::ListItem
    }

    pub(super) fn features(_: &AnimatedLayoutManager) -> LayoutFeatures {
        LayoutFeatures::all()
    }

    pub(super) fn mirrors_itself(_: &AnimatedLayoutManager) -> bool {
        false
    }

    pub(super) fn scroll_margins(_: &AnimatedLayoutManager) -> (f64, f64) {
        (0.0, 0.0)
    }

    pub(super) fn attached(_: &AnimatedLayoutManager, _: &AnimatedContainer) {}

    pub(super) fn detached(_: &AnimatedLayoutManager, _: &AnimatedContainer) {}

    pub(super) fn hides_child(_: &AnimatedLayoutManager, _: &AnimatedContainerItem) -> bool {
        false
    }

    pub(super) fn child_role_for(o: &AnimatedLayoutManager, _: &AnimatedContainerItem) -> gtk::AccessibleRole {
        o.child_accessible_role()
    }

    pub(super) fn enter_rect(_: &AnimatedLayoutManager, r: Rect) -> Rect {
        Rect { h: 0.0, ..r }
    }

    pub(super) fn exit_rect(_: &AnimatedLayoutManager, _: Rect) -> Option<Rect> {
        None
    }

    pub(super) fn reorder_target(_: &AnimatedLayoutManager, cx: &ReorderContext) -> Option<usize> {
        default_reorder_target(cx)
    }

    pub(super) fn drag_position(_: &AnimatedLayoutManager, cx: &ReorderContext) -> DragPosition {
        match cx.kind {
            ReorderKind::Drag { .. } if cx.is_dragged_out() => DragPosition::Out,
            ReorderKind::Drag { drawn, .. } => DragPosition::At(drawn.x, drawn.y),
            ReorderKind::Step { .. } => DragPosition::Refuse,
        }
    }

    pub(super) fn drag_companions(_: &AnimatedLayoutManager, _: &ReorderContext) -> Vec<usize> {
        Vec::new()
    }

    pub(super) fn snapshot_below(_: &AnimatedLayoutManager, _: &DecorationContext, _: &gtk::Snapshot) {}

    pub(super) fn scroll_animated(_: &AnimatedLayoutManager) -> bool {
        false
    }

    pub(super) fn motion(_: &AnimatedLayoutManager) -> Option<LayoutMotion> {
        None
    }

    pub(super) fn children_mask(_: &AnimatedLayoutManager, _: &DecorationContext) -> Option<(gsk::RenderNode, gsk::MaskMode)> {
        None
    }

    pub(super) fn accessible_positions(_: &AnimatedLayoutManager, items: &[AnimatedContainerItem]) -> Vec<Option<(i32, i32)>> {
        default_accessible_positions(items)
    }

    pub(super) fn settle_order(_: &AnimatedLayoutManager, _: &[AnimatedContainerItem], _: bool) -> Option<Vec<AnimatedContainerItem>> {
        None
    }
}

impl imp::AnimatedLayoutManager {
    fn install_defaults(klass: &mut AnimatedLayoutManagerClass) {
        klass.request_mode = Some(defaults::request_mode);
        klass.measure = Some(defaults::measure);
        klass.allocate = Some(defaults::allocate);
        klass.navigate = Some(defaults::navigate);
        klass.orientation = Some(defaults::orientation);
        klass.accessible_role = Some(defaults::accessible_role);
        klass.child_accessible_role = Some(defaults::child_accessible_role);
        klass.features = Some(defaults::features);
        klass.mirrors_itself = Some(defaults::mirrors_itself);
        klass.scroll_margins = Some(defaults::scroll_margins);
        klass.attached = Some(defaults::attached);
        klass.detached = Some(defaults::detached);
        klass.hides_child = Some(defaults::hides_child);
        klass.child_role_for = Some(defaults::child_role_for);
        klass.enter_rect = Some(defaults::enter_rect);
        klass.exit_rect = Some(defaults::exit_rect);
        klass.reorder_target = Some(defaults::reorder_target);
        klass.drag_position = Some(defaults::drag_position);
        klass.drag_companions = Some(defaults::drag_companions);
        klass.snapshot_below = Some(defaults::snapshot_below);
        klass.scroll_animated = Some(defaults::scroll_animated);
        klass.accessible_positions = Some(defaults::accessible_positions);
        klass.motion = Some(defaults::motion);
        klass.children_mask = Some(defaults::children_mask);
        klass.settle_order = Some(defaults::settle_order);
    }
}

fn class_of(obj: &AnimatedLayoutManager) -> &AnimatedLayoutManagerClass {
    obj.class().as_ref()
}

/// Calling the virtual methods, and what a layout tells its container.
pub trait AnimatedLayoutManagerExt: IsA<AnimatedLayoutManager> {

    /// The layout's size request mode.
    fn request_mode(&self) -> gtk::SizeRequestMode {
        (class_of(self.upcast_ref()).request_mode.expect("vfunc"))(self.upcast_ref())
    }

    /// Measures the layout (see [`AnimatedLayoutManagerImpl::measure`]).
    fn measure(&self, children: &LayoutChildren, orientation: gtk::Orientation, for_size: i32) -> (i32, i32) {
        (class_of(self.upcast_ref()).measure.expect("vfunc"))(self.upcast_ref(), children, orientation, for_size)
    }

    /// Places the children (see [`AnimatedLayoutManagerImpl::allocate`]); always one placement per child.
    fn allocate(&self, children: &LayoutChildren, width: i32, height: i32) -> Arrangement {
        let mut arrangement = (class_of(self.upcast_ref()).allocate.expect("vfunc"))(self.upcast_ref(), children, width, height);
        if arrangement.placements.len() != children.len() {
            glib::g_critical!(
                "AnimatedContainer",
                "{} placed {} children of {}",
                self.upcast_ref::<AnimatedLayoutManager>().type_().name(),
                arrangement.placements.len(),
                children.len()
            );
            arrangement.placements.resize(children.len(), ChildPlacement::new(Rect::default()));
        }
        arrangement
    }

    /// The child a keyboard step goes to.
    fn navigate(&self, cx: &NavigationContext, from: usize, step: Navigation) -> Option<usize> {
        (class_of(self.upcast_ref()).navigate.expect("vfunc"))(self.upcast_ref(), cx, from, step).filter(|&n| n < cx.rects.len())
    }

    /// The layout's main direction.
    fn orientation(&self) -> gtk::Orientation {
        (class_of(self.upcast_ref()).orientation.expect("vfunc"))(self.upcast_ref())
    }

    /// The container's accessible role.
    fn accessible_role(&self) -> gtk::AccessibleRole {
        (class_of(self.upcast_ref()).accessible_role.expect("vfunc"))(self.upcast_ref())
    }

    /// The children's accessible role.
    fn child_accessible_role(&self) -> gtk::AccessibleRole {
        (class_of(self.upcast_ref()).child_accessible_role.expect("vfunc"))(self.upcast_ref())
    }

    /// The tile features the layout wants.
    fn features(&self) -> LayoutFeatures {
        (class_of(self.upcast_ref()).features.expect("vfunc"))(self.upcast_ref())
    }

    /// Whether the layout handles right to left itself.
    fn mirrors_itself(&self) -> bool {
        (class_of(self.upcast_ref()).mirrors_itself.expect("vfunc"))(self.upcast_ref())
    }

    /// Room kept around a child scrolled into view.
    fn scroll_margins(&self) -> (f64, f64) {
        (class_of(self.upcast_ref()).scroll_margins.expect("vfunc"))(self.upcast_ref())
    }

    /// Install what the layout needs on `container` (see [`AnimatedLayoutManagerImpl::attached`]).
    fn attached(&self, container: &AnimatedContainer) {
        (class_of(self.upcast_ref()).attached.expect("vfunc"))(self.upcast_ref(), container)
    }

    /// Remove what `attached` installed.
    fn detached(&self, container: &AnimatedContainer) {
        (class_of(self.upcast_ref()).detached.expect("vfunc"))(self.upcast_ref(), container)
    }

    /// Whether the layout hides this child.
    fn hides_child(&self, item: &AnimatedContainerItem) -> bool {
        (class_of(self.upcast_ref()).hides_child.expect("vfunc"))(self.upcast_ref(), item)
    }

    /// This child's accessible role.
    fn child_accessible_role_for(&self, item: &AnimatedContainerItem) -> gtk::AccessibleRole {
        (class_of(self.upcast_ref()).child_role_for.expect("vfunc"))(self.upcast_ref(), item)
    }

    /// Where a new child starts.
    fn enter_rect(&self, rect: Rect) -> Rect {
        (class_of(self.upcast_ref()).enter_rect.expect("vfunc"))(self.upcast_ref(), rect)
    }

    /// Where a removed child's picture goes, if it is clipped there.
    fn exit_rect(&self, rect: Rect) -> Option<Rect> {
        (class_of(self.upcast_ref()).exit_rect.expect("vfunc"))(self.upcast_ref(), rect)
    }

    /// Where a child being reordered goes.
    fn reorder_target(&self, cx: &ReorderContext) -> Option<usize> {
        (class_of(self.upcast_ref()).reorder_target.expect("vfunc"))(self.upcast_ref(), cx).filter(|&n| n < cx.items.len())
    }

    /// Where a dragged child is drawn.
    fn drag_position(&self, cx: &ReorderContext) -> DragPosition {
        (class_of(self.upcast_ref()).drag_position.expect("vfunc"))(self.upcast_ref(), cx)
    }

    /// The children that move with a child being reordered (see
    /// [`AnimatedLayoutManagerImpl::drag_companions`]): valid indices, in order, the moving
    /// child among them; empty when it moves alone.
    fn drag_companions(&self, cx: &ReorderContext) -> Vec<usize> {
        let mut run: Vec<usize> = (class_of(self.upcast_ref()).drag_companions.expect("vfunc"))(self.upcast_ref(), cx);
        let mut seen = Vec::with_capacity(run.len());
        run.retain(|&n| n < cx.items.len() && !seen.contains(&n) && {
            seen.push(n);
            true
        });
        if run.len() < 2 || !run.contains(&cx.moving) {
            run.clear();
        }
        run
    }

    /// Draw decorations under the children.
    fn snapshot_below(&self, cx: &DecorationContext, snapshot: &gtk::Snapshot) {
        (class_of(self.upcast_ref()).snapshot_below.expect("vfunc"))(self.upcast_ref(), cx, snapshot)
    }

    /// Whether scrolling a child into view animates.
    fn scroll_animated(&self) -> bool {
        (class_of(self.upcast_ref()).scroll_animated.expect("vfunc"))(self.upcast_ref())
    }

    /// Each child's position in the set and the set size (one answer per item, always).
    fn accessible_positions(&self, items: &[AnimatedContainerItem]) -> Vec<Option<(i32, i32)>> {
        let mut positions = (class_of(self.upcast_ref()).accessible_positions.expect("vfunc"))(self.upcast_ref(), items);
        positions.resize(items.len(), None);
        positions
    }

    /// A mask over the children that scroll.
    fn children_mask(&self, cx: &DecorationContext) -> Option<(gsk::RenderNode, gsk::MaskMode)> {
        (class_of(self.upcast_ref()).children_mask.expect("vfunc"))(self.upcast_ref(), cx)
    }

    /// The timing the layout asks for by default.
    fn motion(&self) -> Option<LayoutMotion> {
        (class_of(self.upcast_ref()).motion.expect("vfunc"))(self.upcast_ref())
    }

    /// The container this layout is set on, if any (a layout serves one container).
    fn container(&self) -> Option<AnimatedContainer> {
        self.upcast_ref::<AnimatedLayoutManager>().imp().container.upgrade()
    }

    /// Something the layout depends on changed (one of its properties): the container
    /// measures and places its children again, and they animate to their new places.
    fn layout_changed(&self) {
        if let Some(container) = self.container() {
            container.layout_changed();
        }
    }

    /// The answers about features or accessibility changed: the container applies them.
    fn features_changed(&self) {
        if let Some(container) = self.container() {
            container.layout_features_changed();
        }
    }
}

impl<O: IsA<AnimatedLayoutManager>> AnimatedLayoutManagerExt for O {}

impl AnimatedLayoutManager {
    pub(crate) fn set_container(&self, container: Option<&AnimatedContainer>) {
        self.imp().container.set(container);
    }

    /// The order the children have to be in (`settle_order`): `None`, or the same items
    /// in another order.
    pub(crate) fn settle_order(&self, items: &[AnimatedContainerItem], fixed: bool) -> Option<Vec<AnimatedContainerItem>> {
        let order = (class_of(self).settle_order.expect("vfunc"))(self, items, fixed)?;
        let same_items = order.len() == items.len() && items.iter().all(|i| order.contains(i));
        (same_items && order != items && !fixed).then_some(order)
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn apply(t: &gsk::Transform, x: f64, y: f64) -> (f64, f64) {
        let p = t.transform_point(&graphene::Point::new(x as f32, y as f32));
        (p.x() as f64, p.y() as f64)
    }

    #[test]
    fn affine_round_trip() {
        // Rotation, scale, skew, a flip and a translation; each maps points the same way
        // after decomposing.
        let cases = [
            (1.0, 0.0, 0.0, 1.0, 0.0, 0.0),
            (0.0, 1.0, -1.0, 0.0, 10.0, 5.0),
            (2.0, 0.0, 0.0, 0.5, -3.0, 4.0),
            (1.0, 0.0, 0.7, 1.0, 0.0, 0.0),
            (-1.0, 0.0, 0.0, 1.0, 20.0, 0.0),
            (0.8, 0.6, -1.2, 1.6, 7.0, -2.0),
        ];
        for (xx, yx, xy, yy, x0, y0) in cases {
            let t = ChildTransform::from_affine(xx, yx, xy, yy, x0, y0).to_gsk(100.0, 50.0);
            for (x, y) in [(0.0, 0.0), (100.0, 0.0), (0.0, 50.0), (37.0, 11.0)] {
                let (ex, ey) = (xx * x + xy * y + x0, yx * x + yy * y + y0);
                let (gx, gy) = apply(&t, x, y);
                assert!((gx - ex).abs() < 1e-3 && (gy - ey).abs() < 1e-3, "{:?}: ({x}, {y}) -> ({gx}, {gy}), want ({ex}, {ey})", (xx, yx, xy, yy, x0, y0));
            }
        }
    }

    #[test]
    fn transforms_pivot_on_their_origin() {
        // A half turn around the middle keeps the middle where it is, and swaps corners.
        let t = ChildTransform::rotated(180.0).to_gsk(100.0, 50.0);
        let (mx, my) = apply(&t, 50.0, 25.0);
        assert!((mx - 50.0).abs() < 1e-3 && (my - 25.0).abs() < 1e-3);
        let (cx, cy) = apply(&t, 0.0, 0.0);
        assert!((cx - 100.0).abs() < 1e-3 && (cy - 50.0).abs() < 1e-3);
        assert!(ChildTransform::IDENTITY.is_identity());
        assert!(!ChildTransform::scaled(2.0).is_identity());
        // Mirrored twice is the same again.
        let t = ChildTransform { translate_x: 5.0, rotation: 20.0, skew_x: 3.0, origin_x: 0.25, ..ChildTransform::IDENTITY };
        assert_eq!(t.mirrored().mirrored(), t);
        assert_eq!(t.mirrored().rotation, -20.0);
    }

    #[test]
    fn sticky_offsets_like_css() {
        let h = gtk::Orientation::Horizontal;
        let r = Rect::new(300.0, 0.0, 50.0, 30.0);
        // Scrolled past it: kept `start` from the edge; not yet: where it is.
        let s = Sticky::start(h, 10.0);
        assert_eq!(s.offset(r, 400.0, 900.0), 110.0);
        assert_eq!(s.offset(r, 100.0, 600.0), 0.0);
        // Inside its span: pushed out at the span's end.
        let s = Sticky::start(h, 0.0).within(300.0, 500.0);
        assert_eq!(s.offset(r, 420.0, 900.0), 120.0);
        assert_eq!(s.offset(r, 480.0, 900.0), 150.0, "no further than the span's end minus its size");
        // At the end edge: moved back.
        let s = Sticky::end(h, 0.0);
        assert_eq!(s.offset(r, 0.0, 320.0), -30.0);
        assert_eq!(s.offset(r, 0.0, 600.0), 0.0);
        // Mirrored: the start inset becomes the end one, the span flips.
        let m = Sticky::start(h, 5.0).within(0.0, 100.0).mirrored(1000.0);
        assert_eq!((m.start, m.end, m.within), (None, Some(5.0), Some((900.0, 1000.0))));
        // Vertical ones don't mirror.
        let v = Sticky::start(gtk::Orientation::Vertical, 5.0);
        assert_eq!(v.mirrored(1000.0), v);
    }

    /// A 3 × 2 grid of 100 × 50 cells with 10 between, the last row one short.
    fn grid() -> Vec<Option<Rect>> {
        (0..5).map(|n| Some(Rect::new((n % 3) as f64 * 110.0, (n / 3) as f64 * 60.0, 100.0, 50.0))).collect()
    }

    fn cx(rects: &[Option<Rect>], rtl: bool) -> NavigationContext<'_> {
        NavigationContext { rects, rtl, page: 130.0, orientation: gtk::Orientation::Vertical }
    }

    #[test]
    fn default_navigation_in_a_grid() {
        let rects = grid();
        let c = cx(&rects, false);
        assert_eq!(default_navigate(&c, 1, Navigation::Right), Some(2));
        assert_eq!(default_navigate(&c, 1, Navigation::Left), Some(0));
        assert_eq!(default_navigate(&c, 0, Navigation::Left), None, "no wrapping");
        assert_eq!(default_navigate(&c, 1, Navigation::Down), Some(4));
        assert_eq!(default_navigate(&c, 4, Navigation::Up), Some(1));
        // Nothing below the third column: the nearest below is the closest one.
        assert_eq!(default_navigate(&c, 2, Navigation::Down), Some(4));
        assert_eq!(default_navigate(&c, 3, Navigation::Down), None);
        assert_eq!(default_navigate(&c, 3, Navigation::Start), Some(0));
        assert_eq!(default_navigate(&c, 0, Navigation::End), Some(4));
        assert_eq!(default_navigate(&c, 4, Navigation::End), None, "already there");
        // Right to left: Left goes forward.
        let c = cx(&rects, true);
        assert_eq!(default_navigate(&c, 1, Navigation::Left), Some(2));
        assert_eq!(default_navigate(&c, 1, Navigation::Right), Some(0));
    }

    #[test]
    fn default_navigation_skips_hidden_and_pages() {
        let mut rects = grid();
        rects[1] = None;
        let c = cx(&rects, false);
        assert_eq!(default_navigate(&c, 0, Navigation::Right), Some(2), "hidden children are skipped");
        // Ten rows of one: a page (130) is two rows of 60 on.
        let column: Vec<Option<Rect>> = (0..10).map(|n| Some(Rect::new(0.0, n as f64 * 60.0, 100.0, 50.0))).collect();
        let c = cx(&column, false);
        assert_eq!(default_navigate(&c, 0, Navigation::PageForward), Some(2));
        assert_eq!(default_navigate(&c, 5, Navigation::PageBackward), Some(3));
        assert_eq!(default_navigate(&c, 9, Navigation::PageForward), None);
        // A page smaller than a row still moves one.
        let c = NavigationContext { page: 10.0, ..cx(&column, false) };
        assert_eq!(default_navigate(&c, 0, Navigation::PageForward), Some(1));
        // Horizontal: a page goes sideways.
        let row: Vec<Option<Rect>> = (0..6).map(|n| Some(Rect::new(n as f64 * 110.0, 0.0, 100.0, 50.0))).collect();
        let c = NavigationContext { orientation: gtk::Orientation::Horizontal, page: 230.0, ..cx(&row, false) };
        assert_eq!(default_navigate(&c, 0, Navigation::PageForward), Some(2));
        assert_eq!(default_navigate(&c, 3, Navigation::PageBackward), Some(1));
    }
}
