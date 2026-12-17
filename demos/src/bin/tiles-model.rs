//! The tile demo driven by a list model, for apps that don't use relm4: the tiles are
//! `TileObject`s in a `gio::ListStore`, and `AnimatedContainer::bind_model` makes a widget for
//! each one and follows the store, like `GtkFlowBox::bind_model`.
//!
//! Everything changes the store, never the container: shuffle and sort replace the whole
//! store in one `splice` (one `items-changed`, every tile moves), "move first to last"
//! removes and inserts (two `items-changed`, still a move), add inserts, remove takes out.
//! A tile's span lives on its object and is bound to its `AnimatedContainerItem`. Reordering
//! needs no code here: the container is `reorderable`, and keyboard reordering
//! (Alt+Shift+arrows) and dragging a tile both go through `reorder`, whose default moves
//! the item in the `GListStore` under the bound model. Selection is the container's
//! (multiple, double click activates).
//!
//! Filtering and sorting are done by the model, as `GtkFlowBox` wants it with a model: the
//! container shows a `GtkFilterListModel` (the search field) over a `GtkSortListModel`
//! (store order, by number, by size) over the store. Tiles the filter drops fade out, a
//! new sort order moves them. Reordering works through the filter (the item moves in the
//! store) and is refused while a sorter decides the order.
//!
//! `SMTH_FEATURES=<file.mp4>` records a scripted run (`SMTH_CAPTURE=<dir>`: PNGs too) and
//! checks that the container's order matches the store after every step.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::{gdk, gio, glib, subclass::prelude::*};

use gtk_smth::spring::SpringParams;
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, TileLayout, TileLayoutKind};

const TEXTS: [&str; 5] = [
    "Short note.",
    "A medium-length text that wraps onto a second line when the tile is narrow.",
    "A longer text. It wraps over several lines, so a taller tile shows more of it and a \
     short tile cuts it off with an ellipsis at the end of the last line that fits.",
    "This tile is a TileObject in a gio::ListStore; its widget comes from bind_model.",
    "Shuffle and sort replace the whole store in one splice; every tile moves.",
];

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
        const NAME: &'static str = "DemoTileObject";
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

/// Small xorshift generator; `SMTH_SEED` makes runs repeatable.
struct Rng(Cell<u64>);

impl Rng {
    fn new() -> Self {
        let seed = std::env::var("SMTH_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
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

struct Demo {
    store: gio::ListStore,
    /// Between the store and the container: the sort (by the drop-down), then the filter
    /// (by the search field).
    sorted: gtk::SortListModel,
    filter: gtk::CustomFilter,
    query: RefCell<String>,
    layout: AnimatedContainer,
    rng: Rng,
    next_number: Cell<u32>,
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

    /// Remove the selected tiles from the store. The container's child order is the bound
    /// model's (filtered and sorted), so its positions give the objects, and the store has
    /// them where it has them.
    fn remove_selected(&self) {
        self.normal_spring();
        let (Some(model), items) = (self.layout.model(), self.layout.layout_children_items()) else { return };
        let objects: Vec<glib::Object> = (0..items.len()).filter(|&n| items[n].is_selected()).filter_map(|n| model.item(n as u32)).collect();
        for object in objects {
            if let Some(n) = self.store.find(&object) {
                self.store.remove(n);
            }
        }
    }

    /// Filter by the search text (title or text): through the model, so the container
    /// fades out the tiles it drops.
    fn set_query(&self, query: &str) {
        self.normal_spring();
        self.query.replace(query.to_lowercase());
        self.filter.changed(gtk::FilterChange::Different);
    }

    /// 0: store order (no sorter), 1: by number, 2: by size (largest first).
    fn set_sort(&self, which: u32) {
        self.normal_spring();
        let number = |o: &glib::Object| o.downcast_ref::<TileObject>().map_or(0, |t| t.number());
        let size = |o: &glib::Object| o.downcast_ref::<TileObject>().map_or(0, |t| t.column_span() * t.row_span());
        let sorter = match which {
            1 => Some(gtk::CustomSorter::new(move |a, b| number(a).cmp(&number(b)).into())),
            2 => Some(gtk::CustomSorter::new(move |a, b| size(b).cmp(&size(a)).then(number(a).cmp(&number(b))).into())),
            _ => None,
        };
        self.sorted.set_sorter(sorter.as_ref());
    }

    fn remove(&self, object: &TileObject) {
        self.normal_spring();
        if let Some(n) = self.store.find(object) {
            self.store.remove(n);
        }
    }

    /// The widget for a tile: a card in an `AnimatedContainerItem` whose span and featured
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

        let item = AnimatedContainerItem::new(Some(&card));
        object.bind_property("column-span", &item, "column-span").sync_create().build();
        object.bind_property("row-span", &item, "row-span").sync_create().build();
        object.bind_property("starred", &item, "featured").sync_create().build();
        item.upcast()
    }

    /// The container shows the bound model (the store, sorted and filtered), in order.
    fn in_sync(&self) -> bool {
        let Some(model) = self.layout.model() else { return false };
        let numbers: Vec<u32> = (0..model.n_items()).filter_map(|n| model.item(n).and_downcast::<TileObject>()).map(|o| o.number()).collect();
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
    let layout = AnimatedContainer::new();
    layout.set_selection_mode(gtk::SelectionMode::Multiple);
    layout.set_activate_on_single_click(false);
    // Drag a tile to move it (in the store, through `reorder`); from the gaps: rubber band.
    layout.set_reorderable(true);
    let store = gio::ListStore::new::<TileObject>();
    let sorted = gtk::SortListModel::new(Some(store.clone()), None::<gtk::Sorter>);
    let filter = gtk::CustomFilter::new(|_| true);
    let filtered = gtk::FilterListModel::new(Some(sorted.clone()), Some(filter.clone()));
    let demo = Rc::new(Demo {
        store,
        sorted,
        filter: filter.clone(),
        query: RefCell::default(),
        layout: layout.clone(),
        rng: Rng::new(),
        next_number: Cell::new(1),
    });
    let d = Rc::downgrade(&demo);
    filter.set_filter_func(move |o| {
        let (Some(d), Some(t)) = (d.upgrade(), o.downcast_ref::<TileObject>()) else { return true };
        let q = d.query.borrow();
        q.is_empty() || format!("tile {} {}", t.number(), t.text()).to_lowercase().contains(q.as_str())
    });
    for _ in 0..14 {
        demo.store.append(&demo.random_object());
    }
    let d = Rc::downgrade(&demo);
    layout.bind_model(Some(&filtered), move |object| {
        let (Some(d), Some(object)) = (d.upgrade(), object.downcast_ref::<TileObject>()) else {
            return gtk::Label::new(None).upcast();
        };
        d.create_widget(object)
    });

    // Header. One layout object per arrangement; the Grid's settings are the ones the
    // menu changes, and the other tile layouts follow them.
    let layouts: Vec<AnimatedLayoutManager> = TileLayoutKind::ALL.iter().map(|k| k.create()).collect();
    let master = layouts[0].clone().downcast::<TileLayout>().expect("grid");
    for other in &layouts[1..] {
        for property in ["columns", "min-children-per-line", "max-children-per-line", "homogeneous", "row-spacing", "column-spacing"] {
            master.bind_property(property, other, property).sync_create().build();
        }
    }
    layout.set_layout(&layouts[0]);
    let kind = gtk::DropDown::from_strings(&TileLayoutKind::ALL.map(TileLayoutKind::label));
    kind.set_tooltip_text(Some("Layout"));
    kind.connect_selected_notify(glib::clone!(#[weak] layout, move |dd| {
        layout.set_spring(SpringParams::new(0.75, 1.0, 300.0));
        layout.set_layout(&layouts[(dd.selected() as usize).min(layouts.len() - 1)]);
    }));
    let columns = gtk::SpinButton::with_range(1.0, 5.0, 1.0);
    columns.set_tooltip_text(Some("Columns"));
    columns.set_value(master.columns() as f64);
    columns.connect_value_changed(glib::clone!(#[weak] layout, #[weak] master, move |s| {
        layout.set_spring(SpringParams::new(0.75, 1.0, 300.0));
        master.set_columns(s.value() as u32);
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

    // Filter and sort through the model.
    let search = gtk::SearchEntry::builder().placeholder_text("Filter").width_chars(6).build();
    search.connect_search_changed(glib::clone!(#[weak] demo, move |e| demo.set_query(&e.text())));
    let sort = gtk::DropDown::from_strings(&["Store order", "By number", "By size"]);
    sort.set_tooltip_text(Some("Sort model (reordering is refused while sorted)"));
    sort.connect_selected_notify(glib::clone!(#[weak] demo, move |dd| demo.set_sort(dd.selected())));

    // GtkFlowBox's layout properties, bound to the layout object's GObject properties.
    let menu = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
    let homogeneous = gtk::CheckButton::with_label("Homogeneous");
    master.bind_property("homogeneous", &homogeneous, "active").bidirectional().sync_create().build();
    menu.append(&homogeneous);
    for (label, property, lo, hi) in [
        ("Row spacing", "row-spacing", 0.0, 64.0),
        ("Column spacing", "column-spacing", 0.0, 64.0),
        ("Columns (0: fit)", "columns", 0.0, 6.0),
        ("Min. per line", "min-children-per-line", 0.0, 8.0),
        ("Max. per line", "max-children-per-line", 1.0, 8.0),
    ] {
        let row = gtk::Box::builder().spacing(6).build();
        row.append(&gtk::Label::builder().label(label).xalign(0.0).hexpand(true).build());
        let spin = gtk::SpinButton::with_range(lo, hi, if property.ends_with("spacing") { 4.0 } else { 1.0 });
        master.bind_property(property, &spin.adjustment(), "value").bidirectional().sync_create().build();
        row.append(&spin);
        menu.append(&row);
    }
    let more = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("Layout").popover(&gtk::Popover::builder().child(&menu).build()).build();
    header.pack_end(&more);
    header.pack_end(&sort);
    header.pack_end(&search);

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
        text.push_str(" · drag or Alt+Shift+arrows move a tile (in the store)");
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
    if let Some(path) = std::env::var_os("SMTH_FEATURES") {
        run_features(app, &window, &demo, path.into());
    }
    window.present();
}

/// `SMTH_FEATURES=<file.mp4>`: model-driven changes with a selection, checked against
/// the store after each step.
fn run_features(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, path: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    // Steps run in order; a scripted drag or rubber band is waited for before the next
    // step (see `gtk_smth_demos::tour`).
    let tour = gtk_smth_demos::tour::Tour::new(800);
    let at = |ms: u64, f: Box<dyn Fn()>| tour.at(ms, f);
    let idle = |ms: u64, what: &'static str| {
        let d = demo.clone();
        tour.check(ms, what, move || d.layout.dragged_child().is_none() && d.layout.rubberband_rect().is_none());
    };
    let shot = |ms: u64, name: &'static str| {
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = window.clone();
            at(ms, Box::new(move || gtk_smth_demos::demo::capture(&w, &std::path::Path::new(&dir).join(name))));
        }
    };
    let step = |ms: u64, what: &'static str, f: fn(&Demo)| {
        let (d, t) = (demo.clone(), tour.clone());
        at(ms, Box::new(move || {
            f(&d);
            t.report(&format!("{what}: container in sync with the store"), d.in_sync());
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
        // From the padding (CSS, so outside the content box: negative coordinates).
        layout.script_rubberband_begin((-8.0, -8.0), gdk::ModifierType::empty());
        let n = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let k = n.get();
            n.set(k + 1);
            let f = (k as f64 / 40.0).min(1.0);
            layout.script_rubberband_to((-8.0 + (to.0 + 8.0) * f, -8.0 + (to.1 + 8.0) * f));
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
    idle(1300, "the rubber band ended");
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
        let (d, t) = (demo.clone(), tour.clone());
        at(ms, Box::new(move || {
            let _ = d.layout.activate_action(&format!("animated-layout.{action}"), None);
            t.report(&format!("keyboard {action}: container in sync with the store"), d.in_sync());
        }));
    }
    shot(7650, "6-keyboard-reorder.png");
    // Drag the first tile across: the container's own drag, through `reorder`, into the
    // store.
    let d = demo.clone();
    at(8600, Box::new(move || drag(&d, 0, (6.5, 2.5), 90)));
    shot(9600, "7-drag.png");
    idle(10500, "the drag ended");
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
    // Filter through the model: tiles mentioning "wrap" stay, the rest fade out. Then
    // reorder in the filtered view (the item moves in the store under the filter).
    let (d, t) = (demo.clone(), tour.clone());
    at(14600, Box::new(move || {
        d.set_query("wrap");
        t.report(&format!("filter \"wrap\": {} shown of {} in the store; in sync", d.layout.layout_children().len(), d.store.n_items()), d.in_sync());
    }));
    shot(14750, "11-filter-fading.png");
    shot(15600, "12-filtered.png");
    let d = demo.clone();
    at(16000, Box::new(move || drag(&d, 0, (7.0, 0.0), 60)));
    shot(16700, "13-drag-filtered.png");
    idle(17400, "the drag ended");
    let d = demo.clone();
    at(17600, Box::new(move || d.set_query("")));
    shot(17750, "14-filter-cleared.png");
    // Sort through the model: by size, by number; reordering is refused while sorted.
    let (d, t) = (demo.clone(), tour.clone());
    at(18600, Box::new(move || {
        d.set_sort(2);
        t.report("sort by size: in sync", d.in_sync());
    }));
    shot(18750, "15-sort-by-size-moving.png");
    shot(19600, "16-sorted-by-size.png");
    let (d, t) = (demo.clone(), tour.clone());
    at(20000, Box::new(move || {
        let first = d.layout.layout_children()[0].clone();
        t.report("reorder while sorted: refused", !d.layout.request_reorder(&first, 3));
    }));
    let d = demo.clone();
    at(20400, Box::new(move || d.set_sort(1)));
    shot(21300, "17-sorted-by-number.png");
    let d = demo.clone();
    at(21700, Box::new(move || d.set_sort(0)));
    // Homogeneous, spacing and fitting columns, through the layout object's GObject
    // properties.
    let d = demo.clone();
    at(22500, Box::new(move || {
        let layout = d.layout.layout();
        layout.set_property("row-spacing", 30u32);
        layout.set_property("max-children-per-line", 6u32);
    }));
    shot(23500, "18-spacing-children-per-line.png");
    let (r, w, app, d, t) = (recorder, window.clone(), app.clone(), demo.clone(), tour.clone());
    at(24200, Box::new(move || {
        t.report(&format!("end: {} items, container in sync with the store", d.store.n_items()), d.in_sync());
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        t.summary();
        app.quit();
    }));
    tour.start();
}

/// A scripted drag of the tile at `index`, `step` px per frame for `frames` frames, let go.
fn drag(d: &Rc<Demo>, index: usize, step: (f64, f64), frames: u32) {
    let layout = d.layout.clone();
    let Some(item) = layout.child_at_index(index) else { return };
    let (x, y) = layout.position_of(&item).unwrap_or_default();
    let start = (x + 40.0, y + 30.0);
    layout.script_drag_begin(start);
    let (d, n) = (d.clone(), Rc::new(Cell::new(0u32)));
    glib::timeout_add_local(Duration::from_millis(16), move || {
        let k = n.get();
        n.set(k + 1);
        if k >= frames {
            layout.script_drag_end(true);
            println!("check drag: container in sync with the model: {}", if d.in_sync() { "ok" } else { "FAILED" });
            return glib::ControlFlow::Break;
        }
        layout.script_drag_to((start.0 + k as f64 * step.0, start.1 + k as f64 * step.1));
        glib::ControlFlow::Continue
    });
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = std::env::var_os("SMTH_FEATURES").is_some();
    let flags = if scripted { gio::ApplicationFlags::NON_UNIQUE } else { gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.TilesModel").flags(flags).build();
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(gtk_smth_demos::demo::CSS);
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        if std::env::var_os("SMTH_RTL").is_some() {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
    });
    app.connect_activate(build_ui);
    app.run_with_args::<&str>(&[])
}
