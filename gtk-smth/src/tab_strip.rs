//! `TabStripLayout`: a row of tabs, like libadwaita's `AdwTabBar` or a browser's tab strip,
//! written on the public layout interface only. It is also the test of that interface:
//! the hooks it needed are listed in the repository's TODO ("Findings from the tab
//! strip").
//!
//! - **Widths.** Tabs share the strip's width between `min-tab-width` and `max-tab-width`
//!   (all alike, or each by its own natural width with `homogeneous` off); pinned tabs and
//!   group headers keep their natural width. When the tabs don't fit at their minimum the
//!   container grows wider than the view and the view scrolls (put the container in a
//!   `GtkScrolledWindow` that scrolls sideways).
//! - **Closing with the pointer.** A tab closed while the pointer is over the strip leaves
//!   the other tabs at their widths (and the strip at its width, so the view doesn't
//!   scroll), so the next tab slides under the pointer and can be closed with the next
//!   click; when the pointer leaves, the tabs take their new widths.
//! - **Pinned tabs** sit at the start, narrow (their natural width: show an icon only);
//!   pinning moves a tab to the end of the pinned tabs, unpinning to the start of the
//!   others. A drag or a keyboard move stays inside its section (a selection of tabs
//!   dragged together crosses it, below). They stay in view while the others scroll
//!   (sticky placement, covering the tabs that scroll under them).
//! - **Edges.** A scrolled edge fades the tabs out over 36 px, as `AdwTabBox` does.
//! - **Needs attention** (`AnimatedContainerItem:needs-attention`): a mark under the tab
//!   (60 % of the tab's middle, 20–180 px, 14 px pinned; name the middle with
//!   [`set_tab_content`](TabStripLayout::set_tab_content) to size it like `AdwTab`), and an
//!   indicator at the left or right edge while the tab is scrolled out there.
//! - **Dropping a tab in** from another strip: [`begin_drop`](TabStripLayout::begin_drop)
//!   opens a placeholder that follows the pointer, the others glide apart;
//!   [`finish_drop`](TabStripLayout::finish_drop) or
//!   [`cancel_drop`](TabStripLayout::cancel_drop) end it. With a container bound to a list
//!   model (or a relm4 factory), [`finish_drop_with`](TabStripLayout::finish_drop_with)
//!   lets the app insert the tab at the position the drop made, and the new tab takes over
//!   the placeholder's place without a jump.
//! - **Opening** a tab scrolls it into view, as `AdwTabBox` does for every page attached
//!   (a tab dropped in opens where the pointer put it).
//! - **Timing** like libadwaita: 200 ms of `ease`, 250 ms for reorders and drags (the
//!   layout's `motion`, used while the container's `layout-motion` is on; an app that sets
//!   a spring or timed curve on the container gets its own).
//! - **Groups** ([`TabGroup`]): a header (any widget: a chip with the group's name) and the
//!   tabs after it, with a line in the group's colour under them. Collapsing a group hides
//!   its tabs (they narrow away, leave keyboard navigation and the accessibility tree). A
//!   dragged tab joins and leaves groups as in Chrome (see **Drag to reorder**). Dragging
//!   a header drags its whole group, as in Chrome: the group collapses while it is dragged
//!   (the active tab stays active), passes other groups whole, and opens again where it is
//!   dropped (or where it was, with Escape). `tab-group-changed` tells the app when a
//!   tab's group changed.
//! - **Joined tabs** ([`TabLink`], [`link_tabs`](TabStripLayout::link_tabs)): two tabs or
//!   more joined into one unit, each still a tab of its own (close button, selection,
//!   screen readers). They sit 1 px apart with no separator between them, under a tint
//!   and a line in the unit's colour (the accent colour by default; stronger while one is
//!   selected), with style classes for the app's own look (`linked`, `linked-start`,
//!   `linked-end`, `linked-selected`). They always move as one: a drag of any of them
//!   lifts all, keyboard moves, drag out (all of them, see
//!   [`AnimatedContainer::drag_out_children`]), pinning and groups. A change that would
//!   split a unit (the app or its model moved one tab alone, or put another tab inside
//!   it) is put right before the strip is laid out, so no frame shows the unit apart and
//!   the tabs glide to their places in one movement: the rest of the unit gathers beside
//!   the tab that moved, a tab that landed inside goes after it. The repair goes through
//!   the container's `reorder`, so a bound model (or a handler that keeps the order)
//!   follows before the frame is drawn; an app that moves its tabs later sees them shown
//!   in the repaired order meanwhile, and one that refuses the move (a sorted model)
//!   takes the tabs out of the unit instead (see
//!   [`settle_order`](crate::AnimatedLayoutManagerImpl::settle_order)). A closed tab
//!   leaves its unit, and a unit with one tab left comes apart (`tab-link-changed`).
//!   The strip has no menu or gesture of its own to join or unjoin tabs: the app
//!   provides them ([`link_tabs`](TabStripLayout::link_tabs),
//!   [`unlink_tabs`](TabStripLayout::unlink_tabs); the guide shows a tab menu with
//!   "Unjoin Tabs").
//! - **Multiple selection** (`selection-mode` multiple), as in a browser: a click selects
//!   only that tab, Ctrl+click adds or takes away one, Shift+click selects the range from
//!   the anchor, Ctrl+Shift+click adds it. The active tab (`active-tab`, the one the app
//!   shows) is the one clicked last and stays distinct from the selected set (style
//!   classes `tab-active` and `tab-selected`). Dragging a selected tab drags every
//!   selected tab, as Chrome does: pinned or not, from any group, joined tabs whole, and a
//!   group whose tabs are all selected whole, with its header. They gather beside it and
//!   move as one run in their order (past any group whole when whole groups go with it),
//!   and land as Chrome's `TabStripModel::MoveSelectedTabsTo` puts them: the pinned tabs
//!   stay pinned, at the end of the pinned tabs (or where they were dropped among them),
//!   the others where they were dropped (at the start of the others if that was among the
//!   pinned tabs). Those not in a group taken whole join or leave groups as a single
//!   tab does (see **Drag to reorder**). A run with pinned and other tabs is shown where
//!   it would land while it is held, as Chrome moves it: a gap at the end of the pinned
//!   tabs (or where the run is among them) and one where the run is among the others,
//!   the run drawn together at the pointer; it takes the place where it would start
//!   nearest to where it is drawn (Chrome's `CalculateInsertionIndex`).
//!   Escape puts each back where it was, in its group; a drag out (with a tab that isn't
//!   pinned) carries all of them, as they were. Keyboard moves take only the active
//!   (or focused) tab, as Chrome's (see **Keyboard**).
//! - **Drag to reorder** (the container's `reorderable`): the tab stays on the row, inside
//!   the visible part of the strip, and takes another's place once it covers that one's
//!   middle: single tabs (joined tabs whole), inside groups too, a group's header alone
//!   while the group is open, a collapsed group whole. Where it goes decides its group, by
//!   Chrome's rule (`DraggingTabsSession::CalculateGroupForDraggedTabs`): the group on
//!   both sides of it, else the one it leans towards by a quarter of a tab (it stays in
//!   its own group a little longer), never a collapsed one, never for a pinned tab. While
//!   dragged it is drawn with that group's line, and it lands after that group's header
//!   (out of a group: before it). Each tab whose group changed gets `tab-group-changed`;
//!   the moves go through `reorder`, so a bound model follows. Once the strip changed,
//!   it changes again only after the pointer moved 16 px from there (scaled by the width
//!   of the tab at the new place against `max-tab-width`), Chrome's rule against jitter.
//!   With the container's
//!   `can-drag-out` a drag well off the strip (four times
//!   the drag threshold; never a pinned tab alone, nor only pinned tabs) ends in the container's `drag-out` signal, for the app to start a drag and drop or open a window. As in
//!   `AdwTabBox`, the strip then scrolls back by half the tab and holds the widths, as for
//!   a close under the pointer, when the app takes the tab away; put back (the drag was
//!   cancelled), it opens again and is scrolled into view, or, put back with a
//!   `DragReturn` departure, flies back from where the pointer let it go.
//! - **Keyboard**, as in `AdwTabView` / `AdwTabBar`: arrows, Home/End and Page Up/Down in
//!   the strip move between tabs (and select, in browse mode), Shift+arrows and
//!   Shift+Home/End move the focused tab; window-wide (`enabled-shortcuts`): Ctrl+Page
//!   Up/Down and Ctrl+(Shift+)Tab select the previous or next tab (wrapping), Ctrl+Home/End
//!   the first or last, Alt+1…9 and Alt+0 the first ten, Ctrl+Shift+Page Up/Down and
//!   Ctrl+Shift+Home/End move the active tab. A keyboard move is Chrome's
//!   (`TabStripModel::MoveTabRelative`, `TabStrip::ShiftTabRelative`): only that tab
//!   moves (with its joined tabs), whatever else is selected; it passes the next tab in
//!   its section, and at a group's edge one press joins the open group it meets or
//!   leaves its own where it is (the next press moves on); a collapsed group is passed
//!   whole. Home and End take it to its section's start or end, out of its group
//!   (`TabStrip::MoveTabFirst`, `MoveTabLast`). On a group's header, Shift+arrows move the
//!   group past the next tab or group (`TabStrip::ShiftGroupRelative`). A tab that joins
//!   or leaves a group gets `tab-group-changed`, and screen readers hear it ("Tab moved
//!   into group Work", "Tab removed from group Work"); a tab that moved, its new
//!   position. As
//!   with `AdwTabView`, these are caught before the focused widget sees them (with two
//!   tabs or more), Ctrl+Home/End in a text entry included. Each has a flag in [`TabStripShortcuts`], as in
//!   `AdwTabViewShortcuts`: [`remove_shortcuts`](TabStripLayout::remove_shortcuts) (or the
//!   `enabled-shortcuts` property) turns single ones off and lets their keys through, e.g.
//!   Ctrl+Home/End to an editor's text; `shortcuts` turns them all off or on.
//! - **Selection** is the container's (`browse` mode, or `multiple`, above): a click
//!   selects, closing the active tab selects the one that takes its place (or the one
//!   before), a collapsed group gives the selection to the next shown tab, and the active
//!   tab is scrolled into view (smoothly). A click on a tab only partly in view scrolls it into view
//!   first. A middle click asks to close (`close-request`); a vertical mouse wheel scrolls
//!   sideways.
//! - **Accessibility:** the container is a `tab-list`, tabs are `tab`s (with `selected`),
//!   group headers are buttons with an `expanded` state. Positions in the set count tabs
//!   only ("tab 3 of 12" with a header among them).
//!
//! Separators between tabs are drawn by the layout (hidden next to the selected, hovered or
//! dragged tab, and inside a unit of joined tabs), as are the group line and the units'
//! tint and line.

use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::animated_container::AnimatedContainer;
use crate::animated_container_item::AnimatedContainerItem;
use crate::layout_manager::{
    AnimatedLayoutManager, AnimatedLayoutManagerExt, AnimatedLayoutManagerImpl, Arrangement, ChildPlacement, DecorationContext, DragPosition,
    LayoutChildren, LayoutFeatures, LayoutMotion, Navigation, NavigationContext, Rect, ReorderContext, ReorderKind, Sticky,
};
use crate::motion::Curve;
use crate::timed::{Easing, TimedAnimation, TimedParams};

/// `AdwTabBox`'s timing: opening, closing, resizing and scrolling (ms).
const CHANGE_MS: f64 = 200.0;
/// `AdwTabBox`'s timing for reordering (ms).
const REORDER_MS: f64 = 250.0;

/// The space between two tabs joined into one unit ([`TabLink`]).
const LINK_SPACING: f64 = 1.0;

/// `AdwTabBox`'s edge fades: where they start past the view's edge, and how wide they are.
const FADE_OFFSET: f64 = 6.0;
const FADE_WIDTH: f64 = 36.0;

/// `AdwTab`'s attention mark under a tab: its width (a share of the tab's middle, between
/// a minimum and a maximum; a fixed width for pinned tabs) and how long it takes to grow.
const ATTENTION_PINNED_WIDTH: f64 = 14.0;
const ATTENTION_SHARE: f64 = 0.6;
const ATTENTION_MIN_WIDTH: f64 = 20.0;
const ATTENTION_MAX_WIDTH: f64 = 180.0;
const ATTENTION_MS: f64 = 250.0;

/// The attention mark at the view's edge: a CSS node `indicator` (inside a `revealer` with
/// the style class `attention`), styled like libadwaita's.
pub(crate) mod indicator {
    use super::*;

    #[derive(Default)]
    pub(crate) struct Indicator;

    #[glib::object_subclass]
    impl ObjectSubclass for Indicator {
        const NAME: &'static str = "SmthTabStripIndicator";
        type Type = super::Indicator;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("indicator");
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Indicator {}
    impl WidgetImpl for Indicator {}
}

glib::wrapper! {
    pub(crate) struct Indicator(ObjectSubclass<indicator::Indicator>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// Where joined tabs take their colour from when their [`TabLink`] has none: a hidden CSS
/// node `tablink` (style class `accent`, so libadwaita gives it the accent colour), styled
/// with `animatedcontainer > tablink { color: ...; }`.
pub(crate) mod link_node {
    use super::*;

    #[derive(Default)]
    pub(crate) struct LinkNode;

    #[glib::object_subclass]
    impl ObjectSubclass for LinkNode {
        const NAME: &'static str = "SmthTabStripLinkNode";
        type Type = super::LinkNode;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("tablink");
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for LinkNode {}
    impl WidgetImpl for LinkNode {}
}

glib::wrapper! {
    pub(crate) struct LinkNode(ObjectSubclass<link_node::LinkNode>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// A revealer at one edge of the view with an attention mark in it.
fn edge_indicator(align: gtk::Align, side: &str) -> gtk::Revealer {
    let indicator: Indicator = glib::Object::new();
    indicator.add_css_class(side);
    let revealer: gtk::Revealer = glib::Object::builder()
        .property("accessible-role", gtk::AccessibleRole::Presentation)
        .property("transition-type", gtk::RevealerTransitionType::Crossfade)
        .property("halign", align)
        .property("valign", gtk::Align::Fill)
        .property("can-target", false)
        .property("can-focus", false)
        .property("css-classes", ["attention"].to_value())
        .property("child", &indicator)
        .build();
    revealer
}

/// What a child is to the strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Pinned,
    Header,
    Tab,
}

/// The settings the widths depend on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WidthParams {
    pub spacing: f64,
    pub min_tab: f64,
    pub max_tab: f64,
    pub expand: bool,
    pub homogeneous: bool,
}

/// One child for `widths`: its kind, minimum and natural width, and a width it is held at
/// (closing with the pointer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sizing {
    pub kind: Kind,
    pub min: f64,
    pub nat: f64,
    pub held: Option<f64>,
}

/// Every child's width in a strip `width` wide. Pinned tabs and headers get their natural
/// width, a held tab its held width; the other tabs share what is left: alike
/// (`homogeneous`) between their minimum and `max_tab` (no cap with `expand`), or each by
/// its natural width, shrunk towards its minimum when they don't fit (and, with `expand`,
/// grown alike to fill). Whole pixels; the spare pixels go to the first tabs.
#[cfg(test)]
pub(crate) fn widths(children: &[Sizing], width: f64, p: &WidthParams) -> Vec<f64> {
    widths_gapped(children, width, p, p.spacing * (children.len().max(1) as f64 - 1.0))
}

/// [`widths`] with `gaps` between the children in all (joined tabs sit closer).
pub(crate) fn widths_gapped(children: &[Sizing], width: f64, p: &WidthParams, gaps: f64) -> Vec<f64> {
    let n = children.len();
    if n == 0 {
        return Vec::new();
    }
    let tab_min = |c: &Sizing| c.min.max(p.min_tab).floor();
    let mut out: Vec<f64> = children
        .iter()
        .map(|c| match (c.kind, c.held) {
            (_, Some(w)) => w,
            (Kind::Tab, None) => 0.0,
            _ => c.nat.max(c.min).ceil(),
        })
        .collect();
    let flexible: Vec<usize> = (0..n).filter(|&k| children[k].kind == Kind::Tab && children[k].held.is_none()).collect();
    if flexible.is_empty() {
        return out;
    }
    let fixed: f64 = (0..n).filter(|k| !flexible.contains(k)).map(|k| out[k]).sum();
    let available = (width - fixed - gaps).max(0.0);
    let m = flexible.len() as f64;
    if p.homogeneous {
        let mut base = (available / m).floor();
        if !p.expand {
            base = base.min(p.max_tab);
        }
        let mut spare = if !p.expand && base >= p.max_tab { 0.0 } else { available - base * m };
        for &k in &flexible {
            let mut w = base;
            if spare >= 1.0 {
                w += 1.0;
                spare -= 1.0;
            }
            out[k] = w.max(tab_min(&children[k]));
        }
    } else {
        let mins: Vec<f64> = flexible.iter().map(|&k| tab_min(&children[k])).collect();
        let nats: Vec<f64> = flexible.iter().zip(&mins).map(|(&k, &min)| children[k].nat.ceil().clamp(min, p.max_tab.max(min))).collect();
        let (sum_min, sum_nat): (f64, f64) = (mins.iter().sum(), nats.iter().sum());
        let ws: Vec<f64> = if sum_nat > available {
            // Shrink each by the same share of what it can give up.
            let f = if sum_nat > sum_min { ((available - sum_min) / (sum_nat - sum_min)).clamp(0.0, 1.0) } else { 0.0 };
            mins.iter().zip(&nats).map(|(&min, &nat)| (min + (nat - min) * f).floor()).collect()
        } else if p.expand {
            let extra = ((available - sum_nat) / m).floor();
            nats.iter().map(|&nat| nat + extra).collect()
        } else {
            nats
        };
        for (&k, w) in flexible.iter().zip(ws) {
            out[k] = w;
        }
    }
    out
}

/// A run of children that moves as one when another tab passes it: a tab, or a group
/// (header and its tabs, shown or not). Indices into all children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unit {
    pub first: usize,
    pub last: usize,
}

/// Where a dragged child (or run of children) goes: the farthest unit on either side whose
/// middle the dragged box (`drawn`, the whole run's, widened by half the spacing on each
/// side: the room its place takes) covers. (No wider: a unit passed moves by just that
/// room, so its middle leaves the box and the pointer held still doesn't swap it back.)
/// `centres[u]` is unit `u`'s middle along the row, `None` when it isn't shown. `moving`
/// is the first and last index of what is dragged; units are in child order and don't
/// overlap it. The answer is the place the run's last child takes going forward, or its
/// first child going back (for one child, its place).
pub(crate) fn drag_target(units: &[Unit], centres: &[Option<f64>], moving: (usize, usize), drawn: Rect, spacing: f64) -> Option<usize> {
    let (lo, hi) = (drawn.x - spacing / 2.0, drawn.x + drawn.w + spacing / 2.0);
    let covered = |u: usize| centres[u].is_some_and(|c| c > lo && c < hi);
    let after = (0..units.len()).filter(|&u| units[u].first > moving.1 && covered(u)).max_by_key(|&u| units[u].first);
    let before = (0..units.len()).filter(|&u| units[u].last < moving.0 && covered(u)).min_by_key(|&u| units[u].first);
    match (after, before) {
        (Some(u), _) => Some(units[u].last),
        (None, Some(u)) => Some(units[u].first),
        _ => None,
    }
}

/// One neighbour of a dragged selection's unpinned tabs where they would land: its group
/// and whether that group is collapsed.
pub(crate) type Neighbour<G> = Option<(Option<G>, bool)>;

/// Which group the unpinned tabs of a dragged selection join, by Chrome's rule
/// (`DraggingTabsSession::CalculateGroupForDraggedTabs`): the group on both sides of
/// where they land, or else the one they lean towards. `left` and `right` are the tabs
/// next to them there (group headers left out), `left_edge` where a tab right after the
/// left one starts (`start` without one), `x` where the first of them is drawn and `buffer` a quarter of
/// its width; `current` is the group they are in now (they stay in it a little longer,
/// so a group's edge doesn't flicker, but not past `start`, where they can be drawn
/// first: they could never leave). A collapsed group is never joined, and with the
/// run pushed to the end of the strip (`at_end`) they leave the group on their left.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lean_group<G: PartialEq + Clone>(left: Neighbour<G>, left_edge: f64, right: Neighbour<G>, current: Option<&G>, x: f64, buffer: f64, start: f64, at_end: bool) -> Option<G> {
    let (left_group, left_collapsed) = left.unwrap_or((None, false));
    let (right_group, right_collapsed) = right.unwrap_or((None, false));
    if left_group == right_group {
        return left_group;
    }
    let mut edge = left_edge;
    if left_group.is_some() && left_group.as_ref() == current {
        edge += buffer;
    }
    // (Half a pixel: boxes are rounded.)
    if right_group.is_some() && right_group.as_ref() == current && edge > start + 0.5 {
        edge -= buffer;
    }
    if let Some(g) = left_group.filter(|_| !left_collapsed) {
        if at_end {
            return None;
        }
        if x <= edge - buffer {
            return Some(g);
        }
    }
    if x >= edge + buffer
        && let Some(g) = right_group.filter(|_| !right_collapsed)
    {
        return Some(g);
    }
    None
}

/// Where the children of a dragged selection land, as Chrome's
/// `TabStripModel::MoveSelectedTabsTo` puts them: `items` are all children in order with
/// the run (`run`, in order) together somewhere among them. The pinned ones stay pinned,
/// at the run's place if that is among the pinned tabs, else at the end of the pinned
/// tabs; the others (tabs, joined tabs, whole groups with their header) at the run's
/// place if that is past the pinned tabs, else at their start. Group headers decide the
/// rest: tabs that join group `into` go after its header, and tabs that join none never
/// stay between a group's header and its tabs or inside a group (they go before the
/// header, or after the group, whichever is nearer).
pub(crate) fn selection_landing<K: PartialEq + Clone, G: PartialEq>(
    items: &[K],
    run: &[K],
    pinned: impl Fn(&K) -> bool,
    header_of: impl Fn(&K) -> Option<G>,
    group: impl Fn(&K) -> Option<G>,
    into: Option<&G>,
) -> Vec<K> {
    let Some(first) = items.iter().position(|k| run.contains(k)) else { return items.to_vec() };
    let others: Vec<K> = items.iter().filter(|k| !run.contains(k)).cloned().collect();
    let at = items[..first].iter().filter(|k| !run.contains(k)).count();
    let pinned_count = others.iter().take_while(|k| pinned(k)).count();
    let moving: Vec<K> = items.iter().filter(|k| run.contains(k)).cloned().collect();
    let (run_pinned, run_rest): (Vec<K>, Vec<K>) = moving.into_iter().partition(|k| pinned(k));
    let pinned_at = at.min(pinned_count);
    let mut rest_at = at.max(pinned_count);
    // The group a child counts in (a header: its own).
    let in_group = |k: &K| header_of(k).or_else(|| group(k));
    match into {
        Some(g) => {
            if rest_at < others.len() && header_of(&others[rest_at]).as_ref() == Some(g) {
                rest_at += 1;
            }
        }
        None if rest_at > pinned_count && rest_at < others.len() => {
            // Inside a group (or right after its header): out, to the nearer side.
            if let Some(h) = in_group(&others[rest_at - 1])
                && header_of(&others[rest_at]).is_none()
                && group(&others[rest_at]).as_ref() == Some(&h)
            {
                let lo = (0..rest_at).rev().take_while(|&n| in_group(&others[n]).as_ref() == Some(&h)).last().unwrap_or(rest_at);
                let hi = (rest_at..others.len()).take_while(|&n| header_of(&others[n]).is_none() && group(&others[n]).as_ref() == Some(&h)).last().map_or(rest_at, |n| n + 1);
                rest_at = if rest_at - lo >= hi - rest_at { hi } else { lo };
            }
        }
        None => {}
    }
    let mut out = others[..pinned_at].to_vec();
    out.extend(run_pinned);
    out.extend_from_slice(&others[pinned_at..rest_at]);
    out.extend(run_rest);
    out.extend_from_slice(&others[rest_at..]);
    out
}

mod group {
    use super::*;

    #[derive(glib::Properties, Default)]
    #[properties(wrapper_type = super::TabGroup)]
    pub struct TabGroup {
        /// The group's name (for the app's header, and its accessible label).
        #[property(get, set)]
        pub(super) title: RefCell<String>,
        /// The group's colour (the line under its tabs).
        #[property(get, set)]
        pub(super) color: RefCell<Option<gdk::RGBA>>,
        /// Its tabs are hidden: only the header shows.
        #[property(get, set)]
        pub(super) collapsed: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TabGroup {
        const NAME: &'static str = "SmthTabGroup";
        type Type = super::TabGroup;
    }

    #[glib::derived_properties]
    impl ObjectImpl for TabGroup {}
}

glib::wrapper! {
    /// A group of tabs in a [`TabStripLayout`]: a title, a colour, and whether it is
    /// collapsed. Assign tabs with [`TabStripLayout::set_tab_group`] and a header (the
    /// widget that shows the group, usually a button that collapses it) with
    /// [`TabStripLayout::set_group_header`]. Changing `collapsed` or `color` updates every
    /// strip showing the group.
    pub struct TabGroup(ObjectSubclass<group::TabGroup>);
}

impl TabGroup {
    /// A group with a title and a colour.
    pub fn new(title: &str, color: &gdk::RGBA) -> Self {
        glib::Object::builder().property("title", title).property("color", color).build()
    }
}

mod link {
    use super::*;

    #[derive(glib::Properties, Default)]
    #[properties(wrapper_type = super::TabLink)]
    pub struct TabLink {
        /// The unit's colour: its tint and the line under it (`None`: the accent colour,
        /// see [`TabStripLayout`](super::TabStripLayout)).
        #[property(get, set)]
        pub(super) color: RefCell<Option<gdk::RGBA>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TabLink {
        const NAME: &'static str = "SmthTabLink";
        type Type = super::TabLink;
    }

    #[glib::derived_properties]
    impl ObjectImpl for TabLink {}
}

glib::wrapper! {
    /// Tabs of a [`TabStripLayout`] joined into one unit (two web pages side by side,
    /// say): each stays a tab of its own (its close button, its selection, its place for
    /// screen readers), but they sit together, are drawn joined and always move as one:
    /// dragged (any of them lifts all), moved with the keyboard, dragged out
    /// ([`AnimatedContainer::drag_out_children`]), pinned and put in a group together.
    /// Join tabs with [`TabStripLayout::link_tabs`] or
    /// [`TabStripLayout::set_tab_link`]; a tab leaves when it is closed or unjoined, and a
    /// unit with one tab left comes apart (`tab-link-changed`). There is no limit on how
    /// many tabs a unit has; an app keeps its own. Changing `color` updates every strip
    /// showing the unit.
    pub struct TabLink(ObjectSubclass<link::TabLink>);
}

impl Default for TabLink {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl TabLink {
    /// A unit drawn in the accent colour.
    pub fn new() -> Self {
        Self::default()
    }
}

/// What the layout knows about one child.
#[derive(Clone, Default)]
struct TabInfo {
    pinned: bool,
    group: Option<TabGroup>,
    header_of: Option<TabGroup>,
    /// The unit of joined tabs it is in.
    link: Option<TabLink>,
    /// What the tab shows in its middle (icon and title), for the attention mark's width.
    content: Option<glib::WeakRef<gtk::Widget>>,
}

/// The width of a tab's middle as `AdwTab` measures it: what its content needs (natural
/// width), but no more than the content has (allocated, less what the tab is drawn narrower
/// than it is allocated mid-animation). `None` without a content widget inside the tab.
fn content_width(item: &AnimatedContainerItem, content: Option<&glib::WeakRef<gtk::Widget>>, drawn_w: f64) -> Option<f64> {
    let content = content?.upgrade()?;
    if !content.is_visible() || !content.is_ancestor(item) {
        return None;
    }
    let natural = content.measure(gtk::Orientation::Horizontal, -1).1 as f64;
    let squeezed = (item.width() as f64 - drawn_w).max(0.0);
    Some(natural.min(content.width() as f64 - squeezed).max(0.0))
}

/// Widths held while the pointer stays after a close.
struct Frozen {
    widths: Vec<(glib::WeakRef<AnimatedContainerItem>, f64)>,
    total: i32,
}

glib::bitflags::bitflags! {
    /// The strip's window-wide shortcuts, one flag each, as `AdwTabViewShortcuts` (the
    /// GObject flags type `SmthTabStripShortcuts`): turn single ones off with
    /// [`TabStripLayout::remove_shortcuts`] (or the `enabled-shortcuts` property) and the
    /// key goes on to the focused widget and the rest of the window. All are on by default.
    ///
    /// ```no_run
    /// # use gtk_smth::{TabStripLayout, TabStripShortcuts};
    /// # let layout = TabStripLayout::new();
    /// // A text editor keeps Ctrl+Home/End for its text.
    /// layout.remove_shortcuts(TabStripShortcuts::CONTROL_HOME | TabStripShortcuts::CONTROL_END);
    /// ```
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct TabStripShortcuts: u32 {
        /// No shortcuts.
        const NONE = 0;
        /// Ctrl+Tab: select the next tab (wrapping).
        const CONTROL_TAB = 1 << 0;
        /// Ctrl+Shift+Tab: select the previous tab (wrapping).
        const CONTROL_SHIFT_TAB = 1 << 1;
        /// Ctrl+Page Up: select the previous tab (wrapping).
        const CONTROL_PAGE_UP = 1 << 2;
        /// Ctrl+Page Down: select the next tab (wrapping).
        const CONTROL_PAGE_DOWN = 1 << 3;
        /// Ctrl+Home: select the first tab.
        const CONTROL_HOME = 1 << 4;
        /// Ctrl+End: select the last tab.
        const CONTROL_END = 1 << 5;
        /// Ctrl+Shift+Page Up: move the active tab back (into or out of a group first, at its edge).
        const CONTROL_SHIFT_PAGE_UP = 1 << 6;
        /// Ctrl+Shift+Page Down: move the active tab forward (into or out of a group first, at its edge).
        const CONTROL_SHIFT_PAGE_DOWN = 1 << 7;
        /// Ctrl+Shift+Home: move the active tab to the start (of its section), out of its group.
        const CONTROL_SHIFT_HOME = 1 << 8;
        /// Ctrl+Shift+End: move the active tab to the end (of its section), out of its group.
        const CONTROL_SHIFT_END = 1 << 9;
        /// Alt+1…9: select the first nine tabs.
        const ALT_DIGITS = 1 << 10;
        /// Alt+0: select the tenth tab.
        const ALT_ZERO = 1 << 11;
        /// All of them (the default).
        const ALL_SHORTCUTS = 0xFFF;
    }
}

impl Default for TabStripShortcuts {
    fn default() -> Self {
        Self::ALL_SHORTCUTS
    }
}

// The GObject side, as `#[glib::flags]` writes it (written out here so the flags keep
// their docs; the macro drops them).
impl TabStripShortcuts {
    fn register() -> glib::Type {
        static TYPE: OnceLock<glib::Type> = OnceLock::new();
        *TYPE.get_or_init(|| {
            let values: Vec<glib::gobject_ffi::GFlagsValue> = [
                (Self::NONE, c"SMTH_TAB_STRIP_SHORTCUT_NONE", c"none"),
                (Self::CONTROL_TAB, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_TAB", c"control-tab"),
                (Self::CONTROL_SHIFT_TAB, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_SHIFT_TAB", c"control-shift-tab"),
                (Self::CONTROL_PAGE_UP, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_PAGE_UP", c"control-page-up"),
                (Self::CONTROL_PAGE_DOWN, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_PAGE_DOWN", c"control-page-down"),
                (Self::CONTROL_HOME, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_HOME", c"control-home"),
                (Self::CONTROL_END, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_END", c"control-end"),
                (Self::CONTROL_SHIFT_PAGE_UP, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_SHIFT_PAGE_UP", c"control-shift-page-up"),
                (Self::CONTROL_SHIFT_PAGE_DOWN, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_SHIFT_PAGE_DOWN", c"control-shift-page-down"),
                (Self::CONTROL_SHIFT_HOME, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_SHIFT_HOME", c"control-shift-home"),
                (Self::CONTROL_SHIFT_END, c"SMTH_TAB_STRIP_SHORTCUT_CONTROL_SHIFT_END", c"control-shift-end"),
                (Self::ALT_DIGITS, c"SMTH_TAB_STRIP_SHORTCUT_ALT_DIGITS", c"alt-digits"),
                (Self::ALT_ZERO, c"SMTH_TAB_STRIP_SHORTCUT_ALT_ZERO", c"alt-zero"),
                (Self::ALL_SHORTCUTS, c"SMTH_TAB_STRIP_SHORTCUT_ALL_SHORTCUTS", c"all-shortcuts"),
            ]
            .into_iter()
            .map(|(flag, name, nick): (Self, &'static std::ffi::CStr, &'static std::ffi::CStr)| glib::gobject_ffi::GFlagsValue {
                value: flag.bits(),
                value_name: name.as_ptr(),
                value_nick: nick.as_ptr(),
            })
            .chain(std::iter::once(glib::gobject_ffi::GFlagsValue { value: 0, value_name: std::ptr::null(), value_nick: std::ptr::null() }))
            .collect();
            // GLib keeps the values for the life of the process.
            let values = Box::leak(values.into_boxed_slice());
            // SAFETY: a null-terminated array that lives for the process; the name is
            // registered once (the `OnceLock`).
            let type_: glib::Type = unsafe { glib::translate::from_glib(glib::gobject_ffi::g_flags_register_static(c"SmthTabStripShortcuts".as_ptr(), values.as_ptr())) };
            assert!(type_.is_valid());
            type_
        })
    }
}

impl glib::translate::IntoGlib for TabStripShortcuts {
    type GlibType = u32;

    fn into_glib(self) -> u32 {
        self.bits()
    }
}

impl glib::translate::FromGlib<u32> for TabStripShortcuts {
    unsafe fn from_glib(value: u32) -> Self {
        Self::from_bits_truncate(value)
    }
}

impl glib::prelude::StaticType for TabStripShortcuts {
    fn static_type() -> glib::Type {
        Self::register()
    }
}

impl glib::value::ValueType for TabStripShortcuts {
    type Type = Self;
}

// SAFETY: the checker makes sure the value holds this flags type.
unsafe impl<'a> glib::value::FromValue<'a> for TabStripShortcuts {
    type Checker = glib::value::GenericValueTypeChecker<Self>;

    unsafe fn from_value(value: &'a glib::Value) -> Self {
        // SAFETY: the checker passed, so the value holds flags.
        unsafe { glib::translate::from_glib(glib::gobject_ffi::g_value_get_flags(glib::translate::ToGlibPtr::to_glib_none(value).0)) }
    }
}

impl glib::value::ToValue for TabStripShortcuts {
    fn to_value(&self) -> glib::Value {
        let mut value = glib::Value::for_value_type::<Self>();
        // SAFETY: the value was made for this flags type.
        unsafe { glib::gobject_ffi::g_value_set_flags(glib::translate::ToGlibPtrMut::to_glib_none_mut(&mut value).0, self.bits()) }
        value
    }

    fn value_type(&self) -> glib::Type {
        Self::register()
    }
}

impl From<TabStripShortcuts> for glib::Value {
    fn from(v: TabStripShortcuts) -> Self {
        glib::value::ToValue::to_value(&v)
    }
}

impl glib::HasParamSpec for TabStripShortcuts {
    type ParamSpec = glib::ParamSpecFlags;
    type SetValue = Self;
    type BuilderFn = fn(&str) -> glib::ParamSpecFlagsBuilder<'_, Self>;

    fn param_spec_builder() -> Self::BuilderFn {
        |name| Self::ParamSpec::builder(name)
    }
}

mod imp {
    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::TabStripLayout)]
    pub struct TabStripLayout {
        /// Space between tabs (separators are drawn in it).
        #[property(get, set = Self::set_spacing, minimum = 0, maximum = 1000, default = 6, explicit_notify)]
        pub(super) spacing: Cell<u32>,
        /// The narrowest a tab gets (or its own minimum, if more); below that the strip
        /// scrolls.
        #[property(get, set = Self::set_min_tab_width, minimum = 1, maximum = 10000, default = 120, explicit_notify)]
        pub(super) min_tab_width: Cell<u32>,
        /// The widest a tab gets unless `expand-tabs` (and its natural width's cap with
        /// `homogeneous` off).
        #[property(get, set = Self::set_max_tab_width, minimum = 1, maximum = 10000, default = 220, explicit_notify)]
        pub(super) max_tab_width: Cell<u32>,
        /// Tabs grow to fill the strip (`AdwTabBar:expand-tabs`); otherwise they stop at
        /// `max-tab-width` and leave room at the end.
        #[property(get, set = Self::set_expand_tabs, default = true, explicit_notify)]
        pub(super) expand_tabs: Cell<bool>,
        /// All tabs alike (browsers, `AdwTabBar`); off: each by its natural width (its
        /// title), shrinking alike when they don't fit.
        #[property(get, set = Self::set_homogeneous, default = true, explicit_notify)]
        pub(super) homogeneous: Cell<bool>,
        /// Which window-wide shortcuts are on ([`TabStripShortcuts`], all by default),
        /// like `AdwTabView:shortcuts`. As there, they are caught before the focused
        /// widget sees them while the strip has two tabs or more: with `CONTROL_HOME` and
        /// `CONTROL_END` on, Ctrl+Home/End no longer move the cursor of a focused entry
        /// or text view. A shortcut that is off lets its key through. In a `.ui` file:
        /// `control-home | control-end`, ... (the flags' nicks). See also
        /// [`add_shortcuts`](super::TabStripLayout::add_shortcuts) and
        /// [`remove_shortcuts`](super::TabStripLayout::remove_shortcuts).
        #[property(get, set = Self::set_enabled_shortcuts, default = TabStripShortcuts::ALL_SHORTCUTS, explicit_notify)]
        ///
        /// Whether any window-wide shortcut is on: the on/off switch over
        /// `enabled-shortcuts`, kept in step with it. False turns them all off; true turns
        /// them all on if none was, and leaves a chosen set as it is.
        #[property(name = "shortcuts", get = Self::any_shortcut, set = Self::set_shortcuts, type = bool, default = true, explicit_notify)]
        pub(super) enabled_shortcuts: Cell<TabStripShortcuts>,
        /// Tab widths are held after a close until the pointer leaves the strip.
        #[property(get)]
        pub(super) resize_frozen: Cell<bool>,

        infos: RefCell<Vec<(glib::WeakRef<AnimatedContainerItem>, TabInfo)>>,
        groups: RefCell<Vec<(TabGroup, Vec<glib::SignalHandlerId>)>>,
        /// The units of joined tabs shown, and their `color` handlers.
        links: RefCell<Vec<(TabLink, glib::SignalHandlerId)>>,
        /// The order when every unit was last whole: what a repair goes back to.
        pub(super) link_order: RefCell<Vec<glib::WeakRef<AnimatedContainerItem>>>,
        /// Where Shift+click extends the selection from (multiple selection).
        anchor: RefCell<Option<glib::WeakRef<AnimatedContainerItem>>>,
        /// The node joined tabs take their colour from (an overlay).
        link_node: RefCell<Option<LinkNode>>,
        /// An item with an info was freed: its info (and the groups only it used) is let
        /// go when idle.
        prune_queued: Cell<bool>,
        /// The tabs (not pinned) and their widths at the last allocation, and the strip's
        /// width then.
        last: RefCell<Vec<(glib::WeakRef<AnimatedContainerItem>, f64)>>,
        last_width: Cell<i32>,
        frozen: RefCell<Option<Frozen>>,
        pub(super) pointer_inside: Cell<bool>,
        hovered: RefCell<Option<glib::WeakRef<AnimatedContainerItem>>>,
        /// The active tab: the one the app shows. In browse (or single) mode the selected
        /// tab; with `selection-mode` multiple, the one clicked last, as in a browser
        /// (always one of the selected tabs, which the others join with Ctrl or Shift).
        /// Read-only for `.ui` files: set it with
        /// [`set_active_tab`](super::TabStripLayout::set_active_tab).
        #[property(name = "active-tab", get = Self::active_tab, type = Option<AnimatedContainerItem>)]
        selected: RefCell<Option<(glib::WeakRef<AnimatedContainerItem>, usize)>>,
        /// Scroll the selected tab into view after the next allocation.
        pending_scroll: Cell<bool>,
        /// A tab that opened: scrolled into view after the allocation, as `AdwTabBox` does
        /// for every page attached (also one put back after a drag out was cancelled).
        open_scroll: RefCell<Option<glib::WeakRef<AnimatedContainerItem>>>,
        /// Tabs that came from a drop (`finish_drop_with`): they open where the pointer
        /// put them, with no scroll.
        pub(super) dropped: RefCell<Vec<glib::WeakRef<AnimatedContainerItem>>>,
        /// What `attached` installed.
        controllers: RefCell<Vec<gtk::EventController>>,
        handlers: RefCell<Vec<glib::SignalHandlerId>>,
        global_shortcuts: RefCell<Option<gtk::ShortcutController>>,
        /// The attention marks at the view's left and right edges (overlays), and whether
        /// each should show.
        indicators: RefCell<Option<[gtk::Revealer; 2]>>,
        indicators_wanted: Cell<(bool, bool)>,
        /// How far the view scrolled to open room for a tab dragged in (`begin_drop`), to
        /// scroll back if it leaves.
        pub(super) drop_scroll: Cell<f64>,
        /// Each tab's attention mark under it, growing and shrinking.
        attention: RefCell<Vec<(glib::WeakRef<AnimatedContainerItem>, TimedAnimation<f64>)>>,
        /// The children of a browser's selection being dragged (multiple selection: the
        /// selected tabs from anywhere in the strip), as the drag gathered them.
        pub(super) selection_run: RefCell<Vec<glib::WeakRef<AnimatedContainerItem>>>,
        /// While such a drag is under way, once it has moved: the group its unpinned
        /// tabs would join where they are now (`None` inside: none), drawn so.
        pub(super) drag_group: RefCell<Option<Option<TabGroup>>>,
        /// The group collapsed while its header is dragged (opened again at the end).
        drag_collapsed: RefCell<Option<TabGroup>>,
        /// Where the pointer was (along the row) when a drag last changed the strip: it
        /// changes it again only once the pointer moved on from there (Chrome's rule).
        reorder_anchor: Cell<Option<f64>>,
    }

    impl Default for TabStripLayout {
        fn default() -> Self {
            Self {
                spacing: Cell::new(6),
                min_tab_width: Cell::new(120),
                max_tab_width: Cell::new(220),
                expand_tabs: Cell::new(true),
                homogeneous: Cell::new(true),
                enabled_shortcuts: Cell::new(TabStripShortcuts::ALL_SHORTCUTS),
                resize_frozen: Cell::new(false),
                infos: RefCell::default(),
                groups: RefCell::default(),
                links: RefCell::default(),
                link_order: RefCell::default(),
                anchor: RefCell::default(),
                link_node: RefCell::default(),
                prune_queued: Cell::new(false),
                last: RefCell::default(),
                last_width: Cell::new(0),
                frozen: RefCell::default(),
                pointer_inside: Cell::new(false),
                hovered: RefCell::default(),
                selected: RefCell::default(),
                pending_scroll: Cell::new(false),
                open_scroll: RefCell::default(),
                dropped: RefCell::default(),
                controllers: RefCell::default(),
                handlers: RefCell::default(),
                global_shortcuts: RefCell::default(),
                indicators: RefCell::default(),
                indicators_wanted: Cell::new((false, false)),
                drop_scroll: Cell::new(0.0),
                attention: RefCell::default(),
                selection_run: RefCell::default(),
                drag_group: RefCell::default(),
                drag_collapsed: RefCell::default(),
                reorder_anchor: Cell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TabStripLayout {
        const NAME: &'static str = "SmthTabStripLayout";
        type Type = super::TabStripLayout;
        type ParentType = AnimatedLayoutManager;
    }

    #[glib::derived_properties]
    impl ObjectImpl for TabStripLayout {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // A middle click on a tab: the app closes it (or not).
                    glib::subclass::Signal::builder("close-request").param_types([AnimatedContainerItem::static_type()]).run_last().build(),
                    // A tab joined a unit or left it (unjoined, or the last one left when
                    // the others closed).
                    glib::subclass::Signal::builder("tab-link-changed").param_types([AnimatedContainerItem::static_type()]).run_last().build(),
                    // A tab joined a group or left it (`set_tab_group`, pinned, joined
                    // to tabs of another group, or dragged in or out with a selection).
                    glib::subclass::Signal::builder("tab-group-changed").param_types([AnimatedContainerItem::static_type()]).run_last().build(),
                ]
            })
        }

        fn dispose(&self) {
            self.infos.take();
            for (group, handlers) in self.groups.take() {
                for h in handlers {
                    group.disconnect(h);
                }
            }
            for (link, handler) in self.links.take() {
                link.disconnect(handler);
            }
        }
    }

    impl TabStripLayout {
        fn set_spacing(&self, v: u32) {
            if self.spacing.replace(v) != v {
                self.obj().layout_changed();
                self.obj().notify_spacing();
            }
        }

        fn set_min_tab_width(&self, v: u32) {
            if self.min_tab_width.replace(v) != v {
                self.obj().layout_changed();
                self.obj().notify_min_tab_width();
            }
        }

        fn set_max_tab_width(&self, v: u32) {
            if self.max_tab_width.replace(v) != v {
                self.obj().layout_changed();
                self.obj().notify_max_tab_width();
            }
        }

        fn set_expand_tabs(&self, v: bool) {
            if self.expand_tabs.replace(v) != v {
                self.obj().layout_changed();
                self.obj().notify_expand_tabs();
            }
        }

        fn set_homogeneous(&self, v: bool) {
            if self.homogeneous.replace(v) != v {
                self.obj().layout_changed();
                self.obj().notify_homogeneous();
            }
        }

        fn any_shortcut(&self) -> bool {
            !self.enabled_shortcuts.get().is_empty()
        }

        fn set_shortcuts(&self, v: bool) {
            if v != self.any_shortcut() {
                self.set_enabled_shortcuts(if v { TabStripShortcuts::ALL_SHORTCUTS } else { TabStripShortcuts::empty() });
            }
        }

        pub(super) fn set_enabled_shortcuts(&self, v: TabStripShortcuts) {
            let old = self.enabled_shortcuts.replace(v);
            if old == v {
                return;
            }
            if let Some(c) = self.global_shortcuts.borrow().as_ref() {
                c.set_propagation_phase(Self::shortcut_phase(v));
            }
            self.obj().notify_enabled_shortcuts();
            if old.is_empty() != v.is_empty() {
                self.obj().notify_shortcuts();
            }
        }

        /// With none on, the controller doesn't look at keys at all.
        fn shortcut_phase(v: TabStripShortcuts) -> gtk::PropagationPhase {
            if v.is_empty() { gtk::PropagationPhase::None } else { gtk::PropagationPhase::Capture }
        }

        fn params(&self) -> WidthParams {
            WidthParams {
                spacing: self.spacing.get() as f64,
                min_tab: self.min_tab_width.get() as f64,
                max_tab: self.max_tab_width.get() as f64,
                expand: self.expand_tabs.get(),
                homogeneous: self.homogeneous.get(),
            }
        }

        pub(super) fn info(&self, item: &AnimatedContainerItem) -> TabInfo {
            let infos = self.infos.borrow();
            infos.iter().find(|(w, _)| w.upgrade().as_ref() == Some(item)).map(|(_, i)| i.clone()).unwrap_or_default()
        }

        pub(super) fn update_info(&self, item: &AnimatedContainerItem, f: impl FnOnce(&mut TabInfo)) {
            let mut infos = self.infos.borrow_mut();
            infos.retain(|(w, _)| w.upgrade().is_some());
            match infos.iter_mut().find(|(w, _)| w.upgrade().as_ref() == Some(item)) {
                Some((_, info)) => f(info),
                None => {
                    let mut info = TabInfo::default();
                    f(&mut info);
                    infos.push((item.downgrade(), info));
                    // (Not from inside the notify: it may come while `infos` is borrowed.)
                    let weak = self.obj().downgrade();
                    item.add_weak_ref_notify_local(move || {
                        let Some(layout) = weak.upgrade() else { return };
                        if layout.imp().prune_queued.replace(true) {
                            return;
                        }
                        let weak = layout.downgrade();
                        glib::idle_add_local_once(move || {
                            if let Some(layout) = weak.upgrade() {
                                layout.imp().prune_queued.set(false);
                                layout.imp().sync_groups();
                            }
                        });
                    });
                }
            }
        }

        pub(super) fn kind(&self, item: &AnimatedContainerItem) -> Kind {
            let info = self.info(item);
            if info.header_of.is_some() {
                Kind::Header
            } else if info.pinned {
                Kind::Pinned
            } else {
                Kind::Tab
            }
        }

        /// Watch exactly the groups a tab or header in the container is in: a group no
        /// one uses any more is let go (its handlers disconnected, its reference
        /// dropped), and a tab put back as the same item is followed again.
        pub(super) fn sync_groups(&self) {
            let mut used: Vec<TabGroup> = Vec::new();
            let mut used_links: Vec<TabLink> = Vec::new();
            {
                let mut infos = self.infos.borrow_mut();
                infos.retain(|(w, _)| w.upgrade().is_some());
                for (w, info) in infos.iter() {
                    if !w.upgrade().is_some_and(|i| i.parent().is_some()) {
                        continue;
                    }
                    for g in [&info.group, &info.header_of].into_iter().flatten() {
                        if !used.contains(g) {
                            used.push(g.clone());
                        }
                    }
                    if let Some(l) = &info.link
                        && !used_links.contains(l)
                    {
                        used_links.push(l.clone());
                    }
                }
            }
            let gone_links: Vec<(TabLink, glib::SignalHandlerId)> = {
                let mut links = self.links.borrow_mut();
                let (keep, gone) = std::mem::take(&mut *links).into_iter().partition(|(l, _)| used_links.contains(l));
                *links = keep;
                gone
            };
            for (link, handler) in gone_links {
                link.disconnect(handler);
            }
            for link in &used_links {
                self.watch_link(link);
            }
            let gone: Vec<(TabGroup, Vec<glib::SignalHandlerId>)> = {
                let mut groups = self.groups.borrow_mut();
                let (keep, gone) = std::mem::take(&mut *groups).into_iter().partition(|(g, _)| used.contains(g));
                *groups = keep;
                gone
            };
            for (group, handlers) in gone {
                for h in handlers {
                    group.disconnect(h);
                }
            }
            for group in &used {
                self.watch_group(group);
            }
        }

        /// Follow `collapsed` and `color` of a group the layout shows.
        pub(super) fn watch_group(&self, group: &TabGroup) {
            if self.groups.borrow().iter().any(|(g, _)| g == group) {
                return;
            }
            let weak = self.obj().downgrade();
            let collapsed = group.connect_collapsed_notify(glib::clone!(#[strong] weak, move |group| {
                if let Some(layout) = weak.upgrade() {
                    layout.imp().group_collapsed(group);
                }
            }));
            let color = group.connect_color_notify(move |_| {
                if let Some(container) = weak.upgrade().and_then(|l| l.container()) {
                    container.queue_draw();
                }
            });
            self.groups.borrow_mut().push((group.clone(), vec![collapsed, color]));
        }

        /// Follow `color` of a unit the layout shows.
        pub(super) fn watch_link(&self, link: &TabLink) {
            if self.links.borrow().iter().any(|(l, _)| l == link) {
                return;
            }
            let weak = self.obj().downgrade();
            let handler = link.connect_color_notify(move |_| {
                if let Some(container) = weak.upgrade().and_then(|l| l.container()) {
                    container.queue_draw();
                }
            });
            self.links.borrow_mut().push((link.clone(), handler));
        }

        fn group_collapsed(&self, group: &TabGroup) {
            let obj = self.obj();
            let Some(container) = obj.container() else { return };
            // The header says whether its group is open.
            for item in container.layout_children_items() {
                if self.info(&item).header_of.as_ref() == Some(group) {
                    item.update_state(&[gtk::accessible::State::Expanded(Some(!group.collapsed()))]);
                }
            }
            // A collapsing group gives the selection to the next shown tab (not one
            // collapsed only while its header is dragged, as in Chrome).
            let selected = self.active_tab();
            obj.layout_changed();
            if self.drag_collapsed.borrow().as_ref() == Some(group) {
                return;
            }
            if group.collapsed() {
                // Selected tabs it hides leave the selection.
                let hidden: Vec<AnimatedContainerItem> = container.selected_children().into_iter().filter(|i| self.info(i).group.as_ref() == Some(group)).collect();
                if !hidden.is_empty() && container.selection_mode() == gtk::SelectionMode::Multiple {
                    let rest: Vec<AnimatedContainerItem> = container.selected_children().into_iter().filter(|i| !hidden.contains(i)).collect();
                    if !rest.is_empty() {
                        container.set_selection(&rest, None);
                    }
                }
            }
            if let Some(selected) = selected
                && group.collapsed()
                && self.info(&selected).group.as_ref() == Some(group)
            {
                let items = container.layout_children_items();
                let from = items.iter().position(|i| i == &selected).unwrap_or(0);
                let next = items[from..].iter().chain(items[..from].iter().rev()).find(|i| self.selectable_tab(i)).cloned();
                if let Some(next) = next {
                    self.activate(&container, &next);
                }
            }
        }

        /// A tab the selection can go to: shown, selectable, not a header.
        pub(super) fn selectable_tab(&self, item: &AnimatedContainerItem) -> bool {
            item.is_visible() && !item.is_filtered_out() && !item.is_hidden_by_layout() && item.selectable() && self.info(item).header_of.is_none()
        }

        /// Notice closes: a tab that was here at the last allocation and has left its
        /// container, while the pointer is over the strip, holds the widths; a new tab
        /// lets them go.
        fn sync(&self, children: &LayoutChildren) {
            let present: Vec<AnimatedContainerItem> = (0..children.len()).map(|k| children.item(k).clone()).collect();
            let last = self.last.borrow();
            // Gone from its container (it may be gone altogether), not just hidden.
            let closed = last.iter().any(|(w, _)| w.upgrade().is_none_or(|i| i.parent().is_none()));
            let opened = present.iter().any(|i| self.kind(i) == Kind::Tab && !last.iter().any(|(w, _)| w.upgrade().as_ref() == Some(i)));
            if opened && !last.is_empty() {
                let drop_child = children.container().drop_child();
                let mut dropped = self.dropped.borrow_mut();
                dropped.retain(|w| w.upgrade().is_some_and(|i| i.parent().is_some()));
                let new = present.iter().rfind(|i| {
                    self.kind(i) == Kind::Tab
                        && !i.is_hidden_by_layout()
                        && Some(*i) != drop_child.as_ref()
                        && !dropped.iter().any(|w| w.upgrade().as_ref() == Some(*i))
                        && !last.iter().any(|(w, _)| w.upgrade().as_ref() == Some(*i))
                });
                if let Some(new) = new {
                    self.open_scroll.replace(Some(new.downgrade()));
                }
            }
            if opened || closed {
                self.sync_groups();
            }
            self.note_order();
            let frozen_now = self.frozen.borrow().is_some();
            if frozen_now && opened && !last.is_empty() {
                drop(last);
                self.unfreeze(false);
                return;
            }
            if closed && self.pointer_inside.get() && !frozen_now {
                let widths = last.iter().filter(|(w, _)| w.upgrade().is_some_and(|i| i.parent().is_some())).map(|(w, x)| (w.clone(), *x)).collect();
                drop(last);
                self.frozen.replace(Some(Frozen { widths, total: self.last_width.get() }));
                self.set_resize_frozen(true);
            }
        }

        /// After a layout pass that saw the order or the children change: note the active
        /// tab's place (to pass the selection on from there if it closes).
        fn note_order(&self) {
            let Some(container) = self.obj().container() else { return };
            let items = container.layout_children_items();
            if let Some((weak, index)) = self.selected.borrow_mut().as_mut()
                && let Some(n) = weak.upgrade().and_then(|a| items.iter().position(|i| i == &a))
            {
                *index = n;
            }
        }

        /// Keep the units of joined tabs whole (`settle_order`, asked before anything is
        /// laid out after the order or the children changed): tabs that left the strip
        /// leave their unit, a unit with one tab left comes apart, and one that came apart
        /// (a tab of it moved alone, or another tab moved or opened inside it, by the app
        /// or its model) is put together again: the rest gathers beside the tab that moved,
        /// in the unit's order, and a tab that landed inside goes after it. The answer is
        /// the order that does it; the container gets there (through `reorder`, so a bound
        /// model follows) before the strip is measured. With `fixed` (the order can't
        /// change: a sort decides it, or the app refused the move) the tabs out of a unit's
        /// longest whole run leave it instead.
        pub(super) fn settle_links(&self, items: &[AnimatedContainerItem], fixed: bool) -> Option<Vec<AnimatedContainerItem>> {
            let obj = self.obj();
            let container = obj.container()?;
            let same = {
                let order = self.link_order.borrow();
                order.len() == items.len() && order.iter().zip(items).all(|(w, i)| w.upgrade().as_ref() == Some(i))
            };
            let any = !self.links.borrow().is_empty() || items.iter().any(|i| self.info(i).link.is_some());
            if (same && !fixed) || (!any && self.link_order.borrow().is_empty()) {
                return None;
            }
            // Not while tabs are dragged: the drag keeps its run together.
            if container.dragged_child().is_some() {
                return None;
            }
            // Gone: out of the unit.
            {
                let mut infos = self.infos.borrow_mut();
                for (w, info) in infos.iter_mut() {
                    if info.link.is_some() && w.upgrade().is_none_or(|i| !items.contains(&i)) {
                        info.link = None;
                    }
                }
            }
            let mut changed: Vec<AnimatedContainerItem> = Vec::new();
            if fixed {
                // Only the longest whole run of each unit stays in it.
                let mut done: Vec<TabLink> = Vec::new();
                for item in items {
                    let Some(link) = self.info(item).link else { continue };
                    if done.contains(&link) {
                        continue;
                    }
                    done.push(link.clone());
                    let mut runs: Vec<Vec<usize>> = Vec::new();
                    for n in (0..items.len()).filter(|&n| self.info(&items[n]).link.as_ref() == Some(&link)) {
                        match runs.last_mut() {
                            Some(run) if run.last() == Some(&(n - 1)) => run.push(n),
                            _ => runs.push(vec![n]),
                        }
                    }
                    let keep = runs.iter().enumerate().max_by_key(|(k, r)| (r.len(), std::cmp::Reverse(*k))).map_or(0, |(k, _)| k);
                    for (k, run) in runs.iter().enumerate() {
                        if k != keep {
                            for &n in run {
                                self.update_info(&items[n], |info| info.link = None);
                                changed.push(items[n].clone());
                            }
                        }
                    }
                }
            }
            // One left: the unit comes apart.
            for item in items {
                if let Some(link) = self.info(item).link
                    && items.iter().filter(|i| self.info(i).link.as_ref() == Some(&link)).count() == 1
                {
                    self.update_info(item, |info| info.link = None);
                    changed.push(item.clone());
                }
            }
            let target = if fixed {
                items.to_vec()
            } else {
                let current: Vec<(AnimatedContainerItem, Option<TabLink>)> = items.iter().map(|i| (i.clone(), self.info(i).link)).collect();
                let previous: Vec<AnimatedContainerItem> = self.link_order.borrow().iter().filter_map(|w| w.upgrade()).collect();
                crate::runs::repaired(&current, &previous)
            };
            self.link_order.replace(target.iter().map(|i| i.downgrade()).collect());
            self.update_classes_for(&target);
            self.sync_groups();
            container.queue_draw();
            if !changed.is_empty() {
                // (Not from inside a layout pass.)
                let obj = obj.clone();
                glib::idle_add_local_once(move || {
                    for item in &changed {
                        obj.emit_by_name::<()>("tab-link-changed", &[item]);
                    }
                });
            }
            (target != items).then_some(target)
        }

        /// Put the children in `target`'s order, moving those in `moving`, through
        /// `reorder` (so a bound model follows; one that follows later has them shown
        /// there meanwhile).
        pub(super) fn move_items(&self, container: &AnimatedContainer, target: &[AnimatedContainerItem], moving: &[AnimatedContainerItem]) {
            container.move_to_order(target, moving);
        }

        /// The tabs of `item`'s unit in order (just `item` outside one).
        pub(super) fn unit_of(&self, container: &AnimatedContainer, item: &AnimatedContainerItem) -> Vec<AnimatedContainerItem> {
            match self.info(item).link {
                Some(link) => container.layout_children_items().into_iter().filter(|i| self.info(i).link.as_ref() == Some(&link)).collect(),
                None => vec![item.clone()],
            }
        }

        /// The gap before each child: joined tabs sit closer.
        fn gaps(&self, children: &LayoutChildren) -> Vec<f64> {
            let sp = self.spacing.get() as f64;
            let links: Vec<Option<TabLink>> = (0..children.len()).map(|k| self.info(children.item(k)).link).collect();
            (0..children.len())
                .map(|k| match k {
                    0 => 0.0,
                    _ if links[k].is_some() && links[k] == links[k - 1] => LINK_SPACING.min(sp),
                    _ => sp,
                })
                .collect()
        }

        fn set_resize_frozen(&self, frozen: bool) {
            if self.resize_frozen.replace(frozen) != frozen {
                // Not from inside a layout pass.
                let obj = self.obj().clone();
                glib::idle_add_local_once(move || obj.notify_resize_frozen());
            }
        }

        /// Let the widths go (the pointer left): the tabs take their new widths.
        pub(super) fn unfreeze(&self, relayout: bool) {
            if self.frozen.take().is_some() {
                self.set_resize_frozen(false);
                if relayout {
                    self.obj().layout_changed();
                }
            }
        }

        fn held(&self, item: &AnimatedContainerItem) -> Option<f64> {
            let frozen = self.frozen.borrow();
            frozen.as_ref()?.widths.iter().find(|(w, _)| w.upgrade().as_ref() == Some(item)).map(|(_, x)| *x)
        }

        fn sizings(&self, children: &LayoutChildren) -> Vec<Sizing> {
            (0..children.len())
                .map(|k| {
                    let item = children.item(k);
                    let kind = self.kind(item);
                    let (min, nat) = children.plain(k, gtk::Orientation::Horizontal);
                    let held = if kind == Kind::Tab { self.held(item) } else { None };
                    Sizing { kind, min: min as f64, nat: nat as f64, held }
                })
                .collect()
        }

        /// What moves with `cx.moving` (see `drag_companions`): its first and last index,
        /// and its box along the row from the moving tab's (`offset`: how far the run starts
        /// before it; `width`: the run's width).
        fn run_extent(&self, cx: &ReorderContext) -> ((usize, usize), f64, f64) {
            let run = self.companions(cx);
            let slot = cx.rects[cx.moving].unwrap_or_default();
            if run.is_empty() {
                return ((cx.moving, cx.moving), 0.0, slot.w);
            }
            let rects: Vec<Rect> = run.iter().filter_map(|&n| cx.rects[n]).collect();
            let lo = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
            let hi = rects.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
            let range = (run[0], run[run.len() - 1]);
            if lo > hi { (range, 0.0, slot.w) } else { (range, slot.x - lo, hi - lo) }
        }

        /// The children that a drag of `cx.moving` takes along, as a browser's (see
        /// `drag_set`). Indices, in order; empty when it moves alone. (Keyboard moves are
        /// the strip's own, see `step`.)
        pub(super) fn companions(&self, cx: &ReorderContext) -> Vec<usize> {
            let items = cx.items;
            let lead = &items[cx.moving];
            let info = self.info(lead);
            if let ReorderKind::Drag { .. } = cx.kind {
                let container = self.obj().container();
                let dragged = container.as_ref().map(|c| c.dragged_children()).unwrap_or_default();
                let lead_dragged = container.as_ref().is_some_and(|c| c.dragged_child().as_ref() == Some(lead));
                // A drag under way keeps the run it started with (or was dropped in with).
                if lead_dragged && dragged.len() > 1 {
                    let mut run: Vec<usize> = dragged.iter().filter_map(|d| items.iter().position(|i| i == d)).collect();
                    run.sort_unstable();
                    return run;
                }
                let stored: Vec<AnimatedContainerItem> = self.selection_run.borrow().iter().filter_map(|w| w.upgrade()).collect();
                if lead_dragged && stored == dragged {
                    return Vec::new();
                }
                // What a drag of it takes, as Chrome's `TabDragContextImpl::MaybeStartDrag`
                // (`tab_strip.cc`): a group's header takes the whole group, a selected tab
                // the selection, any other tab its unit of joined tabs.
                let set = self.drag_set(items, cx.moving);
                if lead_dragged {
                    // The drag starts now.
                    self.drag_group.replace(None);
                    // (Its first look counts, as Chrome's session starts with a move.)
                    self.reorder_anchor.set(None);
                    self.selection_run.replace(set.iter().map(|&n| items[n].downgrade()).collect());
                    if info.header_of.is_some() {
                        self.collapse_for_drag(lead);
                    }
                }
                return if set.len() > 1 { set } else { Vec::new() };
            }
            Vec::new()
        }

        /// What a drag of the tab at `lead` takes as a browser does (multiple selection,
        /// `lead` selected, and other tabs selected besides its unit): every selected tab
        /// shown, pinned or not and in any group, with its joined tabs, and the header of
        /// every group all of whose tabs are selected (the group goes whole). Indices, in
        /// order; `None` for a drag of `lead` (and its unit) alone.
        pub(super) fn selection_set(&self, items: &[AnimatedContainerItem], lead: usize) -> Option<Vec<usize>> {
            let multiple = self.obj().container().is_some_and(|c| c.selection_mode() == gtk::SelectionMode::Multiple);
            if !multiple || !items[lead].is_selected() {
                return None;
            }
            let infos: Vec<TabInfo> = items.iter().map(|i| self.info(i)).collect();
            if infos[lead].header_of.is_some() {
                return None;
            }
            let unit_of = |n: usize| -> Vec<usize> {
                match infos[n].link.as_ref() {
                    Some(link) => (0..items.len()).filter(|&m| infos[m].link.as_ref() == Some(link) && infos[m].header_of.is_none()).collect(),
                    None => vec![n],
                }
            };
            let lead_unit = unit_of(lead);
            let mut set: Vec<usize> = lead_unit.clone();
            for n in 0..items.len() {
                if items[n].is_selected() && infos[n].header_of.is_none() && !items[n].is_hidden_by_layout() {
                    set.extend(unit_of(n));
                }
            }
            set.sort_unstable();
            set.dedup();
            if set.iter().all(|n| lead_unit.contains(n)) {
                return None;
            }
            // Groups all of whose tabs go: with their header.
            for h in 0..items.len() {
                let Some(group) = infos[h].header_of.as_ref() else { continue };
                let tabs: Vec<usize> = (0..items.len()).filter(|&n| infos[n].header_of.is_none() && infos[n].group.as_ref() == Some(group)).collect();
                if !tabs.is_empty() && tabs.iter().all(|n| set.contains(n)) {
                    set.push(h);
                }
            }
            set.sort_unstable();
            Some(set)
        }

        /// What a drag of the child at `lead` takes, as Chrome's
        /// `TabDragContextImpl::MaybeStartDrag`: a group's header with every tab of its
        /// group (the group goes whole); a selected tab with the selection (see
        /// `selection_set`); any other tab with its unit of joined tabs. Indices, in order.
        pub(super) fn drag_set(&self, items: &[AnimatedContainerItem], lead: usize) -> Vec<usize> {
            let infos: Vec<TabInfo> = items.iter().map(|i| self.info(i)).collect();
            if let Some(group) = infos[lead].header_of.as_ref() {
                let mut set = vec![lead];
                set.extend((0..items.len()).filter(|&n| infos[n].header_of.is_none() && infos[n].group.as_ref() == Some(group)));
                set.sort_unstable();
                return set;
            }
            if let Some(set) = self.selection_set(items, lead) {
                return set;
            }
            match infos[lead].link.as_ref() {
                Some(link) => (0..items.len()).filter(|&m| infos[m].link.as_ref() == Some(link) && infos[m].header_of.is_none()).collect(),
                None => vec![lead],
            }
        }

        /// The run of the drag `cx` is about (see `drag_set`): the drag under way, if it
        /// is one (dropped in from outside too), or the one a drag of `cx.moving` would
        /// start. `None` for a keyboard step.
        fn selection_run_of(&self, cx: &ReorderContext) -> Option<Vec<usize>> {
            if !matches!(cx.kind, ReorderKind::Drag { .. }) {
                return None;
            }
            let container = self.obj().container()?;
            let dragged = container.dragged_children();
            if container.dragged_child().as_ref() == Some(&cx.items[cx.moving]) && !dragged.is_empty() {
                let mut run: Vec<usize> = dragged.iter().filter_map(|d| cx.items.iter().position(|i| i == d)).collect();
                run.sort_unstable();
                return Some(run);
            }
            Some(self.drag_set(cx.items, cx.moving))
        }

        /// A drag of `header` starts: its group collapses for the drag if it is open, and
        /// opens again when the drag ends (dropped, cancelled or dragged out), as Chrome's
        /// `TabDragContextImpl::StartedDragging` / `StoppedDragging` (`tab_strip.cc`) do.
        /// The active tab stays the active tab meanwhile (Chrome sets the group's visual
        /// data directly, which doesn't select another tab).
        fn collapse_for_drag(&self, header: &AnimatedContainerItem) {
            let Some(group) = self.info(header).header_of else { return };
            if group.collapsed() {
                return;
            }
            self.drag_collapsed.replace(Some(group.clone()));
            // (Not from inside the container's question; not if the drag ended meanwhile.)
            let weak = self.obj().downgrade();
            glib::idle_add_local_once(move || {
                if weak.upgrade().is_some_and(|l| l.imp().drag_collapsed.borrow().as_ref() == Some(&group)) {
                    group.set_collapsed(true);
                }
            });
        }

        /// A drag ended: a group collapsed for it opens again.
        fn expand_after_drag(&self) {
            if let Some(group) = self.drag_collapsed.take() {
                group.set_collapsed(false);
            }
        }

        /// What a selection's run holds: (pinned tabs, other tabs, group headers).
        fn run_makeup(&self, items: &[AnimatedContainerItem], run: &[usize]) -> (bool, bool, bool) {
            let kinds: Vec<Kind> = run.iter().map(|&n| self.kind(&items[n])).collect();
            (kinds.contains(&Kind::Pinned), kinds.contains(&Kind::Tab) || kinds.contains(&Kind::Header), kinds.contains(&Kind::Header))
        }

        /// The units a dragged selection (`run`: its first and last index; together)
        /// passes, as a browser's: single tabs (joined tabs whole) anywhere, inside groups
        /// too, a group's header alone while the group is open, a collapsed group whole;
        /// when whole groups go with it, other groups whole too (a group isn't put inside
        /// another). Only in its section when it holds pinned tabs or others only.
        fn selection_units(&self, items: &[AnimatedContainerItem], run: (usize, usize), makeup: (bool, bool, bool)) -> Vec<Unit> {
            let (has_pinned, has_other, has_header) = makeup;
            let kinds: Vec<(Kind, TabInfo)> = items.iter().map(|i| (self.kind(i), self.info(i))).collect();
            let mut units = Vec::new();
            let mut k = 0;
            while k < items.len() {
                let (kind, ref info) = kinds[k];
                let mut last = k;
                match kind {
                    Kind::Header => {
                        let group = info.header_of.clone();
                        if has_header || group.as_ref().is_some_and(|g| g.collapsed()) {
                            while last + 1 < items.len() && kinds[last + 1].0 == Kind::Tab && kinds[last + 1].1.group == group {
                                last += 1;
                            }
                        }
                    }
                    _ => {
                        if let Some(link) = info.link.as_ref() {
                            while last + 1 < items.len() && kinds[last + 1].1.link.as_ref() == Some(link) && kinds[last + 1].0 != Kind::Header {
                                last += 1;
                            }
                        }
                    }
                }
                let unit = Unit { first: k, last };
                k = last + 1;
                let in_section = if kind == Kind::Pinned { has_pinned } else { has_other };
                if in_section && !(unit.first <= run.1 && unit.last >= run.0) {
                    units.push(unit);
                }
            }
            units
        }

        /// The group a dragged selection's unpinned tabs would join with the run moved to
        /// `to` (Chrome's rule, see [`lean_group`]): `run` its children's indices,
        /// `drawn_x` where the run starts on screen, `area` the start and end of where it
        /// can be dragged. Not for a run with whole groups (its loose tabs join none).
        fn selection_group(&self, cx: &ReorderContext, run: &[usize], to: usize, drawn_x: f64, area: (f64, f64)) -> Option<TabGroup> {
            let items = cx.items;
            let run_items: Vec<AnimatedContainerItem> = run.iter().map(|&n| items[n].clone()).collect();
            let loose: Vec<usize> = run.iter().copied().filter(|&n| self.kind(&items[n]) == Kind::Tab).collect();
            let first_loose = *loose.first()?;
            let run_lo = run.iter().filter_map(|&n| cx.rects[n]).map(|r| r.x).fold(f64::INFINITY, f64::min);
            let run_hi = run.iter().filter_map(|&n| cx.rects[n]).map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
            let first_rect = cx.rects[first_loose]?;
            // Along the order (right to left: mirrored), as the rule reads it.
            let along = |x: f64, w: f64| if cx.rtl { -(x + w) } else { x };
            let x = along(drawn_x + first_rect.x - run_lo, first_rect.w);
            let (start, end) = if cx.rtl { (-area.1, -area.0) } else { area };
            let at_end = along(drawn_x, run_hi - run_lo) + (run_hi - run_lo) >= end - self.spacing.get() as f64 - 0.5;
            // The order with the run there, and its unpinned part's neighbours.
            let moved = crate::runs::run_moved_to(items, &run_items, to);
            let others: Vec<&AnimatedContainerItem> = moved.iter().filter(|i| !run_items.contains(i)).collect();
            let first = moved.iter().position(|i| run_items.contains(i)).unwrap_or(0);
            let at = moved[..first].iter().filter(|i| !run_items.contains(i)).count();
            let pinned_count = others.iter().take_while(|i| self.info(i).pinned).count();
            let place = at.max(pinned_count);
            let neighbour = |i: &AnimatedContainerItem| {
                let g = self.info(i).group;
                let collapsed = g.as_ref().is_some_and(|g| g.collapsed());
                (g, collapsed)
            };
            let left = others[..place].iter().rev().find(|i| self.info(i).header_of.is_none());
            let right = others[place..].iter().find(|i| self.info(i).header_of.is_none());
            let rect_of = |i: &AnimatedContainerItem| items.iter().position(|j| j == i).and_then(|n| cx.rects[n]);
            // (Chrome's tabs touch: a tab at rest starts where the one before ends. Here
            // the spacing lies between them, so the edge is where a tab at rest starts.)
            let sp = self.spacing.get() as f64;
            let left_edge = left.and_then(|i| rect_of(i)).map_or(start, |r| along(r.x, r.w) + r.w + sp);
            let current = match self.drag_group.borrow().as_ref() {
                Some(g) => g.clone(),
                None => self.info(&items[first_loose]).group,
            };
            lean_group(left.map(|i| neighbour(i)), left_edge, right.map(|i| neighbour(i)), current.as_ref(), x, first_rect.w / 4.0, start, at_end)
        }

        /// The middle of each unit's shown part along the row.
        fn centres(units: &[Unit], rects: &[Option<Rect>]) -> Vec<Option<f64>> {
            units
                .iter()
                .map(|u| {
                    let shown: Vec<Rect> = (u.first..=u.last).filter_map(|n| rects[n]).collect();
                    let lo = shown.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
                    let hi = shown.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
                    (!shown.is_empty()).then_some((lo + hi) / 2.0)
                })
                .collect()
        }

        /// The extent along the row of the pinned tabs (`pinned`) or of the others.
        fn pinned_extent(&self, cx: &ReorderContext, pinned: bool) -> Option<(f64, f64)> {
            let rects: Vec<Rect> = (0..cx.items.len()).filter(|&n| (self.kind(&cx.items[n]) == Kind::Pinned) == pinned).filter_map(|n| cx.rects[n]).collect();
            let lo = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
            let hi = rects.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
            (lo <= hi).then_some((lo, hi))
        }

        /// Where a dragged selection (`selection`, together at `run`, drawn at `drawn`)
        /// goes, as in a browser: past single tabs (see `selection_units`), and, for its
        /// unpinned tabs, into the group it leans towards, after that group's header (or
        /// out of the group, before it), with the group it would join kept for drawing
        /// and for the drop.
        fn selection_target(&self, cx: &ReorderContext, selection: &[usize], run: (usize, usize), drawn: Rect) -> (usize, Option<TabGroup>) {
            let items = cx.items;
            let makeup = self.run_makeup(items, selection);
            let to = if makeup.0 && makeup.1 {
                self.insertion_index(cx, selection, run, drawn)
            } else {
                let units = self.selection_units(items, run, makeup);
                let centres = Self::centres(&units, cx.rects);
                drag_target(&units, &centres, run, drawn, self.spacing.get() as f64).unwrap_or(cx.moving)
            };
            let area = if makeup.0 { cx.visible } else { cx.scroll_area };
            let (mut area_lo, mut area_hi) = (area.x, area.x + area.w);
            // Unpinned tabs alone are held out from under the pinned tabs (see
            // `drag_position`): where they can go starts after them. (Chrome draws them
            // over the pinned tabs, from the strip's start, `GetAttachedDragPoint`.)
            if !makeup.0
                && let Some((lo, hi)) = self.pinned_extent(cx, false)
            {
                if cx.rtl {
                    area_hi = area_hi.min(hi);
                } else {
                    area_lo = area_lo.max(lo);
                }
            }
            let group = if makeup.2 { None } else { self.selection_group(cx, selection, to, drawn.x, (area_lo, area_hi)) };
            (self.landing_target(cx, selection, to, group.as_ref()), group)
        }

        /// The group a drag would join, kept for drawing and for the drop.
        fn set_drag_group(&self, group: Option<TabGroup>) {
            if self.drag_group.borrow().as_ref() != Some(&group) {
                self.drag_group.replace(Some(group));
                if let Some(container) = self.obj().container() {
                    container.queue_draw();
                }
            }
        }

        /// Where a dragged selection with pinned and other tabs goes, as Chrome's
        /// `TabDragContextImpl::CalculateInsertionIndex`: of the places among the other
        /// children, the one where the whole run would start nearest to where it is drawn
        /// (`drawn`), never inside joined tabs or a collapsed group. (Its tabs then land
        /// apart, see `mixed_drag_rects`, so the middle rule could swap back and forth.)
        fn insertion_index(&self, cx: &ReorderContext, selection: &[usize], run: (usize, usize), drawn: Rect) -> usize {
            let items = cx.items;
            let infos: Vec<TabInfo> = items.iter().map(|i| self.info(i)).collect();
            let sp = self.spacing.get() as f64;
            // Along the row from its start (right to left: from the right).
            let width = self.obj().container().map_or(0.0, |c| c.width() as f64);
            let along = |x: f64, w: f64| if cx.rtl { width - x - w } else { x };
            let target = along(drawn.x, drawn.w);
            let others: Vec<usize> = (0..items.len()).filter(|n| !selection.contains(n)).collect();
            let now = others.iter().filter(|&&n| n < run.0).count();
            let linked = |a: usize, b: usize| infos[a].link.is_some() && infos[a].link == infos[b].link && infos[a].header_of.is_none() && infos[b].header_of.is_none();
            let collapsed_inside = |a: usize, b: usize| {
                let g = infos[a].header_of.clone().or_else(|| infos[a].group.clone());
                g.is_some_and(|g| g.collapsed() && infos[b].header_of.is_none() && infos[b].group.as_ref() == Some(&g))
            };
            let (mut best, mut best_at) = (f64::INFINITY, now);
            // Where the run would start at place `k`: after the shown others before it.
            let mut end: Option<(usize, f64)> = None;
            for k in 0..=others.len() {
                let valid = k == 0 || k == others.len() || !(linked(others[k - 1], others[k]) || collapsed_inside(others[k - 1], others[k]));
                if valid {
                    let x = end.map_or(0.0, |(_, e)| e + sp);
                    if (target - x).abs() < best {
                        (best, best_at) = ((target - x).abs(), k);
                    }
                }
                if k < others.len()
                    && let Some(r) = cx.rects[others[k]]
                {
                    let n = others[k];
                    let start = end.map_or(0.0, |(prev, e)| e + if linked(prev, n) { LINK_SPACING.min(sp) } else { sp });
                    end = Some((n, start + r.w));
                }
            }
            // (`run_moved_to`'s index for that place.)
            match best_at.cmp(&now) {
                std::cmp::Ordering::Less => best_at,
                std::cmp::Ordering::Greater => best_at + selection.len() - 1,
                std::cmp::Ordering::Equal => cx.moving,
            }
        }

        /// While a selection with pinned and other tabs is dragged, Chrome's model has
        /// already put them where they would land (`TabStripModel::MoveSelectedTabsTo`):
        /// the pinned ones among the pinned tabs, the others where the run is. The other
        /// children are laid out in that order, with a gap where each of the dragged ones
        /// would land, while the dragged ones keep their places side by side beside the
        /// dragged tab (they are drawn together at the pointer). `rects` are the boxes in
        /// child order, where the run is together.
        fn mixed_drag_rects(&self, children: &LayoutChildren, rects: &[Rect]) -> Option<Vec<Rect>> {
            let container = children.container();
            let lead = container.dragged_child()?;
            let dragged = container.dragged_children();
            let items: Vec<AnimatedContainerItem> = (0..children.len()).map(|k| children.item(k).clone()).collect();
            let run: Vec<AnimatedContainerItem> = items.iter().filter(|i| dragged.contains(i)).cloned().collect();
            let kinds: Vec<Kind> = run.iter().map(|i| self.kind(i)).collect();
            if !(kinds.contains(&Kind::Pinned) && kinds.iter().any(|k| *k != Kind::Pinned)) {
                return None;
            }
            let l = items.iter().position(|i| i == &lead)?;
            // The group they would land in, as the drop decides it.
            let into = if kinds.contains(&Kind::Header) {
                None
            } else {
                match self.drag_group.borrow().clone() {
                    Some(g) => g,
                    None => run.iter().find(|i| self.kind(i) == Kind::Tab).and_then(|i| self.info(i).group),
                }
            };
            let landing = selection_landing(&items, &run, |i| self.kind(i) == Kind::Pinned, |i| self.info(i).header_of, |i| self.info(i).group, into.as_ref());
            let sp = self.spacing.get() as f64;
            let mut view = rects.to_vec();
            let mut x = 0.0;
            let mut prev: Option<&AnimatedContainerItem> = None;
            for item in &landing {
                let k = items.iter().position(|i| i == item)?;
                if let Some(p) = prev {
                    let (a, b) = (self.info(p).link, self.info(item).link);
                    x += if a.is_some() && a == b { LINK_SPACING.min(sp) } else { sp };
                }
                view[k] = Rect { x, ..rects[k] };
                x += rects[k].w;
                prev = Some(item);
            }
            for item in &run {
                let k = items.iter().position(|i| i == item)?;
                view[k] = Rect { x: view[l].x + rects[k].x - rects[l].x, ..rects[k] };
            }
            Some(view)
        }

        /// The index the run goes to with `to` and the group it joins: past a header when
        /// it joins that group or leaves it, as a browser's tabs go.
        fn landing_target(&self, cx: &ReorderContext, selection: &[usize], to: usize, group: Option<&TabGroup>) -> usize {
            let items = cx.items;
            // Where its children land with that group: the run goes there now if that is
            // past a header (into the group, or out of it), as a browser's tabs do.
            let run_items: Vec<AnimatedContainerItem> = selection.iter().map(|&n| items[n].clone()).collect();
            let moved = crate::runs::run_moved_to(items, &run_items, to);
            let landing = selection_landing(&moved, &run_items, |i| self.kind(i) == Kind::Pinned, |i| self.info(i).header_of, |i| self.info(i).group, group);
            let at_of = |order: &[AnimatedContainerItem]| {
                let first = order.iter().position(|i| run_items.contains(i) && self.kind(i) != Kind::Pinned)?;
                Some(order[..first].iter().filter(|i| !run_items.contains(i)).count())
            };
            let (Some(want), Some(now), Some(then)) = (at_of(&landing), at_of(items), at_of(&moved)) else { return to };
            // (Among the pinned tabs the unpinned ones land at their end: nothing to do.)
            let pinned_count = moved.iter().filter(|i| !run_items.contains(i)).take_while(|i| self.kind(i) == Kind::Pinned).count();
            if want == then || then < pinned_count {
                return to;
            }
            // (`run_moved_to`'s index for the run's place among the others.)
            let k = selection.len();
            match want.cmp(&now) {
                std::cmp::Ordering::Greater => (want + k - 1).min(items.len() - 1),
                std::cmp::Ordering::Less => want,
                std::cmp::Ordering::Equal => cx.moving,
            }
        }

        pub(super) fn attach_controllers(&self, container: &AnimatedContainer) {
            let obj = self.obj();
            let weak = obj.downgrade();
            let mut controllers: Vec<gtk::EventController> = Vec::new();

            // The pointer over the strip: hold widths after a close, hide separators next to
            // the hovered tab. Touch never hovers.
            let motion = gtk::EventControllerMotion::new();
            let touch = |c: &gtk::EventControllerMotion| c.current_event_device().is_some_and(|d| d.source() == gdk::InputSource::Touchscreen);
            motion.connect_enter(glib::clone!(#[strong] weak, move |c, x, y| {
                let Some(layout) = weak.upgrade() else { return };
                if !touch(c) {
                    layout.imp().pointer_inside.set(true);
                }
                layout.imp().hover_at(x, y);
            }));
            motion.connect_motion(glib::clone!(#[strong] weak, move |c, x, y| {
                let Some(layout) = weak.upgrade() else { return };
                if !touch(c) {
                    layout.imp().pointer_inside.set(true);
                }
                layout.imp().hover_at(x, y);
            }));
            motion.connect_leave(glib::clone!(#[strong] weak, move |_| {
                let Some(layout) = weak.upgrade() else { return };
                let imp = layout.imp();
                imp.pointer_inside.set(false);
                imp.hovered.take();
                // Not while a tab is dragged (the pointer may leave the strip mid-drag).
                let dragging = layout.container().is_some_and(|c| c.dragged_child().is_some());
                if !dragging {
                    imp.unfreeze(true);
                }
                if let Some(c) = layout.container() {
                    c.queue_draw();
                }
            }));
            controllers.push(motion.upcast());

            // A middle click asks to close the tab under it.
            let middle = gtk::GestureClick::new();
            middle.set_button(gdk::BUTTON_MIDDLE);
            middle.connect_released(glib::clone!(#[strong] weak, move |g, _, x, y| {
                let (Some(layout), Some(container)) = (weak.upgrade(), g.widget().and_downcast::<AnimatedContainer>()) else { return };
                if let Some(item) = container.child_at_pos(x, y).filter(|i| layout.imp().kind(i) != Kind::Header) {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    layout.emit_by_name::<()>("close-request", &[&item]);
                }
            }));
            controllers.push(middle.upcast());

            // A click on a tab only partly in view scrolls it into view first, like
            // `AdwTabBox` (unless the strip is scrolled to its end already).
            let partial = gtk::GestureClick::new();
            partial.set_button(gdk::BUTTON_PRIMARY);
            partial.set_propagation_phase(gtk::PropagationPhase::Capture);
            partial.connect_pressed(glib::clone!(#[strong] weak, move |g, n, x, y| {
                let (Some(layout), Some(container)) = (weak.upgrade(), g.widget().and_downcast::<AnimatedContainer>()) else { return };
                if n != 1 {
                    return;
                }
                let Some(item) = container.child_at_pos(x, y) else { return };
                // Pinned tabs are always in view.
                if layout.imp().info(&item).pinned {
                    return;
                }
                let Some(index) = container.layout_children_items().iter().position(|i| i == &item) else { return };
                let Some(rect) = container.final_rects()[index] else { return };
                let Some((_, adjustment)) = horizontal_view(&container) else { return };
                // In view: not cut off by the view's edges or under the pinned tabs.
                let area = container.visible_area();
                let (start, end) = (area.x, area.x + area.w);
                let at_end = adjustment.value() >= adjustment.upper() - adjustment.page_size() - 0.5;
                if (rect.x < start - 0.5 || rect.x + rect.w > end + 0.5) && !at_end {
                    container.scroll_to(&item);
                    g.set_state(gtk::EventSequenceState::Claimed);
                }
            }));
            controllers.push(partial.upcast());

            // A vertical mouse wheel scrolls the strip sideways (touchpads scroll as they
            // are moved), smoothly, like `AdwTabBox`.
            let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
            wheel.connect_scroll(|c, _, dy| {
                let Some(container) = c.widget().and_downcast::<AnimatedContainer>() else { return glib::Propagation::Proceed };
                let mouse = c.current_event_device().is_some_and(|d| d.source() == gdk::InputSource::Mouse) && c.unit() == gdk::ScrollUnit::Wheel;
                if !mouse || dy == 0.0 {
                    return glib::Propagation::Proceed;
                }
                let Some((_, adjustment)) = horizontal_view(&container) else { return glib::Propagation::Proceed };
                let page = adjustment.page_size();
                let step = page.powf(2.0 / 3.0).min(page / 2.0);
                let rtl = container.direction() == gtk::TextDirection::Rtl;
                let delta = if rtl { -dy } else { dy } * step;
                container.animate_scroll_by(&adjustment, delta);
                glib::Propagation::Stop
            });
            controllers.push(wheel.upcast());

            // In the strip: Shift+arrows (and Home/End) move the focused tab, as in
            // `AdwTabBox`; before the container's own Shift+arrows (extend the selection).
            let local = gtk::ShortcutController::new();
            local.set_propagation_phase(gtk::PropagationPhase::Capture);
            let shift = gdk::ModifierType::SHIFT_MASK;
            for (key, step) in [
                (gdk::Key::Left, Navigation::Left),
                (gdk::Key::KP_Left, Navigation::Left),
                (gdk::Key::Right, Navigation::Right),
                (gdk::Key::KP_Right, Navigation::Right),
                (gdk::Key::Home, Navigation::Start),
                (gdk::Key::KP_Home, Navigation::Start),
                (gdk::Key::End, Navigation::End),
                (gdk::Key::KP_End, Navigation::End),
            ] {
                local.add_shortcut(gtk::Shortcut::new(
                    Some(gtk::KeyvalTrigger::new(key, shift)),
                    Some(gtk::CallbackAction::new(move |widget, _| {
                        let Some(container) = widget.downcast_ref::<AnimatedContainer>() else { return glib::Propagation::Proceed };
                        let Some(focus) = container.focus_child() else { return glib::Propagation::Proceed };
                        if !container.reorder_step(&focus, step) {
                            container.error_bell();
                        }
                        glib::Propagation::Stop
                    })),
                ));
            }
            controllers.push(local.upcast());

            // Window-wide, like `AdwTabView`'s shortcuts. Each belongs to one flag of
            // `enabled-shortcuts`; one that is off lets the key through, as there.
            let global = gtk::ShortcutController::new();
            global.set_scope(gtk::ShortcutScope::Global);
            global.set_propagation_phase(Self::shortcut_phase(self.enabled_shortcuts.get()));
            let ctrl = gdk::ModifierType::CONTROL_MASK;
            let alt = gdk::ModifierType::ALT_MASK;
            let add = |key: gdk::Key, mods: gdk::ModifierType, flag: TabStripShortcuts, action: Action| {
                let weak = weak.clone();
                global.add_shortcut(gtk::Shortcut::new(
                    Some(gtk::KeyvalTrigger::new(key, mods)),
                    Some(gtk::CallbackAction::new(move |widget, _| {
                        let (Some(layout), Some(container)) = (weak.upgrade(), widget.downcast_ref::<AnimatedContainer>()) else {
                            return glib::Propagation::Proceed;
                        };
                        if !layout.imp().enabled_shortcuts.get().contains(flag) {
                            return glib::Propagation::Proceed;
                        }
                        layout.imp().shortcut(container, action)
                    })),
                ));
            };
            type S = TabStripShortcuts;
            for (keys, mods, flag, action) in [
                (&[gdk::Key::Tab, gdk::Key::KP_Tab][..], ctrl, S::CONTROL_TAB, Action::Next),
                (&[gdk::Key::ISO_Left_Tab, gdk::Key::Tab, gdk::Key::KP_Tab][..], ctrl | shift, S::CONTROL_SHIFT_TAB, Action::Previous),
                (&[gdk::Key::Page_Up, gdk::Key::KP_Page_Up][..], ctrl, S::CONTROL_PAGE_UP, Action::Previous),
                (&[gdk::Key::Page_Down, gdk::Key::KP_Page_Down][..], ctrl, S::CONTROL_PAGE_DOWN, Action::Next),
                (&[gdk::Key::Home, gdk::Key::KP_Home][..], ctrl, S::CONTROL_HOME, Action::First),
                (&[gdk::Key::End, gdk::Key::KP_End][..], ctrl, S::CONTROL_END, Action::Last),
                (&[gdk::Key::Page_Up, gdk::Key::KP_Page_Up][..], ctrl | shift, S::CONTROL_SHIFT_PAGE_UP, Action::Move(Navigation::PageBackward)),
                (&[gdk::Key::Page_Down, gdk::Key::KP_Page_Down][..], ctrl | shift, S::CONTROL_SHIFT_PAGE_DOWN, Action::Move(Navigation::PageForward)),
                (&[gdk::Key::Home, gdk::Key::KP_Home][..], ctrl | shift, S::CONTROL_SHIFT_HOME, Action::Move(Navigation::Start)),
                (&[gdk::Key::End, gdk::Key::KP_End][..], ctrl | shift, S::CONTROL_SHIFT_END, Action::Move(Navigation::End)),
            ] {
                for &key in keys {
                    add(key, mods, flag, action);
                }
            }
            let digits = [gdk::Key::_1, gdk::Key::_2, gdk::Key::_3, gdk::Key::_4, gdk::Key::_5, gdk::Key::_6, gdk::Key::_7, gdk::Key::_8, gdk::Key::_9, gdk::Key::_0];
            let keypad = [gdk::Key::KP_1, gdk::Key::KP_2, gdk::Key::KP_3, gdk::Key::KP_4, gdk::Key::KP_5, gdk::Key::KP_6, gdk::Key::KP_7, gdk::Key::KP_8, gdk::Key::KP_9, gdk::Key::KP_0];
            for (n, (&key, &kp)) in digits.iter().zip(&keypad).enumerate() {
                // Alt+0 is the tenth tab.
                let flag = if n == 9 { S::ALT_ZERO } else { S::ALT_DIGITS };
                add(key, alt, flag, Action::Nth(n));
                add(kp, alt, flag, Action::Nth(n));
            }
            self.global_shortcuts.replace(Some(global.clone()));
            controllers.push(global.upcast());

            for c in &controllers {
                container.add_controller(c.clone());
            }
            self.controllers.replace(controllers);

            // Attention marks at the view's edges, for tabs scrolled out of sight.
            let indicators = [edge_indicator(gtk::Align::Start, "left"), edge_indicator(gtk::Align::End, "right")];
            for i in &indicators {
                container.add_overlay(i);
            }
            self.indicators.replace(Some(indicators));
            self.indicators_wanted.set((false, false));
            // Where joined tabs take their colour from.
            let node: LinkNode = glib::Object::builder().property("visible", false).property("can-target", false).property("css-classes", ["accent"].to_value()).build();
            container.add_overlay(&node);
            self.link_node.replace(Some(node));

            // A browser's multiple selection (with `selection-mode` multiple): a press on a
            // tab that isn't selected selects only it at once (so a drag takes it alone),
            // a click selects only it, Ctrl toggles, Shift selects from the anchor,
            // Ctrl+Shift adds that range; the tab clicked becomes the active one.
            let hook_weak = weak.clone();
            container.set_click_hook(Some(std::rc::Rc::new(move |item: &AnimatedContainerItem, press: bool, ctrl: bool, shift: bool| {
                let Some(layout) = hook_weak.upgrade() else { return false };
                let Some(container) = layout.container() else { return false };
                layout.imp().click(&container, item, press, ctrl, shift)
            })));

            // Keyboard moves, as a browser's (into and out of groups).
            let hook_weak = weak.clone();
            container.set_step_hook(Some(std::rc::Rc::new(move |item: &AnimatedContainerItem, step: Navigation| {
                let layout = hook_weak.upgrade()?;
                let container = layout.container()?;
                Some(layout.imp().step(&container, item, step))
            })));

            // A browser's selection dragged: its tabs land where a browser puts them.
            let hook_weak = weak.clone();
            container.set_drag_end_hook(Some(std::rc::Rc::new(move |_: &AnimatedContainerItem, members: &[AnimatedContainerItem], dropped: bool| {
                if let Some(layout) = hook_weak.upgrade() {
                    layout.imp().drag_ended(members, dropped);
                }
            })));

            // The selection: pass it on when the selected tab goes, scroll to it.
            let handler = container.connect_selected_children_changed(glib::clone!(#[strong] weak, move |container| {
                if let Some(layout) = weak.upgrade() {
                    layout.imp().selection_changed(container);
                }
            }));
            // A tab dragged out leaves (the app takes it away): as `AdwTabBox` does when a
            // drag and drop starts, the view scrolls back by half the tab, and the widths
            // are held as for a close under the pointer (until the pointer next leaves).
            let drag_out = container.connect_drag_out(glib::clone!(#[strong] weak, move |container, item, _, _| {
                if let Some(layout) = weak.upgrade() {
                    layout.imp().dragged_out(container, item);
                }
            }));
            self.handlers.replace(vec![handler, drag_out]);
            self.remember_selected(container);
        }

        pub(super) fn detach_controllers(&self, container: &AnimatedContainer) {
            for c in self.controllers.take() {
                container.remove_controller(&c);
            }
            self.global_shortcuts.take();
            for h in self.handlers.take() {
                container.disconnect(h);
            }
            self.unfreeze(false);
            self.pointer_inside.set(false);
            self.hovered.take();
            self.selected.take();
            self.anchor.take();
            for i in self.indicators.take().into_iter().flatten() {
                container.remove_overlay(&i);
            }
            if let Some(node) = self.link_node.take() {
                container.remove_overlay(&node);
            }
            container.set_click_hook(None);
            container.set_drag_end_hook(None);
            container.set_step_hook(None);
            self.selection_run.take();
            self.reorder_anchor.take();
            self.drag_group.take();
            self.expand_after_drag();
            self.attention.take();
        }

        /// A keyboard move of `item` one step (see `StepHook`), as Chrome's: only `item`
        /// (with its joined tabs), whatever else is selected. A tab passes the next tab
        /// (joined tabs whole) in its section; at a group's edge it first leaves the group,
        /// or joins the open group it meets, where it is (`TabStripModel::MoveTabRelative`,
        /// `TabStrip::ShiftTabRelative`), and passes a collapsed group whole. Start and End
        /// take it to its section's start or end, out of its group (`TabStrip::MoveTabFirst`
        /// and `MoveTabLast`). A group's header takes its group past the next tab or group
        /// (`TabStrip::ShiftGroupRelative`), never among the pinned tabs. False: nothing
        /// could change.
        pub(super) fn step(&self, container: &AnimatedContainer, item: &AnimatedContainerItem, step: Navigation) -> bool {
            let items = container.layout_children_items();
            // Left / Right are screen sides; Page Up / Down and Home / End the order.
            let rtl = container.direction() == gtk::TextDirection::Rtl;
            let forward = match step {
                Navigation::Right => !rtl,
                Navigation::Left => rtl,
                Navigation::PageForward | Navigation::End => true,
                Navigation::PageBackward | Navigation::Start => false,
                _ => return false,
            };
            let to_end = matches!(step, Navigation::Start | Navigation::End);
            let info = self.info(item);
            if let Some(group) = info.header_of {
                return !to_end && self.shift_group(container, &items, item, &group, forward);
            }
            let unit = self.unit_of(container, item);
            let (Some(first), Some(last)) = (items.iter().position(|i| i == &unit[0]), items.iter().position(|i| Some(i) == unit.last())) else { return false };
            let others: Vec<AnimatedContainerItem> = items.iter().filter(|i| !unit.contains(i)).cloned().collect();
            // The order with the unit put at `at` among the others.
            let with_unit_at = |at: usize| {
                let mut order = others[..at].to_vec();
                order.extend(unit.iter().cloned());
                order.extend_from_slice(&others[at..]);
                order
            };
            let index_in_others = |i: &AnimatedContainerItem| others.iter().position(|o| o == i);
            let current = info.group.clone();
            if to_end {
                let pinned_count = others.iter().take_while(|i| self.info(i).pinned).count();
                let at = match (forward, info.pinned) {
                    (true, true) => pinned_count,
                    (true, false) => others.len(),
                    (false, true) => 0,
                    (false, false) => pinned_count,
                };
                let order = with_unit_at(at);
                let moved = order != items;
                if moved {
                    container.step_moved(item, first);
                    self.move_items(container, &order, &unit);
                }
                if let Some(group) = current.as_ref() {
                    self.set_unit_group(&unit, None);
                    if !moved {
                        self.announce_group(container, group, false);
                    }
                }
                return moved || current.is_some();
            }
            // The next tab that way in the section (group headers aren't tabs).
            let is_tab = |n: &usize| self.info(&items[*n]).header_of.is_none();
            let neighbour = if forward { (last + 1..items.len()).find(is_tab) } else { (0..first).rev().find(is_tab) };
            let neighbour = neighbour.filter(|&n| self.info(&items[n]).pinned == info.pinned);
            let target = neighbour.and_then(|n| self.info(&items[n]).group);
            if current != target {
                if let Some(group) = current.as_ref() {
                    // Out of its group where it is (going back: before the header).
                    if !forward && let Some(header) = items[..first].iter().rev().find(|i| self.info(i).header_of.as_ref() == Some(group)) {
                        let at = index_in_others(header).unwrap_or(0);
                        self.move_items(container, &with_unit_at(at), &unit);
                    }
                    self.set_unit_group(&unit, None);
                    self.announce_group(container, group, false);
                    return true;
                }
                let Some(group) = target else { return false };
                let header = items.iter().find(|i| self.info(i).header_of.as_ref() == Some(&group));
                if !group.collapsed() {
                    // Into the open group where it is (going on: after the header).
                    if forward && let Some(at) = header.and_then(index_in_others) {
                        self.move_items(container, &with_unit_at(at + 1), &unit);
                    }
                    self.set_unit_group(&unit, Some(&group));
                    self.announce_group(container, &group, true);
                    return true;
                }
                // Past the collapsed group whole.
                let in_group = |i: &AnimatedContainerItem| {
                    let info = self.info(i);
                    info.group.as_ref() == Some(&group) || info.header_of.as_ref() == Some(&group)
                };
                let at = if forward { others.iter().rposition(in_group).map(|k| k + 1) } else { others.iter().position(in_group) };
                let Some(at) = at else { return false };
                container.step_moved(item, first);
                self.move_items(container, &with_unit_at(at), &unit);
                return true;
            }
            // Past the next tab (joined tabs whole).
            let Some(n) = neighbour else { return false };
            let passed = self.unit_of(container, &items[n]);
            let at = if forward {
                passed.last().and_then(index_in_others).map(|k| k + 1)
            } else {
                passed.first().and_then(index_in_others)
            };
            let Some(at) = at else { return false };
            container.step_moved(item, first);
            self.move_items(container, &with_unit_at(at), &unit);
            true
        }

        /// A group's header takes the group (`group`: header and tabs) past the next tab
        /// that way (joined tabs whole) or the next group whole, never among the pinned
        /// tabs, as Chrome's `TabStrip::ShiftGroupRelative`.
        fn shift_group(&self, container: &AnimatedContainer, items: &[AnimatedContainerItem], header: &AnimatedContainerItem, group: &TabGroup, forward: bool) -> bool {
            let in_group = |i: &AnimatedContainerItem, g: &TabGroup| {
                let info = self.info(i);
                info.group.as_ref() == Some(g) || info.header_of.as_ref() == Some(g)
            };
            let block: Vec<AnimatedContainerItem> = items.iter().filter(|i| in_group(i, group)).cloned().collect();
            let (Some(first), Some(last)) = (items.iter().position(|i| in_group(i, group)), items.iter().rposition(|i| in_group(i, group))) else { return false };
            let is_tab = |n: &usize| self.info(&items[*n]).header_of.is_none();
            let next = if forward { (last + 1..items.len()).find(is_tab) } else { (0..first).rev().find(is_tab) };
            let Some(next) = next.filter(|&n| !self.info(&items[n]).pinned) else { return false };
            let passed: Vec<AnimatedContainerItem> = match self.info(&items[next]).group {
                Some(other) => items.iter().filter(|i| in_group(i, &other)).cloned().collect(),
                None => self.unit_of(container, &items[next]),
            };
            let others: Vec<AnimatedContainerItem> = items.iter().filter(|i| !block.contains(i)).cloned().collect();
            let at = if forward {
                passed.last().and_then(|p| others.iter().position(|o| o == p)).map(|k| k + 1)
            } else {
                passed.first().and_then(|p| others.iter().position(|o| o == p))
            };
            let Some(at) = at else { return false };
            let mut order = others[..at].to_vec();
            order.extend(block.iter().cloned());
            order.extend_from_slice(&others[at..]);
            if let Some(from) = items.iter().position(|i| i == header) {
                container.step_moved(header, from);
            }
            self.move_items(container, &order, &block);
            true
        }

        /// Put the tabs of a unit in `group` (or none) where they are, and tell the app.
        fn set_unit_group(&self, unit: &[AnimatedContainerItem], group: Option<&TabGroup>) {
            let changed: Vec<AnimatedContainerItem> = unit.iter().filter(|t| self.info(t).group.as_ref() != group).cloned().collect();
            for tab in unit {
                self.update_info(tab, |info| info.group = group.cloned());
            }
            self.sync_groups();
            let obj = self.obj();
            obj.layout_changed();
            for tab in &changed {
                obj.emit_by_name::<()>("tab-group-changed", &[tab]);
            }
        }

        /// Say that a tab moved into `group` or out of it, as Chrome does
        /// (`TabStrip::AnnounceTabAddedToGroup`, `AnnounceTabRemovedFromGroup`).
        fn announce_group(&self, container: &AnimatedContainer, group: &TabGroup, added: bool) {
            let title = group.title();
            let text = match (added, title.is_empty()) {
                (true, false) => format!("Tab moved into group {title}"),
                (true, true) => "Tab moved into unnamed group".to_string(),
                (false, false) => format!("Tab removed from group {title}"),
                (false, true) => "Tab removed from unnamed group".to_string(),
            };
            container.announce(&text, gtk::AccessibleAnnouncementPriority::Medium);
        }

        /// A drag ended (see `DragEndHook`). What was dropped (a tab, joined tabs, a
        /// browser's selection, a group by its header, tabs dropped in from another strip)
        /// lands as Chrome puts it (see [`selection_landing`]): pinned tabs stay pinned, at
        /// the end of the pinned tabs unless dropped among them, the others where they were
        /// dropped, joining the group they leant towards (or none), through `reorder`, and
        /// `tab-group-changed` for every tab whose group changed. Cancelled or dragged out:
        /// nothing (the container put them back, or the app takes them). A group collapsed
        /// for the drag opens again either way.
        pub(super) fn drag_ended(&self, members: &[AnimatedContainerItem], dropped: bool) {
            self.selection_run.take();
            self.reorder_anchor.take();
            let group = self.drag_group.take();
            self.expand_after_drag();
            let Some(container) = self.obj().container() else { return };
            container.queue_draw();
            if !dropped || members.is_empty() {
                return;
            }
            let items = container.layout_children_items();
            if !members.iter().all(|m| items.contains(m)) {
                return;
            }
            let run: Vec<AnimatedContainerItem> = items.iter().filter(|i| members.contains(i)).cloned().collect();
            let whole: Vec<TabGroup> = run.iter().filter_map(|i| self.info(i).header_of).collect();
            let loose: Vec<AnimatedContainerItem> = run.iter().filter(|i| self.kind(i) == Kind::Tab && !self.info(i).group.is_some_and(|g| whole.contains(&g))).cloned().collect();
            // The group they join: the one they leant towards last (a run with whole
            // groups: none).
            let into = if !whole.is_empty() {
                None
            } else {
                match group {
                    Some(g) => g,
                    None => loose.first().and_then(|i| self.info(i).group),
                }
            };
            let mut changed = Vec::new();
            for tab in &loose {
                if self.info(tab).group != into {
                    self.update_info(tab, |info| info.group = into.clone());
                    changed.push(tab.clone());
                }
            }
            if let Some(g) = &into {
                self.watch_group(g);
            }
            let target = selection_landing(&items, &run, |i| self.kind(i) == Kind::Pinned, |i| self.info(i).header_of, |i| self.info(i).group, into.as_ref());
            if target != items {
                self.move_items(&container, &target, &run);
            }
            self.sync_groups();
            self.obj().layout_changed();
            for tab in &changed {
                self.obj().emit_by_name::<()>("tab-group-changed", &[tab]);
            }
        }

        fn dragged_out(&self, container: &AnimatedContainer, item: &AnimatedContainerItem) {
            self.pointer_inside.set(true);
            let mut run = container.drag_out_children();
            if run.is_empty() {
                run.push(item.clone());
            }
            let half = (run.iter().map(|i| i.measure(gtk::Orientation::Horizontal, -1).1).sum::<i32>() / 2) as f64;
            if let Some((_, adjustment)) = horizontal_view(container) {
                container.animate_scroll_by(&adjustment, along_strip(container, -half));
            }
        }

        /// Follow the tabs' `needs-attention` after a layout pass (also as the view
        /// scrolls): the marks under the tabs grow or shrink, and the marks at the view's
        /// edges show for tabs scrolled out of sight on that side, like `AdwTabBox`. `rects`
        /// are the final boxes in layout coordinates.
        fn update_attention(&self, children: &LayoutChildren, rects: &[Rect], width: i32) {
            let container = children.container();
            let mut attention = self.attention.borrow_mut();
            attention.retain(|(w, _)| w.upgrade().is_some_and(|i| i.parent().as_ref() == Some(container.upcast_ref())));
            let rtl = container.direction() == gtk::TextDirection::Rtl;
            let area = container.visible_area();
            let (mut left, mut right) = (false, false);
            for (k, r) in rects.iter().enumerate() {
                let item = children.item(k);
                let kind = self.kind(item);
                let wants = item.needs_attention() && kind != Kind::Header;
                let found = attention.iter().find(|(w, _)| w.upgrade().as_ref() == Some(item)).map(|(_, a)| a.clone());
                match found {
                    Some(a) => {
                        if a.target() != if wants { 1.0 } else { 0.0 } {
                            a.animate_to(if wants { 1.0 } else { 0.0 });
                        }
                    }
                    None if wants => {
                        let a = TimedAnimation::new(container, 0.0);
                        a.set_params(TimedParams::new(ATTENTION_MS / 1000.0, Easing::EASE_IN_OUT));
                        let weak = container.downgrade();
                        a.connect_value_changed(move |_| {
                            if let Some(c) = weak.upgrade() {
                                c.queue_draw();
                            }
                        });
                        a.animate_to(1.0);
                        attention.push((item.downgrade(), a));
                    }
                    None => {}
                }
                // Pinned tabs never scroll out of sight.
                if !wants || kind == Kind::Pinned {
                    continue;
                }
                let centre = if rtl { width as f64 - r.x - r.w / 2.0 } else { r.x + r.w / 2.0 };
                left |= centre <= area.x;
                right |= centre >= area.x + area.w;
            }
            drop(attention);
            if self.indicators_wanted.replace((left, right)) != (left, right) {
                // Not from inside a layout pass.
                let weak = self.obj().downgrade();
                glib::idle_add_local_once(move || {
                    let Some(layout) = weak.upgrade() else { return };
                    let (left, right) = layout.imp().indicators_wanted.get();
                    if let Some([l, r]) = layout.imp().indicators.borrow().as_ref() {
                        l.set_reveal_child(left);
                        r.set_reveal_child(right);
                    }
                });
            }
        }

        /// The colour of the attention marks (the theme's, from the edge marks' CSS).
        fn attention_color(&self) -> Option<gdk::RGBA> {
            let indicators = self.indicators.borrow();
            indicators.as_ref()?[0].child().map(|i| i.color())
        }

        fn hover_at(&self, x: f64, y: f64) {
            let Some(container) = self.obj().container() else { return };
            let item = container.child_at_pos(x, y);
            let old = self.hovered.borrow().as_ref().and_then(|w| w.upgrade());
            if old != item {
                self.hovered.replace(item.map(|i| i.downgrade()));
                container.queue_draw();
            }
        }

        fn remember_selected(&self, container: &AnimatedContainer) {
            let active = match container.selection_mode() {
                gtk::SelectionMode::Multiple => self.active_tab().filter(|a| a.is_selected()).or_else(|| self.selected_tabs(container).into_iter().next()),
                _ => self.selected_tabs(container).into_iter().next(),
            };
            self.set_active(container, active.as_ref());
        }

        /// The active tab (see the `active-tab` property), if it is still in the strip.
        pub(super) fn active_tab(&self) -> Option<AnimatedContainerItem> {
            let container = self.obj().container()?;
            self.selected.borrow().as_ref()?.0.upgrade().filter(|i| i.parent().as_ref() == Some(container.upcast_ref()))
        }

        fn set_active(&self, container: &AnimatedContainer, active: Option<&AnimatedContainerItem>) {
            let items = container.layout_children_items();
            let old = self.selected.borrow().as_ref().and_then(|(w, _)| w.upgrade());
            self.selected.replace(active.and_then(|a| items.iter().position(|i| i == a).map(|n| (a.downgrade(), n))));
            self.update_classes(container);
            if old.as_ref() != active {
                // Not from inside a layout pass.
                let obj = self.obj().clone();
                glib::idle_add_local_once(move || obj.notify_active_tab());
            }
        }

        /// The selected tabs, in order (not group headers).
        pub(super) fn selected_tabs(&self, container: &AnimatedContainer) -> Vec<AnimatedContainerItem> {
            container.layout_children_items().into_iter().filter(|i| i.is_selected() && self.info(i).header_of.is_none()).collect()
        }

        /// Make `tab` the active tab: with multiple selection the only selected one (as a
        /// browser does when it switches tabs), otherwise selected.
        pub(super) fn activate(&self, container: &AnimatedContainer, tab: &AnimatedContainerItem) {
            if container.selection_mode() == gtk::SelectionMode::Multiple {
                self.anchor.replace(Some(tab.downgrade()));
                self.set_active(container, Some(tab));
                container.set_selection(std::slice::from_ref(tab), Some(tab));
            } else {
                container.select_child(tab);
            }
        }

        /// A press or a click on `item` with multiple selection, by a browser's rules
        /// (its tab strip's selection model: an active tab, a selected set, an anchor).
        /// True from a click: done.
        fn click(&self, container: &AnimatedContainer, item: &AnimatedContainerItem, press: bool, ctrl: bool, shift: bool) -> bool {
            if container.selection_mode() != gtk::SelectionMode::Multiple || !self.selectable_tab(item) {
                return false;
            }
            if press {
                // A tab that isn't selected is selected alone at once, so a drag from it
                // takes only it.
                if !ctrl && !shift && !item.is_selected() {
                    self.activate(container, item);
                }
                return false;
            }
            let tabs = self.tabs(container);
            let anchor = self.anchor.borrow().as_ref().and_then(|w| w.upgrade()).filter(|a| tabs.contains(a)).or_else(|| self.active_tab()).unwrap_or_else(|| item.clone());
            let range = || -> Vec<AnimatedContainerItem> {
                let (a, b) = (tabs.iter().position(|t| t == &anchor), tabs.iter().position(|t| t == item));
                match (a, b) {
                    (Some(a), Some(b)) => tabs[a.min(b)..=a.max(b)].to_vec(),
                    _ => vec![item.clone()],
                }
            };
            let mut selected = self.selected_tabs(container);
            let (active, anchor) = match (ctrl, shift) {
                (true, true) => {
                    for t in range() {
                        if !selected.contains(&t) {
                            selected.push(t);
                        }
                    }
                    (item.clone(), anchor)
                }
                (false, true) => {
                    selected = range();
                    (item.clone(), anchor)
                }
                (true, false) if item.is_selected() => {
                    // The last selected tab stays.
                    if selected.len() <= 1 {
                        return true;
                    }
                    selected.retain(|t| t != item);
                    let active = self.active_tab().filter(|a| a != item && selected.contains(a)).unwrap_or_else(|| selected[0].clone());
                    (active, item.clone())
                }
                (true, false) => {
                    selected.push(item.clone());
                    (item.clone(), item.clone())
                }
                (false, false) => {
                    selected = vec![item.clone()];
                    (item.clone(), item.clone())
                }
            };
            self.anchor.replace(Some(anchor.downgrade()));
            self.set_active(container, Some(&active));
            container.set_selection(&selected, Some(&anchor));
            true
        }

        /// The style classes that follow the selection and the units: `tab-active` on the
        /// active tab, `tab-selected` on the other selected tabs, and on joined tabs
        /// `linked`, `linked-start` / `linked-end` on a unit's first and last tab (in
        /// order: on the right in right to left) and `linked-selected` on every tab of a
        /// unit with a selected tab.
        pub(super) fn update_classes(&self, container: &AnimatedContainer) {
            self.update_classes_for(&container.layout_children_items());
        }

        /// `update_classes` for the children in `items`' order.
        fn update_classes_for(&self, items: &[AnimatedContainerItem]) {
            let active = self.selected.borrow().as_ref().and_then(|(w, _)| w.upgrade());
            let infos: Vec<TabInfo> = items.iter().map(|i| self.info(i)).collect();
            let toggle = |item: &AnimatedContainerItem, class: &str, on: bool| {
                if item.has_css_class(class) != on {
                    if on {
                        item.add_css_class(class);
                    } else {
                        item.remove_css_class(class);
                    }
                }
            };
            for (n, item) in items.iter().enumerate() {
                let is_active = active.as_ref() == Some(item);
                toggle(item, "tab-active", is_active);
                toggle(item, "tab-selected", item.is_selected() && !is_active);
                let link = infos[n].link.as_ref();
                let members: Vec<usize> = link.map(|l| (0..items.len()).filter(|&m| infos[m].link.as_ref() == Some(l)).collect()).unwrap_or_default();
                toggle(item, "linked", link.is_some());
                toggle(item, "linked-start", members.first() == Some(&n));
                toggle(item, "linked-end", members.last() == Some(&n));
                toggle(item, "linked-selected", members.iter().any(|&m| items[m].is_selected()));
            }
        }

        fn selection_changed(&self, container: &AnimatedContainer) {
            let before = self.selected.borrow().clone();
            let multiple = container.selection_mode() == gtk::SelectionMode::Multiple;
            if (container.selected_children().is_empty() || multiple)
                && let Some((weak, index)) = before
                && weak.upgrade().is_none_or(|i| i.parent().as_ref() != Some(container.upcast_ref()))
                && container.selection_mode() != gtk::SelectionMode::None
            {
                // The active tab was closed: the one that takes its place, or the one
                // before it, is selected (as `AdwTabView` does without a parent tab, and
                // a browser, which selects it alone).
                let items = container.layout_children_items();
                let index = index.min(items.len());
                let next = items[index..].iter().chain(items[..index].iter().rev()).find(|i| self.selectable_tab(i)).cloned();
                if let Some(next) = next {
                    self.activate(container, &next);
                    return;
                }
            }
            self.remember_selected(container);
            self.pending_scroll.set(true);
            container.queue_allocate();
            container.queue_draw();
        }

        /// The tabs the selection moves through: shown, selectable, in order.
        fn tabs(&self, container: &AnimatedContainer) -> Vec<AnimatedContainerItem> {
            container.layout_children_items().into_iter().filter(|i| self.selectable_tab(i)).collect()
        }

        pub(super) fn shortcut(&self, container: &AnimatedContainer, action: Action) -> glib::Propagation {
            let tabs = self.tabs(container);
            if tabs.len() <= 1 {
                return glib::Propagation::Proceed;
            }
            let current = self.active_tab().and_then(|s| tabs.iter().position(|t| t == &s));
            let select = |n: usize| {
                self.activate(container, &tabs[n]);
                glib::Propagation::Stop
            };
            let last = tabs.len() - 1;
            match action {
                Action::Next => select(current.map_or(0, |c| if c == last { 0 } else { c + 1 })),
                Action::Previous => select(current.map_or(last, |c| if c == 0 { last } else { c - 1 })),
                Action::First => select(0),
                Action::Last => select(last),
                Action::Nth(n) if n <= last && current != Some(n) => select(n),
                Action::Nth(_) => glib::Propagation::Proceed,
                Action::Move(step) => {
                    let Some(c) = current else { return glib::Propagation::Proceed };
                    // Page Up / Page Down are the order (logical), not screen sides.
                    if !container.reorder_step(&tabs[c], step) {
                        container.error_bell();
                    }
                    glib::Propagation::Stop
                }
            }
        }
    }

    /// A window-wide shortcut.
    #[derive(Clone, Copy, Debug)]
    pub(super) enum Action {
        Next,
        Previous,
        First,
        Last,
        Nth(usize),
        Move(Navigation),
    }

    impl AnimatedLayoutManagerImpl for TabStripLayout {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, children: &LayoutChildren, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32) {
            self.sync(children);
            let n = children.len();
            if n == 0 {
                return (0, 0);
            }
            match orientation {
                gtk::Orientation::Horizontal => {
                    let p = self.params();
                    let sizings = self.sizings(children);
                    let gaps: f64 = self.gaps(children).iter().sum();
                    let min: f64 = sizings
                        .iter()
                        .map(|s| match (s.kind, s.held) {
                            (_, Some(w)) => w,
                            (Kind::Tab, None) => s.min.max(p.min_tab).floor(),
                            _ => s.nat.max(s.min).ceil(),
                        })
                        .sum::<f64>()
                        + gaps;
                    let nat: f64 = sizings
                        .iter()
                        .map(|s| match (s.kind, s.held) {
                            (_, Some(w)) => w,
                            (Kind::Tab, None) if p.homogeneous => p.max_tab.max(s.min.max(p.min_tab)),
                            (Kind::Tab, None) => s.nat.ceil().clamp(s.min.max(p.min_tab), p.max_tab.max(s.min.max(p.min_tab))),
                            _ => s.nat.max(s.min).ceil(),
                        })
                        .sum::<f64>()
                        + gaps;
                    // While widths are held the strip keeps its width, so the view doesn't
                    // scroll under the pointer.
                    let held = self.frozen.borrow().as_ref().map_or(0, |f| f.total);
                    let min = (min.ceil() as i32).max(held);
                    (min, (nat.ceil() as i32).max(min))
                }
                _ => {
                    let min = (0..n).map(|k| children.plain(k, orientation).0).max().unwrap_or(0);
                    let nat = (0..n).map(|k| children.plain(k, orientation).1).max().unwrap_or(0);
                    (min, nat.max(min))
                }
            }
        }

        fn allocate(&self, children: &LayoutChildren, width: i32, height: i32) -> Arrangement {
            self.sync(children);
            let p = self.params();
            let sizings = self.sizings(children);
            let gaps = self.gaps(children);
            let ws = widths_gapped(&sizings, width as f64, &p, gaps.iter().sum());
            let mut x = 0.0;
            let mut rects: Vec<Rect> = ws
                .iter()
                .zip(&gaps)
                .map(|(&w, &gap)| {
                    x += gap;
                    let r = Rect::new(x, 0.0, w, height as f64);
                    x += w;
                    r
                })
                .collect();
            if let Some(view) = self.mixed_drag_rects(children, &rects) {
                rects = view;
            }
            // Pinned tabs stay where they are while the others scroll (libadwaita gives them
            // a box of their own); the others scroll out of sight under them.
            let placements = rects
                .iter()
                .zip(&sizings)
                .map(|(&r, s)| {
                    let placement = ChildPlacement::new(r);
                    if s.kind == Kind::Pinned {
                        placement.with_sticky(Sticky::start(gtk::Orientation::Horizontal, r.x).covering(p.spacing))
                    } else {
                        placement
                    }
                })
                .collect();
            self.update_attention(children, &rects, width);
            // What a close would hold.
            let last = (0..children.len()).filter(|&k| sizings[k].kind == Kind::Tab).map(|k| (children.item(k).downgrade(), ws[k])).collect();
            self.last.replace(last);
            if self.frozen.borrow().is_none() {
                self.last_width.set(width);
            }
            if let Some(opened) = self.open_scroll.take().and_then(|w| w.upgrade()) {
                // After this pass, at the strip's new width.
                let weak = children.container().downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(c) = weak.upgrade()
                        && opened.parent().as_ref() == Some(c.upcast_ref())
                    {
                        c.scroll_to(&opened);
                    }
                });
            }
            if self.pending_scroll.take()
                && let Some(selected) = self.active_tab()
            {
                // After this pass, at the strip's new width.
                let weak = children.container().downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(c) = weak.upgrade() {
                        c.scroll_to(&selected);
                    }
                });
            }
            Arrangement { placements, follows_scroll: true, ..Arrangement::default() }
        }

        fn navigate(&self, cx: &NavigationContext, from: usize, step: Navigation) -> Option<usize> {
            // One row: Page Up / Page Down go to the previous / next tab (in the order),
            // as in `AdwTabBox`; up and down go nowhere.
            let shown: Vec<usize> = (0..cx.rects.len()).filter(|&n| cx.rects[n].is_some()).collect();
            let k = shown.iter().position(|&n| n == from);
            match step {
                Navigation::Up | Navigation::Down => None,
                Navigation::PageBackward => shown[..k?].last().copied(),
                Navigation::PageForward => shown.get(k? + 1).copied(),
                _ => crate::layout_manager::default_navigate(cx, from, step),
            }
        }

        fn orientation(&self) -> gtk::Orientation {
            gtk::Orientation::Horizontal
        }

        fn accessible_role(&self) -> gtk::AccessibleRole {
            gtk::AccessibleRole::TabList
        }

        fn child_accessible_role(&self) -> gtk::AccessibleRole {
            gtk::AccessibleRole::Tab
        }

        fn child_accessible_role_for(&self, item: &AnimatedContainerItem) -> gtk::AccessibleRole {
            if self.info(item).header_of.is_some() { gtk::AccessibleRole::Button } else { gtk::AccessibleRole::Tab }
        }

        fn settle_order(&self, items: &[AnimatedContainerItem], fixed: bool) -> Option<Vec<AnimatedContainerItem>> {
            self.settle_links(items, fixed)
        }

        fn features(&self) -> LayoutFeatures {
            LayoutFeatures::SELECTION | LayoutFeatures::REORDER | LayoutFeatures::LIST_SEMANTICS
        }

        fn accessible_positions(&self, items: &[AnimatedContainerItem]) -> Vec<Option<(i32, i32)>> {
            // Only tabs count: "tab 4 of 12", not "of 13" with a group header among them.
            let tabs = items.iter().filter(|i| self.info(i).header_of.is_none()).count() as i32;
            let mut k = 0;
            items
                .iter()
                .map(|i| {
                    (self.info(i).header_of.is_none()).then(|| {
                        k += 1;
                        (k, tabs)
                    })
                })
                .collect()
        }

        fn scroll_margins(&self) -> (f64, f64) {
            // About half a tab of context stays in view next to a tab scrolled to.
            ((self.min_tab_width.get() / 2) as f64, 0.0)
        }

        fn scroll_animated(&self) -> bool {
            true
        }

        fn motion(&self) -> Option<LayoutMotion> {
            // libadwaita's `AdwTabBox`: opening, closing, resizing and scrolling over 200 ms,
            // reordering (the tabs making room, the drop) over 250 ms, all `ease`.
            let ease = |ms: f64| Curve::Timed(TimedParams::new(ms / 1000.0, Easing::EASE));
            Some(LayoutMotion { change: ease(CHANGE_MS), reorder: ease(REORDER_MS), scroll: ease(CHANGE_MS) })
        }

        fn attached(&self, container: &AnimatedContainer) {
            self.attach_controllers(container);
        }

        fn detached(&self, container: &AnimatedContainer) {
            self.detach_controllers(container);
        }

        fn hides_child(&self, item: &AnimatedContainerItem) -> bool {
            let info = self.info(item);
            info.header_of.is_none() && info.group.as_ref().is_some_and(|g| g.collapsed())
        }

        fn enter_rect(&self, rect: Rect) -> Rect {
            // Tabs open sideways, from no width.
            Rect { w: 0.0, ..rect }
        }

        fn exit_rect(&self, rect: Rect) -> Option<Rect> {
            // And close the same way: the picture narrows to nothing.
            Some(Rect { w: 0.0, ..rect })
        }

        fn drag_position(&self, cx: &ReorderContext) -> DragPosition {
            let ReorderKind::Drag { drawn, .. } = cx.kind else { return DragPosition::Refuse };
            let Some(slot) = cx.rects[cx.moving] else { return DragPosition::Refuse };
            let sp = self.spacing.get() as f64;
            let Some(run) = self.selection_run_of(cx) else { return DragPosition::Refuse };
            // A browser's selection may hold pinned tabs and others: dragged across both.
            let (has_pinned, has_other, _) = self.run_makeup(cx.items, &run);
            // Well off the strip: dragged out (with a tab that isn't pinned).
            if has_other && cx.is_dragged_out() {
                return DragPosition::Out;
            }
            // On the row, inside the visible part (out from under the pinned tabs, unless it
            // holds one) and inside its section (a selection: its sections): the whole run
            // it drags.
            let (_, offset, width) = self.run_extent(cx);
            let area = if has_pinned { cx.visible } else { cx.scroll_area };
            let mut lo = area.x + sp;
            let mut hi = area.x + area.w - width - sp;
            let extent = if has_pinned && has_other { None } else { self.pinned_extent(cx, has_pinned) };
            if let Some((s_lo, s_hi)) = extent {
                lo = lo.max(s_lo);
                hi = hi.min(s_hi - width);
            }
            let start = drawn.x - offset;
            let x = if hi >= lo { start.clamp(lo, hi) } else { start };
            DragPosition::At(x + offset, slot.y)
        }

        fn reorder_target(&self, cx: &ReorderContext) -> Option<usize> {
            let (run, offset, width) = self.run_extent(cx);
            if let ReorderKind::Drag { drawn, pointer, .. } = cx.kind {
                // Every drag by Chrome's rules (a single tab is a selection of one there).
                let selection = self.selection_run_of(cx)?;
                let (to, group) = self.selection_target(cx, &selection, run, Rect { x: drawn.x - offset, w: width, ..drawn });
                // Chrome's rule against jitter (`DraggingTabsSession::MoveAttachedImpl`):
                // the strip changes (place and group) only once the pointer moved 16 px
                // since it last moved the tabs, scaled by the width of the child at the
                // target against a full tab's. A drag's first look always counts.
                let anchor = self.reorder_anchor.get();
                let at = cx.rects.get(to).copied().flatten().map_or(width, |r| r.w);
                let threshold = (at / self.max_tab_width.get().max(1) as f64 * 16.0).round();
                if anchor.is_some_and(|a| (pointer.0 - a).abs() <= threshold) {
                    return Some(cx.moving);
                }
                self.set_drag_group(group);
                let run_items: Vec<AnimatedContainerItem> = selection.iter().map(|&n| cx.items[n].clone()).collect();
                if anchor.is_none() || crate::runs::run_moved_to(cx.items, &run_items, to) != cx.items {
                    self.reorder_anchor.set(Some(pointer.0));
                }
                return Some(to);
            }
            // Keyboard steps are the strip's own (see `step`).
            None
        }

        fn drag_companions(&self, cx: &ReorderContext) -> Vec<usize> {
            self.companions(cx)
        }

        fn children_mask(&self, cx: &DecorationContext) -> Option<(gsk::RenderNode, gsk::MaskMode)> {
            // `AdwTabBox`'s fades: where the tabs go on past the view, they fade out towards
            // its edge (out from under the pinned tabs), fully once scrolled a few pixels.
            let (before, after) = cx.scrolled_out(gtk::Orientation::Horizontal);
            if before <= 0.0 && after <= 0.0 {
                return None;
            }
            let area = cx.scroll_area();
            let (y, h) = (-cx.height, cx.height * 3.0);
            let snapshot = gtk::Snapshot::new();
            let fade = |from: f64, to: f64, opacity: f64| {
                let (x0, x1) = (from.min(to), from.max(to));
                let rect = graphene::Rect::new(x0 as f32, y as f32, (x1 - x0) as f32, h as f32);
                snapshot.append_linear_gradient(
                    &rect,
                    &graphene::Point::new(from as f32, 0.0),
                    &graphene::Point::new(to as f32, 0.0),
                    &[
                        gsk::ColorStop::new(0.0, gdk::RGBA::new(0.0, 0.0, 0.0, opacity as f32)),
                        gsk::ColorStop::new(1.0, gdk::RGBA::new(0.0, 0.0, 0.0, 0.0)),
                    ],
                );
            };
            let solid = |x: f64, w: f64, opacity: f64| {
                snapshot.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, opacity as f32), &graphene::Rect::new(x as f32, y as f32, w as f32, h as f32));
            };
            // At the edge (and past it) the mask is full, up to FADE_OFFSET in; then it
            // fades over FADE_WIDTH. Its strength grows over the first FADE_OFFSET pixels
            // scrolled.
            if before > 0.0 {
                let (edge, opacity) = (area.x, (before / FADE_OFFSET).clamp(0.0, 1.0));
                solid(edge - 1e4, 1e4 + FADE_OFFSET, opacity);
                fade(edge + FADE_OFFSET, edge + FADE_OFFSET + FADE_WIDTH, opacity);
            }
            if after > 0.0 {
                let (edge, opacity) = (area.x + area.w, (after / FADE_OFFSET).clamp(0.0, 1.0));
                solid(edge - FADE_OFFSET, 1e4 + FADE_OFFSET, opacity);
                fade(edge - FADE_OFFSET, edge - FADE_OFFSET - FADE_WIDTH, opacity);
            }
            snapshot.to_node().map(|node| (node, gsk::MaskMode::InvertedAlpha))
        }

        fn snapshot_below(&self, cx: &DecorationContext, snapshot: &gtk::Snapshot) {
            let Some(container) = self.obj().container() else { return };
            let color = container.color();
            let separator = gdk::RGBA::new(color.red(), color.green(), color.blue(), color.alpha() * 0.15);
            let hovered = self.hovered.borrow().as_ref().and_then(|w| w.upgrade());
            let quiet = |item: &AnimatedContainerItem| item.is_selected() || hovered.as_ref() == Some(item) || item.has_css_class("dragging");
            // Children along the row as drawn (right to left too), skipping faded ones, and
            // what shows of those that scroll under the pinned tabs.
            let area = cx.scroll_area();
            let (lo, hi) = (area.x, area.x + area.w);
            let drawn: Vec<Option<Rect>> = (0..cx.len())
                .map(|k| {
                    let p = cx.drawn(k).filter(|p| p.opacity > 0.5 && p.rect.w > 1.0)?;
                    if p.sticky.is_some() {
                        return Some(p.rect);
                    }
                    let (x0, x1) = (p.rect.x.max(lo), (p.rect.x + p.rect.w).min(hi));
                    (x1 - x0 > 1.0).then_some(Rect { x: x0, w: x1 - x0, ..p.rect })
                })
                .collect();
            let mut order: Vec<usize> = (0..cx.len()).filter(|&k| drawn[k].is_some()).collect();
            order.sort_by(|&a, &b| drawn[a].map(|r| r.x).unwrap_or_default().total_cmp(&drawn[b].map(|r| r.x).unwrap_or_default()));
            let links: Vec<Option<TabLink>> = (0..cx.len()).map(|k| self.info(cx.item(k)).link).collect();
            for pair in order.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if quiet(cx.item(a)) || quiet(cx.item(b)) {
                    continue;
                }
                // None inside a unit of joined tabs.
                if links[a].is_some() && links[a] == links[b] {
                    continue;
                }
                let (Some(ra), Some(rb)) = (drawn[a], drawn[b]) else { continue };
                let x = ((ra.x + ra.w + rb.x) / 2.0).round() - 0.5;
                let h = ra.h.min(rb.h) * 0.5;
                let y = ra.y + (ra.h - h) / 2.0;
                snapshot.append_color(&separator, &graphene::Rect::new(x as f32, y as f32, 1.0, h as f32));
            }
            // Joined tabs: a tint behind each unit (stronger while one of its tabs is
            // selected) and a line along its bottom, in the unit's colour, where its tabs
            // are drawn now (dragged too).
            let accent = self.link_node.borrow().as_ref().map(|n| n.color());
            let mut done: Vec<TabLink> = Vec::new();
            for k in 0..cx.len() {
                let Some(link) = links[k].clone() else { continue };
                if done.contains(&link) {
                    continue;
                }
                done.push(link.clone());
                let members: Vec<usize> = (0..cx.len()).filter(|&m| links[m].as_ref() == Some(&link)).collect();
                let rects: Vec<Rect> = members.iter().filter_map(|&m| drawn[m]).collect();
                if rects.len() < 2 {
                    continue;
                }
                let Some(rgba) = link.color().or(accent) else { continue };
                let lo = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
                let hi = rects.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
                let (y, h) = (rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min), rects.iter().map(|r| r.h).fold(0.0, f64::max));
                let selected = members.iter().any(|&m| cx.item(m).is_selected());
                let tint = gdk::RGBA::new(rgba.red(), rgba.green(), rgba.blue(), rgba.alpha() * if selected { 0.18 } else { 0.08 });
                let bounds = graphene::Rect::new(lo as f32, y as f32, (hi - lo) as f32, h as f32);
                let radius = (h / 4.0).min(8.0) as f32;
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, radius));
                snapshot.append_color(&tint, &bounds);
                snapshot.pop();
                let thickness = 2.0_f32;
                let inset = (radius as f64).max(4.0);
                let line = graphene::Rect::new((lo + inset) as f32, (y + h) as f32 - thickness - 1.0, (hi - lo - 2.0 * inset).max(0.0) as f32, thickness);
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(line, thickness / 2.0));
                snapshot.append_color(&rgba, &line);
                snapshot.pop();
            }
            // Each group's line, under its header and shown tabs (groups scroll: not under
            // the pinned tabs).
            // A browser's selection being dragged is drawn in the group it would join
            // (its unpinned tabs; those of a group it takes whole stay in theirs), and
            // doesn't cut the line of a group it left.
            let dragged: Vec<AnimatedContainerItem> = match self.drag_group.borrow().as_ref() {
                Some(_) => container.dragged_children(),
                None => Vec::new(),
            };
            let whole: Vec<TabGroup> = dragged.iter().filter_map(|i| self.info(i).header_of).collect();
            let drag_group = self.drag_group.borrow().clone().flatten();
            let group_of = |item: &AnimatedContainerItem| {
                let info = self.info(item);
                let loose = info.header_of.is_none() && !info.pinned && dragged.contains(item) && !info.group.as_ref().is_some_and(|g| whole.contains(g));
                if loose { drag_group.clone() } else { info.group }
            };
            snapshot.push_clip(&graphene::Rect::new(lo.max(-1e7) as f32, -1e7, (hi.min(1e7) - lo.max(-1e7)).max(0.0) as f32, 2e7));
            for k in 0..cx.len() {
                let Some(group) = self.info(cx.item(k)).header_of else { continue };
                let (Some(rgba), Some(header)) = (group.color(), cx.drawn(k).map(|p| p.rect)) else { continue };
                let mut lo = header.x;
                let mut hi = header.x + header.w;
                for j in k + 1..cx.len() {
                    let item = cx.item(j);
                    let info = self.info(item);
                    if group_of(item).as_ref() != Some(&group) || info.header_of.is_some() {
                        if dragged.contains(item) && info.header_of.is_none() {
                            continue;
                        }
                        break;
                    }
                    if let Some(r) = cx.drawn(j).map(|p| p.rect).filter(|r| r.w > 0.0) {
                        lo = lo.min(r.x);
                        hi = hi.max(r.x + r.w);
                    }
                }
                let thickness = 3.0_f32;
                let bounds = graphene::Rect::new(lo as f32, (header.y + header.h) as f32 - thickness, (hi - lo).max(0.0) as f32, thickness);
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, thickness / 2.0));
                snapshot.append_color(&rgba, &bounds);
                snapshot.pop();
            }
            snapshot.pop();
            // The attention marks under tabs, like `AdwTab`'s: a short line centred under
            // the tab, a share of its middle (its content, `set_tab_content`; without one,
            // the part between where an icon and a close button usually sit), growing from
            // the middle.
            let attention = self.attention.borrow();
            if attention.is_empty() {
                return;
            }
            let Some(color) = self.attention_color() else { return };
            for k in 0..cx.len() {
                let item = cx.item(k);
                let Some(value) = attention.iter().find(|(w, _)| w.upgrade().as_ref() == Some(item)).map(|(_, a)| a.value()).filter(|v| *v > 0.0) else {
                    continue;
                };
                let Some(p) = cx.drawn(k) else { continue };
                let r = p.rect;
                let info = self.info(item);
                let base = if info.pinned {
                    ATTENTION_PINNED_WIDTH
                } else {
                    let middle = content_width(item, info.content.as_ref(), r.w).unwrap_or((r.w - 2.0 * r.h).max(0.0));
                    (middle * ATTENTION_SHARE).clamp(ATTENTION_MIN_WIDTH, ATTENTION_MAX_WIDTH)
                };
                let w = base * value;
                let bar = graphene::Rect::new((r.x + (r.w - w) / 2.0) as f32, (r.y + r.h + 2.0) as f32, w as f32, 2.0);
                let scrolls = p.sticky.is_none();
                if scrolls {
                    snapshot.push_clip(&graphene::Rect::new(lo.max(-1e7) as f32, -1e7, (hi.min(1e7) - lo.max(-1e7)).max(0.0) as f32, 2e7));
                }
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bar, 1.0));
                snapshot.append_color(&color, &bar);
                snapshot.pop();
                if scrolls {
                    snapshot.pop();
                }
            }
        }
    }
}

/// A scroll by `delta` towards the strip's end (negative: towards its start) as a change
/// of the view's horizontal adjustment: right to left the end is on the left.
fn along_strip(container: &AnimatedContainer, delta: f64) -> f64 {
    if container.direction() == gtk::TextDirection::Rtl { -delta } else { delta }
}

/// The scrolling view around `container` and its horizontal adjustment.
fn horizontal_view(container: &AnimatedContainer) -> Option<(gtk::Widget, gtk::Adjustment)> {
    let mut ancestor = container.parent();
    while let Some(widget) = ancestor {
        if let Some(scrollable) = widget.dynamic_cast_ref::<gtk::Scrollable>() {
            return scrollable.hadjustment().map(|a| (widget.clone(), a));
        }
        ancestor = widget.parent();
    }
    None
}

glib::wrapper! {
    /// A row of tabs, like `AdwTabBar` or a browser's tab strip (see the module docs):
    /// set it as an [`AnimatedContainer`]'s layout, in a `GtkScrolledWindow` that scrolls
    /// sideways, with `selection-mode` browse (or multiple, for a browser's selection) and
    /// `reorderable` on.
    ///
    /// ```no_run
    /// # fn f(window: &gtk::ApplicationWindow) {
    /// use gtk::prelude::*;
    /// use gtk_smth::prelude::*;
    /// use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, TabStripLayout};
    ///
    /// let strip = AnimatedContainer::new();
    /// let tabs = TabStripLayout::new();
    /// strip.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
    /// strip.set_selection_mode(gtk::SelectionMode::Browse);
    /// strip.set_reorderable(true);
    /// for title in ["Inbox", "Drafts", "Notes"] {
    ///     strip.append(&gtk::Label::new(Some(title)), ChildLayout::default());
    /// }
    /// let scrolled = gtk::ScrolledWindow::builder()
    ///     .hscrollbar_policy(gtk::PolicyType::External)
    ///     .vscrollbar_policy(gtk::PolicyType::Never)
    ///     .child(&strip)
    ///     .build();
    /// // The layout scrolls to the selected tab smoothly; GTK shouldn't jump first.
    /// scrolled.child().and_downcast::<gtk::Viewport>().unwrap().set_scroll_to_focus(false);
    /// tabs.connect_close_request(|tabs, item| {
    ///     if let Some(strip) = tabs.container() { strip.remove(item) }
    /// });
    /// # }
    /// ```
    pub struct TabStripLayout(ObjectSubclass<imp::TabStripLayout>) @extends AnimatedLayoutManager;
}

impl Default for TabStripLayout {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl TabStripLayout {
    /// A tab strip with the default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// The item for a child (the app's widget or its item), with a critical if it isn't
    /// in this layout's container.
    fn item(&self, widget: &impl IsA<gtk::Widget>) -> Option<AnimatedContainerItem> {
        let found = self.container().and_then(|c| c.item_for(widget));
        if found.is_none() {
            glib::g_critical!("TabStripLayout", "Add the widget to the strip's container first");
        }
        found
    }

    /// Pin or unpin a tab: a pinned tab moves to the end of the pinned tabs at the start
    /// (unpinned, to the start of the others), keeps its natural width (show an icon only;
    /// the item gets the style class `pinned`) and leaves its group. Joined tabs
    /// ([`TabLink`]) are pinned and unpinned together, and stay joined. The moves go
    /// through the container's `reorder` signal, so a bound model follows.
    pub fn set_tab_pinned(&self, widget: &impl IsA<gtk::Widget>, pinned: bool) {
        let Some(item) = self.item(widget) else { return };
        let Some(container) = self.container() else { return };
        let imp = self.imp();
        if imp.info(&item).pinned == pinned {
            return;
        }
        let unit = imp.unit_of(&container, &item);
        let mut left_group = Vec::new();
        for tab in &unit {
            if pinned && imp.info(tab).group.is_some() {
                left_group.push(tab.clone());
            }
            imp.update_info(tab, |info| {
                info.pinned = pinned;
                if pinned {
                    info.group = None;
                }
            });
            if pinned {
                tab.add_css_class("pinned");
            } else {
                tab.remove_css_class("pinned");
            }
        }
        // To the end of the pinned tabs (or the start of the others): after the other
        // pinned tabs either way.
        let items = container.layout_children_items();
        let others: Vec<AnimatedContainerItem> = items.iter().filter(|i| !unit.contains(i)).cloned().collect();
        let at = others.iter().filter(|i| imp.info(i).pinned).count();
        let mut target = others[..at].to_vec();
        target.extend(unit.iter().cloned());
        target.extend_from_slice(&others[at..]);
        imp.move_items(&container, &target, &unit);
        self.layout_changed();
        for tab in &left_group {
            self.emit_by_name::<()>("tab-group-changed", &[tab]);
        }
    }

    /// Whether a tab is pinned.
    pub fn is_tab_pinned(&self, widget: &impl IsA<gtk::Widget>) -> bool {
        self.container().and_then(|c| c.item_for(widget)).is_some_and(|i| self.imp().info(&i).pinned)
    }

    /// The widget inside a tab that shows its middle (its icon and title, say: in a tab
    /// built as a box of icon, title and close button, a box around the icon and title).
    /// The attention mark under the tab takes 60 % of that middle's width (20–180 px),
    /// like `AdwTab`, which measures its icon and title: what they need (their natural
    /// width), but no more than the tab gives them. Without one (`None`), the strip
    /// estimates the middle as the tab's width less twice its height.
    pub fn set_tab_content(&self, widget: &impl IsA<gtk::Widget>, content: Option<&impl IsA<gtk::Widget>>) {
        let Some(item) = self.item(widget) else { return };
        self.imp().update_info(&item, |info| info.content = content.map(|c| c.upcast_ref::<gtk::Widget>().downgrade()));
        if let Some(container) = self.container() {
            container.queue_draw();
        }
    }

    /// The widget that shows a tab's middle (see [`set_tab_content`](Self::set_tab_content)).
    pub fn tab_content(&self, widget: &impl IsA<gtk::Widget>) -> Option<gtk::Widget> {
        let item = self.container().and_then(|c| c.item_for(widget))?;
        self.imp().info(&item).content.and_then(|w| w.upgrade())
    }

    /// Put a tab in a group (`None`: in none). It moves after the group's last tab (or its
    /// header), through `reorder`; in a collapsed group it is hidden. Joined tabs
    /// ([`TabLink`]) go into the group together.
    pub fn set_tab_group(&self, widget: &impl IsA<gtk::Widget>, group: Option<&TabGroup>) {
        let Some(item) = self.item(widget) else { return };
        let Some(container) = self.container() else { return };
        let imp = self.imp();
        if imp.info(&item).group.as_ref() == group {
            return;
        }
        if let Some(group) = group {
            imp.watch_group(group);
            if imp.info(&item).pinned {
                self.set_tab_pinned(&item, false);
            }
        }
        let unit = imp.unit_of(&container, &item);
        let changed: Vec<AnimatedContainerItem> = unit.iter().filter(|t| imp.info(t).group.as_ref() != group).cloned().collect();
        for tab in &unit {
            imp.update_info(tab, |info| info.group = group.cloned());
        }
        imp.sync_groups();
        if let Some(group) = group {
            let items = container.layout_children_items();
            let others: Vec<AnimatedContainerItem> = items.iter().filter(|i| !unit.contains(i)).cloned().collect();
            let anchor = others.iter().rposition(|i| imp.info(i).group.as_ref() == Some(group) || imp.info(i).header_of.as_ref() == Some(group));
            if let Some(anchor) = anchor {
                let mut target = others[..=anchor].to_vec();
                target.extend(unit.iter().cloned());
                target.extend_from_slice(&others[anchor + 1..]);
                imp.move_items(&container, &target, &unit);
            }
        }
        self.layout_changed();
        for tab in &changed {
            self.emit_by_name::<()>("tab-group-changed", &[tab]);
        }
    }

    /// Join a tab to a unit of joined tabs (`None`: take it out of its unit). It moves
    /// right after the unit's other tabs, through `reorder`, and takes their section
    /// (pinned or not) and group; unjoined from the middle of its unit, it goes after
    /// the unit. A unit left with one tab comes apart. Emits `tab-link-changed` for every
    /// tab whose unit changed. To join several tabs at once use
    /// [`link_tabs`](Self::link_tabs).
    pub fn set_tab_link(&self, widget: &impl IsA<gtk::Widget>, link: Option<&TabLink>) {
        let Some(item) = self.item(widget) else { return };
        let Some(container) = self.container() else { return };
        let imp = self.imp();
        if imp.info(&item).header_of.is_some() {
            glib::g_critical!("TabStripLayout", "A group header can't be joined to tabs");
            return;
        }
        let old = imp.info(&item).link;
        if old.as_ref() == link {
            return;
        }
        let mut changed = vec![item.clone()];
        let mut group_changed = false;
        let items = container.layout_children_items();
        match link {
            Some(link) => {
                let members: Vec<AnimatedContainerItem> = items.iter().filter(|i| *i != &item && imp.info(i).link.as_ref() == Some(link)).cloned().collect();
                if let Some(first) = members.first() {
                    let (pinned, group) = (imp.info(first).pinned, imp.info(first).group);
                    if imp.info(&item).pinned != pinned {
                        imp.update_info(&item, |info| info.pinned = pinned);
                        if pinned {
                            item.add_css_class("pinned");
                        } else {
                            item.remove_css_class("pinned");
                        }
                    }
                    if let Some(g) = &group {
                        imp.watch_group(g);
                    }
                    if imp.info(&item).group != group {
                        group_changed = true;
                    }
                    imp.update_info(&item, |info| info.group = group);
                }
                imp.update_info(&item, |info| info.link = Some(link.clone()));
                imp.watch_link(link);
                if let Some(last) = members.last() {
                    let mut target: Vec<AnimatedContainerItem> = items.iter().filter(|i| *i != &item).cloned().collect();
                    let at = target.iter().position(|i| i == last).map_or(target.len(), |p| p + 1);
                    target.insert(at, item.clone());
                    imp.move_items(&container, &target, std::slice::from_ref(&item));
                }
            }
            None => {
                imp.update_info(&item, |info| info.link = None);
                let rest: Vec<usize> = (0..items.len()).filter(|&n| items[n] != item && old.is_some() && imp.info(&items[n]).link == old).collect();
                let at = items.iter().position(|i| i == &item).unwrap_or(0);
                if let (Some(&first), Some(&last)) = (rest.first(), rest.last())
                    && first < at
                    && at < last
                {
                    let mut target: Vec<AnimatedContainerItem> = items.iter().filter(|i| *i != &item).cloned().collect();
                    let after = target.iter().position(|i| i == &items[last]).map_or(target.len(), |p| p + 1);
                    target.insert(after, item.clone());
                    imp.move_items(&container, &target, std::slice::from_ref(&item));
                }
            }
        }
        // The unit it left, with one tab: apart.
        if let Some(old) = old {
            let left: Vec<AnimatedContainerItem> = container.layout_children_items().into_iter().filter(|i| imp.info(i).link.as_ref() == Some(&old)).collect();
            if left.len() == 1 {
                imp.update_info(&left[0], |info| info.link = None);
                changed.push(left[0].clone());
            }
        }
        imp.link_order.replace(container.layout_children_items().iter().map(|i| i.downgrade()).collect());
        imp.sync_groups();
        imp.update_classes(&container);
        self.layout_changed();
        container.queue_draw();
        for tab in &changed {
            self.emit_by_name::<()>("tab-link-changed", &[tab]);
        }
        if group_changed {
            self.emit_by_name::<()>("tab-group-changed", &[&item]);
        }
    }

    /// A tab's unit of joined tabs.
    pub fn tab_link(&self, widget: &impl IsA<gtk::Widget>) -> Option<TabLink> {
        self.container().and_then(|c| c.item_for(widget)).and_then(|i| self.imp().info(&i).link)
    }

    /// The tabs of a unit, in order.
    pub fn linked_tabs(&self, link: &TabLink) -> Vec<AnimatedContainerItem> {
        let Some(container) = self.container() else { return Vec::new() };
        container.layout_children_items().into_iter().filter(|i| self.imp().info(i).link.as_ref() == Some(link)).collect()
    }

    /// Join tabs into a new unit ([`TabLink`]), as "join selected tabs" does: they gather
    /// beside the first of them (in the strip's order), keep their order, and take its
    /// section (pinned or not) and group; each leaves the unit it was in. Group headers
    /// and widgets not in the strip are left out. `None` (and nothing changes) for fewer
    /// than two tabs.
    ///
    /// ```no_run
    /// # use gtk_smth::TabStripLayout;
    /// # fn f(tabs: &TabStripLayout) {
    /// // Join the selected tabs (an app keeps its own limit, say four).
    /// let selected = tabs.selected_tabs();
    /// if (2..=4).contains(&selected.len()) {
    ///     tabs.link_tabs(&selected);
    /// }
    /// # }
    /// ```
    pub fn link_tabs(&self, widgets: &[impl IsA<gtk::Widget>]) -> Option<TabLink> {
        let container = self.container()?;
        let imp = self.imp();
        let items = container.layout_children_items();
        let wanted: Vec<AnimatedContainerItem> = widgets.iter().filter_map(|w| container.item_for(w)).filter(|i| imp.info(i).header_of.is_none()).collect();
        let tabs: Vec<AnimatedContainerItem> = items.iter().filter(|i| wanted.contains(i)).cloned().collect();
        if tabs.len() < 2 {
            return None;
        }
        let link = TabLink::new();
        let first = tabs[0].clone();
        let (pinned, group) = (imp.info(&first).pinned, imp.info(&first).group);
        let mut changed: Vec<AnimatedContainerItem> = tabs.clone();
        let old_links: Vec<TabLink> = tabs.iter().filter_map(|t| imp.info(t).link).collect();
        let regrouped: Vec<AnimatedContainerItem> = tabs.iter().filter(|t| imp.info(t).group != group).cloned().collect();
        for tab in &tabs {
            imp.update_info(tab, |info| {
                info.link = Some(link.clone());
                info.pinned = pinned;
                info.group = group.clone();
            });
            if pinned {
                tab.add_css_class("pinned");
            } else {
                tab.remove_css_class("pinned");
            }
        }
        imp.watch_link(&link);
        imp.move_items(&container, &crate::runs::gathered(&items, &tabs, &first), &tabs);
        // Units the tabs left, with one tab: apart.
        let now = container.layout_children_items();
        for old in old_links {
            let left: Vec<&AnimatedContainerItem> = now.iter().filter(|i| imp.info(i).link.as_ref() == Some(&old)).collect();
            if left.len() == 1 {
                imp.update_info(left[0], |info| info.link = None);
                changed.push(left[0].clone());
            }
        }
        imp.link_order.replace(now.iter().map(|i| i.downgrade()).collect());
        imp.sync_groups();
        imp.update_classes(&container);
        self.layout_changed();
        container.queue_draw();
        for tab in &changed {
            self.emit_by_name::<()>("tab-link-changed", &[tab]);
        }
        for tab in &regrouped {
            self.emit_by_name::<()>("tab-group-changed", &[tab]);
        }
        Some(link)
    }

    /// Take every tab out of a unit: they stay where they are, as tabs of their own.
    pub fn unlink_tabs(&self, link: &TabLink) {
        let Some(container) = self.container() else { return };
        let imp = self.imp();
        let tabs = self.linked_tabs(link);
        for tab in &tabs {
            imp.update_info(tab, |info| info.link = None);
        }
        imp.sync_groups();
        imp.update_classes(&container);
        self.layout_changed();
        container.queue_draw();
        for tab in &tabs {
            self.emit_by_name::<()>("tab-link-changed", &[tab]);
        }
    }

    /// Make a tab the active one: selected (with multiple selection, selected alone, as a
    /// browser does when it switches to a tab).
    pub fn set_active_tab(&self, widget: &impl IsA<gtk::Widget>) {
        let (Some(item), Some(container)) = (self.item(widget), self.container()) else { return };
        if self.imp().selectable_tab(&item) {
            self.imp().activate(&container, &item);
        }
    }

    /// The selected tabs, in order (group headers are never selected): with multiple
    /// selection, for the app's "close", "join" or "move to a new window" on all of them.
    pub fn selected_tabs(&self) -> Vec<AnimatedContainerItem> {
        self.container().map(|c| self.imp().selected_tabs(&c)).unwrap_or_default()
    }

    /// A tab's group.
    pub fn tab_group(&self, widget: &impl IsA<gtk::Widget>) -> Option<TabGroup> {
        self.container().and_then(|c| c.item_for(widget)).and_then(|i| self.imp().info(&i).group)
    }

    /// Make a child the header of `group` (`None`: a tab again): it keeps its natural
    /// width, isn't selectable (it is focused and activated: collapse the group from
    /// `child-activated`), is a button for screen readers with an `expanded` state, gets
    /// the style class `tab-group-header`, and the group's line starts under it. Put it
    /// before the group's tabs.
    pub fn set_group_header(&self, widget: &impl IsA<gtk::Widget>, group: Option<&TabGroup>) {
        let Some(item) = self.item(widget) else { return };
        let imp = self.imp();
        if let Some(group) = group {
            imp.watch_group(group);
        }
        imp.update_info(&item, |info| info.header_of = group.cloned());
        imp.sync_groups();
        item.set_selectable(group.is_none());
        match group {
            Some(group) => {
                item.add_css_class("tab-group-header");
                self.features_changed();
                item.update_state(&[gtk::accessible::State::Expanded(Some(!group.collapsed()))]);
            }
            None => {
                item.remove_css_class("tab-group-header");
                self.features_changed();
            }
        }
    }

    /// The group a child is the header of.
    pub fn group_header_of(&self, widget: &impl IsA<gtk::Widget>) -> Option<TabGroup> {
        self.container().and_then(|c| c.item_for(widget)).and_then(|i| self.imp().info(&i).header_of)
    }

    /// A tab dragged in from another strip (a drag and drop hovering over this one; call
    /// it from a `GtkDropTarget`'s `enter`): `widget` joins as an invisible tab where a tab
    /// drawn at the pointer `(x, y)` (container coordinates, held at `hotspot` from its top
    /// left corner) would go, its place opens and the others glide apart, then it follows
    /// [`AnimatedContainer::drop_motion`] like a dragged tab, as in `AdwTabBar`. When the
    /// strip scrolls, the view also scrolls by half the new tab, so the room opens around
    /// the pointer. End it with [`finish_drop`](Self::finish_drop) or
    /// [`cancel_drop`](Self::cancel_drop). See [`AnimatedContainer::begin_drop`].
    pub fn begin_drop(&self, widget: &impl IsA<gtk::Widget>, x: f64, y: f64, hotspot: (f64, f64)) -> Option<AnimatedContainerItem> {
        let container = self.container()?;
        let item = container.begin_drop(widget, x, y, hotspot)?;
        if let Some((_, adjustment)) = horizontal_view(&container)
            && adjustment.upper() > adjustment.page_size()
        {
            let half = (item.measure(gtk::Orientation::Horizontal, -1).1 / 2) as f64;
            self.imp().drop_scroll.set(half);
            container.animate_scroll_by(&adjustment, along_strip(&container, half));
        }
        Some(item)
    }

    /// [`begin_drop`](Self::begin_drop) for several tabs dragged in together (joined tabs,
    /// or selected tabs dragged out of another strip, see
    /// [`AnimatedContainer::drag_out_children`]): `widgets` open side by side, in order,
    /// held at `hotspot` on `widgets[lead]`, and move as one. End it with
    /// [`finish_drop_many`](Self::finish_drop_many) (or
    /// [`finish_drop_many_with`](Self::finish_drop_many_with)) or
    /// [`cancel_drop`](Self::cancel_drop); join them again with
    /// [`link_tabs`](Self::link_tabs) if they were joined.
    pub fn begin_drop_many(&self, widgets: &[gtk::Widget], lead: usize, x: f64, y: f64, hotspot: (f64, f64)) -> Vec<AnimatedContainerItem> {
        let Some(container) = self.container() else { return Vec::new() };
        let items = container.begin_drop_many(widgets, lead, x, y, hotspot);
        if !items.is_empty()
            && let Some((_, adjustment)) = horizontal_view(&container)
            && adjustment.upper() > adjustment.page_size()
        {
            let half = (items.iter().map(|i| i.measure(gtk::Orientation::Horizontal, -1).1).sum::<i32>() / 2) as f64;
            self.imp().drop_scroll.set(half);
            container.animate_scroll_by(&adjustment, along_strip(&container, half));
        }
        items
    }

    /// The tabs dragged in were dropped here: they show and settle into their places.
    pub fn finish_drop_many(&self) -> Vec<AnimatedContainerItem> {
        self.imp().drop_scroll.set(0.0);
        self.container().map(|c| c.finish_drop_many()).unwrap_or_default()
    }

    /// The tabs dragged in were dropped here and the app adds them itself (to its model,
    /// all at the position `insert` gets; see
    /// [`AnimatedContainer::finish_drop_many_with`]); they take over the places the drop
    /// made, in order.
    pub fn finish_drop_many_with<F: FnOnce(u32)>(&self, insert: F) -> Vec<AnimatedContainerItem> {
        let Some(container) = self.container() else { return Vec::new() };
        if container.drop_child().is_none() {
            return Vec::new();
        }
        let items = container.finish_drop_many_with(insert);
        if items.is_empty() {
            self.scroll_back_from_drop(&container);
        } else {
            self.imp().drop_scroll.set(0.0);
            self.imp().dropped.borrow_mut().extend(items.iter().map(|i| i.downgrade()));
        }
        items
    }

    /// The tab dragged in was dropped here: it shows and settles into its place.
    pub fn finish_drop(&self) -> Option<AnimatedContainerItem> {
        self.imp().drop_scroll.set(0.0);
        self.container()?.finish_drop()
    }

    /// The tab dragged in was dropped here and the app adds it itself, to the model the
    /// container is bound to or through a relm4 factory: `insert` gets the position (see
    /// [`AnimatedContainer::finish_drop_with`]). The new tab takes over the placeholder's
    /// place and motion, so it settles from where the pointer let it go. If `insert` adds
    /// nothing, the place closes as in [`cancel_drop`](Self::cancel_drop).
    pub fn finish_drop_with<F: FnOnce(u32)>(&self, insert: F) -> Option<AnimatedContainerItem> {
        let container = self.container()?;
        container.drop_child()?;
        let item = container.finish_drop_with(insert);
        match &item {
            Some(item) => {
                self.imp().drop_scroll.set(0.0);
                self.imp().dropped.borrow_mut().push(item.downgrade());
            }
            None => self.scroll_back_from_drop(&container),
        }
        item
    }

    /// The tab dragged in left: its place closes, and the view scrolls back.
    pub fn cancel_drop(&self) {
        let Some(container) = self.container() else { return };
        container.cancel_drop();
        self.scroll_back_from_drop(&container);
    }

    fn scroll_back_from_drop(&self, container: &AnimatedContainer) {
        let half = self.imp().drop_scroll.replace(0.0);
        if half != 0.0 {
            // Once the strip is shorter again.
            let weak = container.downgrade();
            glib::idle_add_local_once(move || {
                if let Some(c) = weak.upgrade()
                    && let Some((_, adjustment)) = horizontal_view(&c)
                {
                    c.animate_scroll_by(&adjustment, along_strip(&c, -half));
                }
            });
        }
    }

    /// Turn on the window-wide shortcuts in `shortcuts`, keeping the others as they are
    /// (`adw_tab_view_add_shortcuts`).
    pub fn add_shortcuts(&self, shortcuts: TabStripShortcuts) {
        self.set_enabled_shortcuts((self.enabled_shortcuts() | shortcuts) & TabStripShortcuts::ALL_SHORTCUTS);
    }

    /// Turn off the window-wide shortcuts in `shortcuts`, keeping the others as they are
    /// (`adw_tab_view_remove_shortcuts`): their keys go on to the focused widget and the
    /// rest of the window.
    pub fn remove_shortcuts(&self, shortcuts: TabStripShortcuts) {
        self.set_enabled_shortcuts(self.enabled_shortcuts() - shortcuts);
    }

    /// Select the next tab (wrapping), as Ctrl+Page Down does. False with fewer than two.
    pub fn select_next(&self) -> bool {
        self.container().is_some_and(|c| self.imp().shortcut(&c, imp::Action::Next) == glib::Propagation::Stop)
    }

    /// Select the previous tab (wrapping), as Ctrl+Page Up does.
    pub fn select_previous(&self) -> bool {
        self.container().is_some_and(|c| self.imp().shortcut(&c, imp::Action::Previous) == glib::Propagation::Stop)
    }

    /// `close-request`: a middle click on a tab; the handler closes it (removes it from
    /// the container) or not.
    pub fn connect_close_request<F: Fn(&Self, &AnimatedContainerItem) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "close-request",
            false,
            glib::closure_local!(move |layout: &Self, item: &AnimatedContainerItem| f(layout, item)),
        )
    }

    /// `tab-link-changed`: a tab joined a unit ([`TabLink`]) or left it: unjoined, or
    /// the last one left when the others closed or were unjoined.
    pub fn connect_tab_link_changed<F: Fn(&Self, &AnimatedContainerItem) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "tab-link-changed",
            false,
            glib::closure_local!(move |layout: &Self, item: &AnimatedContainerItem| f(layout, item)),
        )
    }

    /// `tab-group-changed`: a tab joined a group or left it ([`tab_group`](Self::tab_group)
    /// says which): through [`set_tab_group`](Self::set_tab_group), pinned (a pinned tab
    /// leaves its group), joined to tabs of another group, or dragged in or out of one
    /// (see the module docs). Emitted after the move it comes with was asked for. The
    /// strip doesn't name a tab's group for screen readers: the app can, e.g. in the
    /// tab's description ("Part of group Work", as Chrome's tab names end).
    pub fn connect_tab_group_changed<F: Fn(&Self, &AnimatedContainerItem) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "tab-group-changed",
            false,
            glib::closure_local!(move |layout: &Self, item: &AnimatedContainerItem| f(layout, item)),
        )
    }

    /// For tests and tours: check the units of joined tabs now (normally before the
    /// next layout pass after a change).
    #[doc(hidden)]
    pub fn check_links(&self) {
        if let Some(container) = self.container() {
            container.settle_order_now();
        }
    }

    /// For tests: whether the pointer counts as over the strip (it holds widths after a
    /// close).
    #[doc(hidden)]
    pub fn set_pointer_inside(&self, inside: bool) {
        self.imp().pointer_inside.set(inside);
        if !inside {
            self.imp().unfreeze(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(min: f64, nat: f64) -> Sizing {
        Sizing { kind: Kind::Tab, min, nat, held: None }
    }

    const P: WidthParams = WidthParams { spacing: 6.0, min_tab: 100.0, max_tab: 200.0, expand: false, homogeneous: true };

    #[test]
    fn tabs_share_the_width_up_to_the_maximum() {
        // Plenty of room: capped at the maximum.
        assert_eq!(widths(&[tab(20.0, 80.0); 3], 1000.0, &P), vec![200.0; 3]);
        // Expanding: they fill it (the spare pixels to the first).
        let w = widths(&[tab(20.0, 80.0); 3], 1001.0, &WidthParams { expand: true, ..P });
        assert_eq!(w, vec![330.0, 330.0, 329.0]);
        assert_eq!(w.iter().sum::<f64>() + 12.0, 1001.0);
        // Too many: each at the minimum (the strip then scrolls).
        assert_eq!(widths(&[tab(20.0, 80.0); 10], 500.0, &P), vec![100.0; 10]);
        // A child's own minimum wins over the layout's.
        assert_eq!(widths(&[tab(150.0, 160.0); 3], 300.0, &P), vec![150.0; 3]);
    }

    #[test]
    fn pinned_and_headers_keep_their_natural_width() {
        let pinned = Sizing { kind: Kind::Pinned, min: 20.0, nat: 34.0, held: None };
        let header = Sizing { kind: Kind::Header, min: 30.0, nat: 64.5, held: None };
        let w = widths(&[pinned, header, tab(20.0, 80.0), tab(20.0, 80.0)], 400.0, &WidthParams { expand: true, ..P });
        assert_eq!(&w[..2], &[34.0, 65.0]);
        // 400 - 34 - 65 - 3 gaps of 6 = 283, shared by two.
        assert_eq!(&w[2..], &[142.0, 141.0]);
    }

    #[test]
    fn natural_widths_shrink_alike() {
        let p = WidthParams { homogeneous: false, ..P };
        let tabs = [tab(20.0, 120.0), tab(20.0, 180.0), tab(20.0, 300.0)];
        // Room for all: natural widths, the long one capped.
        assert_eq!(widths(&tabs, 1000.0, &p), vec![120.0, 180.0, 200.0]);
        // Not enough: each gives up the same share of what it has over the minimum
        // (100): 0, 80 and 100 over; 400 for three tabs leaves 100 over the minimums of
        // 300, out of 200 over in total.
        let w = widths(&tabs, 412.0, &p);
        assert_eq!(w, vec![110.0, 140.0, 150.0]);
    }

    #[test]
    fn held_widths_stay() {
        let mut held = tab(20.0, 80.0);
        held.held = Some(170.0);
        let w = widths(&[held, tab(20.0, 80.0)], 1000.0, &WidthParams { expand: true, ..P });
        assert_eq!(w[0], 170.0);
        assert_eq!(w[1], 1000.0 - 170.0 - 6.0);
    }

    fn units(spans: &[(usize, usize)]) -> Vec<Unit> {
        spans.iter().map(|&(first, last)| Unit { first, last }).collect()
    }

    #[test]
    fn a_dragged_tab_takes_a_place_once_it_covers_the_middle() {
        // Tabs 100 wide, 6 apart: 0 at 0, 1 at 106, 2 at 212, 3 at 318; tab 1 dragged.
        let u = units(&[(0, 0), (2, 2), (3, 3)]);
        let centres = vec![Some(50.0), Some(262.0), Some(368.0)];
        let at = |x: f64| drag_target(&u, &centres, (1, 1), Rect::new(x, 0.0, 100.0, 30.0), 6.0);
        assert_eq!(at(106.0), None, "in its own place");
        assert_eq!(at(150.0), None, "not yet over tab 2's middle (262 > 256)");
        assert_eq!(at(160.0), Some(2), "covers it: takes its place");
        assert_eq!(at(270.0), Some(3), "past tab 2 in one step: tab 3's place");
        assert_eq!(at(-50.0), Some(0), "covers tab 0's middle on the left");
    }

    #[test]
    fn a_pointer_held_still_does_not_swap_back() {
        // A group header 10 wide, 6 from the tabs, held still at 376 over tab 0 (243 wide).
        // Before tab 0 (at 266, middle 387.5): covered, it goes after; then tab 0 is at
        // 250 (middle 371.5), left of the box: it stays.
        let drawn = Rect::new(376.0, 0.0, 10.0, 30.0);
        assert_eq!(drag_target(&units(&[(2, 2)]), &[Some(387.5)], (1, 1), drawn, 6.0), Some(2));
        assert_eq!(drag_target(&units(&[(1, 1)]), &[Some(371.5)], (2, 2), drawn, 6.0), None);
    }

    #[test]
    fn a_group_is_passed_as_a_whole() {
        // Tab 0 dragged right past a group (header 1, tabs 2 and 3; tab 3 hidden).
        let u = units(&[(1, 3), (4, 4)]);
        let centres = vec![Some(200.0), Some(400.0)];
        assert_eq!(drag_target(&u, &centres, (0, 0), Rect::new(120.0, 0.0, 100.0, 30.0), 6.0), Some(3), "after the group's last tab");
        // Dragged left back past it: before its header.
        let u = units(&[(0, 2)]);
        assert_eq!(drag_target(&u, &[Some(150.0)], (3, 3), Rect::new(60.0, 0.0, 100.0, 30.0), 6.0), Some(0));
    }

    #[test]
    fn a_run_takes_a_place_as_a_whole() {
        // Tabs 100 wide, 6 apart; tabs 1 and 2 dragged together (their box 206 wide from
        // 106), tab 0 at 0 and tab 3 at 318.
        let u = units(&[(0, 0), (3, 3)]);
        let centres = vec![Some(50.0), Some(368.0)];
        let at = |x: f64| drag_target(&u, &centres, (1, 2), Rect::new(x, 0.0, 206.0, 30.0), 6.0);
        assert_eq!(at(106.0), None, "in its place");
        assert_eq!(at(150.0), None, "not yet over tab 3's middle (368 > 362)");
        assert_eq!(at(160.0), Some(3), "covers tab 3: the run's last tab takes its place");
        assert_eq!(at(-60.0), Some(0), "back over tab 0: the run's first tab takes its place");
        // Joined tabs passed as one unit: a tab dragged over units 1-2 lands after both.
        let u = units(&[(1, 2), (3, 3)]);
        let centres = vec![Some(209.0), Some(368.0)];
        assert_eq!(drag_target(&u, &centres, (0, 0), Rect::new(120.0, 0.0, 100.0, 30.0), 6.0), Some(2));
        assert_eq!(drag_target(&u, &centres, (0, 0), Rect::new(60.0, 0.0, 100.0, 30.0), 6.0), None, "short of the unit's middle");
    }

    #[test]
    fn joined_tabs_take_less_room() {
        // Three tabs, two joined (1 px apart instead of 6): 5 px more to share.
        let w = widths_gapped(&[tab(20.0, 80.0); 3], 400.0, &WidthParams { expand: true, ..P }, 7.0);
        assert_eq!(w.iter().sum::<f64>() + 7.0, 400.0);
        assert_eq!(w, vec![131.0, 131.0, 131.0]);
    }

    /// Tabs for `selection_landing`: a name, pinned (upper case `P`), a header of a group
    /// (`H` and the group's letter), or a tab in a group (the group's letter after a
    /// dot).
    fn land(items: &[&'static str], run: &[&'static str], into: Option<char>) -> Vec<&'static str> {
        let pinned = |k: &&str| k.starts_with('P');
        let header_of = |k: &&str| k.strip_prefix('H').and_then(|g| g.chars().next());
        let group = |k: &&str| k.split_once('.').and_then(|(_, g)| g.chars().next());
        selection_landing(items, run, pinned, header_of, group, into.as_ref())
    }

    #[test]
    fn a_selection_lands_as_chrome_moves_selected_tabs() {
        // `MoveSelectedTabsTo`'s own examples: [A b c D E f], A b c pinned, A D E
        // selected, to index 2 and 3 (the index among the tabs not selected).
        assert_eq!(land(&["Pb", "Pc", "PA", "D", "E", "f"], &["PA", "D", "E"], None), ["Pb", "Pc", "PA", "D", "E", "f"]);
        assert_eq!(land(&["Pb", "Pc", "f", "PA", "D", "E"], &["PA", "D", "E"], None), ["Pb", "Pc", "PA", "f", "D", "E"]);
        // Among the pinned tabs: the pinned ones stay there, the others go to the start
        // of the rest.
        assert_eq!(land(&["Pb", "PA", "D", "E", "Pc", "f"], &["PA", "D", "E"], None), ["Pb", "PA", "Pc", "D", "E", "f"]);
        // All pinned, past the pinned tabs: at their end.
        assert_eq!(land(&["Pb", "f", "PA", "PC", "g"], &["PA", "PC"], None), ["Pb", "PA", "PC", "f", "g"]);
    }

    #[test]
    fn a_selection_lands_by_the_group_it_joins() {
        let strip = ["a", "Hx", "b.x", "c.x", "d"];
        // Right after a header: into the group, after it; out of it, before it.
        assert_eq!(land(&["a", "Hx", "S", "T", "b.x", "c.x", "d"], &["S", "T"], Some('x')), ["a", "Hx", "S", "T", "b.x", "c.x", "d"]);
        assert_eq!(land(&["a", "Hx", "S", "T", "b.x", "c.x", "d"], &["S", "T"], None), ["a", "S", "T", "Hx", "b.x", "c.x", "d"]);
        // Just before a header, joining it: after the header.
        assert_eq!(land(&["a", "S", "Hx", "b.x", "c.x", "d"], &["S"], Some('x')), ["a", "Hx", "S", "b.x", "c.x", "d"]);
        // Inside a group, joining none (whole groups go with it): out, to the nearer side.
        assert_eq!(land(&["a", "Hx", "b.x", "S", "c.x", "e.x", "f.x", "d"], &["S"], None), ["a", "S", "Hx", "b.x", "c.x", "e.x", "f.x", "d"]);
        assert_eq!(land(&["a", "Hx", "b.x", "c.x", "S", "e.x", "d"], &["S"], None), ["a", "Hx", "b.x", "c.x", "e.x", "S", "d"]);
        // A group's own tabs moved whole, with their header.
        assert_eq!(land(&["Pp", "a", "Hy", "e.y", "Hx", "b.x", "c.x", "d"], &["Hy", "e.y"], None), ["Pp", "a", "Hy", "e.y", "Hx", "b.x", "c.x", "d"]);
        assert_eq!(land(&strip, &[], None), strip);
    }

    #[test]
    fn a_selection_leans_into_a_group_as_in_chrome() {
        let g = |c: char| Some((Some(c), false));
        let none: Neighbour<char> = Some((None, false));
        // The same group on both sides: that group.
        assert_eq!(lean_group(g('x'), 100.0, g('x'), None, 0.0, 25.0, 0.0, false), Some('x'));
        // A group on the left only: in it while leaning left of its edge by a buffer.
        assert_eq!(lean_group(g('x'), 100.0, none, None, 70.0, 25.0, 0.0, false), Some('x'));
        assert_eq!(lean_group(g('x'), 100.0, none, None, 90.0, 25.0, 0.0, false), None);
        // ... and longer when it is in that group already (sticky).
        assert_eq!(lean_group(g('x'), 100.0, none, Some(&'x'), 90.0, 25.0, 0.0, false), Some('x'));
        // A group on the right: past the edge by a buffer.
        assert_eq!(lean_group(none, 100.0, g('y'), None, 130.0, 25.0, 0.0, false), Some('y'));
        assert_eq!(lean_group(none, 100.0, g('y'), None, 110.0, 25.0, 0.0, false), None);
        // Collapsed groups are never joined; at the strip's end it leaves the left one.
        assert_eq!(lean_group(Some((Some('x'), true)), 100.0, none, None, 10.0, 25.0, 0.0, false), None);
        assert_eq!(lean_group(none, 100.0, Some((Some('y'), true)), None, 300.0, 25.0, 0.0, false), None);
        assert_eq!(lean_group(g('x'), 100.0, None, None, 10.0, 25.0, 0.0, true), None);
        // In the group on the right, it stays in it back to the edge (sticky), unless the
        // edge is where it can be drawn first (the strip's start, or the end of the pinned
        // tabs): it could never get past it, so there it leaves.
        assert_eq!(lean_group(none, 100.0, g('y'), Some(&'y'), 105.0, 25.0, 0.0, false), Some('y'));
        assert_eq!(lean_group(none, 100.0, g('y'), Some(&'y'), 105.0, 25.0, 100.0, false), None);
    }
}
