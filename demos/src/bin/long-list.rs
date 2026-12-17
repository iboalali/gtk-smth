//! A long list (5000 items by default) in a stock `GtkListView` or `GtkGridView`, animated
//! from outside by `ListAnimator`. GTK does the virtualization, recycling, scrolling,
//! selection (multiple: click, Ctrl/Shift, rubber band, keyboard), sections and
//! accessibility; the animator makes model changes glide.
//!
//! The model chain is what an app would have: a `gio::ListStore` of `RowObject`s, a
//! `GtkSortListModel` (the sort drop-down; sections by hundreds when **Sections** is on), a
//! `GtkFilterListModel` (the search field) and a `GtkMultiSelection`. Every button changes
//! the store or the filter and sorter, never the list view:
//!
//! - **+** inserts a row near the top of the view, the bin removes the selected rows, ✕ on a
//!   row removes it;
//! - **Shuffle** replaces the store in one `splice` (every row moves);
//! - **Live** inserts and removes a row near the view every 300 ms, also while you scroll;
//! - **Grid** swaps the list view for a grid view (same model); resizing the window
//!   changes its column count, which animates;
//! - **Animate** off shows the stock list view without the animator, to compare;
//! - **Slow** runs the animations at 20%.
//!
//! A row opens into a page of an `AdwNavigationView` (its arrow button, Enter, or a
//! double click), as a shared element transition of the `TransitionLayer` around the
//! view: the row's number flies to the page's large one, or (**Open: row**) the row
//! itself opens into the whole page as a container transform. Each row's element has
//! its item for a key, set when the factory binds the row and cleared when it unbinds
//! it, so it is the item that is followed, never the row widget. On the page,
//! **Previous**, **Next** and **+1000** go on to another row, **Remove** takes the row
//! out of the list and **Shuffle** moves it; then go back (the button, Escape, a swipe)
//! and the element flies to where its row is now: into it, over the edge of the list
//! its row is beyond (nothing is scrolled), into the row the list was scrolled to
//! (**Back: scroll to the row**), or nowhere when the row is gone.
//!
//! Scripted runs (`SMTH_SEED` fixes the random choices, `SMTH_ITEMS=<n>` the size):
//!
//! - `SMTH_BENCH=<seconds>`: scrolls up and down continuously while inserting, removing,
//!   filtering, sorting and shuffling every 150 ms, then prints the frame stats and quits.
//!   `SMTH_ANIMATE=0` runs the same on the stock list view (no animator in the widget
//!   tree), `SMTH_GRID=1` on a grid view.
//! - `SMTH_DEMO=<file.mp4>` records a tour (`-` for none; `SMTH_CAPTURE=<dir>` saves PNGs
//!   mid-animation) and prints checks after each step.
//! - `SMTH_LIST_TOUR=<file.mp4>` (`-` for none) is the tour of the rows that open: it
//!   opens rows and goes back in each of the cases above, in the list and the grid, as
//!   a number and as a row, checks every frame, prints `check ...: ok` or `FAILED` and
//!   ends with `checks: N ok, M failed` (exit status 1 if any failed).
//! - `SMTH_OPEN_BENCH=<seconds>` opens a row and goes back every 700 ms for that long
//!   and prints the CPU time per frame, of the frames in which the page is on its way
//!   (between 2% and 98% in). `SMTH_OPEN=number|row|off` picks what is shared
//!   (`off`: the same navigation without shared elements), `SMTH_OPEN_FAR=1` has the
//!   page go on to the row 1000 further 350 ms before it goes back (so the way back is
//!   over the edge, or with `SMTH_RETURN=reveal` to the row the list is scrolled to;
//!   `SMTH_RETURN=fade` fades; `SMTH_STEP_GAP=<ms>` another wait, `0` none: in the same
//!   turn of the main loop). `SMTH_FRAME_LOG=1` also prints every frame of each
//!   navigation by phase, with the rows bound, and how long each `pop()` took.
//! - `SMTH_LIST_PROBE=1` is for swiping back with real (simulated) fingers from outside
//!   (`demos/scripts/drive-long-list.py`); with `SMTH_FRAME_LOG=1` it prints every
//!   frame of each swipe.
//! - `SMTH_ANIMATIONS=0` turns GTK's animations off (in this process only).
//! - `SMTH_TIMED=<ms>[,<easing>]` runs the animator on a timed curve, and
//!   `SMTH_SLOW_FIRST_FRAME=<ms>` makes the first frame of each animation slow
//!   (`SMTH_PACING_GUARD=0` turns the frame-pacing guard off): see
//!   `gtk_smth_demos::toggles`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::{gdk, gio, glib, subclass::prelude::*};

use gtk_smth::__private::FlightInfo;
use gtk_smth::motion::{MotionLevel, level};
use gtk_smth::{ListAnimator, Rect, Resolve, SharedElement, SharedMode, TransitionLayer};
use gtk_smth_demos::stats::FrameStats;

thread_local! {
    /// A check of the tour failed: the exit status says so.
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

const WORDS: [&str; 12] =
    ["apple", "river", "cloud", "stone", "lamp", "garden", "window", "paper", "orbit", "maple", "harbor", "violet"];

const CSS: &str = "
.row-number { font-weight: bold; font-feature-settings: 'tnum'; min-width: 4em; }
.cell { padding: 10px; border-radius: 10px; background-color: alpha(currentColor, 0.06); }
gridview > child { padding: 4px; }
.detail-number { font-size: 72px; font-weight: 800; font-feature-settings: 'tnum'; }
";

mod imp {
    use super::*;

    #[derive(glib::Properties, Default)]
    #[properties(wrapper_type = super::RowObject)]
    pub struct RowObject {
        #[property(get, construct_only)]
        number: Cell<u32>,
        #[property(get, construct_only)]
        text: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowObject {
        const NAME: &'static str = "DemoRowObject";
        type Type = super::RowObject;
    }

    #[glib::derived_properties]
    impl ObjectImpl for RowObject {}
}

glib::wrapper! {
    pub struct RowObject(ObjectSubclass<imp::RowObject>);
}

impl RowObject {
    fn new(number: u32, text: &str) -> Self {
        glib::Object::builder().property("number", number).property("text", text).build()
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
        (x % n.max(1) as u64) as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Store,
    Up,
    Down,
}

/// What of a row opens into its page (`SMTH_OPEN`, the **Open** drop-down).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OpenAs {
    /// The row's number flies to the page's large one.
    Number,
    /// The row is a container that opens into the whole page.
    Row,
    /// Nothing is shared: the navigation as it is without.
    Nothing,
}

/// Where an element goes on the way back when its row has no widget (`SMTH_RETURN`, the
/// **Back** drop-down on the page).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WayBack {
    /// Over the edge of the list its row is beyond (the layer's default).
    Edge,
    /// The list is scrolled to the row (`Resolve::Reveal`).
    Reveal,
    /// It fades out where it is (`Resolve::Lost`).
    Fade,
}

struct Demo {
    layer: TransitionLayer,
    nav: adw::NavigationView,
    root: adw::NavigationPage,
    detail: adw::NavigationPage,
    /// The page as a shared element: the open end of a row that opens whole.
    page: SharedElement,
    /// The page's large number.
    hero: SharedElement,
    hero_text: gtk::Label,
    /// The row the page shows.
    opened: RefCell<Option<RowObject>>,
    open_as: Cell<OpenAs>,
    way_back: Cell<WayBack>,
    store: gio::ListStore,
    sorted: gtk::SortListModel,
    sort: Cell<Sort>,
    sections: Cell<bool>,
    filter: gtk::CustomFilter,
    query: RefCell<String>,
    selection: gtk::MultiSelection,
    animator: Option<ListAnimator>,
    scrolled: gtk::ScrolledWindow,
    list: RefCell<gtk::Widget>,
    status: gtk::Label,
    stats: RefCell<Option<Rc<FrameStats>>>,
    rng: Rng,
    next_number: Cell<u32>,
    live: RefCell<Option<glib::SourceId>>,
}

fn number_of(o: &glib::Object) -> u32 {
    o.downcast_ref::<RowObject>().map_or(0, RowObject::number)
}

impl Demo {
    fn random_row(&self) -> RowObject {
        let number = self.next_number.get();
        self.next_number.set(number + 1);
        let n = 2 + self.rng.below(4);
        let text: Vec<&str> = (0..n).map(|_| WORDS[self.rng.below(WORDS.len())]).collect();
        RowObject::new(number, &text.join(" "))
    }

    fn vadjustment(&self) -> gtk::Adjustment {
        self.scrolled.vadjustment()
    }

    /// The item of a row drawn near the top of the view (a row at about `y` px down), as
    /// a position in the store.
    fn store_position_near_top(&self, y: f64) -> u32 {
        let list = self.list.borrow().clone();
        let picked = list.pick(40.0, y, gtk::PickFlags::DEFAULT);
        let number = picked.and_then(|w| {
            let mut w = Some(w);
            while let Some(widget) = w {
                if let Some(n) = unsafe { widget.data::<u32>("row-number") } {
                    return Some(unsafe { *n.as_ptr() });
                }
                w = widget.parent();
            }
            None
        });
        let found = number.and_then(|n| (0..self.store.n_items()).find(|&i| self.store.item(i).is_some_and(|o| number_of(&o) == n)));
        found.unwrap_or(0)
    }

    fn insert_near_top(&self) {
        let at = self.store_position_near_top(30.0 + self.rng.below(200) as f64);
        self.store.insert(at.min(self.store.n_items()), &self.random_row());
    }

    fn remove_near_top(&self) {
        if self.store.n_items() > 1 {
            let at = self.store_position_near_top(30.0 + self.rng.below(200) as f64);
            self.store.remove(at.min(self.store.n_items() - 1));
        }
    }

    fn remove_selected(&self) {
        let selected = self.selection.selection();
        let numbers: Vec<u32> = (0..selected.size()).filter_map(|i| self.selection.item(selected.nth(i as u32))).map(|o| number_of(&o)).collect();
        for n in numbers {
            if let Some(i) = (0..self.store.n_items()).find(|&i| self.store.item(i).is_some_and(|o| number_of(&o) == n)) {
                self.store.remove(i);
            }
        }
    }

    fn shuffle(&self) {
        let mut items: Vec<glib::Object> = (0..self.store.n_items()).filter_map(|i| self.store.item(i)).collect();
        for i in (1..items.len()).rev() {
            items.swap(i, self.rng.below(i + 1));
        }
        self.store.splice(0, self.store.n_items(), &items);
    }

    fn set_sort(&self, sort: Sort) {
        self.sort.set(sort);
        let sorter = match sort {
            Sort::Store => None,
            Sort::Up => Some(gtk::CustomSorter::new(|a, b| number_of(a).cmp(&number_of(b)).into())),
            Sort::Down => Some(gtk::CustomSorter::new(|a, b| number_of(b).cmp(&number_of(a)).into())),
        };
        self.sorted.set_sorter(sorter.as_ref());
    }

    fn set_sections(&self, on: bool) {
        self.sections.set(on);
        let sorter = on.then(|| gtk::CustomSorter::new(|a, b| (number_of(a) / 100).cmp(&(number_of(b) / 100)).into()));
        self.sorted.set_section_sorter(sorter.as_ref());
        if let Some(list) = self.list.borrow().downcast_ref::<gtk::ListView>() {
            list.set_header_factory(on.then(header_factory).as_ref());
        }
    }

    fn set_query(&self, query: &str) {
        self.query.replace(query.to_lowercase());
        self.filter.changed(gtk::FilterChange::Different);
    }

    fn set_live(self: &Rc<Self>, on: bool) {
        if let Some(id) = self.live.take() {
            id.remove();
        }
        if on {
            let d = Rc::downgrade(self);
            self.live.replace(Some(glib::timeout_add_local(Duration::from_millis(300), move || {
                let Some(d) = d.upgrade() else { return glib::ControlFlow::Break };
                if d.rng.below(2) == 0 {
                    d.insert_near_top();
                } else {
                    d.remove_near_top();
                }
                glib::ControlFlow::Continue
            })));
        }
    }

    /// Where `row` is in what the list shows (sorted and filtered).
    fn position_of(&self, row: &RowObject) -> Option<u32> {
        (0..self.selection.n_items()).find(|&i| self.selection.item(i).is_some_and(|o| o == *row))
    }

    /// Show `row` on the page: its texts, and its item as the key of what is shared.
    fn show(&self, row: &RowObject) {
        if let Some(number) = self.hero.child().and_downcast::<gtk::Label>() {
            number.set_label(&format!("#{}", row.number()));
        }
        self.hero_text.set_label(&row.text());
        self.detail.set_title(&format!("Row {}", row.number()));
        let item = row.upcast_ref::<glib::Object>();
        match self.open_as.get() {
            OpenAs::Number => {
                self.page.clear_shared_key();
                self.hero.set_key_item(Some(item));
            }
            OpenAs::Row => {
                self.hero.clear_shared_key();
                self.page.set_key_item(Some(item));
            }
            OpenAs::Nothing => {
                self.hero.clear_shared_key();
                self.page.clear_shared_key();
            }
        }
        self.opened.replace(Some(row.clone()));
    }

    fn on_page(&self) -> bool {
        self.nav.visible_page().as_ref() == Some(&self.detail)
    }

    /// Open `row`'s page.
    fn open(&self, row: &RowObject) {
        self.show(row);
        if !self.on_page() {
            self.nav.push(&self.detail);
        }
    }

    /// Open the page of the row at `position` of what the list shows.
    fn open_at(&self, position: u32) {
        if let Some(row) = self.selection.item(position).and_downcast::<RowObject>() {
            self.open(&row);
        }
    }

    fn open_number(&self, number: u32) {
        let row = (0..self.store.n_items()).filter_map(|i| self.store.item(i)).find(|o| number_of(o) == number);
        if let Some(row) = row.and_downcast::<RowObject>() {
            self.open(&row);
        }
    }

    fn back(&self) {
        if self.on_page() {
            let start = std::time::Instant::now();
            self.nav.pop();
            POP_CALLS.with_borrow_mut(|calls| calls.push(start.elapsed().as_secs_f64() * 1000.0));
        }
    }

    /// The page goes on to the row `by` further on in the list.
    fn step(&self, by: i64) {
        let Some(row) = self.opened.borrow().clone() else { return };
        let n = self.selection.n_items() as i64;
        if n == 0 {
            return;
        }
        let at = self.position_of(&row).map_or(0, |p| p as i64);
        if let Some(next) = self.selection.item((at + by).clamp(0, n - 1) as u32).and_downcast::<RowObject>() {
            self.show(&next);
        }
    }

    /// Take the row the page shows out of the list.
    fn remove_opened(&self) {
        let row = self.opened.borrow().clone();
        if let Some(i) = row.and_then(|row| self.store.find(&row)) {
            self.store.remove(i);
        }
    }

    /// Scroll the list by the least it takes to show the row at `position`.
    fn scroll_to(&self, position: u32) {
        let list = self.list.borrow().clone();
        if let Some(l) = list.downcast_ref::<gtk::ListView>() {
            l.scroll_to(position, gtk::ListScrollFlags::NONE, None);
        } else if let Some(g) = list.downcast_ref::<gtk::GridView>() {
            g.scroll_to(position, gtk::ListScrollFlags::NONE, None);
        }
    }

    /// The elements of the rows that are built.
    fn row_elements(&self) -> Vec<SharedElement> {
        let mut found = Vec::new();
        let mut row = self.list.borrow().first_child();
        while let Some(r) = row {
            row = r.next_sibling();
            if let Some(element) = r.first_child().and_then(|c| parts(&c).1) {
                found.push(element);
            }
        }
        found
    }

    /// The element of the row that shows `row` now, if that is built and shown.
    fn row_element(&self, row: &RowObject) -> Option<SharedElement> {
        self.row_elements().into_iter().find(|e| e.is_mapped() && e.key_item().is_some_and(|i| i == *row))
    }

    /// `widget`'s box in the layer.
    fn rect(&self, widget: &impl IsA<gtk::Widget>) -> Option<Rect> {
        let b = widget.as_ref().compute_bounds(&self.layer)?;
        Some(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))
    }

    /// The flight of what is open, if it flies.
    fn flight(&self) -> Option<FlightInfo> {
        self.layer.shared_flights().into_iter().next()
    }

    /// Whether the navigation view is between its two pages.
    fn pages_busy(&self) -> bool {
        self.root.is_mapped() && self.detail.is_mapped()
    }

    /// How much of the page the navigation view shows (1: all of it).
    fn page_shown(&self) -> Option<f64> {
        if !self.detail.is_mapped() {
            return None;
        }
        let offset = self.detail.compute_point(&self.nav, &gtk::graphene::Point::zero())?.x() as f64;
        Some((1.0 - offset.abs() / self.nav.width().max(1) as f64).clamp(0.0, 1.0))
    }

    /// Nothing flies and the view is on one page.
    fn calm(&self) -> bool {
        self.layer.shared_flights().is_empty() && !self.pages_busy()
    }

    /// A list view or a grid view over the same selection.
    fn make_list(&self, grid: bool) -> gtk::Widget {
        let open_as = self.open_as.get();
        let list: gtk::Widget = if grid {
            let g = gtk::GridView::new(Some(self.selection.clone()), Some(row_factory(true, open_as)));
            g.set_max_columns(12);
            g.set_enable_rubberband(true);
            g.connect_activate(|g, position| activate_row(g.upcast_ref(), g.model(), position));
            g.upcast()
        } else {
            let l = gtk::ListView::new(Some(self.selection.clone()), Some(row_factory(false, open_as)));
            l.connect_activate(|l, position| activate_row(l.upcast_ref(), l.model(), position));
            l.set_enable_rubberband(true);
            l.set_show_separators(true);
            if self.sections.get() {
                l.set_header_factory(Some(&header_factory()));
            }
            l.upcast()
        };
        list
    }

    fn is_grid(&self) -> bool {
        self.list.borrow().is::<gtk::GridView>()
    }

    fn set_grid(&self, grid: bool) {
        if self.is_grid() != grid {
            self.rebuild(grid);
        }
    }

    /// What of a row opens into its page: the rows are built anew for it.
    fn set_open_as(&self, open_as: OpenAs) {
        if self.open_as.replace(open_as) != open_as {
            self.rebuild(self.is_grid());
        }
    }

    /// A new list view (or grid view) in place of the one there is.
    fn rebuild(&self, grid: bool) {
        if let Some(a) = &self.animator {
            a.set_list(None::<&gtk::Widget>);
        }
        // Give the old one its model back before dropping it (the animator did).
        let list = self.make_list(grid);
        self.scrolled.set_child(Some(&list));
        self.list.replace(list.clone());
        if let Some(a) = &self.animator {
            a.set_list(Some(&list));
        }
    }

    fn update_status(&self) {
        let shown = self.selection.n_items();
        let selected = self.selection.selection().size();
        let stats = self.stats.borrow().as_ref().map(|s| s.get().summary()).unwrap_or_default();
        let anim = self.animator.as_ref().map_or(" · stock list view", |a| if a.is_animating() { " · animating" } else { "" });
        self.status.set_label(&format!("{} items · {shown} shown · {selected} selected{anim} · {stats}", self.store.n_items()));
    }
}

/// A row: number, words, and a button that removes it (clicks keep working while rows
/// move).
/// A row was activated (Enter, a double click): its page opens.
fn activate_row(list: &gtk::Widget, model: Option<gtk::SelectionModel>, position: u32) {
    if let Some(object) = model.and_then(|m| m.item(position)) {
        let _ = list.activate_action("win.open", Some(&number_of(&object).to_variant()));
    }
}

/// The labels in a row, first to last, and its shared element (if it has one).
fn parts(row: &gtk::Widget) -> (Vec<gtk::Label>, Option<SharedElement>) {
    let (mut labels, mut element) = (Vec::new(), None);
    let mut stack = vec![row.clone()];
    while let Some(w) = stack.pop() {
        if let Some(l) = w.downcast_ref::<gtk::Label>() {
            labels.push(l.clone());
        }
        if let Some(e) = w.downcast_ref::<SharedElement>() {
            element = Some(e.clone());
        }
        let mut c = w.last_child();
        while let Some(child) = c {
            stack.push(child.clone());
            c = child.prev_sibling();
        }
    }
    (labels, element)
}

fn row_factory(grid: bool, open_as: OpenAs) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let number = gtk::Label::builder().xalign(0.0).css_classes(["row-number"]).build();
        let text = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let remove = gtk::Button::builder().icon_name("window-close-symbolic").css_classes(["flat", "circular"]).valign(gtk::Align::Center).build();
        remove.update_property(&[gtk::accessible::Property::Label("Remove")]);
        let open = gtk::Button::builder().icon_name("go-next-symbolic").css_classes(["flat", "circular"]).valign(gtk::Align::Center).tooltip_text("Open").build();
        open.update_property(&[gtk::accessible::Property::Label("Open")]);
        // What flies: the number, as a shared element of its own. Its key is the item
        // the row shows, set when the row is bound (below).
        let number: gtk::Widget = if open_as == OpenAs::Number {
            let element = SharedElement::unkeyed();
            element.set_child(Some(number));
            element.upcast()
        } else {
            number.upcast()
        };
        let row = if grid {
            let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            header.append(&number);
            header.append(&open);
            header.append(&remove);
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).width_request(140).css_classes(["cell"]).build();
            b.append(&header);
            text.set_lines(2);
            text.set_wrap(true);
            b.append(&text);
            b
        } else {
            let b = gtk::Box::builder().spacing(12).margin_start(12).margin_end(6).margin_top(6).margin_bottom(6).build();
            b.append(&number);
            b.append(&text);
            b.append(&open);
            b.append(&remove);
            b
        };
        // Or the row itself, as a container that opens into the page.
        if open_as == OpenAs::Row {
            let element = SharedElement::unkeyed();
            element.set_mode(SharedMode::Bounds);
            element.set_radius(if grid { 10.0 } else { 0.0 });
            element.set_child(Some(row));
            item.set_child(Some(&element));
        } else {
            item.set_child(Some(&row));
        }
        let it = item.downgrade();
        open.connect_clicked(move |button| {
            let Some(object) = it.upgrade().and_then(|i| i.item()) else { return };
            let _ = button.activate_action("win.open", Some(&number_of(&object).to_variant()));
        });
        let item = item.downgrade();
        remove.connect_clicked(move |button| {
            let Some(item) = item.upgrade() else { return };
            let Some(object) = item.item() else { return };
            // The demo's store is the base of the model chain.
            let Some(window) = button.root() else { return };
            if let Some(store) = unsafe { window.data::<gio::ListStore>("store") }.map(|s| unsafe { s.as_ref() }.clone())
                && let Some(i) = store.find(&object)
            {
                store.remove(i);
            }
        });
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let object = item.item().and_downcast::<RowObject>().unwrap();
        let row = item.child().unwrap();
        BOUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        unsafe { row.set_data("row-number", object.number()) };
        let (labels, element) = parts(&row);
        labels[0].set_label(&format!("#{}", object.number()));
        labels[1].set_label(&object.text());
        item.set_accessible_label(&format!("Row {}: {}", object.number(), object.text()));
        // The key is the item, not the row: the list view uses this widget for
        // another item as soon as this one is scrolled away.
        if let Some(element) = element {
            element.set_key_item(Some(object.upcast_ref::<glib::Object>()));
        }
    });
    factory.connect_unbind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        if let Some(element) = item.child().and_then(|row| parts(&row).1) {
            element.clear_shared_key();
        }
    });
    factory
}

fn header_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, header| {
        let header = header.downcast_ref::<gtk::ListHeader>().unwrap();
        header.set_child(Some(&gtk::Label::builder().xalign(0.0).css_classes(["heading"]).build()));
    });
    factory.connect_bind(|_, header| {
        let header = header.downcast_ref::<gtk::ListHeader>().unwrap();
        let first = header.item().map_or(0, |o| number_of(&o)) / 100 * 100;
        header.child().and_downcast::<gtk::Label>().unwrap().set_label(&format!("{first}–{}", first + 99));
    });
    factory
}

/// The demo's window (`demos/tests/long_list_input.rs` builds it the same way).
pub(crate) fn build_ui(app: &adw::Application) {
    let animate = std::env::var("SMTH_ANIMATE").map_or(true, |v| v != "0");
    let n: u32 = std::env::var("SMTH_ITEMS").ok().and_then(|s| s.parse().ok()).unwrap_or(5000);
    let store = gio::ListStore::new::<RowObject>();
    let sorted = gtk::SortListModel::new(Some(store.clone()), None::<gtk::Sorter>);
    let filter = gtk::CustomFilter::new(|_| true);
    let filtered = gtk::FilterListModel::new(Some(sorted.clone()), Some(filter.clone()));
    let selection = gtk::MultiSelection::new(Some(filtered));
    let scrolled = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
    let status = gtk::Label::builder().xalign(0.0).css_classes(["caption", "numeric"]).margin_start(12).margin_end(12).margin_top(6).margin_bottom(6).build();
    let open_as = match std::env::var("SMTH_OPEN").as_deref() {
        Ok("row") => OpenAs::Row,
        Ok("off") => OpenAs::Nothing,
        _ => OpenAs::Number,
    };
    let way_back = match std::env::var("SMTH_RETURN").as_deref() {
        Ok("reveal") => WayBack::Reveal,
        Ok("fade") => WayBack::Fade,
        _ => WayBack::Edge,
    };
    if std::env::var("SMTH_ANIMATIONS").is_ok_and(|v| v == "0")
        && let Some(settings) = gtk::Settings::default()
    {
        settings.set_gtk_enable_animations(false);
    }
    // The page a row opens into: a large number (what the row's number flies to), the
    // row's words, and ways to go on to another row or change the list under the page.
    let hero = SharedElement::unkeyed();
    hero.set_child(Some(gtk::Label::builder().css_classes(["detail-number"]).build()));
    hero.set_halign(gtk::Align::Start);
    let hero_text = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["title-2"]).build();
    let page = SharedElement::unkeyed();
    page.set_mode(SharedMode::Bounds);
    let detail = adw::NavigationPage::builder().title("Row").tag("row").child(&page).build();
    let root = adw::NavigationPage::builder().title("Long list").tag("list").build();
    let nav = adw::NavigationView::new();
    let layer = TransitionLayer::new();
    gtk_smth_demos::toggles::software_effects_from_env(&layer);
    gtk_smth_demos::toggles::raster_cache_from_env();
    let demo = Rc::new(Demo {
        layer: layer.clone(),
        nav: nav.clone(),
        root: root.clone(),
        detail,
        page: page.clone(),
        hero: hero.clone(),
        hero_text: hero_text.clone(),
        opened: RefCell::default(),
        open_as: Cell::new(open_as),
        way_back: Cell::new(way_back),
        store: store.clone(),
        sorted,
        sort: Cell::new(Sort::Store),
        sections: Cell::new(false),
        filter: filter.clone(),
        query: RefCell::default(),
        selection,
        animator: animate.then(ListAnimator::new),
        scrolled: scrolled.clone(),
        list: RefCell::new(gtk::Label::new(None).upcast()),
        status: status.clone(),
        stats: RefCell::default(),
        rng: Rng::new(),
        next_number: Cell::new(0),
        live: RefCell::default(),
    });
    let rows: Vec<RowObject> = (0..n).map(|_| demo.random_row()).collect();
    store.extend_from_slice(&rows);
    // SMTH_TIMED: a timed curve instead of the spring; SMTH_SLOW_FIRST_FRAME: the first
    // frame of each animation is slow (see `gtk_smth_demos::toggles`).
    let slow_start = gtk_smth_demos::toggles::SlowStart::from_env();
    gtk_smth_demos::toggles::reduced_motion_from_env();
    if let Some(animator) = &demo.animator {
        if let Some(timed) = gtk_smth_demos::toggles::timed_from_env() {
            animator.set_timed(Some(timed));
        }
        let a = animator.clone();
        slow_start.watch(animator, move || a.is_animating());
    }
    let d = Rc::downgrade(&demo);
    filter.set_filter_func(move |o| {
        let Some(d) = d.upgrade() else { return true };
        let q = d.query.borrow();
        if q.is_empty() {
            return true;
        }
        let row = o.downcast_ref::<RowObject>().unwrap();
        row.text().contains(q.as_str()) || row.number().to_string().starts_with(q.as_str())
    });

    let grid = std::env::var("SMTH_GRID").is_ok_and(|v| v == "1");
    let list = demo.make_list(grid);
    scrolled.set_child(Some(&list));
    demo.list.replace(list.clone());
    let content: gtk::Widget = match &demo.animator {
        Some(a) => {
            a.set_child(Some(&scrolled));
            a.set_list(Some(&list));
            a.clone().upcast()
        }
        None => scrolled.clone().upcast(),
    };

    // Header bar.
    let header = adw::HeaderBar::new();
    let add = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("Insert a row near the top").build();
    let remove = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Remove the selected rows").build();
    let shuffle = gtk::Button::builder().icon_name("media-playlist-shuffle-symbolic").tooltip_text("Shuffle").build();
    let live = gtk::ToggleButton::builder().label("Live").tooltip_text("Insert and remove rows near the view").build();
    header.pack_start(&add);
    header.pack_start(&remove);
    header.pack_start(&shuffle);
    header.pack_start(&live);
    let search = gtk::SearchEntry::builder().placeholder_text("Filter").width_chars(12).build();
    header.set_title_widget(Some(&search));
    let sort = gtk::DropDown::from_strings(&["Store order", "Number ↑", "Number ↓"]);
    let view = gtk::DropDown::from_strings(&["List", "Grid"]);
    view.set_selected(grid as u32);
    let sections = gtk::ToggleButton::with_label("Sections");
    let anim = gtk::ToggleButton::builder().label("Animate").active(animate).sensitive(animate).build();
    let slow = gtk::ToggleButton::with_label("Slow");
    let opens = gtk::DropDown::from_strings(&["Open: number", "Open: row"]);
    opens.set_tooltip_text(Some("What of a row opens into its page"));
    opens.set_selected((open_as == OpenAs::Row) as u32);
    opens.set_sensitive(open_as != OpenAs::Nothing);
    let d = demo.clone();
    opens.connect_selected_notify(move |dd| d.set_open_as(if dd.selected() == 1 { OpenAs::Row } else { OpenAs::Number }));
    for w in [slow.upcast_ref::<gtk::Widget>(), anim.upcast_ref(), sections.upcast_ref(), opens.upcast_ref(), view.upcast_ref(), sort.upcast_ref()] {
        header.pack_end(w);
    }

    let d = demo.clone();
    add.connect_clicked(move |_| d.insert_near_top());
    let d = demo.clone();
    remove.connect_clicked(move |_| d.remove_selected());
    let d = demo.clone();
    shuffle.connect_clicked(move |_| d.shuffle());
    let d = demo.clone();
    live.connect_toggled(move |b| d.set_live(b.is_active()));
    let d = demo.clone();
    search.connect_search_changed(move |e| d.set_query(&e.text()));
    let d = demo.clone();
    sort.connect_selected_notify(move |dd| d.set_sort([Sort::Store, Sort::Up, Sort::Down][dd.selected() as usize]));
    let d = demo.clone();
    view.connect_selected_notify(move |dd| d.set_grid(dd.selected() == 1));
    let d = demo.clone();
    sections.connect_toggled(move |b| d.set_sections(b.is_active()));
    let d = demo.clone();
    anim.connect_toggled(move |b| {
        if let Some(a) = &d.animator {
            a.set_list(b.is_active().then(|| d.list.borrow().clone()).as_ref());
        }
    });
    let d = demo.clone();
    slow.connect_toggled(move |b| {
        if let Some(a) = &d.animator {
            a.set_time_scale(if b.is_active() { 0.2 } else { 1.0 });
        }
    });

    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&content);
    body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    body.append(&status);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&body));
    // The page.
    let button = |label: &str, tip: &str| gtk::Button::builder().label(label).tooltip_text(tip).build();
    let previous = button("Previous", "The page goes on to the row before");
    let next = button("Next", "The page goes on to the next row");
    let far = button("+1000", "The page goes on to the row 1000 further: one that isn't built");
    let take_out = button("Remove", "Take this row out of the list");
    let mix = button("Shuffle", "Shuffle the list under the page");
    let back = gtk::DropDown::from_strings(&["Back: over the edge", "Back: scroll to the row", "Back: fade"]);
    back.set_tooltip_text(Some("Where the way back goes when the row isn't built"));
    back.set_selected(match way_back {
        WayBack::Edge => 0,
        WayBack::Reveal => 1,
        WayBack::Fade => 2,
    });
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for b in [&previous, &next, &far, &take_out, &mix] {
        buttons.append(b);
    }
    buttons.append(&back);
    let hint = gtk::Label::builder()
        .label("Go on to another row, or change the list, then go back: the number flies to where its row is now.")
        .xalign(0.0)
        .wrap(true)
        .css_classes(["dim-label"])
        .build();
    let detail_body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_start(24).margin_end(24).margin_top(24).margin_bottom(24).build();
    detail_body.append(&hero);
    detail_body.append(&hero_text);
    detail_body.append(&buttons);
    detail_body.append(&hint);
    let detail_toolbar = adw::ToolbarView::new();
    detail_toolbar.add_top_bar(&adw::HeaderBar::new());
    detail_toolbar.set_content(Some(&detail_body));
    detail_toolbar.add_css_class("background");
    page.set_child(Some(detail_toolbar));
    let d = demo.clone();
    previous.connect_clicked(move |_| d.step(-1));
    let d = demo.clone();
    next.connect_clicked(move |_| d.step(1));
    let d = demo.clone();
    far.connect_clicked(move |_| d.step(1000));
    let d = demo.clone();
    take_out.connect_clicked(move |_| d.remove_opened());
    let d = demo.clone();
    mix.connect_clicked(move |_| d.shuffle());
    let d = demo.clone();
    back.connect_selected_notify(move |dd| d.way_back.set([WayBack::Edge, WayBack::Reveal, WayBack::Fade][dd.selected() as usize]));

    // The navigation view in a transition layer: the layer follows the view's pushes,
    // pops and swipes, and flies what the two pages share. A key that has nowhere to
    // go on the way back (its row isn't built) is asked about.
    root.set_child(Some(&toolbar));
    nav.add(&root);
    layer.set_child(Some(&nav));
    if open_as != OpenAs::Nothing {
        layer.set_navigation_view(Some(&nav));
    }
    let d = Rc::downgrade(&demo);
    layer.connect_resolve(move |_, _| match d.upgrade().map(|d| d.way_back.get()) {
        Some(WayBack::Reveal) => Resolve::Reveal,
        Some(WayBack::Fade) => Resolve::Lost,
        _ => Resolve::Auto,
    });
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Long list")
        .default_width(720)
        .default_height(820)
        .content(&layer)
        .build();
    unsafe { window.set_data("store", store.clone()) };
    let action = gio::SimpleAction::new("open", Some(glib::VariantTy::UINT32));
    let d = Rc::downgrade(&demo);
    action.connect_activate(move |_, number| {
        if let (Some(d), Some(number)) = (d.upgrade(), number.and_then(|v| v.get::<u32>())) {
            d.open_number(number);
        }
    });
    window.add_action(&action);

    let bench = std::env::var("SMTH_BENCH").ok().and_then(|s| s.parse::<f64>().ok());
    let running = Rc::new(Cell::new(bench.is_none()));
    let r = running.clone();
    // (The rows-that-open benchmark counts the frames in which the page is on its way:
    // the frame that ends a push unmaps the list page and its two hundred rows, with
    // or without shared elements, and would drown what is measured.)
    let transit = std::env::var_os("SMTH_OPEN_BENCH").map(|_| demo.clone());
    let stats = FrameStats::attach(&window, move || match &transit {
        Some(d) => d.pages_busy() && d.page_shown().is_some_and(|shown| shown > 0.02 && shown < 0.98),
        None => r.get(),
    });
    demo.stats.replace(Some(stats.clone()));
    if std::env::var_os("SMTH_RENDER_PROFILE").is_some() {
        // (Measured from the layer down: the frames' render nodes are kept for the
        // render profile.)
        window.set_content(None::<&gtk::Widget>);
        window.set_content(Some(&stats.meter(&layer)));
    }
    let d = Rc::downgrade(&demo);
    glib::timeout_add_local(Duration::from_millis(250), move || {
        let Some(d) = d.upgrade() else { return glib::ControlFlow::Break };
        d.update_status();
        glib::ControlFlow::Continue
    });

    if let Some(seconds) = bench {
        run_bench(app, &window, &demo, seconds, running, stats);
    } else if let Some(path) = std::env::var_os("SMTH_DEMO") {
        run_tour(app, &window, &demo, path.into());
    } else if let Some(seconds) = std::env::var("SMTH_OPEN_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        open_bench(app, &demo, &stats, seconds);
    } else if let Some(path) = std::env::var_os("SMTH_LIST_TOUR") {
        open_tour(app, &window, &demo, path.into());
    } else if std::env::var_os("SMTH_LIST_PROBE").is_some() {
        probe(&window, &demo);
    }
    window.present();
}

/// `SMTH_BENCH`: scroll continuously while changing the model every 150 ms.
fn run_bench(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, seconds: f64, running: Rc<Cell<bool>>, stats: Rc<FrameStats>) {
    let (d, app, w) = (demo.clone(), app.clone(), window.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        running.set(true);
        stats.reset();
        let start = std::time::Instant::now();
        // Scroll at ~600 px/s, turning at the ends of a 6000 px stretch.
        let dir = Rc::new(Cell::new(1.0));
        let (d2, dir2) = (d.clone(), dir.clone());
        let scroll_tick = Rc::new(RefCell::new(Some(d.scrolled.add_tick_callback(move |_, _| {
            let adj = d2.vadjustment();
            let v = adj.value() + 10.0 * dir2.get();
            if v > 6000.0_f64.min(adj.upper() - adj.page_size()) || v < 0.0 {
                dir2.set(-dir2.get());
            }
            adj.set_value(v);
            glib::ControlFlow::Continue
        }))));
        let step = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(150), move || {
            let k = step.get();
            step.set(k + 1);
            if start.elapsed().as_secs_f64() > seconds {
                let s = stats.get();
                let kind = if d.animator.is_some() { "animated" } else { "stock" };
                let view = if d.list.borrow().is::<gtk::GridView>() { "grid" } else { "list" };
                println!("bench {kind} {view}: {} · {} items", s.summary(), d.store.n_items());
                println!("{}", s.phases_summary());
                println!("{}", s.presented_summary());
                if let Some(id) = scroll_tick.take() {
                    id.remove();
                }
                w.close();
                app.quit();
                return glib::ControlFlow::Break;
            }
            match k % 20 {
                0 | 4 | 8 | 12 | 16 => d.insert_near_top(),
                2 | 6 | 10 | 14 | 18 => d.remove_near_top(),
                3 => d.set_query("ap"),
                5 => d.set_query(""),
                9 => d.set_sort(Sort::Up),
                11 => d.set_sort(Sort::Store),
                15 => d.shuffle(),
                _ => {}
            }
            glib::ControlFlow::Continue
        });
    });
}

/// One step of the tour.
type Step = Box<dyn Fn(&Rc<Demo>)>;

/// `SMTH_DEMO`: a tour of the changes, with checks.
fn run_tour(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, path: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    // Steps run in order; what a step did is looked at once two frames have shown it, not
    // after a fixed delay (see `gtk_smth_demos::tour`).
    let tour = gtk_smth_demos::tour::Tour::new(800);
    let at = |ms: u64, f: Box<dyn Fn()>| tour.at(ms, f);
    let frame_count = {
        let w = window.clone();
        move || w.frame_clock().map_or(0, |c| c.frame_counter())
    };
    let shot = |ms: u64, name: &'static str| {
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = window.clone();
            at(ms, Box::new(move || gtk_smth_demos::demo::capture(&w, &std::path::Path::new(&dir).join(name))));
        }
    };
    let step = |ms: u64, what: &'static str, f: Step| {
        let (d, start) = (demo.clone(), Rc::new(Cell::new(i64::MAX)));
        let (s, fc, w) = (start.clone(), frame_count.clone(), window.clone());
        at(ms, Box::new(move || {
            f(&d);
            s.set(fc());
            w.queue_draw();
        }));
        // Two frames later: what moves and how many pictures of gone rows fade.
        let (d, fc, w) = (demo.clone(), frame_count.clone(), window.clone());
        tour.wait_then(
            ms + 1,
            format!("{what}: two frames drawn"),
            move || {
                w.queue_draw();
                fc() >= start.get().saturating_add(2)
            },
            move || {
                let ghosts = d.animator.as_ref().map_or(0, ListAnimator::n_ghosts);
                let animating = d.animator.as_ref().is_some_and(ListAnimator::is_animating);
                println!("{what}: {} items, {} shown, rows moving {animating}, {ghosts} pictures", d.store.n_items(), d.selection.n_items());
            },
        );
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path.as_os_str() != "-" {
        let (r, w) = (recorder.clone(), window.clone());
        at(0, Box::new(move || match Recorder::start(&w, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        }));
    }
    // Select the third row; it keeps its selection through moves.
    step(200, "select row 3", Box::new(|d| {
        d.selection.select_item(2, true);
    }));
    step(700, "insert near the top", Box::new(|d| d.store.insert(1, &d.random_row())));
    shot(780, "1-insert-mid.png");
    step(1600, "remove row 2", Box::new(|d| d.store.remove(1)));
    shot(1680, "2-remove-mid.png");
    step(2500, "move row 0 to 5 (remove + insert)", Box::new(|d| {
        let o = d.store.item(0).unwrap();
        d.store.remove(0);
        d.store.insert(5, &o);
    }));
    shot(2580, "3-move-mid.png");
    step(3400, "filter \"ap\"", Box::new(|d| d.set_query("ap")));
    shot(3480, "4-filter-mid.png");
    step(4400, "clear the filter", Box::new(|d| d.set_query("")));
    step(5400, "sort by number", Box::new(|d| d.set_sort(Sort::Up)));
    shot(5480, "5-sort-mid.png");
    step(6400, "back to store order, shuffle (one splice of every row)", Box::new(|d| {
        d.set_sort(Sort::Store);
        d.shuffle();
    }));
    shot(6480, "6-shuffle-mid.png");
    step(7400, "sections by hundreds", Box::new(|d| d.set_sections(true)));
    shot(7480, "7-sections-mid.png");
    step(8400, "insert in a section", Box::new(|d| d.insert_near_top()));
    step(9200, "live changes while scrolling", Box::new(|d| {
        d.set_live(true);
        let adj = d.vadjustment();
        let n = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(16), move || {
            n.set(n.get() + 1);
            adj.set_value(adj.value() + 8.0);
            if n.get() > 180 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        });
    }));
    shot(10200, "8-live-scroll.png");
    step(12400, "grid view", Box::new(|d| {
        d.set_live(false);
        d.set_sections(false);
        d.set_grid(true);
    }));
    step(13200, "grid: remove the first shown", Box::new(|d| {
        if let Some(i) = d.selection.item(0).and_then(|o| d.store.find(&o)) {
            d.store.remove(i);
        }
    }));
    shot(13280, "9-grid-remove-mid.png");
    step(14200, "grid: narrower (fewer columns)", Box::new(|d| {
        if let Some(a) = &d.animator {
            a.set_margin_end(300);
        }
    }));
    shot(14300, "10-grid-reflow-mid.png");
    step(15400, "grid: shuffle", Box::new(|d| d.shuffle()));
    let (r, app, w, d, t) = (recorder, app.clone(), window.clone(), demo.clone(), tour.clone());
    at(17000, Box::new(move || {
        let selected = d.selection.selection();
        println!("end: {} items, {} selected", d.store.n_items(), selected.size());
        if let Some(rec) = r.take() {
            rec.finish(w.frame_clock().map_or(0, |c| c.frame_time()));
        }
        t.summary();
        w.close();
        app.quit();
    }));
    tour.start();
}

/// `SMTH_OPEN_BENCH`: open a row and go back, every 700 ms.
fn open_bench(app: &adw::Application, demo: &Rc<Demo>, stats: &Rc<FrameStats>, seconds: u64) {
    let far = std::env::var_os("SMTH_OPEN_FAR").is_some();
    let gap: u64 = std::env::var("SMTH_STEP_GAP").ok().and_then(|v| v.parse().ok()).unwrap_or(350);
    let (d, s, a) = (demo.clone(), stats.clone(), app.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        s.reset();
        if std::env::var_os("SMTH_FRAME_LOG").is_some() {
            // (Every frame of a navigation: "push" or "pop", how much of the page shows
            // after it, and how many rows were bound since the frame before.)
            let d = d.clone();
            s.log_frames(move || d.pages_busy().then(|| format!("{} {:.3} {:3} rows", if d.on_page() { "push" } else { "pop" }, d.page_shown().unwrap_or(0.0), BOUND.swap(0, std::sync::atomic::Ordering::Relaxed))));
        }
        if std::env::var_os("SMTH_RENDER_PROFILE").is_some() {
            let d = d.clone();
            s.sample_nodes_when(3, 12, move || d.pages_busy() && d.page_shown().is_some_and(|shown| shown > 0.1 && shown < 0.9));
        }
        let switches = Rc::new(Cell::new(0_u32));
        let (d2, n) = (d.clone(), switches.clone());
        // (With the list scrolled to the row on the way back, the next row to open is
        // the one it was scrolled to: 3 and 1003 in turn.)
        let base = Cell::new(3_i64);
        glib::timeout_add_local(Duration::from_millis(700), move || {
            if d2.on_page() {
                if far {
                    let by = if d2.way_back.get() == WayBack::Reveal && base.get() != 3 { -1000 } else { 1000 };
                    d2.step(by);
                    if d2.way_back.get() == WayBack::Reveal {
                        base.set(base.get() + by);
                    }
                    // (Back a while after the page went on, as a person would: not in
                    // the same turn of the main loop. `SMTH_STEP_GAP=0`: in the same.)
                    if gap == 0 {
                        d2.back();
                    } else {
                        let d3 = d2.clone();
                        glib::timeout_add_local_once(Duration::from_millis(gap), move || d3.back());
                    }
                } else {
                    d2.back();
                }
            } else {
                d2.open_at(base.get() as u32);
            }
            n.set(n.get() + 1);
            glib::ControlFlow::Continue
        });
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            let st = s.get();
            println!(
                "rows that open ({:?}, back {:?}{}, {}, {}): {} · {} page switches",
                d.open_as.get(),
                d.way_back.get(),
                if far { " from 1000 rows on" } else { "" },
                if d.is_grid() { "grid" } else { "list" },
                if d.animator.is_some() { "animator" } else { "stock list" },
                st.summary(),
                switches.get(),
            );
            println!("{}", st.phases_summary());
            println!("{}", st.presented_summary());
            if let Some(line) = gtk_smth_demos::toggles::kept_shadows_line() {
                println!("{line}");
            }
            if let Some(line) = gtk_smth_demos::toggles::occlusion_line() {
                println!("{line}");
            }
            if std::env::var_os("SMTH_RENDER_PROFILE").is_some() {
                println!("{}", gtk_smth_demos::render_profile::report(&s.take_samples(), None));
            }
            if std::env::var_os("SMTH_FRAME_LOG").is_some() {
                print_frame_log(&s.take_log());
            }
            a.quit();
        });
    });
}

/// `SMTH_FRAME_LOG`: every frame of each navigation (the time since the frame before,
/// the CPU time by phase), then the longest frame of each push and pop.
fn print_frame_log(frames: &[gtk_smth_demos::stats::FrameRecord]) {
    let calls: Vec<String> = POP_CALLS.with_borrow(|calls| calls.iter().map(|ms| format!("{ms:.1}")).collect());
    println!("pop() took (ms): {}", calls.join(" "));
    let mut runs: Vec<Vec<&gtk_smth_demos::stats::FrameRecord>> = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        let kind = |f: &gtk_smth_demos::stats::FrameRecord| f.label.split(' ').next().unwrap_or("").to_owned();
        // (A new navigation: another kind, or more than 0.2 s since the frame before.)
        let new = i == 0 || kind(&frames[i - 1]) != kind(f) || f.frame_time - frames[i - 1].frame_time > 200_000;
        if new {
            runs.push(Vec::new());
        }
        runs.last_mut().unwrap().push(f);
    }
    let ms = |us: u64| us as f64 / 1000.0;
    let mut worst: std::collections::BTreeMap<String, Vec<(usize, f64, f64)>> = Default::default();
    for (n, run) in runs.iter().enumerate() {
        println!("frame log, navigation {n}:");
        for (i, f) in run.iter().enumerate() {
            let since = if i == 0 { 0.0 } else { (f.frame_time - run[i - 1].frame_time) as f64 / 1000.0 };
            println!(
                "  {i:2} {:<20} +{since:5.1} ms · cpu {:6.2} (update {:5.2} · layout {:5.2} · paint {:5.2}) · wall {:6.2}",
                f.label,
                ms(f.cpu_us()),
                ms(f.update_us),
                ms(f.layout_us),
                ms(f.paint_us),
                ms(f.wall_us)
            );
        }
        if let Some((i, f)) = run.iter().enumerate().skip(1).max_by_key(|(_, f)| f.cpu_us()) {
            let kind = f.label.split(' ').next().unwrap_or("").to_owned();
            worst.entry(kind).or_default().push((i, ms(f.cpu_us()), ms(f.wall_us)));
        }
    }
    for (kind, w) in worst {
        let mut cpu: Vec<f64> = w.iter().map(|w| w.1).collect();
        cpu.sort_by(f64::total_cmp);
        let at: Vec<String> = w.iter().map(|w| format!("{}:{:.1}", w.0, w.1)).collect();
        println!("longest frame after the first, {kind}: median {:.2} ms cpu, max {:.2} (frame:ms {})", cpu[cpu.len() / 2], cpu[cpu.len() - 1], at.join(" "));
    }
}

/// What one painted frame showed of what is open.
#[derive(Clone, Debug)]
struct Sample {
    flight: Option<FlightInfo>,
    /// How much of the page the navigation view showed.
    shown: Option<f64>,
    /// The page's end draws itself in its place.
    in_place: bool,
    /// The view was between its two pages.
    busy: bool,
    /// The frame's time (seconds).
    time: f64,
}

/// Note every painted frame (see [`Sample`]).
fn sampler(window: &adw::ApplicationWindow, demo: &Rc<Demo>) -> Rc<RefCell<Vec<Sample>>> {
    let samples: Rc<RefCell<Vec<Sample>>> = Rc::default();
    let (d, s) = (demo.clone(), samples.clone());
    window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (d, s) = (d.clone(), s.clone());
        clock.connect_after_paint(move |clock| {
            let end = if d.open_as.get() == OpenAs::Row { &d.page } else { &d.hero };
            let time = clock.frame_time() as f64 / 1e6;
            s.borrow_mut().push(Sample { flight: d.flight(), shown: d.page_shown(), in_place: end.is_mapped() && !end.is_hidden_in_place(), busy: d.pages_busy(), time });
        });
    });
    samples
}

fn flown(samples: &[Sample]) -> Vec<&FlightInfo> {
    samples.iter().filter_map(|s| s.flight.as_ref()).collect()
}

/// Whether a flight was seen in enough frames: five, or, where the navigation itself
/// had fewer (a machine so busy that its frames come late, the first one most of all:
/// it maps the page), every one of those and at least three. (That it flew in every
/// frame it had to is [`seamless`]'s to say.)
fn enough_frames(samples: &[Sample]) -> bool {
    let flown = flown(samples).len();
    let busy = samples.iter().filter(|s| s.busy).count();
    flown >= 5 || (flown >= 3 && flown >= busy)
}

/// No frame showed what is open nowhere, or twice.
fn seamless(samples: &[Sample]) -> Result<(), String> {
    let gaps = samples.iter().filter(|s| s.busy && s.flight.is_none() && !s.in_place).count();
    let twice = samples.iter().filter(|s| s.flight.is_some() && s.in_place).count();
    if gaps + twice == 0 { Ok(()) } else { Err(format!("{} frames: {gaps} without it, {twice} with it twice", samples.len())) }
}

/// How tall the glyphs of a row's number element are drawn (their ink, from the text
/// node's glyphs and font).
fn number_height(element: &SharedElement) -> Option<f64> {
    fn ink(node: &gtk::gsk::RenderNode) -> Option<f64> {
        use gtk::gsk;
        if let Some(t) = node.downcast_ref::<gsk::TextNode>() {
            let infos = t.glyphs();
            let mut glyphs = gtk::pango::GlyphString::new();
            glyphs.set_size(infos.len() as i32);
            glyphs.glyph_info_mut().clone_from_slice(&infos);
            return Some(glyphs.extents(&t.font()).0.height() as f64 / gtk::pango::SCALE as f64);
        }
        if let Some(c) = node.downcast_ref::<gsk::ContainerNode>() {
            return (0..c.n_children()).find_map(|i| ink(&c.child(i)));
        }
        let child = if let Some(n) = node.downcast_ref::<gsk::TransformNode>() {
            n.child()
        } else if let Some(n) = node.downcast_ref::<gsk::DebugNode>() {
            n.child()
        } else if let Some(n) = node.downcast_ref::<gsk::ClipNode>() {
            n.child()
        } else {
            node.downcast_ref::<gsk::OpacityNode>()?.child()
        };
        ink(&child)
    }
    let label = element.child()?;
    let snapshot = gtk::Snapshot::new();
    element.snapshot_child(&label, &snapshot);
    ink(&snapshot.to_node()?)
}

fn near(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

/// A jump of the flight's box: a frame in which it moved much faster (px per second,
/// so a late frame isn't one) than in the frames before and after it. `Err` says how
/// fast.
fn no_jump(samples: &[Sample]) -> Result<(), String> {
    let boxes: Vec<(Rect, f64)> = samples.iter().filter_map(|s| Some((s.flight.as_ref()?.rect, s.time))).collect();
    let speeds: Vec<f64> = boxes
        .windows(2)
        .filter(|w| w[1].1 > w[0].1)
        .map(|w| {
            let (a, b) = (w[0].0, w[1].0);
            (b.x - a.x).abs().max((b.y - a.y).abs()).max((b.w - a.w).abs()).max((b.h - a.h).abs()) / (w[1].1 - w[0].1)
        })
        .collect();
    for n in 1..speeds.len().saturating_sub(1) {
        let around = speeds[n - 1].max(speeds[n + 1]);
        if speeds[n] > 3.0 * around + 1500.0 {
            let all: Vec<String> = boxes.iter().map(|(r, t)| format!("{:.0}:{:.0},{:.0},{:.0},{:.0}", t * 1000.0, r.x, r.y, r.w, r.h)).collect();
            return Err(format!("a jump: {:.0} px/s between {:.0} and {:.0}; DBG {}", speeds[n], speeds[n - 1], speeds[n + 1], all.join(" ")));
        }
    }
    Ok(())
}

/// What a step of the tour looks at once it is over: the demo, and the frames since
/// the step began.
type Judge = Box<dyn Fn(&Rc<Demo>, &[Sample]) -> Result<(), String>>;

/// `SMTH_LIST_TOUR`: rows that open into the page and go back, in every case.
fn open_tour(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, path: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let tour = gtk_smth_demos::tour::Tour::new(1000);
    let samples = sampler(window, demo);
    // With reduced motion the pages crossfade and nothing flies; with animations off
    // nothing moves at all.
    let moving = level(&demo.layer) == MotionLevel::Full;
    let flies = moving && demo.open_as.get() != OpenAs::Nothing;
    println!("tour: {:?}, motion {:?}, {}", demo.open_as.get(), level(&demo.layer), if demo.animator.is_some() { "list animator" } else { "stock list view" });
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path.as_os_str() != "-" {
        let (r, w) = (recorder.clone(), window.clone());
        tour.at(0, move || match Recorder::start(&w, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    let clock = Cell::new(200_u64);
    let after = |ms: u64| {
        clock.set(clock.get() + ms);
        clock.get()
    };
    // A step: the frames are noted from here on.
    let act = |ms: u64, f: Step| {
        let (d, s) = (demo.clone(), samples.clone());
        tour.at(ms, move || {
            s.borrow_mut().clear();
            f(&d);
        });
    };
    // Something to do in the middle of a transition (at once when nothing moves).
    let midway = |ms: u64, what: &'static str, when: Box<dyn Fn(f64) -> bool>, f: Step| {
        let (d, d2) = (demo.clone(), demo.clone());
        tour.wait_then(ms, what, move || !moving || (d.pages_busy() && d.page_shown().is_some_and(&when)), move || f(&d2));
    };
    let landed = |ms: u64, what: &'static str, on_page: bool| {
        let d = demo.clone();
        tour.check(ms, what, move || d.calm() && d.on_page() == on_page);
    };
    let judge = |ms: u64, what: &'static str, f: Judge| {
        let (d, s, t) = (demo.clone(), samples.clone(), tour.clone());
        tour.at(ms, move || {
            let samples = s.borrow();
            let mut result = if flies {
                f(&d, &samples)
            } else if flown(&samples).is_empty() {
                Ok(())
            } else {
                Err("something flew".into())
            };
            let left = d.row_elements().iter().chain([&d.hero, &d.page]).filter(|e| e.is_hidden_in_place() || e.is_in_flight()).count();
            if left > 0 {
                result = Err(format!("{left} elements left out of their place"));
            }
            if let Err(why) = &result {
                println!("  {why}");
            }
            t.report(what, result.is_ok());
        });
    };
    // Where the row that is about to open is, and how far the list is scrolled.
    let from: Rc<Cell<Option<Rect>>> = Rc::default();
    let scrolled_to = Rc::new(Cell::new(0.0));
    let open = |ms: u64, position: u32| {
        // (Its row is there and laid out first: the list may just have been built
        // anew or scrolled.)
        let d = demo.clone();
        tour.wait_then(
            ms,
            "the row to open is laid out",
            move || d.selection.item(position).and_downcast::<RowObject>().and_then(|row| d.row_element(&row)).is_some_and(|e| e.width() > 0 && e.height() > 0),
            || {},
        );
        let (from, at) = (from.clone(), scrolled_to.clone());
        act(ms, Box::new(move |d| {
            let row = d.selection.item(position).and_downcast::<RowObject>();
            from.set(row.as_ref().and_then(|row| d.row_element(row)).and_then(|e| d.rect(&e)));
            at.set(d.vadjustment().value());
            d.open_at(position);
        }));
    };
    let back = |ms: u64| act(ms, Box::new(|d| d.back()));
    // Opening, in the frames of a judge: from the row, all the way.
    let opened_from_row = {
        let from = from.clone();
        move || -> Judge {
            let from = from.clone();
            Box::new(move |d, samples| {
                let flown = flown(samples);
                let from = from.get().ok_or("the row wasn't there")?;
                let first = flown.first().ok_or("nothing flew")?;
                if !enough_frames(samples) || !near(first.source, from, 2.0) || flown.iter().any(|f| f.to_place || f.lost) {
                    // (How long the frames took, in ms: what a dropped frame looks like;
                    // `*` flew, `b` the navigation was busy.)
                    let gaps: Vec<String> = samples
                        .windows(2)
                        .map(|w| format!("{:.0}{}{}", (w[1].time - w[0].time) * 1000.0, if w[1].flight.is_some() { "*" } else { "" }, if w[1].busy { "b" } else { "" }))
                        .collect();
                    return Err(format!("{} frames, from {:?} (the row: {from:?}); frames {}", flown.len(), first.source, gaps.join(" ")));
                }
                if d.open_as.get() == OpenAs::Row && !flown.iter().all(|f| f.bounds) {
                    return Err("not a container transform".into());
                }
                seamless(samples)
            })
        }
    };
    // Back into the row that shows what the page showed, wherever that is now.
    let back_into_its_row = || -> Judge {
        Box::new(|d, samples| {
            let flown = flown(samples);
            let row = d.opened.borrow().clone().and_then(|row| d.row_element(&row)).and_then(|e| d.rect(&e)).ok_or("its row isn't built")?;
            let last = flown.last().ok_or("nothing flew")?;
            if !enough_frames(samples) || last.to_place || !last.target.is_some_and(|t| near(t, row, 2.0)) {
                return Err(format!("{} frames, to {:?} (the row: {row:?})", flown.len(), last.target));
            }
            seamless(samples)
        })
    };
    // A row's number that flew back over the edge lands at a row's number's size (its
    // glyphs as tall as a built row's: every row's number is as tall), not the page's
    // number scaled by the place's box.
    let at_the_rows_size = |judge: Judge| -> Judge {
        Box::new(move |d, samples| {
            judge(d, samples)?;
            if d.open_as.get() != OpenAs::Number {
                return Ok(());
            }
            let flown = flown(samples);
            let (first, last) = (flown.first().ok_or("nothing flew")?, flown.last().ok_or("nothing flew")?);
            let (Some(from), Some(to)) = (first.glyphs, last.glyphs) else {
                return Err(format!("not flown by its glyphs ({} of {} frames)", flown.iter().filter(|f| f.glyphs.is_some()).count(), flown.len()));
            };
            let row = d.row_elements().into_iter().filter(|e| e.is_mapped()).find_map(|e| number_height(&e)).ok_or("no row's number to compare")?;
            let p = last.progress.clamp(0.0, 1.0);
            if p < 0.97 || (to.h - row).abs() > (1.0 - p) * (from.h - row).abs() + 0.04 * row + 0.5 {
                return Err(format!("its glyphs end {:.2} px tall at {p:.3}, a row's number's are {row:.2}", to.h));
            }
            Ok(())
        })
    };
    // Back over an edge of the list: `below` it or above; nothing was scrolled.
    let over_the_edge = |below: bool, still: bool| -> Judge {
        let at = scrolled_to.clone();
        Box::new(move |d, samples| {
            let flown = flown(samples);
            let list = d.rect(&d.scrolled).ok_or("no list")?;
            let last = flown.last().ok_or("nothing flew")?;
            let to = last.target.ok_or("no target")?;
            let edge = if below { (to.y - (list.y + list.h)).abs() } else { (to.y + to.h - list.y).abs() };
            if !enough_frames(samples) || !last.to_place || edge > 1.0 || last.clip.is_none() {
                return Err(format!("{} frames, to {to:?} (a place: {}, cut off: {}), the list: {list:?}", flown.len(), last.to_place, last.clip.is_some()));
            }
            if still && d.vadjustment().value() != at.get() {
                return Err(format!("the list was scrolled: {} → {}", at.get(), d.vadjustment().value()));
            }
            if d.open_as.get() == OpenAs::Row && !flown.iter().all(|f| f.bounds) {
                return Err("not a container transform".into());
            }
            seamless(samples)
        })
    };

    // A row opens into its page, and the page closes into it.
    open(after(300), 3);
    landed(after(150), "a row's page is shown", true);
    judge(after(20), "it opened from its row, in every frame", opened_from_row());
    back(after(350));
    landed(after(150), "back on the list", false);
    judge(after(20), "and closed into its row", back_into_its_row());

    // The page goes on to the next row: back into that one.
    open(after(350), 3);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.step(1)));
    back(after(250));
    landed(after(150), "back on the list", false);
    judge(after(20), "back into the row the page went on to", back_into_its_row());

    // On to a row far down, which has no widget: over the bottom edge of the list.
    open(after(350), 3);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.step(1000)));
    back(after(250));
    landed(after(150), "back on the list", false);
    judge(after(20), "to a row that isn't built: over the list's bottom edge, nothing scrolled, at a row's number's size", at_the_rows_size(over_the_edge(true, true)));

    // The same with the list scrolled to the row (`Resolve::Reveal`).
    act(after(350), Box::new(|d| d.way_back.set(WayBack::Reveal)));
    open(after(50), 3);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.step(1000)));
    back(after(250));
    landed(after(150), "back on the list", false);
    judge(after(20), "Reveal: the list is scrolled to the row, and it lands there", Box::new(|d, samples| {
        let list = d.rect(&d.scrolled).ok_or("no list")?;
        let row = d.opened.borrow().clone().and_then(|row| d.row_element(&row)).and_then(|e| d.rect(&e)).ok_or("the list wasn't scrolled to the row")?;
        let flown = flown(samples);
        let last = flown.last().ok_or("nothing flew")?;
        if row.y < list.y - 1.0 || row.y + row.h > list.y + list.h + 1.0 || last.to_place || !last.target.is_some_and(|t| near(t, row, 2.0)) {
            return Err(format!("to {:?}, the row {row:?} in {list:?}", last.target));
        }
        seamless(samples)
    }));

    // And faded (`Resolve::Lost`): nothing flies, the page takes it along.
    act(after(350), Box::new(|d| {
        d.way_back.set(WayBack::Fade);
        d.scroll_to(0);
    }));
    open(after(300), 3);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.step(1000)));
    back(after(250));
    landed(after(150), "back on the list", false);
    let nothing_flew = || -> Judge {
        Box::new(|_, samples| {
            let n = flown(samples).len();
            if n == 0 && samples.iter().filter(|s| s.busy).all(|s| s.in_place) { Ok(()) } else { Err(format!("{n} frames with a flight")) }
        })
    };
    judge(after(20), "Lost: nothing flies, the page slides away with it", nothing_flew());

    // The row is removed while its page is open.
    act(after(350), Box::new(|d| d.way_back.set(WayBack::Edge)));
    open(after(50), 3);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.remove_opened()));
    back(after(250));
    landed(after(150), "back on the list", false);
    judge(after(20), "its row was removed: nothing flies", nothing_flew());

    // The list is sorted the other way round under the page. (A stock list view stays
    // with the rows it showed, so the row is usually still there, somewhere else.)
    open(after(350), 3);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.set_sort(Sort::Down)));
    back(after(600));
    landed(after(150), "back on the list", false);
    judge(after(20), "sorted the other way round: to where its row is now (in it, or over the edge it is beyond)", {
        let (into, over) = (back_into_its_row(), over_the_edge(true, false));
        Box::new(move |d, samples| {
            let built = d.opened.borrow().clone().is_some_and(|row| d.row_element(&row).is_some());
            if built { into(d, samples) } else { over(d, samples) }
        })
    });
    act(after(350), Box::new(|d| {
        d.set_sort(Sort::Store);
        d.scroll_to(0);
    }));

    // The list is scrolled far away in the middle of the way back: the row widgets are
    // other items' then.
    open(after(700), 3);
    landed(after(150), "open again", true);
    back(after(300));
    midway(after(1), "the page is part of the way out", Box::new(|shown| shown < 0.75), Box::new(|d| d.scroll_to(1600)));
    landed(after(150), "back on the list", false);
    judge(after(20), "scrolled away mid-way: on over the top edge, without a jump", {
        let over = over_the_edge(false, false);
        Box::new(move |d, samples| {
            no_jump(samples)?;
            over(d, samples)
        })
    });

    // Open, back at once, and open again before that has settled.
    act(after(350), Box::new(|d| d.scroll_to(0)));
    open(after(400), 3);
    midway(after(1), "the page is half in", Box::new(|shown| shown > 0.5), Box::new(|d| d.back()));
    midway(after(1), "and half out again", Box::new(|shown| shown < 0.5), Box::new(|d| d.open_at(3)));
    landed(after(150), "it ends on the page", true);
    judge(after(20), "open, back and open again: all the way without a jump", Box::new(|_, samples| {
        if flown(samples).len() < 5 {
            return Err(format!("{} frames", flown(samples).len()));
        }
        no_jump(samples)
    }));
    back(after(350));
    landed(after(150), "back on the list", false);
    judge(after(20), "and back into its row", back_into_its_row());

    // The grid view.
    act(after(350), Box::new(|d| d.set_grid(true)));
    open(after(500), 4);
    landed(after(150), "grid: a cell's page is shown", true);
    judge(after(20), "grid: it opened from its cell", opened_from_row());
    back(after(350));
    landed(after(150), "back on the grid", false);
    judge(after(20), "grid: and closed into its cell", back_into_its_row());
    open(after(350), 4);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.step(1000)));
    back(after(250));
    landed(after(150), "back on the grid", false);
    judge(after(20), "grid: to a cell that isn't built: over the bottom edge, at a cell's number's size", at_the_rows_size(over_the_edge(true, true)));

    // The whole row as a container that opens into the page (unless the run is about
    // one of the two only).
    if demo.open_as.get() == OpenAs::Number && std::env::var_os("SMTH_OPEN").is_none() {
        act(after(350), Box::new(|d| {
            d.set_grid(false);
            d.set_open_as(OpenAs::Row);
        }));
        open(after(500), 3);
        landed(after(150), "row: its page is shown", true);
        judge(after(20), "row: it opened into the page as a container", opened_from_row());
        back(after(350));
        landed(after(150), "back on the list", false);
        judge(after(20), "row: and closed into its row", back_into_its_row());
        open(after(350), 3);
        landed(after(150), "open again", true);
        act(after(200), Box::new(|d| d.step(1000)));
        back(after(250));
        landed(after(150), "back on the list", false);
        judge(after(20), "row: to a row that isn't built: the container closes over the bottom edge", over_the_edge(true, true));
    }

    let (r, app, w, t) = (recorder, app.clone(), window.clone(), tour.clone());
    tour.at(after(600), move || {
        if let Some(rec) = r.take() {
            rec.finish(w.frame_clock().map_or(0, |c| c.frame_time()));
        }
        t.summary();
        FAILED.set(t.results().1 > 0);
        w.close();
        app.quit();
    });
    tour.start();
}

/// `SMTH_LIST_PROBE`: for swiping back with real (simulated) fingers from outside
/// (`demos/scripts/drive-long-list.py`). Maximized, it opens a row (with
/// `SMTH_OPEN_FAR=1` the page then goes on to the row 1000 further, which isn't built)
/// and prints `probe: ready` when that is shown; from then on it checks every
/// transition the layer follows, frame by frame, and prints how it ended. After a swipe
/// that went all the way it opens a row again the same way and prints `probe: ready`
/// (with `SMTH_RETURN=reveal`, the row the list was scrolled to, and the page goes
/// back the other way: 1003 and 3 in turn). `SMTH_FRAME_LOG=1` also prints every
/// frame of each swipe by phase, with the rows bound.
fn probe(window: &adw::ApplicationWindow, demo: &Rc<Demo>) {
    let far = std::env::var_os("SMTH_OPEN_FAR").is_some();
    let log = std::env::var_os("SMTH_FRAME_LOG").is_some();
    window.maximize();
    let samples = sampler(window, demo);
    let ready = Rc::new(Cell::new(false));
    // (The row opened last, and how far the page goes on from it.)
    let base = Rc::new(Cell::new((3_u32, 1000_i64)));
    let (s, r) = (samples.clone(), ready.clone());
    demo.layer.connect_transition_started(move |_, transition| {
        if r.get() && transition.follows_navigation() {
            s.borrow_mut().clear();
            println!("probe: started");
        }
    });
    let (d, s, r, b) = (demo.clone(), samples.clone(), ready.clone(), base.clone());
    demo.layer.connect_transition_finished(move |_, transition, committed| {
        if !r.get() || !transition.follows_navigation() {
            return;
        }
        {
            let samples = s.borrow();
            let check = |what: &str, ok: bool| println!("check swipe: {what}: {}", if ok { "ok" } else { "FAILED" });
            let flown = flown(&samples);
            let busy = samples.iter().filter(|s| s.busy).count();
            // (To a row that isn't built, the first frame is the page's: the layer asks
            // where the element goes before the next.)
            check("it flew in every frame of the swipe", flown.len() >= 5 && flown.len() + 2 >= busy);
            let in_step = samples.iter().filter_map(|s| Some((s.flight.as_ref()?.progress, s.shown?))).all(|(progress, shown)| (progress - (1.0 - shown)).abs() < 1e-6);
            check("as far on its way as the page is out, in every frame", in_step);
            check("no frame without it, none with two", seamless(&samples).is_ok());
            if far && d.way_back.get() == WayBack::Reveal {
                // (Scrolled ahead, while the page rested: into the row from the start.)
                check("to the row the list was scrolled to, from the first frame", !flown.is_empty() && flown.iter().all(|f| !f.to_place && f.target.is_some()));
            } else if far {
                check("to a place over the list's edge, cut off by it", flown.iter().all(|f| f.to_place) && flown.last().is_some_and(|f| f.clip.is_some()));
            } else {
                check("to its row", flown.iter().all(|f| !f.to_place && f.target.is_some()));
            }
            let mut between: Vec<i64> = flown.iter().filter(|f| f.progress > 0.02 && f.progress < 0.98).map(|f| (f.progress * 1000.0) as i64).collect();
            between.dedup();
            check("it moved with the page", between.len() >= 5);
            let furthest = flown.iter().map(|f| f.progress).fold(0.0, f64::max);
            println!("probe: finished committed={committed} on_page={} frames={} furthest={furthest:.2}", d.on_page(), samples.len());
        }
        if committed && !d.on_page() {
            r.set(false);
            if far && d.way_back.get() == WayBack::Reveal {
                // (The list was scrolled to the row: open that one, and go back the
                // other way.)
                let (at, by) = b.get();
                b.set(((at as i64 + by) as u32, -by));
            }
            let (d, r, b) = (d.clone(), r.clone(), b.clone());
            glib::timeout_add_local_once(Duration::from_millis(300), move || open_for_probe(&d, far, b.get(), r));
        }
    });
    // (Each swipe's frame log when the view is on one page again. With nothing shared
    // no transition says when a swipe starts and ends: the view does.)
    let nothing = demo.open_as.get() == OpenAs::Nothing;
    if log || nothing {
        let (d, r, b) = (demo.clone(), ready.clone(), base.clone());
        let busy = Rc::new(Cell::new(false));
        let furthest = Rc::new(Cell::new(0.0_f64));
        window.connect_realize(move |window| {
            let Some(clock) = window.frame_clock() else { return };
            let (d, r, b) = (d.clone(), r.clone(), b.clone());
            let (busy, furthest) = (busy.clone(), furthest.clone());
            clock.connect_after_paint(move |_| {
                let now = d.pages_busy();
                if now {
                    furthest.set(furthest.get().max(1.0 - d.page_shown().unwrap_or(1.0)));
                }
                if !r.get() || now == busy.replace(now) {
                    return;
                }
                if nothing && now {
                    furthest.set(0.0);
                    println!("probe: started");
                }
                if now {
                    return;
                }
                if log && let Some(stats) = d.stats.borrow().as_ref() {
                    print_frame_log(&stats.take_log());
                    log_swipe(&d, stats);
                }
                if nothing {
                    println!("probe: finished committed={} on_page={} frames=0 furthest={:.2}", !d.on_page(), d.on_page(), furthest.get());
                    if !d.on_page() {
                        r.set(false);
                        let (d, r, b) = (d.clone(), r.clone(), b.clone());
                        glib::timeout_add_local_once(Duration::from_millis(300), move || open_for_probe(&d, far, b.get(), r));
                    }
                }
            });
        });
    }
    let d = demo.clone();
    glib::timeout_add_local_once(Duration::from_millis(1000), move || {
        if log && let Some(stats) = d.stats.borrow().as_ref() {
            log_swipe(&d, stats);
        }
        open_for_probe(&d, far, base.get(), ready);
    });
}

/// Open the row at `at` (with `far`, the page then goes on `by` rows) and print `probe:
/// ready` once that is shown and nothing moves.
fn open_for_probe(d: &Rc<Demo>, far: bool, (at, by): (u32, i64), ready: Rc<Cell<bool>>) {
    d.open_at(at);
    let stepped = Cell::new(false);
    let d = d.clone();
    glib::timeout_add_local(Duration::from_millis(20), move || {
        if d.on_page() && d.calm() {
            if far && !stepped.replace(true) {
                d.step(by);
                return glib::ControlFlow::Continue;
            }
            ready.set(true);
            BOUND.store(0, std::sync::atomic::Ordering::Relaxed);
            println!("probe: ready");
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}

/// `SMTH_FRAME_LOG` in the probe: keep every frame in which both pages are mapped.
fn log_swipe(d: &Rc<Demo>, stats: &FrameStats) {
    BOUND.store(0, std::sync::atomic::Ordering::Relaxed);
    let d = d.clone();
    stats.log_frames(move || d.pages_busy().then(|| format!("swipe {:.3} {:3} rows", d.page_shown().unwrap_or(0.0), BOUND.swap(0, std::sync::atomic::Ordering::Relaxed))));
}

/// The demo's style and direction, when the application starts.
pub(crate) fn startup() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    if std::env::var_os("SMTH_RTL").is_some() {
        gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    }
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = ["SMTH_BENCH", "SMTH_DEMO", "SMTH_OPEN_BENCH", "SMTH_LIST_TOUR", "SMTH_LIST_PROBE"].iter().any(|v| std::env::var_os(v).is_some());
    let flags = if scripted { gio::ApplicationFlags::NON_UNIQUE } else { gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.LongList").flags(flags).build();
    app.connect_startup(|_| startup());
    app.connect_activate(build_ui);
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}

thread_local! {
    /// How long each `pop()` took (ms), for `SMTH_FRAME_LOG`: a list scrolled and laid out
    /// before the pop's animation starts is in it.
    static POP_CALLS: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
}

/// Rows bound by the row factory, for `SMTH_FRAME_LOG`.
static BOUND: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
