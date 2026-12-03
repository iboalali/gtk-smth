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
//!   (**New window**) to move it there, or anywhere else to open it in a new window;
//!   Escape puts it back.
//! - Keyboard, as in libadwaita: Ctrl+Page Up/Down, Ctrl+Tab, Alt+1…9 select;
//!   Ctrl+Shift+Page Up/Down move the selected tab; in the strip, arrows move between
//!   tabs and Shift+arrows move the focused one.
//! - **Natural widths** sizes tabs by their titles instead of all alike.
//!
//! `SMTH_TABS=<file.mp4>` (or `-` for no video) runs a scripted tour and prints what it
//! checks; `SMTH_CAPTURE=<dir>` saves PNGs of each step. `SMTH_TIMED`,
//! `SMTH_REDUCED_MOTION` and `SMTH_SLOW_FIRST_FRAME` work as in the other demos.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ChildLayout, Navigation, TabGroup, TabStripLayout};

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
const GROUP_COLOURS: [(f32, f32, f32); 4] = [(0.21, 0.52, 0.89), (0.15, 0.64, 0.41), (0.88, 0.43, 0.16), (0.57, 0.25, 0.67)];

const CSS: &str = "
animatedcontainer.tab-strip { padding: 4px 6px; }
animatedcontainer.tab-strip > animatedcontaineritem { border-radius: 8px; min-height: 34px; }
animatedcontainer.tab-strip > animatedcontaineritem:hover { background: alpha(currentColor, 0.07); }
animatedcontainer.tab-strip > animatedcontaineritem:selected { background: alpha(currentColor, 0.14); }
animatedcontainer.tab-strip > animatedcontaineritem.dragging { background: @card_bg_color; box-shadow: 0 2px 6px alpha(black, 0.25); }
.tab-close { min-width: 22px; min-height: 22px; padding: 0; }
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
    windows: Rc<RefCell<Vec<Rc<Window>>>>,
}

thread_local! {
    static NEXT: Cell<usize> = const { Cell::new(0) };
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
    fn open_tab(self: &Rc<Self>, title: &str, icon: &str, at: Option<usize>, select: bool) -> gtk::Widget {
        let tab = gtk::Box::builder().spacing(6).margin_start(8).margin_end(4).build();
        tab.append(&gtk::Image::from_icon_name(icon));
        let label = gtk::Label::builder().label(title).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).hexpand(true).css_classes(["tab-title"]).build();
        // Natural widths: up to about 18 characters of title.
        label.set_width_chars(4);
        label.set_max_width_chars(18);
        tab.append(&label);
        let close = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Close tab").valign(gtk::Align::Center).css_classes(["flat", "circular", "tab-close"]).build();
        tab.append(&close);
        tab.set_tooltip_text(Some(title));

        let page = gtk::Label::builder().label(title).css_classes(["title-1"]).accessible_role(gtk::AccessibleRole::TabPanel).build();
        page.update_property(&[gtk::accessible::Property::Label(title)]);
        self.stack.add_child(&page);
        self.pages.borrow_mut().push((tab.clone().upcast(), page.clone().upcast()));

        let len = self.container.layout_children().len();
        let item = self.container.insert(&tab, at.map_or(-1, |a| a.min(len) as i32), ChildLayout::default()).expect("a new tab");
        // The tab's name for screen readers, and the page it shows.
        item.update_property(&[gtk::accessible::Property::Label(title)]);
        item.update_relation(&[gtk::accessible::Relation::Controls(&[page.upcast_ref()])]);

        let (me, t) = (Rc::downgrade(self), tab.clone());
        close.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.close_tab(t.upcast_ref());
            }
        });
        if select {
            self.container.select_child(&item);
        }
        self.update_state();
        tab.upcast()
    }

    fn close_tab(&self, tab: &gtk::Widget) {
        if self.container.item_for(tab).is_none() {
            return;
        }
        self.container.remove(tab);
        let page = self.page_of(tab);
        self.pages.borrow_mut().retain(|(t, _)| t != tab);
        if let Some(page) = page {
            self.stack.remove(&page);
        }
        self.update_state();
    }

    fn selected_tab(&self) -> Option<gtk::Widget> {
        self.container.selected_children().into_iter().next().and_then(|i| self.tab_widget(&i))
    }

    fn toggle_pin(&self) {
        let Some(tab) = self.selected_tab() else { return };
        let pinned = !self.tabs.is_tab_pinned(&tab);
        // A pinned tab shows its icon only.
        let mut child = tab.first_child().and_then(|c| c.next_sibling());
        while let Some(c) = child {
            c.set_visible(!pinned);
            child = c.next_sibling();
        }
        self.tabs.set_tab_pinned(&tab, pinned);
    }

    /// Put the selected tab in a new group, with a header before it.
    fn group_selected(self: &Rc<Self>) {
        let Some(tab) = self.selected_tab() else { return };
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

    /// The tab nearest the strip's x (container coordinates): where a drop goes.
    fn index_at(&self, x: f64) -> usize {
        let rects = self.container.final_rects();
        let rtl = self.container.direction() == gtk::TextDirection::Rtl;
        rects
            .iter()
            .position(|r| r.is_some_and(|r| if rtl { x > r.x + r.w / 2.0 } else { x < r.x + r.w / 2.0 }))
            .unwrap_or(rects.len())
    }

    fn update_state(&self) {
        let n = self.container.layout_children().len();
        let frozen = if self.tabs.resize_frozen() { " · widths held until the pointer leaves" } else { "" };
        let h = self.scrolled.hadjustment();
        let scrolls = if h.upper() > h.page_size() + 1.0 { " · scrolls" } else { "" };
        self.state.set_label(&format!("{n} tabs{scrolls}{frozen}"));
    }

    /// The tab was dragged off the strip: a real drag and drop from here. Dropped on a
    /// strip, that window takes it; dropped elsewhere, it opens in a new window; cancelled
    /// (Escape), it comes back where it was.
    fn drag_out(self: &Rc<Self>, item: &AnimatedContainerItem, x: f64, y: f64) {
        let Some(tab) = self.tab_widget(item) else { return };
        let title = tab.tooltip_text().map(|t| t.to_string()).unwrap_or_default();
        let icon = tab.first_child().and_downcast::<gtk::Image>().and_then(|i| i.icon_name()).map(|s| s.to_string()).unwrap_or_default();
        let (Some(surface), Some(device)) = (self.window.surface(), WidgetExt::display(&self.window).default_seat().and_then(|s| s.pointer())) else { return };
        let Some(p) = self.container.compute_point(&self.window, &gtk::graphene::Point::new(x as f32, y as f32)) else { return };
        let (sx, sy) = self.window.surface_transform();
        let content = gdk::ContentProvider::for_value(&format!("{icon}\n{title}").to_value());
        let Some(drag) = gdk::Drag::begin(&surface, &device, &content, gdk::DragAction::MOVE, p.x() as f64 + sx, p.y() as f64 + sy) else {
            return;
        };
        let picture = gtk::WidgetPaintable::new(Some(item)).current_image();
        let rect = self.container.drawn_placement(item).map(|p| p.rect).unwrap_or_default();
        gtk::DragIcon::set_from_paintable(&drag, &picture, (x - rect.x) as i32, (y - rect.y) as i32);
        let index = self.container.layout_children().iter().position(|w| w == &tab).unwrap_or(0);
        let was_selected = item.is_selected();
        self.close_tab(&tab);
        let me = Rc::downgrade(self);
        let (t, i) = (title.clone(), icon.clone());
        drag.connect_cancel(move |_, reason| {
            let Some(me) = me.upgrade() else { return };
            match reason {
                // Dropped nowhere: a window of its own.
                gdk::DragCancelReason::NoTarget => {
                    let w = new_window(&me.app, &me.windows, false);
                    w.open_tab(&t, &i, None, true);
                    w.window.present();
                }
                // Escape (or an error): back where it was.
                _ => {
                    me.open_tab(&t, &i, Some(index), was_selected);
                }
            }
        });
    }
}

fn new_window(app: &adw::Application, windows: &Rc<RefCell<Vec<Rc<Window>>>>, first: bool) -> Rc<Window> {
    let container = AnimatedContainer::new();
    container.add_css_class("tab-strip");
    let tabs = TabStripLayout::new();
    container.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
    container.set_selection_mode(gtk::SelectionMode::Browse);
    container.set_reorderable(true);
    tabs.set_can_drag_out(true);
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
    let me = Rc::new(Window {
        app: app.clone(),
        window: window.clone(),
        container: container.clone(),
        tabs: tabs.clone(),
        scrolled: scrolled.clone(),
        stack: stack.clone(),
        state: state.clone(),
        pages: RefCell::default(),
        windows: windows.clone(),
    });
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
    let m = Rc::downgrade(&me);
    group.connect_clicked(move |_| {
        if let Some(me) = m.upgrade() {
            me.group_selected();
        }
    });
    let natural = gtk::ToggleButton::builder().label("Natural widths").tooltip_text("Size tabs by their titles").build();
    natural.bind_property("active", &tabs, "homogeneous").invert_boolean().sync_create().build();
    let another = button("window-new-symbolic", None, "New window (drag tabs between them)");
    let (a, w) = (app.clone(), windows.clone());
    another.connect_clicked(move |_| {
        let other = new_window(&a, &w, false);
        let (t, i) = next_title();
        other.open_tab(&t, i, None, true);
        other.window.present();
    });
    header.pack_start(&open);
    header.pack_start(&pin);
    header.pack_start(&group);
    header.pack_end(&another);
    header.pack_end(&natural);

    // Selection shows the page.
    let m = Rc::downgrade(&me);
    container.connect_selected_children_changed(move |c| {
        let Some(me) = m.upgrade() else { return };
        if let Some(page) = c.selected_children().first().and_then(|i| i.child()).and_then(|t| me.page_of(&t)) {
            me.stack.set_visible_child(&page);
        }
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

    // A tab dropped on this strip (from this or another window) opens where it lands.
    let drop = gtk::DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
    let m = Rc::downgrade(&me);
    drop.connect_drop(move |_, value, x, y| {
        let (Some(me), Ok(text)) = (m.upgrade(), value.get::<String>()) else { return false };
        let Some((icon, title)) = text.split_once('\n') else { return false };
        let p = me.scrolled.compute_point(&me.container, &gtk::graphene::Point::new(x as f32, y as f32)).map_or(x, |p| p.x() as f64);
        let at = me.index_at(p);
        me.open_tab(title, icon, Some(at), true);
        me.window.present();
        true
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
    let m = Rc::downgrade(&me);
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>w"),
        Some(gtk::CallbackAction::new(move |_, _| {
            if let Some(me) = m.upgrade()
                && let Some(tab) = me.selected_tab()
            {
                me.close_tab(&tab);
            }
            glib::Propagation::Stop
        })),
    ));
    window.add_controller(keys);

    let bar = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    bar.append(&header);
    bar.append(&scrolled);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&bar);
    view.set_content(Some(&stack));
    view.add_bottom_bar(&state);
    window.set_content(Some(&view));
    let (w, m) = (windows.clone(), me.clone());
    window.connect_close_request(move |_| {
        w.borrow_mut().retain(|x| !Rc::ptr_eq(x, &m));
        glib::Propagation::Proceed
    });
    me
}

fn main() -> glib::ExitCode {
    let scripted = std::env::var_os("SMTH_TABS").is_some();
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Tabs").flags(flags).build();
    app.connect_activate(|app| {
        gtk_smth_demos::toggles::reduced_motion_from_env();
        if let Some(display) = gdk::Display::default() {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(CSS);
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        let windows: Rc<RefCell<Vec<Rc<Window>>>> = Rc::default();
        let w = new_window(app, &windows, true);
        for _ in 0..5 {
            let (t, i) = next_title();
            w.open_tab(&t, i, None, false);
        }
        if let Some(first) = w.container.child_at_index(0) {
            w.container.select_child(&first);
        }
        let slow = gtk_smth_demos::toggles::SlowStart::from_env();
        let c = w.container.clone();
        slow.watch(&w.container, move || c.is_animating());
        if let Some(path) = std::env::var_os("SMTH_TABS") {
            script(app, &w, path.into());
        }
        w.window.present();
    });
    app.run_with_args::<&str>(&[])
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
/// keyboard, and check each step.
fn script(app: &adw::Application, w: &Rc<Window>, path: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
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
        at(ms, Box::new(move || println!("check {what}: {}", if f(&w) { "ok" } else { "FAILED" })));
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
        h.value() >= h.upper() - h.page_size() - 1.0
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
    let ww = w.clone();
    at(6500, Box::new(move || {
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
        let header = ww.container.layout_children().into_iter().find(|c| ww.tabs.group_header_of(c).is_some()).unwrap();
        ww.tabs.group_header_of(&header).unwrap().set_collapsed(true);
    }));
    shot(7280, "08-collapsing.png");
    report(7900, "collapsed");
    check(7950, "two tabs hidden", Box::new(|w| w.container.layout_children_items().iter().filter(|i| i.is_hidden_by_layout()).count() == 2));
    // Drag the first unpinned tab right past the group (a live drag, the others glide).
    let ww = w.clone();
    at(8200, Box::new(move || {
        let c = &ww.container;
        let r = c.final_rects()[1].unwrap();
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        c.script_drag_begin((x, y));
        for step in 1..=24 {
            let c = c.clone();
            glib::timeout_add_local_once(Duration::from_millis(step * 25), move || c.script_drag_to((x + step as f64 * 12.0, y + 6.0)));
        }
        let c = c.clone();
        glib::timeout_add_local_once(Duration::from_millis(700), move || c.script_drag_end(true));
    }));
    shot(8500, "09-dragging.png");
    report(9500, "dragged past the group");
    // Open the group again; move the selected tab with the keyboard.
    let ww = w.clone();
    at(9700, Box::new(move || {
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
    let (r, window, app) = (recorder, w.window.clone(), app.clone());
    at(11400, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), window.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        app.quit();
    }));
}
