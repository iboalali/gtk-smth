//! `TabStripLayout` in an `AnimatedContainer`: a browser-like tab strip over a stack of
//! pages, built only on the public layout interface.
//!
//! - **+** opens a tab (it grows in sideways); the ✕ on a tab, a middle click or Ctrl+W
//!   closes one. Close several with the pointer: the tabs keep their widths until the
//!   pointer leaves the strip, so the next tab slides under it.
//! - Open enough tabs and they shrink to their minimum, then the strip scrolls (wheel or
//!   touchpad); the selected tab is scrolled into view smoothly.
//! - **Pin** pins the selected tab (narrow, at the start); **Group** puts the selected tab
//!   in a new coloured group with a header; click a header to collapse or open its group.
//! - Drag a tab: the others glide out of the way; it stays on the strip. Drag it well
//!   off the strip and it becomes a drag and drop: drop it on another window's strip
//!   (**New window**) to move it there, or on no window at all to open it in a new
//!   window (X11, and GNOME on Wayland: `DragReturn::with_drop_on_nothing`); dropped on
//!   any other window, or with Escape, it flies back into its place from where the
//!   pointer let it go, over another window of the app too (`DragReturn`).
//! - Keyboard, as in libadwaita: Ctrl+Page Up/Down, Ctrl+Tab, Alt+1…9 select;
//!   Ctrl+Shift+Page Up/Down move the selected tab; in the strip, arrows move between
//!   tabs and Shift+arrows move the focused one.
//! - **Join** (Ctrl+J) joins the selected tabs (with one selected, the active tab and
//!   the next) into one unit (`TabLink`, at most four here): drawn as one, with an
//!   underline, they drag, move with the keyboard, pin and leave the strip together.
//!   **Unjoin** (Ctrl+Shift+J) takes the active tab's unit apart.
//! - **Select several** turns on multiple selection, as in a browser: a click selects
//!   only that tab, Ctrl+click adds or takes one out, Shift+click selects a range,
//!   Ctrl+Shift+click adds one. Dragging a selected tab drags them all (to another window
//!   too); Ctrl+W closes them all. `SMTH_TABS_MULTIPLE=1` starts with it on.
//! - **Natural widths** sizes tabs by their titles instead of all alike.
//! - **Ping** marks the tab furthest out of sight as wanting attention: a mark under it
//!   (sized from its icon and title, `set_tab_content`) and at the view's edge.
//! - `SMTH_TABS_MODEL=1` binds every window's strip to a list model (a `GListStore`):
//!   opening, closing, pinning and dragging tabs between windows go through the model
//!   (tabs dropped in are inserted with `finish_drop_many_with`); groups need headers outside
//!   the model, so **Group** is off then.
//!
//! `SMTH_TABS=<file.mp4>` (or `-` for no video) runs a scripted tour and prints what it
//! checks (each check waits for its condition, see `gtk_smth_demos::tour`), then
//! `checks: N ok, M failed`; the exit status is 1 if any failed. `SMTH_CAPTURE=<dir>`
//! saves PNGs of each step. `SMTH_RTL=1` starts right to left. `SMTH_TIMED`,
//! `SMTH_REDUCED_MOTION` and `SMTH_SLOW_FIRST_FRAME` work as in the other demos.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib};
use gtk_smth::timed::{Easing, TimedAnimation, TimedParams};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ChildLayout, DragReturn, Navigation, TabGroup, TabLink, TabStripLayout, TransitionLayer};

const TITLES: [&str; 16] = [
    "Inbox", "Calendar", "Notes", "Recipes", "Weather", "Maps", "Music", "Photos", "Reading list", "Projects", "Travel", "Budget",
    "Garden", "Books", "Podcasts", "Archive",
];
const ICONS: [&str; 6] = [
    "mail-unread-symbolic",
    "x-office-calendar-symbolic",
    "accessories-text-editor-symbolic",
    "weather-few-clouds-symbolic",
    "folder-music-symbolic",
    "image-x-generic-symbolic",
];
/// How many tabs this app lets join one unit (the strip has no limit of its own).
const JOIN_LIMIT: usize = 4;
const GROUP_COLOURS: [(f32, f32, f32); 4] = [(0.21, 0.52, 0.89), (0.15, 0.64, 0.41), (0.88, 0.43, 0.16), (0.57, 0.25, 0.67)];

const CSS: &str = "
animatedcontainer.tab-strip { padding: 4px 6px; }
animatedcontainer.tab-strip > animatedcontaineritem { border-radius: 8px; min-height: 34px; }
animatedcontainer.tab-strip > animatedcontaineritem:hover { background: alpha(currentColor, 0.07); }
animatedcontainer.tab-strip > animatedcontaineritem:selected { background: alpha(currentColor, 0.14); }
animatedcontainer.tab-strip > animatedcontaineritem.tab-selected { background: alpha(currentColor, 0.08); box-shadow: 0 0 0 2px alpha(@accent_bg_color, 0.45); }
animatedcontainer.tab-strip > animatedcontaineritem.dragging { background: @card_bg_color; box-shadow: 0 2px 6px alpha(black, 0.25); }
.tab-close { min-width: 22px; min-height: 22px; padding: 0; }
.drag-run { margin: 8px; }
.drag-tab { background: @card_bg_color; border-radius: 8px; box-shadow: 0 2px 6px alpha(black, 0.25); min-height: 34px; }
.drag-tab.linked { box-shadow: inset 0 -2px @accent_color, 0 2px 6px alpha(black, 0.25); }
.group-dot { min-width: 10px; min-height: 10px; border-radius: 5px; }
";

/// One window: its strip, its pages.
struct Window {
    app: adw::Application,
    window: adw::ApplicationWindow,
    container: AnimatedContainer,
    tabs: TabStripLayout,
    scrolled: gtk::ScrolledWindow,
    stack: gtk::Stack,
    state: gtk::Label,
    /// Tab widget → page.
    pages: RefCell<Vec<(gtk::Widget, gtk::Widget)>>,
    /// With `SMTH_TABS_MODEL`: the model the strip is bound to ("icon\ntitle" strings),
    /// and which item each tab widget shows.
    store: Option<gtk::gio::ListStore>,
    objects: RefCell<Vec<(glib::WeakRef<gtk::Widget>, glib::Object)>>,
    windows: Rc<RefCell<Vec<Rc<Window>>>>,
    /// **Select several**: multiple selection on.
    multiple: gtk::ToggleButton,
}

thread_local! {
    static NEXT: Cell<usize> = const { Cell::new(0) };
}

/// A tab's widget: its content (icon and title, what the attention mark is sized from),
/// then a close button (the drag icon uses one too).
fn tab_widget(title: &str, icon: &str) -> gtk::Box {
    let tab = gtk::Box::builder().spacing(6).margin_start(8).margin_end(4).build();
    let content = gtk::Box::builder().spacing(6).hexpand(true).css_classes(["tab-content"]).build();
    content.append(&gtk::Image::from_icon_name(icon));
    let label = gtk::Label::builder().label(title).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).hexpand(true).css_classes(["tab-title"]).build();
    // Natural widths: up to about 18 characters of title.
    label.set_width_chars(4);
    label.set_max_width_chars(18);
    content.append(&label);
    tab.append(&content);
    let close = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Close tab").valign(gtk::Align::Center).css_classes(["flat", "circular", "tab-close"]).build();
    tab.append(&close);
    tab.set_tooltip_text(Some(title));
    tab
}

/// The margin around the dragged tab's picture (room for its shadow).
const DRAG_MARGIN: f64 = 8.0;

/// What a dragged tab carries: a type of this app's own, so only this app can take it.
/// It has no serializer, so it never becomes a mime type on the drag offer: another app
/// sees nothing it can accept, while a drop in this process, in any of its windows, gets
/// the value directly (GDK hands a local drag's content over on Wayland and X11).
#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "TabsDemoTabDrag")]
struct TabDrag {
    title: String,
}

/// One of the tabs a drag carries.
#[derive(Clone, Debug)]
struct DraggedTab {
    title: String,
    icon: String,
    /// Which unit of joined tabs it was in (an index among the drag's units).
    unit: Option<usize>,
    selected: bool,
    active: bool,
    /// Where it is in the dragged run, from the run's left edge (right to left the first
    /// tab is the one on the right), and how wide.
    offset: f64,
    width: f64,
}

/// The width of a run of dragged tabs.
fn run_width(tabs: &[DraggedTab]) -> f64 {
    tabs.iter().map(|t| t.offset + t.width).fold(0.0, f64::max)
}

impl DraggedTab {
    fn alone(title: &str, icon: &str) -> Vec<Self> {
        vec![Self { title: title.into(), icon: icon.into(), unit: None, selected: true, active: true, offset: 0.0, width: 160.0 }]
    }
}

/// Tabs being dragged between strips (drag and drop): what they are (one, joined tabs, or
/// the selected tabs), where the pointer holds them, and their picture under the pointer,
/// which takes the width they would have in the strip it hovers over (as libadwaita's
/// does).
struct CurrentDrag {
    /// Which drag and drop this is: GDK may report a cancel after the drag ended (on
    /// Wayland a `cancel` follows `dnd-finished`), which must not end a later one.
    id: u64,
    tabs: Vec<DraggedTab>,
    /// The tab the pointer holds, and where (from its top left corner).
    lead: usize,
    hotspot: (f64, f64),
    /// The width of the whole picture.
    width: TimedAnimation<f64>,
    source_width: f64,
    /// For a tab dragged out of this app's strip: where the pointer last had it, so a
    /// cancelled drag flies it back from there.
    back: Option<DragReturn>,
}

impl CurrentDrag {
    fn lead_title(&self) -> &str {
        &self.tabs[self.lead].title
    }
}

thread_local! {
    static DRAG: RefCell<Option<CurrentDrag>> = const { RefCell::new(None) };
    static DRAG_ID: Cell<u64> = const { Cell::new(0) };
}

/// A tab's icon and title (from its content box).
/// The title label inside a tab widget.
fn find_label(widget: &gtk::Widget) -> Option<gtk::Label> {
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(label) = c.downcast_ref::<gtk::Label>() {
            return Some(label.clone());
        }
        if let Some(label) = find_label(&c) {
            return Some(label);
        }
        child = c.next_sibling();
    }
    None
}

fn tab_parts(tab: &gtk::Widget) -> (String, String) {
    let title = tab.tooltip_text().map(|t| t.to_string()).unwrap_or_default();
    let icon = tab.first_child().and_then(|c| c.first_child()).and_downcast::<gtk::Image>().and_then(|i| i.icon_name()).map(|s| s.to_string()).unwrap_or_default();
    (icon, title)
}

/// The model item for a tab: "icon\ntitle".
fn tab_object(icon: &str, title: &str) -> glib::Object {
    gtk::StringObject::new(&format!("{icon}\n{title}")).upcast()
}

thread_local! {
    /// The scripted tour runs: a drag out doesn't start a real drag and drop.
    static SCRIPTED: Cell<bool> = const { Cell::new(false) };
    /// What a cancelled drag out does (the tour's stand-in for Escape).
    static CANCEL_DRAG: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
    /// A check in the tour failed: the exit status says so.
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

fn next_title() -> (String, &'static str) {
    let n = NEXT.with(|c| {
        let n = c.get();
        c.set(n + 1);
        n
    });
    let title = TITLES[n % TITLES.len()];
    let title = if n >= TITLES.len() { format!("{title} {}", n / TITLES.len() + 1) } else { title.to_string() };
    (title, ICONS[n % ICONS.len()])
}

impl Window {
    fn page_of(&self, tab: &gtk::Widget) -> Option<gtk::Widget> {
        self.pages.borrow().iter().find(|(t, _)| t == tab).map(|(_, p)| p.clone())
    }

    fn tab_widget(&self, item: &AnimatedContainerItem) -> Option<gtk::Widget> {
        item.child()
    }

    /// A tab: icon, title (ellipsized), close button. Pinned, only the icon shows.
    fn build_tab(self: &Rc<Self>, title: &str, icon: &str) -> gtk::Box {
        let tab = tab_widget(title, icon);
        let close = tab.last_child().and_downcast::<gtk::Button>().expect("the close button");
        let (me, t) = (Rc::downgrade(self), tab.clone());
        close.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.close_tab(t.upcast_ref());
            }
        });
        tab
    }

    /// The page a tab shows, and what screen readers hear about the tab.
    fn add_page(&self, tab: &gtk::Box, item: &AnimatedContainerItem, title: &str) {
        let page = gtk::Label::builder().label(title).css_classes(["title-1"]).accessible_role(gtk::AccessibleRole::TabPanel).build();
        page.update_property(&[gtk::accessible::Property::Label(title)]);
        self.stack.add_child(&page);
        self.pages.borrow_mut().push((tab.clone().upcast(), page.clone().upcast()));
        // The tab's name for screen readers, and the page it shows.
        item.update_property(&[gtk::accessible::Property::Label(title)]);
        item.update_relation(&[gtk::accessible::Relation::Controls(&[page.upcast_ref()])]);
    }

    fn open_tab(self: &Rc<Self>, title: &str, icon: &str, at: Option<usize>, select: bool) -> gtk::Widget {
        let len = self.container.layout_children().len();
        let at = at.map_or(len, |a| a.min(len));
        let (tab, item) = match &self.store {
            // Through the model: the container makes the tab (`bind_model`).
            Some(store) => {
                store.insert(at as u32, &tab_object(icon, title));
                let item = self.container.child_at_index(at).expect("a new tab");
                (item.child().and_downcast::<gtk::Box>().expect("a tab"), item)
            }
            None => {
                let tab = self.build_tab(title, icon);
                let item = self.container.insert(&tab, at as i32, ChildLayout::default()).expect("a new tab");
                (tab, item)
            }
        };
        self.adopt(&tab, &item, title);
        if select {
            self.tabs.set_active_tab(&item);
        }
        self.update_state();
        tab.upcast()
    }

    /// A new tab joined: its page, and what its attention mark is sized from.
    fn adopt(&self, tab: &gtk::Box, item: &AnimatedContainerItem, title: &str) {
        self.add_page(tab, item, title);
        self.tabs.set_tab_content(tab, tab.first_child().as_ref());
    }

    /// The model position of a tab (with `SMTH_TABS_MODEL`).
    fn model_position(&self, tab: &gtk::Widget) -> Option<u32> {
        let store = self.store.as_ref()?;
        let objects = self.objects.borrow();
        let object = objects.iter().find(|(w, _)| w.upgrade().as_ref() == Some(tab)).map(|(_, o)| o.clone())?;
        store.find(&object)
    }

    fn close_tab(&self, tab: &gtk::Widget) {
        if self.container.item_for(tab).is_none() {
            return;
        }
        match self.model_position(tab) {
            Some(position) => self.store.as_ref().unwrap().remove(position),
            None => self.container.remove(tab),
        }
        self.objects.borrow_mut().retain(|(w, _)| w.upgrade().is_some_and(|w| &w != tab));
        let page = self.page_of(tab);
        self.pages.borrow_mut().retain(|(t, _)| t != tab);
        if let Some(page) = page {
            self.stack.remove(&page);
        }
        self.update_state();
    }

    /// The active tab (with multiple selection, the one whose page shows).
    fn selected_tab(&self) -> Option<gtk::Widget> {
        self.tabs.active_tab().and_then(|i| self.tab_widget(&i))
    }

    /// The tabs Ctrl+W closes, or a drag takes: the selected ones.
    fn selected_tabs(&self) -> Vec<gtk::Widget> {
        self.tabs.selected_tabs().iter().filter_map(|i| self.tab_widget(i)).collect()
    }

    fn toggle_pin(&self) {
        let Some(tab) = self.selected_tab() else { return };
        // Joined tabs are pinned together.
        self.tabs.set_tab_pinned(&tab, !self.tabs.is_tab_pinned(&tab));
        self.show_pinned();
    }

    /// A pinned tab shows its icon only: no title, no close button.
    fn show_pinned(&self) {
        for tab in self.container.layout_children() {
            if self.tabs.group_header_of(&tab).is_some() {
                continue;
            }
            let pinned = self.tabs.is_tab_pinned(&tab);
            let content = tab.first_child();
            if let Some(title) = content.as_ref().and_then(|c| c.last_child()) {
                title.set_visible(!pinned);
            }
            if let Some(close) = content.and_then(|c| c.next_sibling()) {
                close.set_visible(!pinned);
            }
        }
    }

    /// Join the selected tabs into one unit; with one selected, the active tab and the
    /// tab after it (or its unit). Up to [`JOIN_LIMIT`] tabs.
    fn join_selected(&self) {
        let mut tabs = self.selected_tabs();
        if tabs.len() < 2 {
            let Some(active) = self.selected_tab() else { return };
            let children = self.container.layout_children();
            let Some(k) = children.iter().position(|c| c == &active) else { return };
            let next = children[k + 1..].iter().find(|c| self.tabs.group_header_of(*c).is_none() && (self.tabs.tab_link(*c).is_none() || self.tabs.tab_link(*c) != self.tabs.tab_link(&active)));
            let Some(next) = next else { return };
            // The active tab's unit, if it is in one, and the next tab's.
            let unit = |t: &gtk::Widget| match self.tabs.tab_link(t) {
                Some(link) => self.tabs.linked_tabs(&link).into_iter().filter_map(|i| i.child()).collect(),
                None => vec![t.clone()],
            };
            tabs = unit(&active);
            tabs.extend(unit(next));
        }
        if tabs.len() > JOIN_LIMIT {
            self.state.set_label(&format!("At most {JOIN_LIMIT} tabs join"));
            return;
        }
        self.tabs.link_tabs(&tabs);
    }

    /// Take the active tab's unit apart.
    fn unjoin(&self) {
        if let Some(link) = self.selected_tab().and_then(|t| self.tabs.tab_link(&t)) {
            self.tabs.unlink_tabs(&link);
        }
    }

    /// Multiple selection on or off.
    fn set_multiple(&self, on: bool) {
        self.multiple.set_active(on);
        self.container.set_selection_mode(if on { gtk::SelectionMode::Multiple } else { gtk::SelectionMode::Browse });
        // Back to one: the active tab.
        if !on && let Some(tab) = self.selected_tab() {
            self.tabs.set_active_tab(&tab);
        }
    }

    /// Join tabs that were joined before a drag: `widgets` are the tabs `dragged`
    /// describes, in order.
    fn relink(&self, widgets: &[gtk::Widget], dragged: &[DraggedTab]) {
        let mut units: Vec<usize> = dragged.iter().filter_map(|t| t.unit).collect();
        units.dedup();
        for unit in units {
            let members: Vec<gtk::Widget> = widgets.iter().zip(dragged).filter(|(_, t)| t.unit == Some(unit)).map(|(w, _)| w.clone()).collect();
            self.tabs.link_tabs(&members);
        }
    }

    /// Select tabs as they were before a drag: the active one, and the others selected
    /// with it (with multiple selection).
    fn reselect(&self, widgets: &[gtk::Widget], dragged: &[DraggedTab]) {
        let Some(active) = widgets.iter().zip(dragged).find(|(_, t)| t.active).map(|(w, _)| w.clone()) else { return };
        self.tabs.set_active_tab(&active);
        if self.container.selection_mode() == gtk::SelectionMode::Multiple {
            for (w, _) in widgets.iter().zip(dragged).filter(|(w, t)| t.selected && **w != active) {
                if let Some(item) = self.container.item_for(w) {
                    self.container.select_child(&item);
                }
            }
        }
    }

    /// What a drag carries of `items` (a run of tabs, in order): titles, units, selection,
    /// and where each is drawn in the run, from its left edge in either direction (as
    /// `DragReturn::departure_part` takes it).
    fn describe(&self, items: &[AnimatedContainerItem]) -> Vec<DraggedTab> {
        let mut links: Vec<TabLink> = Vec::new();
        let rect = |i: &AnimatedContainerItem| self.container.drawn_placement(i).map(|p| p.rect).unwrap_or_default();
        let start = items.iter().map(|i| rect(i).x).fold(f64::INFINITY, f64::min);
        let active = self.tabs.active_tab();
        items
            .iter()
            .filter_map(|i| {
                let tab = i.child()?;
                let (icon, title) = tab_parts(&tab);
                let unit = self.tabs.tab_link(&tab).map(|l| match links.iter().position(|k| k == &l) {
                    Some(n) => n,
                    None => {
                        links.push(l);
                        links.len() - 1
                    }
                });
                let r = rect(i);
                Some(DraggedTab { title, icon, unit, selected: i.is_selected(), active: active.as_ref() == Some(i), offset: r.x - start, width: r.w })
            })
            .collect()
    }

    /// Put the selected tab in a new group, with a header before it.
    fn group_selected(self: &Rc<Self>) {
        let Some(tab) = self.selected_tab().filter(|_| self.store.is_none()) else { return };
        if self.tabs.is_tab_pinned(&tab) {
            self.tabs.set_tab_pinned(&tab, false);
        }
        let n = self.container.layout_children().iter().filter(|w| self.tabs.group_header_of(*w).is_some()).count();
        let (r, g, b) = GROUP_COLOURS[n % GROUP_COLOURS.len()];
        let name = ["Work", "Home", "Trip", "Ideas"][n % 4];
        let group = TabGroup::new(name, &gdk::RGBA::new(r, g, b, 1.0));
        let header = gtk::Box::builder().spacing(6).margin_start(8).margin_end(8).build();
        let dot = gtk::Box::builder().valign(gtk::Align::Center).css_classes(["group-dot"]).build();
        let provider = gtk::CssProvider::new();
        provider.load_from_string(&format!(".group-dot {{ background: rgb({}, {}, {}); }}", (r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8));
        #[allow(deprecated)]
        dot.style_context().add_provider(&provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        header.append(&dot);
        let label = gtk::Label::builder().label(name).css_classes(["heading"]).build();
        header.append(&label);
        let index = self.container.layout_children().iter().position(|w| w == &tab).unwrap_or(0);
        let item = self.container.insert(&header, index as i32, ChildLayout::default()).expect("a header");
        self.tabs.set_group_header(&header, Some(&group));
        // After `set_group_header`: the new role comes with a new accessible object,
        // which doesn't carry over what the app set on the old one.
        item.update_property(&[gtk::accessible::Property::Label(&format!("{name} group"))]);
        self.tabs.set_tab_group(&tab, Some(&group));
        // Collapsed, the header says how many tabs it hides.
        let (l, me, g) = (label.clone(), Rc::downgrade(self), group.clone());
        group.connect_collapsed_notify(move |group| {
            let Some(me) = me.upgrade() else { return };
            let hidden = me.container.layout_children().iter().filter(|w| me.tabs.tab_group(*w).as_ref() == Some(&g)).count();
            l.set_label(&if group.collapsed() { format!("{} · {hidden}", group.title()) } else { group.title() });
        });
    }

    fn update_state(&self) {
        let n = self.container.layout_children().len();
        let frozen = if self.tabs.resize_frozen() { " · widths held until the pointer leaves" } else { "" };
        let h = self.scrolled.hadjustment();
        let scrolls = if h.upper() > h.page_size() + 1.0 { " · scrolls" } else { "" };
        let selected = self.tabs.selected_tabs().len();
        let selected = if selected > 1 { format!(" · {selected} selected") } else { String::new() };
        self.state.set_label(&format!("{n} tabs{selected}{scrolls}{frozen}"));
    }

    /// The tab was dragged off the strip: a real drag and drop from here, with the tabs
    /// that left with it (its joined tabs, or the selected tabs it was one of). Over a
    /// strip (this window's or another's) the others make room for them as they move;
    /// dropped there, that window takes them; dropped on no window, they open in a new
    /// window; dropped on another window or cancelled (Escape), they come back where they
    /// were.
    fn drag_out(self: &Rc<Self>, item: &AnimatedContainerItem, x: f64, y: f64) {
        let mut items = self.container.drag_out_children();
        if items.is_empty() {
            items = vec![item.clone()];
        }
        let lead = items.iter().position(|i| i == item).unwrap_or(0);
        let tabs = self.describe(&items);
        if tabs.len() != items.len() {
            return;
        }
        let rect = self.container.drawn_placement(item).map(|p| p.rect).unwrap_or_default();
        // Where the pointer holds it (the strip kept its drawn place on the row, so not the
        // pointer minus that), and where that is on the whole run.
        let hotspot = self.container.drag_out_hotspot().unwrap_or((x - rect.x, y - rect.y));
        let run_hotspot = (hotspot.0 + tabs[lead].offset, hotspot.1);
        let size = (run_width(&tabs), rect.h);
        // Follows the pointer over the app's windows; on a cancel GTK's icon doesn't slide
        // back, the tabs themselves fly back.
        let back = DragReturn::new(&self.container, x, y, run_hotspot, size);
        let index = self.container.layout_children().iter().position(|w| Some(w) == items[0].child().as_ref()).unwrap_or(0);
        let title = tabs[lead].title.clone();
        let close = |me: &Rc<Self>| {
            for tab in items.iter().filter_map(|i| i.child()) {
                me.close_tab(&tab);
            }
        };
        if SCRIPTED.get() {
            // The tour: what a drag and drop would do here, without a real pointer.
            pretend_drag(tabs.clone(), lead, &self.window);
            DRAG.with_borrow_mut(|d| {
                if let Some(d) = d.as_mut() {
                    d.hotspot = hotspot;
                    d.back = Some(back.clone());
                }
            });
            close(self);
            let me = Rc::downgrade(self);
            CANCEL_DRAG.with_borrow_mut(|c| {
                *c = Some(Box::new(move || {
                    DRAG.with_borrow_mut(|d| d.take());
                    if let Some(me) = me.upgrade() {
                        me.put_back(&tabs, index, &back);
                    }
                }))
            });
            return;
        }
        // What drags it (a touch drag has to start from the touch).
        let device = self.container.drag_out_device().or_else(|| WidgetExt::display(&self.window).default_seat().and_then(|s| s.pointer()));
        let (Some(surface), Some(device)) = (self.window.surface(), device) else { return };
        let Some(p) = self.container.compute_point(&self.window, &gtk::graphene::Point::new(x as f32, y as f32)) else { return };
        let (sx, sy) = self.window.surface_transform();
        // The tabs, and a way to tell a drop on no window at all (on GNOME's Wayland, where
        // a cancel doesn't say why).
        let content = back.with_drop_on_nothing(&gdk::ContentProvider::for_value(&TabDrag { title: title.clone() }.to_value()));
        let Some(drag) = gdk::Drag::begin(&surface, &device, &content, gdk::DragAction::MOVE, p.x() as f64 + sx, p.y() as f64 + sy) else {
            probe(|| "drag-begin failed".into());
            return;
        };
        probe(|| format!("drag-begin {title}{}", if tabs.len() > 1 { format!(" and {} more", tabs.len() - 1) } else { String::new() }));
        let (picture, width) = drag_picture(&tabs, rect.h);
        let icon_widget = gtk::DragIcon::for_drag(&drag);
        icon_widget.set_child(Some(&picture));
        // The picture has a margin for its shadow.
        drag.set_hotspot((run_hotspot.0 + DRAG_MARGIN) as i32, (run_hotspot.1 + DRAG_MARGIN) as i32);
        back.track(&drag);
        let id = next_drag_id();
        DRAG.with_borrow_mut(|d| *d = Some(CurrentDrag { id, tabs: tabs.clone(), lead, hotspot, width, source_width: size.0, back: Some(back.clone()) }));
        close(self);
        let me = Rc::downgrade(self);
        let (me2, tabs2, back2) = (me.clone(), tabs.clone(), back.clone());
        // After `back.track`, so `dropped_on_nothing` has its answer here.
        drag.connect_cancel(move |_, reason| {
            // Already over (dropped, or a cancel reported twice): nothing to do.
            if take_drag(id).is_none() {
                probe(|| format!("cancel {reason:?} after the end"));
                return;
            }
            let nothing = back.dropped_on_nothing();
            probe(|| format!("cancel {reason:?}{}", if nothing { " on nothing" } else { "" }));
            let Some(me) = me.upgrade() else { return };
            match reason {
                // Dropped nowhere (X11): a window of its own.
                gdk::DragCancelReason::NoTarget if nothing => me.tear_off(&tabs, lead),
                // Escape, dropped on a window that refused it (or, on X11, over a window
                // of this app before GDK asked it), an error (on Wayland every cancel):
                // back where they were, flying from where the pointer let them go.
                _ => me.put_back(&tabs, index, &back),
            }
        });
        // Not on `drop-performed`: GTK emits that before a drop target in this process
        // gets its `drop` (which needs the drag's state). A drop taken here clears it, a
        // refused one ends in `cancel`. A drag that ends here still holding it wasn't
        // taken by a strip: dropped on no window at all (GNOME's compositor took it,
        // `dropped_on_nothing`) the tabs open in a window of their own; otherwise a GTK
        // window took the drop-on-nothing format and did nothing with it (or, on X11,
        // another app took the drop and failed it), and they come back as from a cancel.
        drag.connect_dnd_finished(move |_| {
            let held = DRAG.with_borrow(|d| d.as_ref().is_some_and(|d| d.id == id));
            let nothing = back2.dropped_on_nothing();
            probe(|| format!("dnd-finished{}{}", if held { " not taken" } else { "" }, if nothing { " on nothing" } else { "" }));
            if take_drag(id).is_some()
                && let Some(me) = me2.upgrade()
            {
                if nothing {
                    me.tear_off(&tabs2, lead);
                } else {
                    me.put_back(&tabs2, index, &back2);
                }
            }
        });
    }

    /// Tabs dragged out and dropped outside every window: a window of their own, joined as
    /// they were, the one the pointer held active.
    fn tear_off(&self, tabs: &[DraggedTab], lead: usize) {
        probe(|| format!("tear-off {}", tabs[lead].title));
        let w = new_window(&self.app, &self.windows, false);
        w.set_multiple(self.multiple.is_active());
        let widgets: Vec<gtk::Widget> = tabs.iter().map(|t| w.open_tab(&t.title, &t.icon, None, false)).collect();
        w.relink(&widgets, tabs);
        w.tabs.set_active_tab(&widgets[lead]);
        w.window.present();
    }

    /// Tabs dragged out and cancelled come back from `index` on, each flying from where
    /// the pointer let it go (its part of the drag's picture), joined and selected as
    /// they were.
    fn put_back(self: &Rc<Self>, tabs: &[DraggedTab], index: usize, back: &DragReturn) {
        probe(|| {
            let b = back.bounds();
            let p = self.container.compute_point(&self.window, &gtk::graphene::Point::new(b.x as f32, b.y as f32)).map_or((f64::NAN, f64::NAN), |p| (p.x() as f64, p.y() as f64));
            format!("put-back {} at {index} from {:.0} {:.0}", tabs[0].title, p.0, p.1)
        });
        let height = back.bounds().h;
        let mut widgets = Vec::new();
        for (k, t) in tabs.iter().enumerate() {
            // One tab flies back as its picture; of several, each from its part of it.
            let departure = if tabs.len() == 1 { back.departure() } else { back.departure_part((t.offset, 0.0), (t.width, height)) };
            let mut widget = None;
            match departure {
                Some(d) => {
                    self.container.arrive_with(d, || widget = Some(self.open_tab(&t.title, &t.icon, Some(index + k), false)));
                }
                None => widget = Some(self.open_tab(&t.title, &t.icon, Some(index + k), false)),
            }
            widgets.extend(widget);
        }
        self.relink(&widgets, tabs);
        self.reselect(&widgets, tabs);
    }

    /// Tabs dragged over this strip (from here or another window): make room for them.
    fn drop_enter(self: &Rc<Self>, x: f64, y: f64) -> bool {
        let Some((tabs, lead, hotspot)) = DRAG.with_borrow(|d| d.as_ref().map(|d| (d.tabs.clone(), d.lead, d.hotspot))) else {
            return false;
        };
        let (x, y) = self.to_strip(x, y);
        let widgets: Vec<gtk::Widget> = tabs.iter().map(|t| self.build_tab(&t.title, &t.icon).upcast()).collect();
        let items = self.tabs.begin_drop_many(&widgets, lead, x, y, hotspot);
        if items.is_empty() {
            return false;
        }
        // The picture under the pointer takes the width the tabs will have here.
        let all = self.container.layout_children_items();
        let rects = self.container.final_rects();
        let rect = |i: &AnimatedContainerItem| all.iter().position(|a| a == i).and_then(|n| rects[n]);
        let placed: Vec<gtk_smth::Rect> = items.iter().filter_map(rect).collect();
        if placed.len() == items.len() {
            // From the left edge to the right one (right to left the first is on the right).
            let left = placed.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
            let right = placed.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
            DRAG.with_borrow(|d| {
                if let Some(d) = d.as_ref() {
                    d.width.animate_to(right - left);
                }
            });
        }
        true
    }

    fn drop_motion(&self, x: f64, y: f64) {
        let (x, y) = self.to_strip(x, y);
        self.container.drop_motion(x, y);
    }

    fn drop_leave(&self) {
        if self.container.drop_child().is_some() {
            self.tabs.cancel_drop();
            DRAG.with_borrow(|d| {
                if let Some(d) = d.as_ref() {
                    d.width.animate_to(d.source_width);
                }
            });
        }
    }

    /// Dropped here: the tabs stay where they made room, with their pages, joined as they
    /// were; the one the pointer held is active, the others selected with it.
    fn drop_done(&self) -> bool {
        let Some((tabs, lead)) = DRAG.with_borrow(|d| d.as_ref().map(|d| (d.tabs.clone(), d.lead))) else { return false };
        let items = match &self.store {
            // Into the model, where the drop made room; the new tabs take over from there.
            Some(store) => {
                let objects: Vec<glib::Object> = tabs.iter().map(|t| tab_object(&t.icon, &t.title)).collect();
                self.tabs.finish_drop_many_with(|position| store.splice(position, 0, &objects))
            }
            None => self.tabs.finish_drop_many(),
        };
        if items.len() != tabs.len() {
            return false;
        }
        // Taken: the drag is over (a refused drop leaves it for the source's `cancel`).
        DRAG.with_borrow_mut(|d| d.take());
        let mut widgets = Vec::new();
        for (item, t) in items.iter().zip(&tabs) {
            let Some(tab) = item.child().and_downcast::<gtk::Box>() else { return false };
            self.adopt(&tab, item, &t.title);
            widgets.push(tab.upcast::<gtk::Widget>());
        }
        self.relink(&widgets, &tabs);
        // As a browser does: what came in is selected, the held tab active.
        let selected: Vec<DraggedTab> = tabs.iter().enumerate().map(|(k, t)| DraggedTab { active: k == lead, selected: true, ..t.clone() }).collect();
        self.reselect(&widgets, &selected);
        self.update_state();
        self.window.present();
        true
    }

    /// The drop target's coordinates (the scrolled window's) in the strip's.
    fn to_strip(&self, x: f64, y: f64) -> (f64, f64) {
        self.scrolled.compute_point(&self.container, &gtk::graphene::Point::new(x as f32, y as f32)).map_or((x, y), |p| (p.x() as f64, p.y() as f64))
    }

    /// Mark the tab furthest out of sight as wanting attention (selecting it clears it).
    fn ping(&self) {
        let items = self.container.layout_children_items();
        let area = self.container.visible_area();
        let rects = self.container.final_rects();
        let out = items
            .iter()
            .zip(&rects)
            .filter(|(i, r)| !i.is_selected() && r.is_some_and(|r| r.x + r.w / 2.0 < area.x || r.x + r.w / 2.0 > area.x + area.w))
            .max_by_key(|(_, r)| {
                let r = r.unwrap();
                ((r.x + r.w / 2.0 - (area.x + area.w / 2.0)).abs()) as i64
            })
            .map(|(i, _)| i.clone());
        let target = out.or_else(|| items.iter().rev().find(|i| !i.is_selected() && self.tabs.group_header_of(*i).is_none()).cloned());
        if let Some(item) = target {
            item.set_needs_attention(true);
        }
    }
}

fn new_window(app: &adw::Application, windows: &Rc<RefCell<Vec<Rc<Window>>>>, first: bool) -> Rc<Window> {
    let container = AnimatedContainer::new();
    container.add_css_class("tab-strip");
    let tabs = TabStripLayout::new();
    container.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
    container.set_selection_mode(gtk::SelectionMode::Browse);
    container.set_reorderable(true);
    container.set_can_drag_out(true);
    if let Some(timed) = gtk_smth_demos::toggles::timed_from_env() {
        container.set_timed(Some(timed));
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&container)
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .hexpand(true)
        .build();
    // The layout scrolls to the selected tab smoothly; GTK shouldn't jump there first.
    if let Some(viewport) = scrolled.child().and_downcast::<gtk::Viewport>() {
        viewport.set_scroll_to_focus(false);
    }
    let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).vexpand(true).build();
    let state = gtk::Label::builder().css_classes(["caption", "dim-label"]).margin_start(12).margin_end(12).margin_top(3).margin_bottom(3).xalign(0.0).build();
    let header = adw::HeaderBar::new();
    let window = adw::ApplicationWindow::builder().application(app).title("Tabs").default_width(if first { 1000 } else { 700 }).default_height(480).build();
    let store = std::env::var_os("SMTH_TABS_MODEL").map(|_| gtk::gio::ListStore::new::<gtk::StringObject>());
    let multiple = gtk::ToggleButton::builder().label("Select several").tooltip_text("Multiple selection: Ctrl+click and Shift+click select tabs, a drag takes them all").build();
    let me = Rc::new(Window {
        app: app.clone(),
        window: window.clone(),
        container: container.clone(),
        tabs: tabs.clone(),
        scrolled: scrolled.clone(),
        stack: stack.clone(),
        state: state.clone(),
        pages: RefCell::default(),
        store: store.clone(),
        objects: RefCell::default(),
        windows: windows.clone(),
        multiple: multiple.clone(),
    });
    if let Some(store) = &store {
        let m = Rc::downgrade(&me);
        container.bind_model(Some(store), move |object| {
            let text = object.downcast_ref::<gtk::StringObject>().map(|s| s.string().to_string()).unwrap_or_default();
            let (icon, title) = text.split_once('\n').unwrap_or(("", &text));
            let Some(me) = m.upgrade() else { return gtk::Label::new(Some(title)).upcast() };
            let tab = me.build_tab(title, icon);
            me.objects.borrow_mut().push((tab.clone().upcast::<gtk::Widget>().downgrade(), object.clone()));
            tab.upcast()
        });
    }
    windows.borrow_mut().push(me.clone());

    let button = |icon: &str, label: Option<&str>, tip: &str| {
        let b = gtk::Button::builder().tooltip_text(tip).build();
        match label {
            Some(l) => b.set_label(l),
            None => b.set_icon_name(icon),
        }
        b
    };
    let open = button("tab-new-symbolic", None, "New tab (Ctrl+T)");
    let m = Rc::downgrade(&me);
    open.connect_clicked(move |_| {
        if let Some(me) = m.upgrade() {
            let (t, i) = next_title();
            me.open_tab(&t, i, None, true);
        }
    });
    let pin = button("", Some("Pin"), "Pin or unpin the selected tab");
    let m = Rc::downgrade(&me);
    pin.connect_clicked(move |_| {
        if let Some(me) = m.upgrade() {
            me.toggle_pin();
        }
    });
    let group = button("", Some("Group"), "Put the selected tab in a new group");
    if store.is_some() {
        group.set_sensitive(false);
        group.set_tooltip_text(Some("Groups need headers outside the model"));
    }
    let m = Rc::downgrade(&me);
    group.connect_clicked(move |_| {
        if let Some(me) = m.upgrade() {
            me.group_selected();
        }
    });
    let attention = button("", Some("Ping"), "Mark the tab furthest out of sight as wanting attention");
    let m = Rc::downgrade(&me);
    attention.connect_clicked(move |_| {
        if let Some(me) = m.upgrade() {
            me.ping();
        }
    });
    let join = button("", Some("Join"), "Join the selected tabs, or the active tab and the next (Ctrl+J)");
    let m = Rc::downgrade(&me);
    join.connect_clicked(move |_| {
        if let Some(me) = m.upgrade() {
            me.join_selected();
        }
    });
    let unjoin = button("", Some("Unjoin"), "Take the active tab's joined tabs apart (Ctrl+Shift+J)");
    let m = Rc::downgrade(&me);
    unjoin.connect_clicked(move |_| {
        if let Some(me) = m.upgrade() {
            me.unjoin();
        }
    });
    let m = Rc::downgrade(&me);
    multiple.connect_toggled(move |b| {
        if let Some(me) = m.upgrade()
            && (me.container.selection_mode() == gtk::SelectionMode::Multiple) != b.is_active()
        {
            me.set_multiple(b.is_active());
        }
    });
    let natural = gtk::ToggleButton::builder().label("Natural widths").tooltip_text("Size tabs by their titles").build();
    natural.bind_property("active", &tabs, "homogeneous").invert_boolean().sync_create().build();
    let another = button("window-new-symbolic", None, "New window (drag tabs between them)");
    let (a, w) = (app.clone(), windows.clone());
    another.connect_clicked(move |_| {
        let other = new_window(&a, &w, false);
        if let Some(first) = w.borrow().first() {
            other.set_multiple(first.multiple.is_active());
        }
        let (t, i) = next_title();
        other.open_tab(&t, i, None, true);
        other.window.present();
    });
    header.pack_start(&open);
    header.pack_start(&pin);
    header.pack_start(&group);
    header.pack_start(&attention);
    header.pack_start(&join);
    header.pack_start(&unjoin);
    header.pack_end(&another);
    header.pack_end(&natural);
    header.pack_end(&multiple);

    // The active tab shows its page.
    let m = Rc::downgrade(&me);
    tabs.connect_active_tab_notify(move |tabs| {
        let Some(me) = m.upgrade() else { return };
        let Some(active) = tabs.active_tab() else { return };
        if let Some(page) = active.child().and_then(|t| me.page_of(&t)) {
            me.stack.set_visible_child(&page);
        }
        // Seen: it no longer needs attention.
        active.set_needs_attention(false);
    });
    let m = Rc::downgrade(&me);
    container.connect_selected_children_changed(move |_| {
        if let Some(me) = m.upgrade() {
            me.update_state();
        }
    });
    // Pinning a joined tab pins its unit: titles show as they should.
    let m = Rc::downgrade(&me);
    tabs.connect_tab_link_changed(move |_, _| {
        if let Some(me) = m.upgrade() {
            me.show_pinned();
        }
    });
    // Which group a tab is in, for screen readers, as Chrome's tab names say it.
    tabs.connect_tab_group_changed(|tabs, item| {
        let text = tabs.tab_group(item).map(|g| format!("Part of group {}", g.title())).unwrap_or_default();
        item.update_property(&[gtk::accessible::Property::Description(&text)]);
    });
    // A group header collapses or opens its group.
    let m = Rc::downgrade(&me);
    container.connect_child_activated(move |_, item| {
        let Some(me) = m.upgrade() else { return };
        if let Some(group) = me.tabs.group_header_of(item) {
            group.set_collapsed(!group.collapsed());
        }
    });
    let m = Rc::downgrade(&me);
    tabs.connect_close_request(move |_, item| {
        if let (Some(me), Some(tab)) = (m.upgrade(), item.child()) {
            me.close_tab(&tab);
        }
    });
    let m = Rc::downgrade(&me);
    container.connect_drag_out(move |_, item, x, y| {
        probe(|| "drag-out".into());
        if let Some(me) = m.upgrade() {
            me.drag_out(item, x, y);
        }
    });
    let m = Rc::downgrade(&me);
    tabs.connect_resize_frozen_notify(move |_| {
        if let Some(me) = m.upgrade() {
            me.update_state();
        }
    });
    let m = Rc::downgrade(&me);
    scrolled.hadjustment().connect_upper_notify(move |_| {
        if let Some(me) = m.upgrade() {
            me.update_state();
        }
    });

    // A tab dragged over this strip (from this or another window) makes room where it
    // hovers and stays there when dropped.
    // Only this app's own tab type: text or files from elsewhere aren't tabs.
    let drop = gtk::DropTarget::new(TabDrag::static_type(), gdk::DragAction::MOVE);
    let m = Rc::downgrade(&me);
    drop.connect_enter(move |_, x, y| match m.upgrade() {
        Some(me) if me.drop_enter(x, y) => gdk::DragAction::MOVE,
        _ => gdk::DragAction::empty(),
    });
    let m = Rc::downgrade(&me);
    drop.connect_motion(move |_, x, y| {
        let Some(me) = m.upgrade() else { return gdk::DragAction::empty() };
        if me.container.drop_child().is_none() {
            return gdk::DragAction::empty();
        }
        me.drop_motion(x, y);
        gdk::DragAction::MOVE
    });
    let m = Rc::downgrade(&me);
    drop.connect_leave(move |_| {
        if let Some(me) = m.upgrade() {
            me.drop_leave();
        }
    });
    let m = Rc::downgrade(&me);
    drop.connect_drop(move |_, value, _, _| {
        // The tabs dropped are the ones this app is dragging (the drag state has the rest).
        let Ok(TabDrag { title }) = value.get::<TabDrag>() else { return false };
        if DRAG.with_borrow(|d| d.as_ref().is_none_or(|d| d.lead_title() != title)) {
            return false;
        }
        m.upgrade().is_some_and(|me| me.drop_done())
    });
    scrolled.add_controller(drop);

    // Ctrl+T and Ctrl+W, as in a browser.
    let keys = gtk::ShortcutController::new();
    keys.set_scope(gtk::ShortcutScope::Managed);
    let m = Rc::downgrade(&me);
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>t"),
        Some(gtk::CallbackAction::new(move |_, _| {
            if let Some(me) = m.upgrade() {
                let (t, i) = next_title();
                me.open_tab(&t, i, None, true);
            }
            glib::Propagation::Stop
        })),
    ));
    // Ctrl+W closes every selected tab, as a browser does.
    let m = Rc::downgrade(&me);
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>w"),
        Some(gtk::CallbackAction::new(move |_, _| {
            if let Some(me) = m.upgrade() {
                for tab in me.selected_tabs() {
                    me.close_tab(&tab);
                }
            }
            glib::Propagation::Stop
        })),
    ));
    for (trigger, unjoin) in [("<Control>j", false), ("<Control><Shift>j", true)] {
        let m = Rc::downgrade(&me);
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string(trigger),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(me) = m.upgrade() {
                    if unjoin { me.unjoin() } else { me.join_selected() }
                }
                glib::Propagation::Stop
            })),
        ));
    }
    window.add_controller(keys);

    let bar = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    bar.append(&header);
    bar.append(&scrolled);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&bar);
    view.set_content(Some(&stack));
    view.add_bottom_bar(&state);
    // Above everything, so a tab flying back from below the strip isn't cut off by it.
    let layer = TransitionLayer::new();
    layer.set_child(Some(&view));
    window.set_content(Some(&layer));
    let (w, m) = (windows.clone(), me.clone());
    window.connect_close_request(move |_| {
        w.borrow_mut().retain(|x| !Rc::ptr_eq(x, &m));
        glib::Propagation::Proceed
    });
    me
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = std::env::var_os("SMTH_TABS").is_some();
    SCRIPTED.set(scripted);
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Tabs").flags(flags).build();
    app.connect_activate(|app| {
        gtk_smth_demos::toggles::reduced_motion_from_env();
        if std::env::var_os("SMTH_RTL").is_some() {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
        if let Some(display) = gdk::Display::default() {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(CSS);
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        let windows: Rc<RefCell<Vec<Rc<Window>>>> = Rc::default();
        let w = new_window(app, &windows, true);
        w.set_multiple(std::env::var_os("SMTH_TABS_MULTIPLE").is_some());
        for _ in 0..5 {
            let (t, i) = next_title();
            w.open_tab(&t, i, None, false);
        }
        if let Some(first) = w.container.child_at_index(0) {
            w.tabs.set_active_tab(&first);
        }
        let slow = gtk_smth_demos::toggles::SlowStart::from_env();
        let c = w.container.clone();
        slow.watch(&w.container, move || c.is_animating());
        if let Some(path) = std::env::var_os("SMTH_TABS") {
            script(app, &w, path.into());
        }
        probe_tabs(&w, &windows);
        w.window.present();
    });
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}

/// `SMTH_TABS_PROBE`: print a line for whoever drives the tabs from outside.
fn probe(line: impl FnOnce() -> String) {
    use std::io::Write;
    if std::env::var_os("SMTH_TABS_PROBE").is_some() {
        println!("probe: {}", line());
        let _ = std::io::stdout().flush();
    }
}

/// `SMTH_TABS_PROBE`: the first window maximized, where its tabs are (window coordinates),
/// where the pointer goes and how many tabs every window has, printed as they change.
/// `SMTH_TABS_PROBE=2` opens a second window over it, which reports the pointer as
/// `pointer2` (and `drag-pointer2` during a drag and drop).
fn probe_tabs(w: &Rc<Window>, windows: &Rc<RefCell<Vec<Rc<Window>>>>) {
    let Some(mode) = std::env::var_os("SMTH_TABS_PROBE") else { return };
    w.window.maximize();
    probe_pointer(&w.window, "");
    if mode == "2" {
        // Once the first is up, so the window manager puts this one above it.
        let (app, windows) = (w.app.clone(), windows.clone());
        glib::timeout_add_local_once(Duration::from_millis(800), move || {
            let second = new_window(&app, &windows, false);
            second.window.set_default_size(560, 360);
            probe_pointer(&second.window, "2");
            second.window.present();
        });
    }
    let (first, windows) = (Rc::downgrade(w), Rc::downgrade(windows));
    let last = RefCell::new(String::new());
    glib::timeout_add_local(Duration::from_millis(200), move || {
        let (Some(w), Some(windows)) = (first.upgrade(), windows.upgrade()) else { return glib::ControlFlow::Break };
        let counts: Vec<String> = windows.borrow().iter().map(|w| w.container.layout_children().len().to_string()).collect();
        let mut lines = vec![format!("windows {} calm {}", counts.join(" "), !w.container.is_animating())];
        for (n, (tab, r)) in w.container.layout_children().iter().zip(w.container.final_rects()).enumerate() {
            let Some(r) = r else { continue };
            let Some(p) = w.container.compute_point(&w.window, &gtk::graphene::Point::new(r.x as f32, r.y as f32)) else { continue };
            lines.push(format!("tab {n} {:.0} {:.0} {:.0} {:.0} {}", p.x(), p.y(), r.w, r.h, tab_parts(tab).1));
        }
        let text = lines.join("\n");
        if *last.borrow() != text {
            for l in &lines {
                probe(|| l.clone());
            }
            probe(|| "geometry end".into());
            last.replace(text);
        }
        glib::ControlFlow::Continue
    });
}

/// `SMTH_TABS_PROBE`: report where the pointer goes over `window`, also during a drag and
/// drop (`pointer<suffix>`, `drag-pointer<suffix>`).
fn probe_pointer(window: &adw::ApplicationWindow, suffix: &'static str) {
    let motion = gtk::EventControllerMotion::new();
    motion.connect_motion(move |_, x, y| probe(|| format!("pointer{suffix} {x:.0} {y:.0}")));
    window.add_controller(motion);
    let drop_motion = gtk::DropControllerMotion::new();
    drop_motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    drop_motion.connect_motion(move |_, x, y| probe(|| format!("drag-pointer{suffix} {x:.0} {y:.0}")));
    window.add_controller(drop_motion);
}

/// Where tab `n` is drawn, in the scrolled window's coordinates (on screen).
fn on_screen(w: &Window, n: usize) -> f64 {
    let Some(item) = w.container.child_at_index(n) else { return f64::NAN };
    let r = w.container.drawn_placement(&item).map(|p| p.rect).unwrap_or_default();
    w.container.compute_point(&w.scrolled, &gtk::graphene::Point::new(r.x as f32, 0.0)).map_or(f64::NAN, |p| p.x() as f64)
}

/// Along the strip's order: 1.0 left to right, -1.0 right to left.
fn forward(w: &Window) -> f64 {
    if w.container.direction() == gtk::TextDirection::Rtl { -1.0 } else { 1.0 }
}

/// The scroll position that shows the start of the strip (its first tabs), or its end.
fn scroll_start(w: &Window) -> f64 {
    let h = w.scrolled.hadjustment();
    if forward(w) > 0.0 { 0.0 } else { h.upper() - h.page_size() }
}

fn scroll_end(w: &Window) -> f64 {
    let h = w.scrolled.hadjustment();
    if forward(w) > 0.0 { h.upper() - h.page_size() } else { 0.0 }
}

/// A point just inside a tab's start edge (its left, right to left its right), in the
/// scrolled window's coordinates.
fn near_start(w: &Window, n: usize) -> (f64, f64) {
    let r = w.container.final_rects()[n].unwrap();
    let x = if forward(w) > 0.0 { r.x + 10.0 } else { r.x + r.w - 10.0 };
    let p = w.container.compute_point(&w.scrolled, &gtk::graphene::Point::new(x as f32, (r.y + 10.0) as f32)).unwrap();
    (p.x() as f64, p.y() as f64)
}

/// A tab's title (its tooltip).
fn title_of(item: &AnimatedContainerItem) -> String {
    item.child().and_then(|t| t.tooltip_text()).map(|t| t.to_string()).unwrap_or_default()
}

/// The tab titled `title`.
fn find_tab(w: &Window, title: &str) -> Option<AnimatedContainerItem> {
    w.container.layout_children_items().into_iter().find(|i| title_of(i) == title)
}

/// The middle of a tab's place (container coordinates).
fn centre_of(w: &Window, item: &AnimatedContainerItem) -> Option<(f64, f64)> {
    let n = w.container.layout_children_items().iter().position(|i| i == item)?;
    w.container.final_rects()[n].map(|r| (r.x + r.w / 2.0, r.y + r.h / 2.0))
}

/// The tabs titled `titles` are in the strip side by side, in that order.
fn side_by_side(w: &Window, titles: &[String]) -> bool {
    let all: Vec<String> = w.container.layout_children_items().iter().map(title_of).collect();
    let at: Vec<Option<usize>> = titles.iter().map(|t| all.iter().position(|a| a == t)).collect();
    !titles.is_empty() && at.iter().all(Option::is_some) && at.windows(2).all(|p| p[1] == p[0].map(|a| a + 1))
}

/// The tabs titled `titles` are one unit of joined tabs, and only they.
fn joined(w: &Window, titles: &[String]) -> bool {
    let Some(link) = find_tab(w, &titles[0]).and_then(|i| w.tabs.tab_link(&i)) else { return false };
    w.tabs.linked_tabs(&link).iter().map(title_of).collect::<Vec<_>>() == titles
}

/// The tabs a drag carries are measured from the run's left edge, in the strip's order
/// along it (right to left: the first on the right), and the drag's picture shows each
/// at its place: what a cancelled drag's tabs fly back from (`DragReturn::departure_part`).
fn run_laid_out(w: &Window, tabs: &[DraggedTab]) -> bool {
    let offsets: Vec<f64> = tabs.iter().map(|t| t.offset).collect();
    let in_order = offsets.windows(2).all(|p| (p[1] - p[0]) * forward(w) > 0.0);
    let from_left = offsets.iter().copied().fold(f64::INFINITY, f64::min).abs() < 0.5;
    let (picture, _) = drag_picture(tabs, 34.0);
    let (_, width, _, _) = picture.measure(gtk::Orientation::Horizontal, -1);
    let (_, height, _, _) = picture.measure(gtk::Orientation::Vertical, width);
    picture.allocate(width, height, -1, None);
    let mut pane = picture.first_child();
    let mut placed = 0;
    while let Some(p) = pane {
        let title = p.first_child().and_then(|t| t.tooltip_text()).map(|t| t.to_string()).unwrap_or_default();
        let x = p.compute_bounds(&picture).map_or(f64::NAN, |b| b.x() as f64);
        if tabs.iter().any(|t| t.title == title && (t.offset - x).abs() < 1.5) {
            placed += 1;
        }
        pane = p.next_sibling();
    }
    in_order && from_left && placed == tabs.len()
}

fn next_drag_id() -> u64 {
    let id = DRAG_ID.get() + 1;
    DRAG_ID.set(id);
    id
}

/// Take the drag state if it is still drag and drop `id`'s (not ended by a drop, nor
/// replaced by a later drag).
fn take_drag(id: u64) -> Option<CurrentDrag> {
    DRAG.with_borrow_mut(|d| if d.as_ref().is_some_and(|d| d.id == id) { d.take() } else { None })
}

/// The drag state a real drag out of a strip sets up, for the scripted tour.
fn pretend_drag(tabs: Vec<DraggedTab>, lead: usize, window: &adw::ApplicationWindow) {
    let source_width = run_width(&tabs);
    let width = TimedAnimation::new(window, source_width);
    DRAG.with_borrow_mut(|d| *d = Some(CurrentDrag { id: next_drag_id(), tabs, lead, hotspot: (60.0, 15.0), width, source_width, back: None }));
}

/// The picture under the pointer while tabs are dragged: each like its tab, side by side
/// as on the strip (joined ones underlined), and the animation of its whole width, which
/// scales them all. The tabs are placed from the left by their offsets (a left margin
/// each), so the picture and its panes are left to right whatever the text direction; the
/// tab in each pane is not.
fn drag_picture(tabs: &[DraggedTab], height: f64) -> (gtk::Box, TimedAnimation<f64>) {
    let picture = gtk::Box::builder().css_classes(["drag-run"]).build();
    picture.set_direction(gtk::TextDirection::Ltr);
    let total = run_width(tabs);
    let mut panes = Vec::new();
    let mut end = 0.0;
    let mut by_place: Vec<&DraggedTab> = tabs.iter().collect();
    by_place.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    for t in by_place {
        let pane = gtk::Box::builder().css_classes(["drag-tab"]).build();
        pane.set_direction(gtk::TextDirection::Ltr);
        if t.unit.is_some() {
            pane.add_css_class("linked");
        }
        let inner = tab_widget(&t.title, &t.icon);
        inner.set_hexpand(true);
        // The drag icon takes its child's natural size: a title asking for its full width
        // would make the picture wider than the tab was. It gets the width it is given.
        if let Some(label) = find_label(inner.upcast_ref()) {
            label.set_max_width_chars(label.width_chars());
        }
        pane.append(&inner);
        pane.set_size_request(t.width.round() as i32, height as i32);
        let gap = (t.offset - end).max(0.0);
        pane.set_margin_start(gap.round() as i32);
        end = t.offset + t.width;
        picture.append(&pane);
        panes.push((pane, gap, t.width));
    }
    let width = TimedAnimation::new(&picture, total);
    width.set_params(TimedParams::new(0.2, Easing::EASE));
    width.connect_value_changed(move |w| {
        let scale = if total > 0.0 { w / total } else { 1.0 };
        for (pane, gap, width) in &panes {
            pane.set_margin_start((gap * scale).round() as i32);
            pane.set_size_request((width * scale).round() as i32, -1);
        }
    });
    (picture, width)
}

fn capture(window: &adw::ApplicationWindow, name: &str) {
    let Some(dir) = std::env::var_os("SMTH_CAPTURE") else { return };
    let path = std::path::Path::new(&dir).join(name);
    let w = window.clone();
    let id: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let i = id.clone();
    let Some(clock) = window.frame_clock() else { return };
    *id.borrow_mut() = Some(clock.connect_after_paint(move |clock| {
        if let Some(id) = i.borrow_mut().take() {
            clock.disconnect(id);
        }
        let paintable = gtk::WidgetPaintable::new(Some(&w));
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, w.width() as f64, w.height() as f64);
        if let (Some(node), Some(renderer)) = (snapshot.to_node(), w.renderer())
            && let Err(err) = renderer.render_texture(&node, None).save_to_png(&path)
        {
            eprintln!("capture failed: {err}");
        }
    }));
    window.queue_draw();
}

/// The scripted tour: open tabs until the strip scrolls, select the last (it scrolls
/// there), close two with the pointer held over the strip (widths held), let go, pin one,
/// group two and collapse the group, drag a tab past the group, move one with the
/// keyboard, drag tabs between windows; then select two tabs (multiple selection), join
/// them, drag them with a third, drop all three on the other window, drag the joined
/// ones out and back, unjoin them; and check each step.
fn script(app: &adw::Application, w: &Rc<Window>, path: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    // Steps at their times on an idle machine; checks wait for their condition and the
    // steps after them wait too (see `gtk_smth_demos::tour`).
    let tour = gtk_smth_demos::tour::Tour::new(800);
    let at = |ms: u64, f: Box<dyn Fn()>| tour.at(ms, f);
    let shot = |ms: u64, name: &'static str| {
        let window = w.window.clone();
        at(ms, Box::new(move || capture(&window, name)));
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path.as_os_str() != "-" {
        let (r, window) = (recorder.clone(), w.window.clone());
        at(0, Box::new(move || match Recorder::start(&window, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        }));
    }
    let titles = |w: &Window| -> Vec<String> {
        w.container
            .layout_children()
            .iter()
            .map(|t| t.tooltip_text().map(|s| s.to_string()).unwrap_or_else(|| "(header)".into()))
            .collect()
    };
    let report = |ms: u64, what: &'static str| {
        let w = w.clone();
        at(ms, Box::new(move || {
            let c = &w.container;
            let widths: Vec<String> = c.final_rects().iter().map(|r| r.map_or("-".into(), |r| format!("{:.0}", r.w))).collect();
            let h = w.scrolled.hadjustment();
            println!(
                "{what}: {} children [{}], widths [{}], frozen {}, scroll {:.0} of {:.0} (page {:.0}), animating {}",
                c.layout_children().len(),
                titles(&w).join(", "),
                widths.join(" "),
                w.tabs.resize_frozen(),
                h.value(),
                h.upper(),
                h.page_size(),
                c.is_animating()
            );
        }));
    };
    shot(100, "01-five-tabs.png");
    report(150, "start");
    // Open tabs until they shrink and the strip scrolls.
    for k in 0..9 {
        let w = w.clone();
        at(300 + k * 120, Box::new(move || {
            let (t, i) = next_title();
            w.open_tab(&t, i, None, false);
        }));
    }
    shot(400, "02-opening.png");
    report(1700, "many tabs");
    let check = |ms: u64, what: &'static str, f: Box<dyn Fn(&Window) -> bool>| {
        let w = w.clone();
        tour.check(ms, what, move || f(&w));
    };
    check(1750, "the strip scrolls", Box::new(|w| w.scrolled.hadjustment().upper() > w.scrolled.hadjustment().page_size() + 1.0));
    // Select the last: it scrolls into view, smoothly.
    let ww = w.clone();
    at(1900, Box::new(move || {
        if let Some(last) = ww.container.child_at_index(ww.container.layout_children().len() - 1) {
            ww.container.select_child(&last);
        }
    }));
    shot(1980, "03-scrolling-to-selected.png");
    check(2600, "scrolled to the end", Box::new(|w| {
        let h = w.scrolled.hadjustment();
        (h.value() - scroll_end(w)).abs() <= 1.0
    }));
    // Close two with the pointer over the strip: widths held.
    let ww = w.clone();
    at(2800, Box::new(move || {
        ww.tabs.set_pointer_inside(true);
        let tab = ww.container.layout_children()[3].clone();
        ww.close_tab(&tab);
    }));
    shot(2880, "04-closing-held.png");
    let ww = w.clone();
    at(3300, Box::new(move || {
        let tab = ww.container.layout_children()[3].clone();
        ww.close_tab(&tab);
    }));
    report(3800, "closed two with the pointer");
    check(3850, "widths held", Box::new(|w| w.tabs.resize_frozen()));
    let ww = w.clone();
    at(4000, Box::new(move || ww.tabs.set_pointer_inside(false)));
    shot(4080, "05-pointer-left.png");
    report(4700, "pointer left");
    // Back to the start, pin the first tab.
    let ww = w.clone();
    at(4900, Box::new(move || {
        let second = ww.container.child_at_index(2).unwrap();
        ww.container.select_child(&second);
        ww.toggle_pin();
    }));
    shot(5000, "06-pinning.png");
    report(5700, "pinned");
    check(5750, "the pinned tab is first", Box::new(|w| w.tabs.is_tab_pinned(&w.container.layout_children()[0])));
    // Group the selected tab and the next one, then collapse the group.
    let ww = w.clone();
    at(5900, Box::new(move || {
        let third = ww.container.child_at_index(3).unwrap();
        ww.container.select_child(&third);
        ww.group_selected();
    }));
    let model = w.store.is_some();
    if model {
        println!("(a model-bound strip: the group steps are skipped)");
    }
    let ww = w.clone();
    at(6500, Box::new(move || {
        if model {
            return;
        }
        let children = ww.container.layout_children();
        let header = children.iter().find(|c| ww.tabs.group_header_of(*c).is_some()).cloned().unwrap();
        let group = ww.tabs.group_header_of(&header).unwrap();
        let k = children.iter().position(|c| c == &header).unwrap();
        // The tab after the group joins it.
        if let Some(next) = children.get(k + 2) {
            ww.tabs.set_tab_group(next, Some(&group));
        }
    }));
    shot(6900, "07-group.png");
    report(7000, "grouped");
    let ww = w.clone();
    at(7200, Box::new(move || {
        if model {
            return;
        }
        let header = ww.container.layout_children().into_iter().find(|c| ww.tabs.group_header_of(c).is_some()).unwrap();
        ww.tabs.group_header_of(&header).unwrap().set_collapsed(true);
    }));
    shot(7280, "08-collapsing.png");
    report(7900, "collapsed");
    check(7950, "two tabs hidden", Box::new(move |w| model || w.container.layout_children_items().iter().filter(|i| i.is_hidden_by_layout()).count() == 2));
    // Drag the first unpinned tab right past the group (a live drag, the others glide),
    // scrolled to the start so it is in view.
    let ww = w.clone();
    at(8000, Box::new(move || ww.scrolled.hadjustment().set_value(scroll_start(&ww))));
    let ww = w.clone();
    at(8200, Box::new(move || {
        let c = &ww.container;
        let r = c.final_rects()[1].unwrap();
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let f = forward(&ww);
        c.script_drag_begin((x, y));
        for step in 1..=24 {
            let c = c.clone();
            glib::timeout_add_local_once(Duration::from_millis(step * 25), move || c.script_drag_to((x + f * step as f64 * 12.0, y + 6.0)));
        }
        let c = c.clone();
        glib::timeout_add_local_once(Duration::from_millis(700), move || c.script_drag_end(true));
    }));
    shot(8500, "09-dragging.png");
    report(9500, "dragged past the group");
    // Open the group again; move the selected tab with the keyboard.
    let ww = w.clone();
    at(9700, Box::new(move || {
        if model {
            return;
        }
        let header = ww.container.layout_children().into_iter().find(|c| ww.tabs.group_header_of(c).is_some()).unwrap();
        ww.tabs.group_header_of(&header).unwrap().set_collapsed(false);
    }));
    let ww = w.clone();
    at(10300, Box::new(move || {
        let last = ww.container.child_at_index(ww.container.layout_children().len() - 1).unwrap();
        ww.container.select_child(&last);
        ww.container.reorder_step(&last, Navigation::PageBackward);
    }));
    shot(10400, "10-keyboard-move.png");
    report(11000, "moved with the keyboard");
    // Scrolled to the start and then the end: the pinned tab stays where it is, the
    // others scroll under it and fade at the edges.
    let pinned_x: Rc<Cell<f64>> = Rc::default();
    let (ww, px) = (w.clone(), pinned_x.clone());
    at(11100, Box::new(move || {
        ww.scrolled.hadjustment().set_value(scroll_start(&ww));
        let (ww, px) = (ww.clone(), px.clone());
        glib::timeout_add_local_once(Duration::from_millis(100), move || px.set(on_screen(&ww, 0)));
    }));
    let ww = w.clone();
    at(11400, Box::new(move || {
        ww.scrolled.hadjustment().set_value(scroll_end(&ww));
    }));
    shot(11500, "11-pinned-stays.png");
    let px = pinned_x.clone();
    check(11600, "the pinned tab stays put while the others scroll", Box::new(move |w| (on_screen(w, 0) - px.get()).abs() < 0.5 && (w.scrolled.hadjustment().value() - scroll_start(w)).abs() > 50.0));
    // A tab out of sight asks for attention: a mark at the view's edge.
    let ww = w.clone();
    at(11800, Box::new(move || ww.ping()));
    shot(12200, "12-attention.png");
    check(12300, "a tab out of sight needs attention", Box::new(|w| {
        let area = w.container.visible_area();
        let rects = w.container.final_rects();
        w.container
            .layout_children_items()
            .iter()
            .zip(rects)
            .any(|(i, r)| i.needs_attention() && r.is_some_and(|r| r.x + r.w / 2.0 < area.x || r.x + r.w / 2.0 > area.x + area.w))
    }));
    // Another window, and a tab dragged over its strip (the drag and drop's enter, motion
    // and drop, without a real pointer): the others glide apart for it, it follows the
    // pointer, and it stays where it is dropped. A second one leaves again.
    let other: Rc<RefCell<Option<Rc<Window>>>> = Rc::default();
    let (o, a, ws) = (other.clone(), app.clone(), w.windows.clone());
    at(12500, Box::new(move || {
        let w2 = new_window(&a, &ws, false);
        for _ in 0..4 {
            let (t, i) = next_title();
            w2.open_tab(&t, i, None, false);
        }
        w2.window.present();
        *o.borrow_mut() = Some(w2);
    }));
    let o = other.clone();
    at(13100, Box::new(move || {
        let Some(w2) = o.borrow().clone() else { return };
        pretend_drag(DraggedTab::alone("Dragged in", "mail-unread-symbolic"), 0, &w2.window);
        let (x, y) = near_start(&w2, 1);
        let f = forward(&w2);
        w2.drop_enter(x, y);
        for step in 1..=16 {
            let w2 = w2.clone();
            glib::timeout_add_local_once(Duration::from_millis(step * 25), move || w2.drop_motion(x + f * step as f64 * 15.0, y));
        }
        let w2c = w2.clone();
        glib::timeout_add_local_once(Duration::from_millis(250), move || capture(&w2c.window, "13-drop-placeholder.png"));
        glib::timeout_add_local_once(Duration::from_millis(600), move || {
            w2.drop_done();
            DRAG.with_borrow_mut(|d| d.take());
        });
    }));
    let o = other.clone();
    check(14100, "the tab dragged in stays", Box::new(move |_| {
        o.borrow().as_ref().is_some_and(|w2| w2.container.layout_children().iter().any(|t| t.tooltip_text().as_deref() == Some("Dragged in")))
    }));
    let o = other.clone();
    at(14200, Box::new(move || {
        let Some(w2) = o.borrow().clone() else { return };
        pretend_drag(DraggedTab::alone("Passing by", "folder-music-symbolic"), 0, &w2.window);
        let (x, y) = near_start(&w2, 2);
        w2.drop_enter(x, y);
        glib::timeout_add_local_once(Duration::from_millis(300), move || {
            w2.drop_leave();
            DRAG.with_borrow_mut(|d| d.take());
        });
    }));
    let o = other.clone();
    check(15000, "a tab that only passes by leaves no trace", Box::new(move |_| {
        o.borrow().as_ref().is_some_and(|w2| w2.container.layout_children().len() == 5 && w2.container.n_fading() == 0)
    }));
    // The source side of a drag out: a tab dragged well off the strip leaves it (here
    // without a real drag and drop); the strip scrolls back by half the tab and holds the
    // widths, as `AdwTabBox` does. Cancelled (Escape), it comes back and into view.
    let scroll_before: Rc<Cell<(f64, f64)>> = Rc::default();
    let dragged: Rc<RefCell<String>> = Rc::default();
    let (ww, sb, dt) = (w.clone(), scroll_before.clone(), dragged.clone());
    at(15200, Box::new(move || {
        let h = ww.scrolled.hadjustment();
        h.set_value(((h.upper() - h.page_size()) / 2.0).round());
        let (ww, sb, dt) = (ww.clone(), sb.clone(), dt.clone());
        glib::timeout_add_local_once(Duration::from_millis(100), move || {
            let c = &ww.container;
            let area = c.visible_area();
            let items = c.layout_children_items();
            let rects = c.final_rects();
            let Some(k) = (0..items.len()).find(|&k| {
                !ww.tabs.is_tab_pinned(&items[k]) && rects[k].is_some_and(|r| r.x > area.x + 20.0 && r.x + r.w < area.x + area.w - 20.0)
            }) else {
                return;
            };
            let r = rects[k].unwrap();
            let half = (items[k].measure(gtk::Orientation::Horizontal, -1).1 / 2) as f64;
            sb.set((ww.scrolled.hadjustment().value(), half));
            *dt.borrow_mut() = items[k].child().and_then(|t| t.tooltip_text()).map(|t| t.to_string()).unwrap_or_default();
            let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            c.script_drag_begin((x, y));
            for step in 1..=12 {
                let c = c.clone();
                glib::timeout_add_local_once(Duration::from_millis(step * 25), move || {
                    let p = (x + step as f64 * 2.0, y + step as f64 * 12.0);
                    c.script_drag_to(p);
                    // Once it is a drag and drop, where the window's pointer watch would
                    // see it (no real pointer here).
                    DRAG.with_borrow(|d| {
                        if let Some(back) = d.as_ref().and_then(|d| d.back.as_ref()) {
                            back.moved(&c, p.0, p.1);
                        }
                    });
                });
            }
        });
    }));
    shot(15700, "14-dragged-out.png");
    report(15900, "dragged out");
    let sb = scroll_before.clone();
    check(15950, "the source strip scrolled back by half the tab", Box::new(move |w| {
        // Towards the start: right to left, to the right.
        let (before, half) = sb.get();
        let h = w.scrolled.hadjustment();
        let to = (before - forward(w) * half).clamp(0.0, h.upper() - h.page_size());
        half > 0.0 && (h.value() - to).abs() < 1.0
    }));
    check(15960, "the widths held while it is out", Box::new(|w| w.tabs.resize_frozen()));
    // Escape: it flies back from where the pointer let it go (not grown in at its place).
    let (ww, dt, t) = (w.clone(), dragged.clone(), tour.clone());
    at(16100, Box::new(move || {
        let held = DRAG.with_borrow(|d| d.as_ref().and_then(|d| d.back.as_ref()).map(|b| b.bounds()));
        if let Some(cancel) = CANCEL_DRAG.with_borrow_mut(|c| c.take()) {
            cancel();
        }
        let title = dt.borrow().clone();
        let tab = ww.container.layout_children().into_iter().find(|t| t.tooltip_text().is_some_and(|t| t == title));
        let (Some(tab), Some(held), Some(clock)) = (tab, held, ww.window.frame_clock()) else {
            t.report("cancelled: it flies back from where it was let go", false);
            return;
        };
        let full = gtk_smth::motion::level(&ww.window) == gtk_smth::motion::MotionLevel::Full;
        let id: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
        let (i, c, t) = (id.clone(), ww.container.clone(), t.clone());
        *id.borrow_mut() = Some(clock.connect_after_paint(move |clock| {
            let Some(r) = c.drawn_placement(&tab).map(|p| p.rect).filter(|r| r.w > 0.0) else { return };
            if let Some(id) = i.borrow_mut().take() {
                clock.disconnect(id);
            }
            let ok = if full { c.is_flying(&tab) && (r.x - held.x).abs() < 30.0 && (r.y - held.y).abs() < 30.0 } else { !c.is_flying(&tab) };
            t.report(&format!("cancelled: it flies back from where it was let go ({:.0}, {:.0}; let go at {:.0}, {:.0})", r.x, r.y, held.x, held.y), ok);
        }));
    }));
    shot(16200, "15-drag-cancelled.png");
    report(16700, "drag out cancelled");
    let dt = dragged.clone();
    check(16750, "it came back, in view", Box::new(move |w| {
        let area = w.container.visible_area();
        let title = dt.borrow().clone();
        let back = w.container.layout_children_items().into_iter().zip(w.container.final_rects()).find(|(i, _)| {
            i.child().and_then(|t| t.tooltip_text()).is_some_and(|t| t == title)
        });
        !title.is_empty() && back.is_some_and(|(_, r)| r.is_some_and(|r| r.x >= area.x - 0.5 && r.x + r.w <= area.x + area.w + 0.5))
    }));
    // Multiple selection, as in a browser: a click selects a tab, Ctrl+click a second
    // one; Join puts them side by side, joined.
    let unit: Rc<RefCell<Vec<String>>> = Rc::default();
    let extra: Rc<RefCell<String>> = Rc::default();
    let (ww, u, e) = (w.clone(), unit.clone(), extra.clone());
    let ww2 = w.clone();
    at(16900, Box::new(move || {
        ww2.set_multiple(true);
        ww2.scrolled.hadjustment().set_value(scroll_start(&ww2));
    }));
    at(17100, Box::new(move || {
        let c = &ww.container;
        // Tabs of their own, not pinned, in no group.
        let free: Vec<AnimatedContainerItem> = c
            .layout_children_items()
            .into_iter()
            .filter(|i| ww.tabs.group_header_of(i).is_none() && !ww.tabs.is_tab_pinned(i) && ww.tabs.tab_group(i).is_none() && !i.is_hidden_by_layout())
            .collect();
        if free.len() < 5 {
            return;
        }
        *u.borrow_mut() = vec![title_of(&free[0]), title_of(&free[2])];
        *e.borrow_mut() = title_of(&free[4]);
        let (x, y) = centre_of(&ww, &free[0]).unwrap();
        c.script_click(x, y, 1, gdk::ModifierType::empty());
        let (x, y) = centre_of(&ww, &free[2]).unwrap();
        c.script_click(x, y, 1, gdk::ModifierType::CONTROL_MASK);
    }));
    let u = unit.clone();
    check(17300, "Ctrl+click selects a second tab, which is active", Box::new(move |w| {
        let u = u.borrow();
        let selected: Vec<String> = w.tabs.selected_tabs().iter().map(title_of).collect();
        !u.is_empty()
            && selected == *u
            && w.tabs.active_tab().is_some_and(|a| title_of(&a) == u[1])
            && find_tab(w, &u[0]).is_some_and(|i| i.has_css_class("tab-selected"))
    }));
    let ww = w.clone();
    at(17400, Box::new(move || ww.join_selected()));
    shot(17700, "16-joined.png");
    let u = unit.clone();
    check(17800, "the selected tabs joined, side by side and drawn as one", Box::new(move |w| {
        let u = u.borrow();
        let ends = find_tab(w, &u[0]).is_some_and(|i| i.has_css_class("linked-start")) && find_tab(w, &u[1]).is_some_and(|i| i.has_css_class("linked-end"));
        joined(w, &u) && side_by_side(w, &u) && ends && !w.container.is_animating()
    }));
    // Select the unit and one more tab, and drag them by the unit's first tab: they
    // gather beside it and move as one.
    let most: Rc<Cell<usize>> = Rc::default();
    let (ww, u, e, mx) = (w.clone(), unit.clone(), extra.clone(), most.clone());
    at(18000, Box::new(move || {
        let c = &ww.container;
        let (Some(first), Some(other)) = (find_tab(&ww, &u.borrow()[0]), find_tab(&ww, &e.borrow())) else { return };
        let (x, y) = centre_of(&ww, &first).unwrap();
        c.script_click(x, y, 1, gdk::ModifierType::empty());
        let (ox, oy) = centre_of(&ww, &other).unwrap();
        c.script_click(ox, oy, 1, gdk::ModifierType::CONTROL_MASK);
        let (x, y) = centre_of(&ww, &first).unwrap();
        let f = forward(&ww);
        c.script_drag_begin((x, y));
        for step in 1..=16 {
            let (c, mx) = (c.clone(), mx.clone());
            glib::timeout_add_local_once(Duration::from_millis(step * 25), move || {
                c.script_drag_to((x + f * step as f64 * 4.0, y + 4.0));
                mx.set(mx.get().max(c.dragged_children().len()));
            });
        }
        let c = c.clone();
        glib::timeout_add_local_once(Duration::from_millis(600), move || c.script_drag_end(true));
    }));
    shot(18300, "17-dragging-selected.png");
    let (u, e, mx) = (unit.clone(), extra.clone(), most.clone());
    check(19000, "the selected tabs dragged as one: gathered, side by side, still joined", Box::new(move |w| {
        let mut all = u.borrow().clone();
        all.push(e.borrow().clone());
        // The unit is highlighted as one through its selected tab.
        let lit = u.borrow().iter().all(|t| find_tab(w, t).is_some_and(|i| i.has_css_class("linked-selected")));
        mx.get() == 3 && side_by_side(w, &all) && joined(w, &u.borrow()) && !w.container.is_animating() && lit
    }));
    // Dragged out together (here without a real drag and drop) and dropped on the other
    // window's strip: all three move there, the held one active, the two still joined.
    let (ww, u) = (w.clone(), unit.clone());
    at(19200, Box::new(move || {
        let c = &ww.container;
        let Some(first) = find_tab(&ww, &u.borrow()[0]) else { return };
        let (x, y) = centre_of(&ww, &first).unwrap();
        c.script_drag_begin((x, y));
        for step in 1..=12 {
            let c = c.clone();
            glib::timeout_add_local_once(Duration::from_millis(step * 25), move || c.script_drag_to((x + step as f64 * 2.0, y + step as f64 * 12.0)));
        }
    }));
    check(19700, "the selected tabs left the strip together", Box::new(|_| DRAG.with_borrow(|d| d.as_ref().is_some_and(|d| d.tabs.len() == 3))));
    check(19750, "measured from the run's left edge, the picture in their places", Box::new(|w| DRAG.with_borrow(|d| d.as_ref().is_some_and(|d| run_laid_out(w, &d.tabs)))));
    let o = other.clone();
    at(19800, Box::new(move || {
        let Some(w2) = o.borrow().clone() else { return };
        // The drag's picture is wider than the strip's tabs: the other strip is short.
        let (x, y) = near_start(&w2, 1);
        let f = forward(&w2);
        w2.drop_enter(x, y);
        for step in 1..=8 {
            let w2 = w2.clone();
            glib::timeout_add_local_once(Duration::from_millis(step * 25), move || w2.drop_motion(x + f * step as f64 * 10.0, y));
        }
        glib::timeout_add_local_once(Duration::from_millis(400), move || {
            w2.drop_done();
            // Taken: the source's cancel has nothing left to do.
            CANCEL_DRAG.with_borrow_mut(|c| c.take());
        });
    }));
    let (o, u, e) = (other.clone(), unit.clone(), extra.clone());
    check(20600, "dropped on the other window: side by side, joined, the held tab active", Box::new(move |w| {
        let Some(w2) = o.borrow().clone() else { return false };
        let mut all = u.borrow().clone();
        all.push(e.borrow().clone());
        side_by_side(&w2, &all) && joined(&w2, &u.borrow()) && w2.tabs.active_tab().is_some_and(|a| title_of(&a) == u.borrow()[0]) && all.iter().all(|t| find_tab(w, t).is_none())
    }));
    // From there the joined tabs are dragged out alone and the drag cancelled: they fly
    // back to their places, still joined.
    let (o, u) = (other.clone(), unit.clone());
    at(20800, Box::new(move || {
        let Some(w2) = o.borrow().clone() else { return };
        let c = &w2.container;
        let Some(first) = find_tab(&w2, &u.borrow()[0]) else { return };
        let (x, y) = centre_of(&w2, &first).unwrap();
        let f = forward(&w2);
        c.script_click(x, y, 1, gdk::ModifierType::empty());
        c.script_drag_begin((x, y));
        for step in 1..=12 {
            let c = c.clone();
            glib::timeout_add_local_once(Duration::from_millis(step * 25), move || {
                let p = (x + f * step as f64 * 2.0, y + step as f64 * 12.0);
                c.script_drag_to(p);
                // Once out, where the window's pointer watch would see it.
                DRAG.with_borrow(|d| {
                    if let Some(back) = d.as_ref().and_then(|d| d.back.as_ref()) {
                        back.moved(&c, p.0, p.1);
                    }
                });
            });
        }
    }));
    check(21300, "the joined tabs left the strip together", Box::new(|_| DRAG.with_borrow(|d| d.as_ref().is_some_and(|d| d.tabs.len() == 2))));
    check(21350, "the joined tabs measured from the run's left edge, the picture in their places", Box::new(|w| DRAG.with_borrow(|d| d.as_ref().is_some_and(|d| run_laid_out(w, &d.tabs)))));
    // Cancelled: each flies back from its part of the drag's picture (in the first frame
    // drawn at the part's place, the run's box plus the tab's offset, inside that box).
    let (o, t) = (other.clone(), tour.clone());
    at(21400, Box::new(move || {
        let held = DRAG.with_borrow(|d| d.as_ref().and_then(|d| d.back.as_ref().map(|b| (b.bounds(), d.tabs.clone()))));
        if let Some(cancel) = CANCEL_DRAG.with_borrow_mut(|c| c.take()) {
            cancel();
        }
        let (Some(w2), Some((held, tabs))) = (o.borrow().clone(), held) else {
            t.report("cancelled: each joined tab flies back from its part of the picture", false);
            return;
        };
        let Some(clock) = w2.window.frame_clock() else { return };
        let full = gtk_smth::motion::level(&w2.window) == gtk_smth::motion::MotionLevel::Full;
        let id: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
        let (i, t) = (id.clone(), t.clone());
        *id.borrow_mut() = Some(clock.connect_after_paint(move |clock| {
            let c = &w2.container;
            let drawn: Vec<Option<(AnimatedContainerItem, gtk_smth::Rect)>> = tabs
                .iter()
                .map(|tab| find_tab(&w2, &tab.title).and_then(|item| c.drawn_placement(&item).map(|p| (item, p.rect))).filter(|(_, r)| r.w > 0.0))
                .collect();
            if drawn.iter().any(Option::is_none) {
                return;
            }
            if let Some(id) = i.borrow_mut().take() {
                clock.disconnect(id);
            }
            let mut at = Vec::new();
            let ok = drawn.iter().flatten().zip(&tabs).all(|((item, r), tab)| {
                at.push(format!("{:.0} from {:.0}", r.x, held.x + tab.offset));
                // Inside the run's box, where the picture showed it.
                let inside = r.x >= held.x - 2.0 && r.x + r.w <= held.x + held.w + 2.0;
                if full { c.is_flying(item) && inside && (r.x - (held.x + tab.offset)).abs() < 30.0 && (r.y - held.y).abs() < 30.0 } else { !c.is_flying(item) }
            });
            t.report(&format!("cancelled: each joined tab flies back from its part of the picture ({})", at.join(", ")), ok);
        }));
    }));
    shot(21500, "18-joined-back.png");
    let (o, u, e) = (other.clone(), unit.clone(), extra.clone());
    check(21600, "cancelled: they came back to their places, joined", Box::new(move |_| {
        let Some(w2) = o.borrow().clone() else { return false };
        let mut all = u.borrow().clone();
        all.push(e.borrow().clone());
        side_by_side(&w2, &all) && joined(&w2, &u.borrow()) && !w2.container.is_animating()
    }));
    // Unjoin: tabs of their own again.
    let (o, u) = (other.clone(), unit.clone());
    at(21800, Box::new(move || {
        let Some(w2) = o.borrow().clone() else { return };
        if let Some(first) = find_tab(&w2, &u.borrow()[0]) {
            w2.tabs.set_active_tab(&first);
        }
        w2.unjoin();
    }));
    let (o, u) = (other.clone(), unit.clone());
    check(22000, "unjoined", Box::new(move |_| {
        let Some(w2) = o.borrow().clone() else { return false };
        u.borrow().iter().all(|t| find_tab(&w2, t).is_some_and(|i| w2.tabs.tab_link(&i).is_none() && !i.has_css_class("linked")))
    }));
    // A browser's selection across sections and groups: the pinned tab, a tab of the
    // group and a tab of its own, dragged by the last. They gather and move as one; let
    // go, the pinned tab goes back to the pinned tabs, the others land where they were
    // let go, the grouped one out of its group (as in a browser).
    let mixed: Rc<RefCell<Vec<String>>> = Rc::default();
    let left_group: Rc<RefCell<Vec<String>>> = Rc::default();
    let most: Rc<Cell<usize>> = Rc::default();
    // (A group with two tabs, so one of them leaves it: with all of a group's tabs
    // selected the group would go whole, header and all.)
    let ww = w.clone();
    at(22100, Box::new(move || {
        let items = ww.container.layout_children_items();
        let Some(group) = items.iter().find_map(|i| ww.tabs.group_header_of(i)) else { return };
        let members = items.iter().filter(|i| ww.tabs.tab_group(*i).as_ref() == Some(&group)).count();
        let free = items.iter().find(|i| ww.tabs.group_header_of(*i).is_none() && !ww.tabs.is_tab_pinned(*i) && ww.tabs.tab_group(*i).is_none());
        if members < 2
            && let Some(free) = free
        {
            ww.tabs.set_tab_group(free, Some(&group));
        }
    }));
    let (ww, m, lg, mx) = (w.clone(), mixed.clone(), left_group.clone(), most.clone());
    at(22300, Box::new(move || {
        let c = &ww.container;
        ww.scrolled.hadjustment().set_value(scroll_start(&ww));
        let items = c.layout_children_items();
        let shown = |i: &&AnimatedContainerItem| ww.tabs.group_header_of(*i).is_none() && !i.is_hidden_by_layout();
        let pinned = items.iter().filter(shown).find(|i| ww.tabs.is_tab_pinned(*i)).cloned();
        let grouped = items.iter().filter(shown).find(|i| ww.tabs.tab_group(*i).is_some()).cloned();
        let free: Vec<AnimatedContainerItem> = items.iter().filter(shown).filter(|i| !ww.tabs.is_tab_pinned(*i) && ww.tabs.tab_group(*i).is_none()).cloned().collect();
        let (Some(pinned), Some(free)) = (pinned, free.get(1).cloned()) else { return };
        let mut picked = vec![pinned];
        picked.extend(grouped);
        picked.push(free.clone());
        *m.borrow_mut() = picked.iter().map(title_of).collect();
        let lg = lg.clone();
        ww.tabs.connect_tab_group_changed(move |_, item| lg.borrow_mut().push(title_of(item)));
        for (k, tab) in picked.iter().enumerate() {
            let (x, y) = centre_of(&ww, tab).unwrap();
            let mods = if k == 0 { gdk::ModifierType::empty() } else { gdk::ModifierType::CONTROL_MASK };
            c.script_click(x, y, 1, mods);
        }
        let (x, y) = centre_of(&ww, &free).unwrap();
        let f = forward(&ww);
        c.script_drag_begin((x, y));
        for step in 1..=16 {
            let (c, mx) = (c.clone(), mx.clone());
            glib::timeout_add_local_once(Duration::from_millis(step * 25), move || {
                c.script_drag_to((x + f * step as f64 * 12.0, y + 4.0));
                mx.set(mx.get().max(c.dragged_children().len()));
            });
        }
        let c = c.clone();
        glib::timeout_add_local_once(Duration::from_millis(600), move || c.script_drag_end(true));
    }));
    shot(22600, "19-dragging-mixed.png");
    let (m, lg, mx) = (mixed.clone(), left_group.clone(), most.clone());
    check(23200, "a selection with a pinned tab and a grouped one dragged as one: the pinned tab back with the pinned tabs, the others out of the group, together", Box::new(move |w| {
        let m = m.borrow();
        if m.len() < 2 || w.container.is_animating() {
            return false;
        }
        let items = w.container.layout_children_items();
        let pinned_prefix = items.iter().take_while(|i| w.tabs.is_tab_pinned(*i)).map(title_of).collect::<Vec<_>>();
        let rest = &m[1..];
        let grouped_left = m.len() < 3 || (lg.borrow().as_slice() == [m[1].clone()] && find_tab(w, &m[1]).is_some_and(|i| w.tabs.tab_group(&i).is_none()));
        mx.get() == m.len() && pinned_prefix.contains(&m[0]) && side_by_side(w, rest) && grouped_left && w.tabs.selected_tabs().len() == m.len()
    }));
    let (r, window, app, t) = (recorder, w.window.clone(), app.clone(), tour.clone());
    at(23400, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), window.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        t.summary();
        FAILED.set(t.results().1 > 0);
        app.quit();
    }));
    tour.start();
}
