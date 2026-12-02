//! `PaneLayout` in an `AnimatedLayout`: panes side by side that become a horizontal,
//! snap-scrolling row when the view is narrow. Open (+), close (✕ on a pane), move the
//! focused pane (Alt+Shift+←/→, or the arrow buttons), and **Narrow** squeezes the view
//! so the panes turn into a row (the switch animates; a plain window resize doesn't).
//! Scroll the row: it snaps to a pane when scrolling stops; focusing something in a pane
//! scrolls it into view sideways. The drop-down swaps the same container to a tile layout
//! and back (that animates too, and changes the accessible roles from groups to a list).
//!
//! `PROTO_PANES=<file.mp4>` records a scripted run (`PROTO_CAPTURE=<dir>` saves PNGs of
//! each step) and prints what it checks.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;
use gtk_smth_prototype::animated_layout::AnimatedLayout;
use gtk_smth_prototype::layout_manager::{AnimatedLayoutManager, AnimatedLayoutManagerExt};
use gtk_smth_prototype::pane_layout::PaneLayout;
use gtk_smth_prototype::tile_layouts::{GridLayout, ListLayout};

const WORDS: [&str; 8] = ["Inbox", "Drafts", "Notes", "Photos", "Music", "Projects", "Reading", "Archive"];

struct Panes {
    container: AnimatedLayout,
    layouts: Vec<(&'static str, AnimatedLayoutManager)>,
    next: Cell<usize>,
    clamp: adw::Clamp,
    scrolled: gtk::ScrolledWindow,
}

impl Panes {
    fn pane_layout(&self) -> PaneLayout {
        self.layouts[0].1.clone().downcast().expect("panes first")
    }

    fn open(self: &Rc<Self>) {
        let n = self.next.get();
        self.next.set(n + 1);
        let title = WORDS[n % WORDS.len()];
        let pane = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .css_classes(["card", "pane"])
            // A named group (a plain box is `generic`, which has no name).
            .accessible_role(gtk::AccessibleRole::Group)
            .build();
        let header = gtk::Box::builder().spacing(6).margin_start(12).margin_end(6).margin_top(6).build();
        header.append(&gtk::Label::builder().label(title).xalign(0.0).hexpand(true).css_classes(["heading"]).build());
        let close = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Close pane").css_classes(["flat", "circular"]).build();
        header.append(&close);
        pane.append(&header);
        let list = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
        for k in 1..=24 {
            list.append(&gtk::Label::builder().label(format!("{title} {k}")).xalign(0.0).margin_start(6).build());
        }
        pane.append(&gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build());
        // The pane's accessible name, for screen readers (the layout makes it a group).
        pane.update_property(&[gtk::accessible::Property::Label(title)]);
        let (me, p) = (Rc::downgrade(self), pane.clone());
        close.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.container.remove(&p);
            }
        });
        self.container.append(&pane, Default::default());
    }

    /// The pane holding the focus (or the first).
    fn focused_pane(&self) -> Option<gtk::Widget> {
        let children = self.container.layout_children();
        let focus = self.container.root().and_then(|r| r.focus());
        focus
            .and_then(|f| children.iter().find(|c| f.is_ancestor(*c) || &&f == c).cloned())
            .or_else(|| children.first().cloned())
    }

    fn move_focused(&self, by: i32) {
        let Some(pane) = self.focused_pane() else { return };
        let children = self.container.layout_children();
        let Some(at) = children.iter().position(|c| c == &pane) else { return };
        let to = (at as i32 + by).clamp(0, children.len() as i32 - 1) as usize;
        self.container.move_to(&pane, to);
    }

    fn set_narrow(&self, narrow: bool) {
        self.clamp.set_maximum_size(if narrow { 460 } else { 4000 });
        self.clamp.set_tightening_threshold(if narrow { 460 } else { 4000 });
    }
}

fn main() -> glib::ExitCode {
    let scripted = std::env::var_os("PROTO_PANES").is_some();
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Panes").flags(flags).build();
    app.connect_activate(build_ui);
    app.run_with_args::<&str>(&[])
}

fn build_ui(app: &adw::Application) {
    let layouts: Vec<(&'static str, AnimatedLayoutManager)> = vec![
        ("Panes", PaneLayout::new().upcast()),
        ("Grid", GridLayout::new().upcast()),
        ("List", ListLayout::new().upcast()),
    ];
    let container = AnimatedLayout::new();
    container.set_layout(&layouts[0].1);
    container.set_reorderable(true);
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&container)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .build();
    let clamp = adw::Clamp::builder().child(&scrolled).maximum_size(4000).tightening_threshold(4000).build();
    let panes = Rc::new(Panes { container: container.clone(), layouts, next: Cell::new(0), clamp: clamp.clone(), scrolled: scrolled.clone() });
    for _ in 0..3 {
        panes.open();
    }

    let names: Vec<&str> = panes.layouts.iter().map(|(n, _)| *n).collect();
    let kind = gtk::DropDown::from_strings(&names);
    kind.set_tooltip_text(Some("Layout (the same container)"));
    let p = panes.clone();
    kind.connect_selected_notify(move |dd| p.container.set_layout(&p.layouts[(dd.selected() as usize).min(p.layouts.len() - 1)].1));
    let open = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("Open a pane").build();
    let p = panes.clone();
    open.connect_clicked(move |_| p.open());
    let left = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Move the focused pane left").build();
    let p = panes.clone();
    left.connect_clicked(move |_| p.move_focused(-1));
    let right = gtk::Button::builder().icon_name("go-next-symbolic").tooltip_text("Move the focused pane right").build();
    let p = panes.clone();
    right.connect_clicked(move |_| p.move_focused(1));
    let narrow = gtk::ToggleButton::builder().label("Narrow").tooltip_text("Squeeze the view: the panes become a scrolling row").build();
    let p = panes.clone();
    narrow.connect_toggled(move |b| p.set_narrow(b.is_active()));
    let header = adw::HeaderBar::new();
    for w in [kind.upcast_ref::<gtk::Widget>(), open.upcast_ref(), left.upcast_ref(), right.upcast_ref()] {
        header.pack_start(w);
    }
    header.pack_end(&narrow);
    let state = gtk::Label::builder().css_classes(["caption", "dim-label"]).margin_start(12).margin_end(12).margin_top(3).margin_bottom(3).xalign(0.0).build();
    let pane_layout = panes.pane_layout();
    pane_layout
        .bind_property("narrow", &state, "label")
        .transform_to(|_, narrow: bool| Some(if narrow { "Narrow: a row of panes, one view wide, snapping" } else { "Side by side" }.to_string()))
        .sync_create()
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&clamp));
    view.add_bottom_bar(&state);
    let window = adw::ApplicationWindow::builder().application(app).title("Panes").default_width(1100).default_height(640).content(&view).build();
    if let Some(path) = std::env::var_os("PROTO_PANES") {
        script(app, &window, &panes, &kind, &narrow, path.into());
    } else if let Some(seconds) = std::env::var("PROTO_A11Y_CYCLE").ok().and_then(|s| s.parse::<u64>().ok()) {
        // For checking with an AT-SPI client: the next layout every few seconds (Panes,
        // Grid, List, Panes, ...), saying which on standard output.
        let k = kind.clone();
        glib::timeout_add_seconds_local(seconds as u32, move || {
            let next = (k.selected() + 1) % names_len(&k);
            k.set_selected(next);
            println!("layout {next}");
            glib::ControlFlow::Continue
        });
    }
    window.present();
}

fn names_len(dd: &gtk::DropDown) -> u32 {
    dd.model().map(|m| m.n_items()).unwrap_or(1).max(1)
}

fn capture(window: &adw::ApplicationWindow, name: &str) {
    let Some(dir) = std::env::var_os("PROTO_CAPTURE") else { return };
    let path = std::path::Path::new(&dir).join(name);
    // After the next painted frame.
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

/// The scripted run: wide, open a fourth pane, close one, reorder, go narrow (the
/// panes become a row), focus into the third pane (it scrolls sideways), scroll halfway
/// between panes (it snaps), swap to Grid and back, go wide again.
fn script(app: &adw::Application, window: &adw::ApplicationWindow, panes: &Rc<Panes>, kind: &gtk::DropDown, narrow: &gtk::ToggleButton, path: std::path::PathBuf) {
    use gtk_smth_prototype::record::Recorder;
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let shot = |ms: u64, name: &'static str| {
        let w = window.clone();
        at(ms, Box::new(move || capture(&w, name)));
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    at(0, Box::new(move || match Recorder::start(&w, &path) {
        Ok(rec) => *r.borrow_mut() = Some(rec),
        Err(err) => eprintln!("can't start ffmpeg: {err}"),
    }));
    let report = |ms: u64, what: &'static str| {
        let p = panes.clone();
        at(ms, Box::new(move || {
            let c = &p.container;
            let rects: Vec<String> = c.final_rects().iter().flatten().map(|r| format!("{:.0}+{:.0}", r.x, r.w)).collect();
            let h = p.scrolled.hadjustment();
            println!(
                "{what}: {} panes, narrow {}, layout roles {:?}/{:?}, boxes [{}], scroll {:.0} of {:.0} (page {:.0})",
                c.layout_children().len(),
                p.pane_layout().narrow(),
                c.layout().accessible_role(),
                c.layout().child_accessible_role(),
                rects.join(" "),
                h.value(),
                h.upper(),
                h.page_size()
            );
        }));
    };
    shot(200, "1-three-panes.png");
    report(300, "start");
    let p = panes.clone();
    at(600, Box::new(move || p.open()));
    shot(700, "2-opening.png");
    shot(1500, "3-four-panes.png");
    let p = panes.clone();
    at(1800, Box::new(move || {
        let second = p.container.layout_children()[1].clone();
        p.container.remove(&second);
    }));
    shot(1950, "4-closing.png");
    report(2600, "closed one");
    let p = panes.clone();
    at(2800, Box::new(move || {
        let first = p.container.layout_children()[0].clone();
        p.container.move_to(&first, 2);
    }));
    shot(2950, "5-reordering.png");
    report(3700, "reordered");
    let n = narrow.clone();
    at(4000, Box::new(move || n.set_active(true)));
    shot(4120, "6-to-narrow.png");
    shot(5000, "7-narrow-row.png");
    report(5100, "narrow");
    // Focus into the third pane: the row scrolls to it.
    let p = panes.clone();
    at(5400, Box::new(move || {
        let third = p.container.layout_children()[2].clone();
        if let Some(button) = find_button(&third) {
            button.grab_focus();
        }
    }));
    shot(6300, "8-focused-third.png");
    report(6400, "focused third");
    // Scroll to between the first and second pane: it snaps when scrolling stops.
    let p = panes.clone();
    at(6800, Box::new(move || {
        let h = p.scrolled.hadjustment();
        h.set_value(h.page_size() * 0.6);
    }));
    shot(6850, "9-scrolled-between.png");
    shot(7800, "10-snapped.png");
    report(7900, "after snap");
    let k = kind.clone();
    at(8300, Box::new(move || k.set_selected(1)));
    shot(8450, "11-to-grid.png");
    shot(9400, "12-grid.png");
    report(9500, "grid");
    let k = kind.clone();
    at(9900, Box::new(move || k.set_selected(0)));
    shot(10050, "13-back-to-panes.png");
    let n = narrow.clone();
    at(11000, Box::new(move || n.set_active(false)));
    shot(11150, "14-to-wide.png");
    shot(12100, "15-wide.png");
    report(12200, "wide again");
    let (r, w, app) = (recorder, window.clone(), app.clone());
    at(12600, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        app.quit();
    }));
}

fn find_button(widget: &gtk::Widget) -> Option<gtk::Widget> {
    if widget.is::<gtk::Button>() {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = find_button(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}
