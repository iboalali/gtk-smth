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
//!   others. A drag or a keyboard move stays inside its section. They stay in view while
//!   the others scroll (sticky placement, covering the tabs that scroll under them).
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
//!   its tabs (they narrow away, leave keyboard navigation and the accessibility tree); a
//!   tab in a group is dragged within it, a tab outside one passes a group as a whole.
//! - **Drag to reorder** (the container's `reorderable`): the tab stays on the row, inside
//!   the visible part of the strip, and takes another's place once it covers that one's
//!   middle; with the container's `can-drag-out` a drag well off the strip (four times
//!   the drag threshold; never a pinned tab) ends in the container's `drag-out` signal, for the app to start a drag and drop or open a window. As in
//!   `AdwTabBox`, the strip then scrolls back by half the tab and holds the widths, as for
//!   a close under the pointer, when the app takes the tab away; put back (the drag was
//!   cancelled), it opens again and is scrolled into view, or, put back with a
//!   `DragReturn` departure, flies back from where the pointer let it go.
//! - **Keyboard**, as in `AdwTabView` / `AdwTabBar`: arrows, Home/End and Page Up/Down in
//!   the strip move between tabs (and select, in browse mode), Shift+arrows and
//!   Shift+Home/End move the focused tab; window-wide (`enabled-shortcuts`): Ctrl+Page
//!   Up/Down and Ctrl+(Shift+)Tab select the previous or next tab (wrapping), Ctrl+Home/End
//!   the first or last, Alt+1…9 and Alt+0 the first ten, Ctrl+Shift+Page Up/Down and
//!   Ctrl+Shift+Home/End move the selected tab. As with `AdwTabView`, these are caught
//!   before the focused widget sees them (with two tabs or more), Ctrl+Home/End in a
//!   text entry included. Each has a flag in [`TabStripShortcuts`], as in
//!   `AdwTabViewShortcuts`: [`remove_shortcuts`](TabStripLayout::remove_shortcuts) (or the
//!   `enabled-shortcuts` property) turns single ones off and lets their keys through, e.g.
//!   Ctrl+Home/End to an editor's text; `shortcuts` turns them all off or on.
//! - **Selection** is the container's (use `browse` mode): a click selects, closing the
//!   selected tab selects the one that takes its place (or the one before), a collapsed
//!   group gives the selection to the next shown tab, and the selected tab is scrolled
//!   into view (smoothly). A click on a tab only partly in view scrolls it into view
//!   first. A middle click asks to close (`close-request`); a vertical mouse wheel scrolls
//!   sideways.
//! - **Accessibility:** the container is a `tab-list`, tabs are `tab`s (with `selected`),
//!   group headers are buttons with an `expanded` state. Positions in the set count tabs
//!   only ("tab 3 of 12" with a header among them).
//!
//! Separators between tabs are drawn by the layout (hidden next to the selected, hovered or
//! dragged tab), as is the group line.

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
pub(crate) fn widths(children: &[Sizing], width: f64, p: &WidthParams) -> Vec<f64> {
    let n = children.len();
    if n == 0 {
        return Vec::new();
    }
    let gaps = p.spacing * (n as f64 - 1.0);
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

/// Where a dragged child goes: the farthest unit on either side whose middle the dragged
/// box (`drawn`, widened by the spacing) covers. `centres[u]` is unit `u`'s middle along
/// the row, `None` when it isn't shown. `moving` is the dragged child's index; units are
/// in child order and don't contain it.
pub(crate) fn drag_target(units: &[Unit], centres: &[Option<f64>], moving: usize, drawn: Rect, spacing: f64) -> Option<usize> {
    let (lo, hi) = (drawn.x - spacing, drawn.x + drawn.w + spacing);
    let covered = |u: usize| centres[u].is_some_and(|c| c > lo && c < hi);
    let after = (0..units.len()).filter(|&u| units[u].first > moving && covered(u)).max_by_key(|&u| units[u].first);
    let before = (0..units.len()).filter(|&u| units[u].last < moving && covered(u)).min_by_key(|&u| units[u].first);
    match (after, before) {
        (Some(u), _) => Some(units[u].last),
        (None, Some(u)) => Some(units[u].first),
        _ => None,
    }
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

/// What the layout knows about one child.
#[derive(Clone, Default)]
struct TabInfo {
    pinned: bool,
    group: Option<TabGroup>,
    header_of: Option<TabGroup>,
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
        /// Ctrl+Shift+Page Up: move the selected tab back.
        const CONTROL_SHIFT_PAGE_UP = 1 << 6;
        /// Ctrl+Shift+Page Down: move the selected tab forward.
        const CONTROL_SHIFT_PAGE_DOWN = 1 << 7;
        /// Ctrl+Shift+Home: move the selected tab to the start (of its section).
        const CONTROL_SHIFT_HOME = 1 << 8;
        /// Ctrl+Shift+End: move the selected tab to the end (of its section).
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
        /// The selected tab and its index, to pass the selection on when it goes.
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
                }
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

        fn group_collapsed(&self, group: &TabGroup) {
            let obj = self.obj();
            let Some(container) = obj.container() else { return };
            // The header says whether its group is open.
            for item in container.layout_children_items() {
                if self.info(&item).header_of.as_ref() == Some(group) {
                    item.update_state(&[gtk::accessible::State::Expanded(Some(!group.collapsed()))]);
                }
            }
            // A collapsing group gives the selection to the next shown tab.
            let selected = container.selected_children().into_iter().next();
            obj.layout_changed();
            if let Some(selected) = selected
                && group.collapsed()
                && self.info(&selected).group.as_ref() == Some(group)
            {
                let items = container.layout_children_items();
                let from = items.iter().position(|i| i == &selected).unwrap_or(0);
                let next = items[from..].iter().chain(items[..from].iter().rev()).find(|i| self.selectable_tab(i)).cloned();
                if let Some(next) = next {
                    container.select_child(&next);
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

        /// The groups and tabs another tab passes as a whole, in `moving`'s section (and
        /// group): indices into `items`.
        fn units(&self, items: &[AnimatedContainerItem], moving: usize) -> Vec<Unit> {
            let info = self.info(&items[moving]);
            let kinds: Vec<(Kind, TabInfo)> = items.iter().map(|i| (self.kind(i), self.info(i))).collect();
            let mut units = Vec::new();
            let mut k = 0;
            while k < items.len() {
                let (kind, ref i) = kinds[k];
                let mut last = k;
                if kind == Kind::Header {
                    let group = i.header_of.clone();
                    while last + 1 < items.len() && kinds[last + 1].0 == Kind::Tab && kinds[last + 1].1.group == group {
                        last += 1;
                    }
                }
                let unit = Unit { first: k, last };
                k = last + 1;
                let same_section = match (info.pinned, kind) {
                    (true, Kind::Pinned) => true,
                    (true, _) | (false, Kind::Pinned) => false,
                    (false, _) => true,
                };
                if !same_section || (unit.first..=unit.last).contains(&moving) {
                    continue;
                }
                units.push(unit);
            }
            // A tab in a group with a header moves among its group's tabs only.
            if !info.pinned
                && let Some(group) = info.group.as_ref()
                && items.iter().any(|i| self.info(i).header_of.as_ref() == Some(group))
            {
                let members: Vec<Unit> = (0..items.len())
                    .filter(|&n| n != moving && kinds[n].0 == Kind::Tab && kinds[n].1.group.as_ref() == Some(group))
                    .map(|n| Unit { first: n, last: n })
                    .collect();
                return members;
            }
            units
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

        /// The extent along the row of `moving`'s section (pinned or not), for keeping a
        /// dragged tab in it.
        fn section_extent(&self, cx: &ReorderContext) -> Option<(f64, f64)> {
            let pinned = self.info(&cx.items[cx.moving]).pinned;
            let group = self.info(&cx.items[cx.moving]).group.filter(|g| cx.items.iter().any(|i| self.info(i).header_of.as_ref() == Some(g)));
            let rects: Vec<Rect> = (0..cx.items.len())
                .filter(|&n| {
                    let info = self.info(&cx.items[n]);
                    match &group {
                        Some(g) if !pinned => info.group.as_ref() == Some(g) && info.header_of.is_none(),
                        _ => info.pinned == pinned,
                    }
                })
                .filter_map(|n| cx.rects[n])
                .collect();
            let lo = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
            let hi = rects.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
            (lo <= hi).then_some((lo, hi))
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
            for i in self.indicators.take().into_iter().flatten() {
                container.remove_overlay(&i);
            }
            self.attention.take();
        }

        fn dragged_out(&self, container: &AnimatedContainer, item: &AnimatedContainerItem) {
            self.pointer_inside.set(true);
            let half = (item.measure(gtk::Orientation::Horizontal, -1).1 / 2) as f64;
            if let Some((_, adjustment)) = horizontal_view(container) {
                container.animate_scroll_by(&adjustment, -half);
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
            let items = container.layout_children_items();
            let selected = container.selected_children().into_iter().next();
            self.selected.replace(selected.and_then(|s| items.iter().position(|i| i == &s).map(|n| (s.downgrade(), n))));
        }

        fn selection_changed(&self, container: &AnimatedContainer) {
            let before = self.selected.borrow().clone();
            if container.selected_children().is_empty()
                && let Some((weak, index)) = before
                && weak.upgrade().is_none_or(|i| i.parent().as_ref() != Some(container.upcast_ref()))
                && container.selection_mode() != gtk::SelectionMode::None
            {
                // The selected tab was closed: the one that takes its place, or the one
                // before it, is selected (as `AdwTabView` does without a parent tab).
                let items = container.layout_children_items();
                let index = index.min(items.len());
                let next = items[index..].iter().chain(items[..index].iter().rev()).find(|i| self.selectable_tab(i)).cloned();
                if let Some(next) = next {
                    container.select_child(&next);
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
            let current = container.selected_children().into_iter().next().and_then(|s| tabs.iter().position(|t| t == &s));
            let select = |n: usize| {
                container.select_child(&tabs[n]);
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
                    let gaps = p.spacing * (n as f64 - 1.0);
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
            let ws = widths(&sizings, width as f64, &p);
            let mut x = 0.0;
            let rects: Vec<Rect> = ws
                .iter()
                .map(|&w| {
                    let r = Rect::new(x, 0.0, w, height as f64);
                    x += w + p.spacing;
                    r
                })
                .collect();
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
                && let Some(selected) = children.container().selected_children().into_iter().next()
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
            let item = &cx.items[cx.moving];
            let info = self.info(item);
            if info.header_of.is_some() {
                return DragPosition::Refuse;
            }
            let Some(slot) = cx.rects[cx.moving] else { return DragPosition::Refuse };
            let sp = self.spacing.get() as f64;
            // Well off the strip: dragged out (a tab that isn't pinned).
            if !info.pinned && cx.is_dragged_out() {
                return DragPosition::Out;
            }
            // On the row, inside the visible part (out from under the pinned tabs, unless it
            // is one) and inside its section (or group).
            let area = if info.pinned { cx.visible } else { cx.scroll_area };
            let mut lo = area.x + sp;
            let mut hi = area.x + area.w - slot.w - sp;
            if let Some((s_lo, s_hi)) = self.section_extent(cx) {
                lo = lo.max(s_lo);
                hi = hi.min(s_hi - slot.w);
            }
            let x = if hi >= lo { drawn.x.clamp(lo, hi) } else { drawn.x };
            DragPosition::At(x, slot.y)
        }

        fn reorder_target(&self, cx: &ReorderContext) -> Option<usize> {
            if self.info(&cx.items[cx.moving]).header_of.is_some() {
                return None;
            }
            let units = self.units(cx.items, cx.moving);
            match cx.kind {
                ReorderKind::Drag { drawn, .. } => {
                    let centres = Self::centres(&units, cx.rects);
                    drag_target(&units, &centres, cx.moving, drawn, self.spacing.get() as f64).or(Some(cx.moving))
                }
                ReorderKind::Step { step, .. } => {
                    // Left / Right are screen sides; Page Up / Down the order.
                    let forward = match step {
                        Navigation::Right | Navigation::PageForward | Navigation::End => {
                            !(cx.rtl && matches!(step, Navigation::Right))
                        }
                        Navigation::Left | Navigation::PageBackward | Navigation::Start => cx.rtl && matches!(step, Navigation::Left),
                        _ => return None,
                    };
                    let to_end = matches!(step, Navigation::Start | Navigation::End);
                    let unit = if forward {
                        let after = units.iter().filter(|u| u.first > cx.moving);
                        if to_end { after.max_by_key(|u| u.first) } else { after.min_by_key(|u| u.first) }
                    } else {
                        let before = units.iter().filter(|u| u.last < cx.moving);
                        if to_end { before.min_by_key(|u| u.first) } else { before.max_by_key(|u| u.first) }
                    }?;
                    Some(if forward { unit.last } else { unit.first })
                }
            }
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
            for pair in order.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if quiet(cx.item(a)) || quiet(cx.item(b)) {
                    continue;
                }
                let (Some(ra), Some(rb)) = (drawn[a], drawn[b]) else { continue };
                let x = ((ra.x + ra.w + rb.x) / 2.0).round() - 0.5;
                let h = ra.h.min(rb.h) * 0.5;
                let y = ra.y + (ra.h - h) / 2.0;
                snapshot.append_color(&separator, &graphene::Rect::new(x as f32, y as f32, 1.0, h as f32));
            }
            // Each group's line, under its header and shown tabs (groups scroll: not under
            // the pinned tabs).
            snapshot.push_clip(&graphene::Rect::new(lo.max(-1e7) as f32, -1e7, (hi.min(1e7) - lo.max(-1e7)).max(0.0) as f32, 2e7));
            for k in 0..cx.len() {
                let Some(group) = self.info(cx.item(k)).header_of else { continue };
                let (Some(rgba), Some(header)) = (group.color(), cx.drawn(k).map(|p| p.rect)) else { continue };
                let mut lo = header.x;
                let mut hi = header.x + header.w;
                for j in k + 1..cx.len() {
                    let info = self.info(cx.item(j));
                    if info.group.as_ref() != Some(&group) || info.header_of.is_some() {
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
    /// sideways, with `selection-mode` browse and `reorderable` on.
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
    /// the item gets the style class `pinned`) and leaves its group. The move goes through
    /// the container's `reorder` signal, so a bound model follows.
    pub fn set_tab_pinned(&self, widget: &impl IsA<gtk::Widget>, pinned: bool) {
        let Some(item) = self.item(widget) else { return };
        let Some(container) = self.container() else { return };
        let imp = self.imp();
        if imp.info(&item).pinned == pinned {
            return;
        }
        let items = container.layout_children_items();
        let n_pinned = items.iter().filter(|i| *i != &item && imp.info(i).pinned).count();
        imp.update_info(&item, |info| {
            info.pinned = pinned;
            if pinned {
                info.group = None;
            }
        });
        if pinned {
            item.add_css_class("pinned");
        } else {
            item.remove_css_class("pinned");
        }
        container.request_reorder(&item, n_pinned as u32);
        self.layout_changed();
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
    /// header), through `reorder`; in a collapsed group it is hidden.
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
        imp.update_info(&item, |info| info.group = group.cloned());
        imp.sync_groups();
        if let Some(group) = group {
            let items = container.layout_children_items();
            let from = items.iter().position(|i| i == &item).unwrap_or(0);
            let anchor = items.iter().rposition(|i| i != &item && (imp.info(i).group.as_ref() == Some(group) || imp.info(i).header_of.as_ref() == Some(group)));
            if let Some(anchor) = anchor {
                let to = if anchor < from { anchor + 1 } else { anchor };
                container.request_reorder(&item, to as u32);
            }
        }
        self.layout_changed();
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
            container.animate_scroll_by(&adjustment, half);
        }
        Some(item)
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
                    c.animate_scroll_by(&adjustment, -half);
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
        let at = |x: f64| drag_target(&u, &centres, 1, Rect::new(x, 0.0, 100.0, 30.0), 6.0);
        assert_eq!(at(106.0), None, "in its own place");
        assert_eq!(at(150.0), None, "not yet over tab 2's middle (262 > 256)");
        assert_eq!(at(160.0), Some(2), "covers it: takes its place");
        assert_eq!(at(270.0), Some(3), "past tab 2 in one step: tab 3's place");
        assert_eq!(at(-50.0), Some(0), "covers tab 0's middle on the left");
    }

    #[test]
    fn a_group_is_passed_as_a_whole() {
        // Tab 0 dragged right past a group (header 1, tabs 2 and 3; tab 3 hidden).
        let u = units(&[(1, 3), (4, 4)]);
        let centres = vec![Some(200.0), Some(400.0)];
        assert_eq!(drag_target(&u, &centres, 0, Rect::new(120.0, 0.0, 100.0, 30.0), 6.0), Some(3), "after the group's last tab");
        // Dragged left back past it: before its header.
        let u = units(&[(0, 2)]);
        assert_eq!(drag_target(&u, &[Some(150.0)], 3, Rect::new(60.0, 0.0, 100.0, 30.0), 6.0), Some(0));
    }
}
