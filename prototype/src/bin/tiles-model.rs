//! The tile demo driven by a list model, for apps that don't use relm4: the tiles are
//! `TileObject`s in a `gio::ListStore`, and `AnimatedLayout::bind_model` makes a widget for
//! each one and follows the store, like `GtkFlowBox::bind_model`.
//!
//! Everything changes the store, never the container: shuffle and sort replace the whole
//! store in one `splice` (one `items-changed`, every tile moves), "move first to last"
//! removes and inserts (two `items-changed`, still a move), add inserts, remove takes out.
//! A tile's span lives on its object and is bound to its `AnimatedLayoutItem`. Keyboard
//! reordering (Alt+Shift+arrows) needs no code here: with a bound `GListStore` the
//! container moves the item in the store. Dragging a tile asks the same way
//! (`request_reorder`). Selection is the container's (multiple, double click activates).
//!
//! `PROTO_FEATURES=<file.mp4>` records a scripted run (`PROTO_CAPTURE=<dir>`: PNGs too) and
//! checks that the container's order matches the store after every step.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::{gdk, gio, glib, subclass::prelude::*};

use gtk_smth_prototype::animated_layout::{AnimatedLayout, AnimatedLayoutItem};
use gtk_smth_prototype::layouts::LayoutKind;
use gtk_smth_prototype::spring::SpringParams;

const TEXTS: [&str; 5] = [
    "Short note.",
    "A medium-length text that wraps onto a second line when the tile is narrow.",
    "A longer text. It wraps over several lines, so a taller tile shows more of it and a \
     short tile cuts it off with an ellipsis at the end of the last line that fits.",
    "This tile is a TileObject in a gio::ListStore; its widget comes from bind_model.",
    "Shuffle and sort replace the whole store in one splice; every tile moves.",
];

const DRAG_THRESHOLD: f64 = 8.0;

mod imp {
    use super::*;

    /// One tile's data.
    #[derive(glib::Properties, Default)]
    #[properties(wrapper_type = super::TileObject)]
    pub struct TileObject {
        #[property(get, set, construct_only)]
        number: Cell<u32>,
        #[property(get, set, construct_only)]
        text: RefCell<String>,
        #[property(get, set, minimum = 1, maximum = 2, default = 1)]
        column_span: Cell<u32>,
        #[property(get, set, minimum = 1, maximum = 2, default = 1)]
        row_span: Cell<u32>,
        #[property(get, set)]
        starred: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TileObject {
        const NAME: &'static str = "ProtoTileObject";
        type Type = super::TileObject;
    }

    #[glib::derived_properties]
    impl ObjectImpl for TileObject {}
}

glib::wrapper! {
    pub struct TileObject(ObjectSubclass<imp::TileObject>);
}

impl TileObject {
    fn new(number: u32, text: &str, columns: u32, rows: u32) -> Self {
        glib::Object::builder()
            .property("number", number)
            .property("text", text)
            .property("column-span", columns)
            .property("row-span", rows)
            .build()
    }
}

/// Small xorshift generator; `PROTO_SEED` makes runs repeatable.
struct Rng(Cell<u64>);

impl Rng {
    fn new() -> Self {
        let seed = std::env::var("PROTO_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
            SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64)
        });
        Self(Cell::new(seed | 1))
    }

    fn below(&self, n: usize) -> usize {
        let mut x = self.0.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0.set(x);
        (x % n as u64) as usize
    }
}

/// The card inside a tile's item (it carries the `.dragging` style).
fn card_of(item: &gtk::Widget) -> gtk::Widget {
    item.first_child().unwrap_or_else(|| item.clone())
}

struct Drag {
    /// The tile's `AnimatedLayoutItem`.
    widget: gtk::Widget,
    tile_start: (f64, f64),
    pointer_start: (f64, f64),
    active: bool,
    last_swap: Option<gtk::Widget>,
}

struct Demo {
    store: gio::ListStore,
    layout: AnimatedLayout,
    rng: Rng,
    next_number: Cell<u32>,
    drag: RefCell<Option<Drag>>,
}

impl Demo {
    fn objects(&self) -> Vec<TileObject> {
        (0..self.store.n_items()).filter_map(|n| self.store.item(n).and_downcast()).collect()
    }

    fn random_object(&self) -> TileObject {
        let number = self.next_number.get();
        self.next_number.set(number + 1);
        let (c, r) = [(1, 1), (1, 1), (1, 1), (2, 1), (1, 2), (2, 2)][self.rng.below(6)];
        TileObject::new(number, TEXTS[self.rng.below(TEXTS.len())], c, r)
    }

    fn normal_spring(&self) {
        self.layout.set_spring(SpringParams::new(0.75, 1.0, 300.0));
    }

    /// One `splice` of the whole store: every tile moves to its new place.
    fn shuffle(&self) {
        self.normal_spring();
        let mut objects = self.objects();
        for i in (1..objects.len()).rev() {
            objects.swap(i, self.rng.below(i + 1));
        }
        self.store.splice(0, self.store.n_items(), &objects);
    }

    fn sort(&self) {
        self.normal_spring();
        let mut objects = self.objects();
        objects.sort_by_key(|o| o.number());
        self.store.splice(0, self.store.n_items(), &objects);
    }

    /// `GListStore` has no move: remove, then insert. Two `items-changed`, still a move.
    fn move_first_to_last(&self) {
        self.normal_spring();
        if let Some(first) = self.store.item(0) {
            self.store.remove(0);
            self.store.append(&first);
        }
    }

    fn add(&self) {
        self.normal_spring();
        let at = self.rng.below(self.store.n_items() as usize + 1) as u32;
        self.store.insert(at, &self.random_object());
    }

    /// Remove the selected tiles from the store (positions from the container: its child
    /// order is the store's order), from the end so the positions stay valid.
    fn remove_selected(&self) {
        self.normal_spring();
        let items = self.layout.layout_children_items();
        for n in (0..items.len()).rev().filter(|&n| items[n].is_selected()) {
            self.store.remove(n as u32);
        }
    }

    fn remove(&self, object: &TileObject) {
        self.normal_spring();
        if let Some(n) = self.store.find(object) {
            self.store.remove(n);
        }
    }

    /// The widget for a tile: a card in an `AnimatedLayoutItem` whose span and featured
    /// flag are bound to the object.
    fn create_widget(self: &Rc<Self>, object: &TileObject) -> gtk::Widget {
        let title = gtk::Label::builder()
            .label(format!("Tile {}", object.number()))
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        let size = gtk::Label::builder().css_classes(["caption", "dim-label", "numeric"]).build();
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.append(&title);
        header.append(&size);
        let body = gtk::Label::builder()
            .label(object.text())
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(10)
            .xalign(0.0)
            .yalign(0.0)
            .vexpand(true)
            .build();
        let button = |label: &str, tooltip: &str| gtk::Button::builder().label(label).tooltip_text(tooltip).css_classes(["flat"]).build();
        let wider = button("↔", "Wider / narrower");
        let taller = button("↕", "Taller / shorter");
        let star = gtk::ToggleButton::builder().icon_name("starred-symbolic").tooltip_text("Star").css_classes(["flat"]).build();
        let remove = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Remove").css_classes(["flat", "circular"]).build();
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        for w in [wider.upcast_ref::<gtk::Widget>(), taller.upcast_ref(), star.upcast_ref(), gtk::Box::builder().hexpand(true).build().upcast_ref(), remove.upcast_ref()] {
            actions.append(w);
        }
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["card", "tile", &format!("tile-{}", object.number() % 6)])
            .build();
        card.append(&header);
        card.append(&body);
        card.append(&actions);

        // The object holds the data; the widgets follow it.
        let update_size = glib::clone!(#[weak] size, #[weak] body, move |o: &TileObject| {
            size.set_label(&format!("{}×{}", o.column_span(), o.row_span()));
            body.set_lines(if o.row_span() > 1 { 9 } else { 2 });
        });
        update_size(object);
        let u = update_size.clone();
        object.connect_column_span_notify(move |o| u(o));
        object.connect_row_span_notify(move |o| update_size(o));
        object.bind_property("starred", &star, "active").bidirectional().sync_create().build();
        wider.connect_clicked(glib::clone!(#[weak] object, #[weak(rename_to = d)] self, move |_| {
            d.normal_spring();
            object.set_column_span(3 - object.column_span());
        }));
        taller.connect_clicked(glib::clone!(#[weak] object, #[weak(rename_to = d)] self, move |_| {
            d.normal_spring();
            object.set_row_span(3 - object.row_span());
        }));
        remove.connect_clicked(glib::clone!(#[weak] object, #[weak(rename_to = d)] self, move |_| d.remove(&object)));

        let item = AnimatedLayoutItem::new(Some(&card));
        object.bind_property("column-span", &item, "column-span").sync_create().build();
        object.bind_property("row-span", &item, "row-span").sync_create().build();
        object.bind_property("starred", &item, "featured").sync_create().build();
        item.upcast()
    }

    /// The tile card under a point (not on its buttons).
    fn tile_at(&self, x: f64, y: f64) -> Option<gtk::Widget> {
        let picked = self.layout.pick(x, y, gtk::PickFlags::DEFAULT)?;
        if std::iter::successors(Some(picked.clone()), |w| w.parent()).any(|w| w.is::<gtk::Button>()) {
            return None;
        }
        std::iter::successors(Some(picked), |w| w.parent()).find(|w| w.is::<AnimatedLayoutItem>())
    }

    fn drag_begin(&self, x: f64, y: f64) {
        let drag = self.tile_at(x, y).map(|widget| Drag {
            tile_start: self.layout.position_of(&widget).unwrap_or_default(),
            widget,
            pointer_start: (x, y),
            active: false,
            last_swap: None,
        });
        self.drag.replace(drag);
    }

    /// Returns true once the press has turned into a drag. Over another tile's slot the
    /// dragged tile asks to take its place: `request_reorder` goes through `reorder`, and
    /// the container moves it in the store.
    fn drag_update(&self, dx: f64, dy: f64) -> bool {
        let mut guard = self.drag.borrow_mut();
        let Some(drag) = guard.as_mut() else { return false };
        if !drag.active {
            if dx.hypot(dy) < DRAG_THRESHOLD {
                return false;
            }
            drag.active = true;
            card_of(&drag.widget).add_css_class("dragging");
        }
        self.layout.set_pinned(&drag.widget, Some((drag.tile_start.0 + dx, drag.tile_start.1 + dy)));
        let pointer = (drag.pointer_start.0 + dx, drag.pointer_start.1 + dy);
        let hovered = self.layout.child_at_slot(pointer.0, pointer.1).filter(|w| w != &drag.widget);
        let Some(hovered) = hovered else {
            drag.last_swap = None;
            return true;
        };
        if drag.last_swap.as_ref() == Some(&hovered) {
            return true;
        }
        drag.last_swap = Some(hovered.clone());
        let widget = drag.widget.clone();
        drop(guard);
        let to = self.layout.layout_children().iter().position(|w| w == &hovered);
        if let Some(to) = to {
            self.layout.set_spring(SpringParams::with_duration(0.4, 0.05));
            self.layout.request_reorder(&widget, to as u32);
        }
        true
    }

    fn drag_end(&self) {
        let Some(drag) = self.drag.take() else { return };
        if drag.active {
            card_of(&drag.widget).remove_css_class("dragging");
            self.layout.set_spring(SpringParams::with_duration(0.4, 0.05));
            self.layout.set_pinned(&drag.widget, None);
        }
    }

    /// The container shows the store, in order.
    fn in_sync(&self) -> bool {
        let numbers: Vec<u32> = self.objects().iter().map(|o| o.number()).collect();
        let shown: Vec<u32> = self
            .layout
            .layout_children_items()
            .iter()
            .map(|i| {
                let title = i.child().and_then(|c| c.first_child()).and_then(|h| h.first_child()).and_downcast::<gtk::Label>();
                title.map_or(0, |l| l.label().trim_start_matches("Tile ").parse().unwrap_or(0))
            })
            .collect();
        numbers == shown
    }
}

fn build_ui(app: &adw::Application) {
    let layout = AnimatedLayout::new();
    layout.set_selection_mode(gtk::SelectionMode::Multiple);
    layout.set_activate_on_single_click(false);
    let demo = Rc::new(Demo {
        store: gio::ListStore::new::<TileObject>(),
        layout: layout.clone(),
        rng: Rng::new(),
        next_number: Cell::new(1),
        drag: RefCell::default(),
    });
    for _ in 0..14 {
        demo.store.append(&demo.random_object());
    }
    let d = Rc::downgrade(&demo);
    layout.bind_model(Some(&demo.store), move |object| {
        let (Some(d), Some(object)) = (d.upgrade(), object.downcast_ref::<TileObject>()) else {
            return gtk::Label::new(None).upcast();
        };
        d.create_widget(object)
    });

    // Drag to reorder, in the capture phase: a drag from a tile is ours before the
    // container's rubber band sees it; from the gaps it selects.
    let gesture = gtk::GestureDrag::new();
    gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
    let d = Rc::downgrade(&demo);
    gesture.connect_drag_begin(move |_, x, y| {
        if let Some(d) = d.upgrade() {
            d.drag_begin(x, y);
        }
    });
    let d = Rc::downgrade(&demo);
    gesture.connect_drag_update(move |g, dx, dy| {
        if d.upgrade().is_some_and(|d| d.drag_update(dx, dy)) {
            g.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    let d = Rc::downgrade(&demo);
    gesture.connect_drag_end(move |_, _, _| {
        if let Some(d) = d.upgrade() {
            d.drag_end();
        }
    });
    let d = Rc::downgrade(&demo);
    gesture.connect_cancel(move |_, _| {
        if let Some(d) = d.upgrade() {
            d.drag_end();
        }
    });
    layout.add_controller(gesture);

    // Header.
    let kind = gtk::DropDown::from_strings(&LayoutKind::ALL.map(LayoutKind::label));
    kind.set_tooltip_text(Some("Layout"));
    kind.connect_selected_notify(glib::clone!(#[weak] layout, move |dd| {
        layout.set_spring(SpringParams::new(0.75, 1.0, 300.0));
        layout.set_layout_kind(LayoutKind::ALL[(dd.selected() as usize).min(LayoutKind::ALL.len() - 1)]);
    }));
    let columns = gtk::SpinButton::with_range(1.0, 5.0, 1.0);
    columns.set_tooltip_text(Some("Columns"));
    columns.set_value(layout.columns() as f64);
    columns.connect_value_changed(glib::clone!(#[weak] layout, move |s| {
        layout.set_spring(SpringParams::new(0.75, 1.0, 300.0));
        layout.set_columns(s.value() as u32);
    }));
    let header = adw::HeaderBar::new();
    header.pack_start(&kind);
    header.pack_start(&columns);
    let button = |icon: &str, tooltip: &str, f: fn(&Demo)| {
        let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).build();
        let d = demo.clone();
        b.connect_clicked(move |_| f(&d));
        b
    };
    header.pack_start(&button("media-playlist-shuffle-symbolic", "Shuffle (one splice)", Demo::shuffle));
    header.pack_start(&button("view-sort-ascending-symbolic", "Sort by number (one splice)", Demo::sort));
    header.pack_start(&button("go-last-symbolic", "Move the first tile to the end (remove + insert)", Demo::move_first_to_last));
    header.pack_start(&button("list-add-symbolic", "Insert a tile at a random place", Demo::add));
    let remove_selected = button("user-trash-symbolic", "Remove the selected tiles", Demo::remove_selected);
    remove_selected.set_sensitive(false);
    header.pack_end(&remove_selected);

    // Status: store size, selection, the last activated tile.
    let status = gtk::Label::builder()
        .xalign(0.0)
        .margin_start(12)
        .margin_top(6)
        .margin_bottom(6)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["caption"])
        .build();
    let activated: Rc<RefCell<String>> = Rc::default();
    let update = glib::clone!(#[weak] status, #[weak] remove_selected, #[weak(rename_to = d)] demo, #[strong] activated, move || {
        let n = d.layout.selected_children().len();
        remove_selected.set_sensitive(n > 0);
        let mut text = format!("{} items in the store · {} selected", d.store.n_items(), n);
        if !activated.borrow().is_empty() {
            text.push_str(&format!(" · activated {}", activated.borrow()));
        }
        text.push_str(" · Alt+Shift+arrows move the focused tile (in the store)");
        status.set_label(&text);
    });
    update();
    let u = update.clone();
    layout.connect_selected_children_changed(move |_| u());
    let u = update.clone();
    demo.store.connect_items_changed(move |_, _, _, _| u());
    let a = activated.clone();
    layout.connect_child_activated(move |_, item| {
        let title = item.child().and_then(|c| c.first_child()).and_then(|h| h.first_child()).and_downcast::<gtk::Label>();
        a.replace(title.map(|l| l.label().to_string()).unwrap_or_default());
        update();
    });

    let scrolled = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&layout).build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&scrolled));
    view.add_bottom_bar(&status);
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Tiles — list model")
        .default_width(960)
        .default_height(820)
        .content(&view)
        .build();
    if let Some(path) = std::env::var_os("PROTO_FEATURES") {
        run_features(app, &window, &demo, path.into());
    }
    window.present();
}

/// `PROTO_FEATURES=<file.mp4>`: model-driven changes with a selection, checked against
/// the store after each step.
fn run_features(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, path: std::path::PathBuf) {
    use gtk_smth_prototype::record::Recorder;
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let shot = |ms: u64, name: &'static str| {
        if let Some(dir) = std::env::var_os("PROTO_CAPTURE") {
            let w = window.clone();
            at(ms, Box::new(move || gtk_smth_prototype::demo::capture(&w, &std::path::Path::new(&dir).join(name))));
        }
    };
    let step = |ms: u64, what: &'static str, f: fn(&Demo)| {
        let d = demo.clone();
        at(ms, Box::new(move || {
            f(&d);
            println!("{what}: container in sync with the store: {}", d.in_sync());
        }));
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    at(0, Box::new(move || match Recorder::start(&w, &path) {
        Ok(rec) => *r.borrow_mut() = Some(rec),
        Err(err) => eprintln!("can't start ffmpeg: {err}"),
    }));

    // Select three tiles: a rubber band over the first two, Ctrl+click on the fifth.
    let d = demo.clone();
    at(300, Box::new(move || {
        let layout = d.layout.clone();
        let Some(second) = layout.child_at_index(1) else { return };
        let (x, y) = layout.position_of(&second).unwrap_or_default();
        let to = (x + 30.0, y + 30.0);
        layout.script_rubberband_begin((4.0, 4.0), gdk::ModifierType::empty());
        let n = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let k = n.get();
            n.set(k + 1);
            let f = (k as f64 / 40.0).min(1.0);
            layout.script_rubberband_to((4.0 + (to.0 - 4.0) * f, 4.0 + (to.1 - 4.0) * f));
            if k >= 50 {
                layout.script_rubberband_end(true);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }));
    let d = demo.clone();
    at(1400, Box::new(move || {
        if let Some(item) = d.layout.child_at_index(4) {
            let (x, y) = d.layout.position_of(&item).unwrap_or_default();
            d.layout.script_click(x + 20.0, y + 20.0, 1, gdk::ModifierType::CONTROL_MASK);
        }
    }));
    shot(1600, "1-selected.png");
    step(2200, "shuffle (one splice)", Demo::shuffle);
    shot(2350, "2-shuffle-mid.png");
    shot(3200, "3-shuffled.png");
    step(3800, "sort (one splice)", Demo::sort);
    shot(3950, "4-sort-mid.png");
    step(5200, "move first to last (remove + insert)", Demo::move_first_to_last);
    shot(5350, "5-move-first-to-last-mid.png");
    // Keyboard reordering: the container moves the item in the store.
    let (d, w) = (demo.clone(), window.clone());
    at(6600, Box::new(move || {
        w.set_focus_visible(true);
        if let Some(item) = d.layout.child_at_index(2) {
            item.grab_focus();
        }
    }));
    for (ms, action) in [(7000, "move-right"), (7500, "move-down")] {
        let d = demo.clone();
        at(ms, Box::new(move || {
            let _ = d.layout.activate_action(&format!("animated-layout.{action}"), None);
            println!("keyboard {action}: container in sync with the store: {}", d.in_sync());
        }));
    }
    shot(7650, "6-keyboard-reorder.png");
    // Drag the first tile across: request_reorder, the same path.
    let d = demo.clone();
    at(8600, Box::new(move || {
        let Some(item) = d.layout.child_at_index(0) else { return };
        let (x, y) = d.layout.position_of(&item).unwrap_or_default();
        d.drag_begin(x + 40.0, y + 30.0);
        let (d, n) = (d.clone(), Rc::new(Cell::new(0u32)));
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let k = n.get();
            n.set(k + 1);
            if k >= 90 {
                d.drag_end();
                println!("drag: container in sync with the store: {}", d.in_sync());
                return glib::ControlFlow::Break;
            }
            d.drag_update(k as f64 * 6.5, k as f64 * 2.5);
            glib::ControlFlow::Continue
        });
    }));
    shot(9600, "7-drag.png");
    step(11000, "add", Demo::add);
    step(11150, "add", Demo::add);
    step(11300, "add", Demo::add);
    shot(11450, "8-add.png");
    step(12400, "remove selected", Demo::remove_selected);
    shot(12550, "9-remove-selected.png");
    // A span change on an object: the binding moves it to the item, the layout animates.
    let d = demo.clone();
    at(13600, Box::new(move || {
        if let Some(object) = d.store.item(0).and_downcast::<TileObject>() {
            d.normal_spring();
            object.set_column_span(3 - object.column_span());
        }
    }));
    shot(13800, "10-span-from-object.png");
    let (r, w, app, d) = (recorder, window.clone(), app.clone(), demo.clone());
    at(15000, Box::new(move || {
        println!("end: {} items, container in sync with the store: {}", d.store.n_items(), d.in_sync());
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        app.quit();
    }));
}

fn main() -> glib::ExitCode {
    let scripted = std::env::var_os("PROTO_FEATURES").is_some();
    let flags = if scripted { gio::ApplicationFlags::NON_UNIQUE } else { gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.TilesModel").flags(flags).build();
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(gtk_smth_prototype::demo::CSS);
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        if std::env::var_os("PROTO_RTL").is_some() {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
    });
    app.connect_activate(build_ui);
    app.run_with_args::<&str>(&[])
}
