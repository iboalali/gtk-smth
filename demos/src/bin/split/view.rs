//! The `split` demo's window: the list, the detail pane beside it and what opens an item
//! (a click, Enter or Space on a row: the list's `child-activated`). Its own module so
//! that `demos/tests/split_keys.rs` drives the same window with real keys.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};
use gtk_smth::timed::{Easing, TimedParams};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, ChildLayout, ContainerTransform, FadeMode, FitMode, ProgressRange, ProgressRanges, SharedElement, SharedMode, SharedResize, SharedTransition, TransitionLayer};

const CSS: &str = "
.split-row { border-radius: 12px; background: alpha(currentColor, 0.07); padding: 10px 12px; }
.split-row:hover { background: alpha(currentColor, 0.11); }
animatedcontaineritem.split-open:focus-visible { outline-color: transparent; }
.split-pane { background: @view_bg_color; }
.split-key { font-family: monospace; opacity: 0.7; }
.split-status { border-radius: 99px; padding: 2px 10px; background: alpha(@accent_bg_color, 0.2); font-size: smaller; }
.split-pane-title { font-size: 20pt; font-weight: bold; }
";

/// An item of the list.
pub struct Item {
    pub id: u32,
    pub title: &'static str,
    pub status: &'static str,
    pub icon: &'static str,
}

pub const ITEMS: &[Item] = &[
    Item { id: 101, title: "Write the first draft of the introduction and send it round for comments", status: "Open", icon: "document-edit-symbolic" },
    Item { id: 102, title: "Order paper", status: "Done", icon: "emblem-ok-symbolic" },
    Item { id: 103, title: "The window forgets its size when it is closed while maximized", status: "In progress", icon: "dialog-warning-symbolic" },
    Item { id: 104, title: "Plan the next release", status: "Open", icon: "x-office-calendar-symbolic" },
    Item { id: 105, title: "Try the new search field on a small screen and note what doesn't fit", status: "Open", icon: "system-search-symbolic" },
    Item { id: 106, title: "Translations", status: "Waiting", icon: "preferences-desktop-locale-symbolic" },
    Item { id: 107, title: "Scrolling stutters in long lists with pictures", status: "In progress", icon: "dialog-warning-symbolic" },
    Item { id: 108, title: "Tidy up the settings page", status: "Done", icon: "emblem-ok-symbolic" },
    Item { id: 109, title: "Answer the questions from the last meeting", status: "Open", icon: "mail-unread-symbolic" },
    Item { id: 110, title: "Backups", status: "Waiting", icon: "drive-harddisk-symbolic" },
];

pub fn keys_of(id: u32) -> [String; 5] {
    [format!("row:{id}"), format!("key:{id}"), format!("title:{id}"), format!("status:{id}"), format!("type:{id}")]
}

/// How the titles fly (`SMTH_SPLIT_TITLE`).
#[derive(Clone, Copy, PartialEq)]
pub enum TitleFlight {
    /// A container transform of its own: each look scaled by height, fading through.
    Bounds,
    /// One content scaled to the box's width (an element's default).
    Scale,
    /// One content cut off by the box.
    Clip,
}

pub fn title_flight() -> TitleFlight {
    match std::env::var("SMTH_SPLIT_TITLE").as_deref() {
        Ok("scale") => TitleFlight::Scale,
        Ok("clip") => TitleFlight::Clip,
        _ => TitleFlight::Bounds,
    }
}

/// A part of a row or of the pane's header: an `Element`-mode shared element.
fn part(key: String, child: &impl IsA<gtk::Widget>) -> SharedElement {
    let element = SharedElement::new(key);
    element.set_child(Some(child.as_ref()));
    element.set_valign(gtk::Align::Center);
    element
}

/// A title part, flown as `how` says.
fn title_part(id: u32, label: &gtk::Label, how: TitleFlight) -> SharedElement {
    let element = part(format!("title:{id}"), label);
    match how {
        TitleFlight::Bounds => {
            element.set_mode(SharedMode::Bounds);
            let ranges = ProgressRanges { fade: ProgressRange::FULL, ..ProgressRanges::default() };
            element.set_container(ContainerTransform::default().with_fade(FadeMode::Through).with_fit(FitMode::Height).with_scrim(None).with_elevation(false).with_ranges(ranges));
        }
        TitleFlight::Scale => {}
        TitleFlight::Clip => element.set_resize(SharedResize::Clip),
    }
    element
}

pub struct Split {
    pub window: adw::ApplicationWindow,
    pub layer: TransitionLayer,
    pub list: AnimatedContainer,
    pub rows: Vec<SharedElement>,
    pub pane: SharedElement,
    pub close: gtk::Button,
    pub shown: Cell<Option<usize>>,
    titles: TitleFlight,
}

impl Split {
    /// The window, with nothing open. `app` may be none (in a test).
    pub fn new(app: Option<&adw::Application>, titles: TitleFlight) -> Rc<Split> {
        if let Some(display) = gdk::Display::default() {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(CSS);
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        let layer = TransitionLayer::new();
        let list = AnimatedContainer::new();
        // (One row per line, each as tall as it needs.)
        let flow = gtk_smth::FlowLayout::new();
        flow.set_max_children_per_line(1);
        flow.set_row_spacing(6);
        list.set_layout(flow.upcast_ref::<gtk_smth::AnimatedLayoutManager>());
        // Rows that open, as in a stock list beside a detail pane (activatable rows): a
        // click, Enter or Space on the focused row opens it (`child-activated`). The open
        // row is marked by its gap and the pane, not by a selection.
        list.set_selection_mode(gtk::SelectionMode::None);
        list.set_margin_start(10);
        list.set_margin_end(10);
        list.set_margin_top(10);
        list.set_margin_bottom(10);
        let look = ContainerTransform::default().with_fade(FadeMode::Through).with_scrim(None);
        let mut rows = Vec::new();
        for item in ITEMS {
            let row = SharedElement::new(format!("row:{}", item.id));
            row.set_mode(SharedMode::Bounds);
            row.set_radius(12.0);
            row.set_container(look);
            row.set_leave_gap(true);
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            line.add_css_class("split-row");
            let icon = gtk::Image::from_icon_name(item.icon);
            line.append(&part(format!("type:{}", item.id), &icon));
            let key = gtk::Label::new(Some(&format!("#{}", item.id)));
            key.add_css_class("split-key");
            line.append(&part(format!("key:{}", item.id), &key));
            let title = gtk::Label::builder().label(item.title).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).width_chars(14).build();
            let title = title_part(item.id, &title, titles);
            title.set_hexpand(true);
            line.append(&title);
            let status = gtk::Label::new(Some(item.status));
            status.add_css_class("split-status");
            line.append(&part(format!("status:{}", item.id), &status));
            row.set_child(Some(line.upcast_ref::<gtk::Widget>()));
            list.append(&row, ChildLayout::default());
            rows.push(row);
        }
        let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).build();
        let pane = SharedElement::unkeyed();
        pane.set_mode(SharedMode::Bounds);
        pane.set_container(look);
        pane.set_hexpand(true);
        pane.set_vexpand(true);
        let paned = gtk::Paned::builder().orientation(gtk::Orientation::Horizontal).start_child(&scrolled).end_child(&pane).position(380).shrink_start_child(false).resize_start_child(false).build();
        layer.set_child(Some(&paned));
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.set_tooltip_text(Some("Close the item"));
        let header = adw::HeaderBar::new();
        header.pack_start(&close);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&layer));
        let window = adw::ApplicationWindow::builder().title("Split").default_width(1000).default_height(640).content(&view).build();
        if let Some(app) = app {
            window.set_application(Some(app));
        }
        let split = Rc::new(Split { window, layer, list, rows, pane, close, shown: Cell::new(None), titles });
        split.show(None);
        // The window owns the split until it is closed: the handlers below hold it
        // weakly, and the caller may drop its own (the demo's `build` does). (Not until
        // `destroy`: GTK emits that when the window's last reference goes, and the
        // split holds one.)
        let owner = RefCell::new(Some(split.clone()));
        split.window.connect_close_request(move |_| {
            owner.take();
            glib::Propagation::Proceed
        });
        let s = Rc::downgrade(&split);
        split.list.connect_child_activated(move |_, item| {
            let Some(s) = s.upgrade() else { return };
            if let Some(n) = s.row_of(item)
                && s.shown.get() != Some(n)
            {
                s.open(n);
            }
        });
        let s = Rc::downgrade(&split);
        split.close.connect_clicked(move |_| {
            if let Some(s) = s.upgrade() {
                s.close();
            }
        });
        split
    }

    /// The index of the row `item` holds.
    fn row_of(&self, item: &AnimatedContainerItem) -> Option<usize> {
        let child = item.child()?;
        self.rows.iter().position(|r| r.upcast_ref::<gtk::Widget>() == &child)
    }

    /// The list's item (the focusable row) that holds the row of `ITEMS[n]`.
    pub fn item(&self, n: usize) -> Option<AnimatedContainerItem> {
        self.rows[n].parent().and_downcast()
    }

    /// Build the pane for `ITEMS[n]` (or the empty pane), keyed for it.
    pub fn show(&self, n: Option<usize>) {
        // The open row is a gap: its focus ring isn't drawn either (the pane shows what
        // is focused).
        if let Some(item) = self.shown.get().and_then(|old| self.item(old)) {
            item.remove_css_class("split-open");
        }
        if let Some(item) = n.and_then(|n| self.item(n)) {
            item.add_css_class("split-open");
        }
        self.pane.set_shared_key(n.map(|n| format!("row:{}", ITEMS[n].id)));
        let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
        page.add_css_class("split-pane");
        match n.map(|n| &ITEMS[n]) {
            None => {
                let empty = adw::StatusPage::builder().icon_name("view-list-symbolic").title("Nothing open").description("Pick an item on the left").vexpand(true).build();
                page.append(&empty);
            }
            Some(item) => {
                page.set_margin_top(0);
                let header = gtk::Box::new(gtk::Orientation::Horizontal, 14);
                header.set_margin_start(28);
                header.set_margin_end(28);
                header.set_margin_top(28);
                let icon = gtk::Image::from_icon_name(item.icon);
                icon.set_pixel_size(40);
                header.append(&part(format!("type:{}", item.id), &icon));
                let titles = gtk::Box::new(gtk::Orientation::Vertical, 6);
                titles.set_hexpand(true);
                let key = gtk::Label::new(Some(&format!("#{}", item.id)));
                key.add_css_class("split-key");
                key.set_xalign(0.0);
                let key = part(format!("key:{}", item.id), &key);
                key.set_halign(gtk::Align::Start);
                titles.append(&key);
                let title = gtk::Label::builder().label(item.title).wrap(true).xalign(0.0).max_width_chars(34).build();
                title.add_css_class("split-pane-title");
                let title = title_part(item.id, &title, self.titles);
                title.set_halign(gtk::Align::Start);
                titles.append(&title);
                header.append(&titles);
                let status = gtk::Label::new(Some(item.status));
                status.add_css_class("split-status");
                let status = part(format!("status:{}", item.id), &status);
                status.set_valign(gtk::Align::Start);
                header.append(&status);
                page.append(&header);
                let body = gtk::Label::builder()
                    .label("Notes, links and the history of this item would be here. The pane is built again for every item it shows; its parts are new widgets with the item's keys.")
                    .wrap(true)
                    .xalign(0.0)
                    .margin_start(28)
                    .margin_end(28)
                    .build();
                page.append(&body);
            }
        }
        self.pane.set_child(Some(page.upcast_ref::<gtk::Widget>()));
        self.shown.set(n);
    }

    /// What activating the row of `ITEMS[n]` does (a click, Enter or Space).
    pub fn open(&self, n: usize) -> SharedTransition {
        let mut keys: Vec<String> = keys_of(ITEMS[n].id).to_vec();
        if let Some(old) = self.shown.get() {
            keys.extend(keys_of(ITEMS[old].id));
        }
        let t = self.layer.begin_transition_for(keys);
        t.set_curve(TimedParams::new(0.3, Easing::CubicBezier(0.65, 0.0, 0.35, 1.0)));
        self.show(Some(n));
        t
    }

    /// Close the pane into its row.
    pub fn close(&self) -> Option<SharedTransition> {
        let old = self.shown.get()?;
        let t = self.layer.begin_transition_for(keys_of(ITEMS[old].id));
        t.set_curve(TimedParams::new(0.3, Easing::CubicBezier(0.65, 0.0, 0.35, 1.0)));
        self.show(None);
        Some(t)
    }
}
