//! The tile demo as a relm4 app: a `FactoryVecDeque` of tile components inside an
//! `AnimatedLayout`. Everything goes through relm4 messages: reordering the factory
//! (shuffle, drag) animates through `FactoryView::factory_move_after`, a tile changing its
//! own span tells the container from `update_with_view`, and the layout kind and column
//! count are `#[watch]`ed properties of the container.
//!
//! Tiles use stock widgets only (`gtk::Label`, `gtk::Button`, `gtk::ToggleButton`).
//!
//! Selection is the container's (multiple, like a file manager: click, Ctrl/Shift click,
//! rubber band from the gaps, double click activates). relm4's factory has no selection of
//! its own, and doesn't need one: the selection belongs to the items, so it follows them
//! through factory moves, and the container's child order is the factory order, so the
//! selected items' positions are factory indices (here for "Remove selected"). Ask when
//! needed: a move changes the indices without changing the selection.
//!
//! `PROTO_SHOWCASE=<file.mp4>` records a scripted run, driven by sending the app messages.

use std::cell::Cell;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::glib;
use relm4::factory::{DynamicIndex, FactoryComponent, FactorySender, FactoryVecDeque, Position};
use relm4::prelude::*;

use gtk_smth_prototype::animated_layout::{AnimatedLayout, AnimatedLayoutItem, ChildLayout};
use gtk_smth_prototype::layouts::LayoutKind;
use gtk_smth_prototype::spring::SpringParams;

const TEXTS: [&str; 5] = [
    "Short note.",
    "A medium-length text that wraps onto a second line when the tile is narrow.",
    "A longer text. It wraps over several lines, so a taller tile shows more of it and a \
     short tile cuts it off with an ellipsis at the end of the last line that fits.",
    "Use the ↔ and ↕ buttons to change this tile's size. Press them again before the tiles \
     settle to change the target mid-animation.",
    "This tile is a relm4 factory component built from stock GTK widgets.",
];

/// Same springs as the other demo binaries.
fn normal_spring() -> SpringParams {
    SpringParams::new(0.75, 1.0, 300.0)
}

fn drag_spring() -> SpringParams {
    SpringParams::with_duration(0.4, 0.05)
}

const DRAG_THRESHOLD: f64 = 8.0;

/// Index of a layout in the drop-down. (relm4's `Position` trait has a blanket
/// `.position()` on every type, which shadows `Iterator::position` in this file.)
fn kind_index(kind: LayoutKind) -> u32 {
    Iterator::position(&mut LayoutKind::ALL.iter(), |k| *k == kind).unwrap_or(0) as u32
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

// ---------------------------------------------------------------------------------------
// Tile: one factory component.

#[derive(Debug)]
struct Tile {
    number: u32,
    text: &'static str,
    columns: u32,
    rows: u32,
    starred: bool,
}

impl Tile {
    fn child_layout(&self) -> ChildLayout {
        ChildLayout { columns: self.columns, rows: self.rows, featured: self.starred }
    }
}

/// The factory position of a tile is its span (like `GridPosition` for `gtk::Grid`).
impl Position<ChildLayout, DynamicIndex> for Tile {
    fn position(&self, _index: &DynamicIndex) -> ChildLayout {
        self.child_layout()
    }
}

#[derive(Debug)]
enum TileMsg {
    ToggleWidth,
    ToggleHeight,
    Star(bool),
}

#[derive(Debug)]
enum TileOutput {
    Remove(DynamicIndex),
}

struct TileWidgets {
    root: gtk::Box,
    size_label: gtk::Label,
    body: gtk::Label,
}

impl FactoryComponent for Tile {
    type Init = (u32, &'static str, u32, u32);
    type Input = TileMsg;
    type Output = TileOutput;
    type CommandOutput = ();
    type Root = gtk::Box;
    type Widgets = TileWidgets;
    type ParentWidget = AnimatedLayout;
    type Index = DynamicIndex;

    fn init_model((number, text, columns, rows): Self::Init, _index: &DynamicIndex, _sender: FactorySender<Self>) -> Self {
        Self { number, text, columns, rows, starred: false }
    }

    fn init_root(&self) -> Self::Root {
        gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["card", "tile", &format!("tile-{}", self.number % 6)])
            .build()
    }

    fn init_widgets(&mut self, index: &DynamicIndex, root: Self::Root, _returned: &AnimatedLayoutItem, sender: FactorySender<Self>) -> Self::Widgets {
        relm4::view! {
            #[local_ref]
            root -> gtk::Box {
                gtk::Box {
                    set_spacing: 6,
                    gtk::Label {
                        set_label: &format!("Tile {}", self.number),
                        set_xalign: 0.0,
                        set_hexpand: true,
                        set_ellipsize: gtk::pango::EllipsizeMode::End,
                        add_css_class: "heading",
                    },
                    #[name(size_label)]
                    gtk::Label {
                        add_css_class: "caption",
                        add_css_class: "dim-label",
                        add_css_class: "numeric",
                    },
                },
                #[name(body)]
                gtk::Label {
                    set_label: self.text,
                    set_wrap: true,
                    set_wrap_mode: gtk::pango::WrapMode::WordChar,
                    set_ellipsize: gtk::pango::EllipsizeMode::End,
                    set_max_width_chars: 10,
                    set_xalign: 0.0,
                    set_yalign: 0.0,
                    set_vexpand: true,
                },
                gtk::Box {
                    set_spacing: 4,
                    gtk::Button {
                        set_label: "↔",
                        set_tooltip_text: Some("Wider / narrower"),
                        add_css_class: "flat",
                        connect_clicked => TileMsg::ToggleWidth,
                    },
                    gtk::Button {
                        set_label: "↕",
                        set_tooltip_text: Some("Taller / shorter"),
                        add_css_class: "flat",
                        connect_clicked => TileMsg::ToggleHeight,
                    },
                    gtk::ToggleButton {
                        set_icon_name: "starred-symbolic",
                        set_tooltip_text: Some("Star (featured in the Featured layout)"),
                        add_css_class: "flat",
                        connect_toggled[sender] => move |b| sender.input(TileMsg::Star(b.is_active())),
                    },
                    gtk::Box { set_hexpand: true },
                    gtk::Button {
                        set_icon_name: "window-close-symbolic",
                        set_tooltip_text: Some("Remove"),
                        add_css_class: "flat",
                        add_css_class: "circular",
                        connect_clicked[sender, index] => move |_| {
                            let _ = sender.output(TileOutput::Remove(index.clone()));
                        },
                    },
                },
            }
        }
        let widgets = TileWidgets { root: root.clone(), size_label, body };
        self.update_view(&mut widgets_ref(&widgets), sender);
        widgets
    }

    fn update_with_view(&mut self, widgets: &mut Self::Widgets, msg: Self::Input, sender: FactorySender<Self>) {
        match msg {
            TileMsg::ToggleWidth => self.columns = 3 - self.columns,
            TileMsg::ToggleHeight => self.rows = 3 - self.rows,
            TileMsg::Star(on) => self.starred = on,
        }
        self.update_view(widgets, sender);
        // relm4 only re-sends positions when the order changes, so set the new span on
        // the tile's item ourselves; the container animates every tile that moves.
        if let Some(item) = widgets.root.parent().and_downcast::<AnimatedLayoutItem>() {
            if let Some(container) = item.parent().and_downcast::<AnimatedLayout>() {
                container.set_spring(normal_spring());
            }
            item.set_child_layout(self.child_layout());
        }
    }

    fn update_view(&self, widgets: &mut Self::Widgets, _sender: FactorySender<Self>) {
        widgets.size_label.set_label(&format!("{}×{}", self.columns, self.rows));
        widgets.body.set_lines(if self.rows > 1 { 9 } else { 2 });
    }
}

/// `update_view` takes `&mut Widgets`; during `init_widgets` we only have a fresh value.
fn widgets_ref(w: &TileWidgets) -> TileWidgets {
    TileWidgets { root: w.root.clone(), size_label: w.size_label.clone(), body: w.body.clone() }
}

// ---------------------------------------------------------------------------------------
// App.

struct Drag {
    widget: gtk::Widget,
    tile_start: (f64, f64),
    pointer_start: (f64, f64),
    active: bool,
    last_swap: Option<gtk::Widget>,
}

struct App {
    tiles: FactoryVecDeque<Tile>,
    kind: LayoutKind,
    columns: u32,
    rng: Rng,
    next_number: u32,
    drag: Option<Drag>,
    /// How many tiles are selected (from `selected-children-changed`).
    n_selected: usize,
    activated: Option<u32>,
}

#[derive(Debug)]
enum AppMsg {
    SetKind(LayoutKind),
    SetColumns(u32),
    Shuffle,
    Add,
    Remove(DynamicIndex),
    /// Scripted runs: remove the tile at this index.
    RemoveAt(usize),
    /// Keyboard reordering (`AnimatedLayout::reorder`): the factory owns the order.
    Move(usize, usize),
    /// Scripted runs: send a message to the tile at this index.
    Tile(usize, TileMsg),
    DragBegin(f64, f64),
    DragUpdate(f64, f64),
    DragEnd,
    /// The container's selection changed: this many are selected.
    Selected(usize),
    /// A tile was activated (double click, Enter): its factory index.
    Activated(usize),
    RemoveSelected,
}

impl App {
    fn container(&self) -> &AnimatedLayout {
        self.tiles.widget()
    }

    fn add_random_tile(&mut self) {
        let (c, r) = [(1, 1), (1, 1), (1, 1), (2, 1), (1, 2), (2, 2)][self.rng.below(6)];
        let text = TEXTS[self.rng.below(TEXTS.len())];
        self.container().set_spring(normal_spring());
        self.tiles.guard().push_back((self.next_number, text, c, r));
        self.next_number += 1;
    }

    fn index_of(&self, widget: &gtk::Widget) -> Option<usize> {
        Iterator::position(&mut self.container().layout_children().iter(), |w| w == widget)
    }

    fn status(&self) -> String {
        let mut text = match self.n_selected {
            0 => "Nothing selected".to_string(),
            n => format!("{n} selected"),
        };
        if let Some(number) = self.activated {
            text.push_str(&format!(" · activated Tile {number}"));
        }
        text
    }

    /// The tile (the component root in a container item) under a point, if any. Presses on
    /// a tile's buttons stay with the buttons.
    fn tile_at(&self, x: f64, y: f64) -> Option<gtk::Widget> {
        let container: gtk::Widget = self.container().clone().upcast();
        let mut widget = container.pick(x, y, gtk::PickFlags::DEFAULT)?;
        if std::iter::successors(Some(widget.clone()), |w| w.parent()).any(|w| w.is::<gtk::Button>()) {
            return None;
        }
        while widget.parent().as_ref() != Some(&container) {
            widget = widget.parent()?;
        }
        widget.downcast::<AnimatedLayoutItem>().ok()?.child()
    }
}

#[relm4::component]
impl SimpleComponent for App {
    type Init = ();
    type Input = AppMsg;
    type Output = ();

    view! {
        adw::ApplicationWindow {
            set_title: Some("Tiles — relm4"),
            set_default_size: (960, 820),

            adw::ToolbarView {
                add_top_bar = &adw::HeaderBar {
                    pack_start = &gtk::DropDown::from_strings(&LayoutKind::ALL.map(LayoutKind::label)) {
                        set_tooltip_text: Some("Layout"),
                        // Follows the model, also when the layout changes by message.
                        #[watch]
                        #[block_signal(kind_handler)]
                        set_selected: kind_index(model.kind),
                        connect_selected_notify[sender] => move |d| {
                            sender.input(AppMsg::SetKind(LayoutKind::ALL[(d.selected() as usize).min(LayoutKind::ALL.len() - 1)]));
                        } @kind_handler,
                    },
                    pack_start = &gtk::SpinButton::with_range(1.0, 5.0, 1.0) {
                        set_tooltip_text: Some("Columns"),
                        #[watch]
                        #[block_signal(columns_handler)]
                        set_value: model.columns as f64,
                        connect_value_changed[sender] => move |s| sender.input(AppMsg::SetColumns(s.value() as u32)) @columns_handler,
                    },
                    pack_start = &gtk::Button {
                        set_icon_name: "media-playlist-shuffle-symbolic",
                        set_tooltip_text: Some("Shuffle"),
                        connect_clicked => AppMsg::Shuffle,
                    },
                    pack_start = &gtk::Button {
                        set_icon_name: "list-add-symbolic",
                        set_tooltip_text: Some("Add a tile"),
                        connect_clicked => AppMsg::Add,
                    },
                    pack_end = &gtk::Button {
                        set_icon_name: "user-trash-symbolic",
                        set_tooltip_text: Some("Remove selected"),
                        #[watch]
                        set_sensitive: model.n_selected > 0,
                        connect_clicked => AppMsg::RemoveSelected,
                    },
                },

                add_bottom_bar = &gtk::Label {
                    set_xalign: 0.0,
                    set_margin_start: 12,
                    set_margin_top: 6,
                    set_margin_bottom: 6,
                    set_ellipsize: gtk::pango::EllipsizeMode::End,
                    add_css_class: "caption",
                    #[watch]
                    set_label: &model.status(),
                },

                #[wrap(Some)]
                set_content = &gtk::ScrolledWindow {
                    set_hscrollbar_policy: gtk::PolicyType::Never,
                    set_vexpand: true,

                    #[local_ref]
                    tiles_container -> AnimatedLayout {
                        set_selection_mode: gtk::SelectionMode::Multiple,
                        set_activate_on_single_click: false,
                        #[watch]
                        set_layout_kind: model.kind,
                        #[watch]
                        set_columns: model.columns,
                    },
                },
            },
        }
    }

    fn init(_: (), root: Self::Root, sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let tiles = FactoryVecDeque::builder().launch_default().forward(sender.input_sender(), |out| match out {
            TileOutput::Remove(index) => AppMsg::Remove(index),
        });
        let mut model = App {
            tiles,
            kind: LayoutKind::Grid,
            columns: 4,
            rng: Rng::new(),
            next_number: 1,
            drag: None,
            n_selected: 0,
            activated: None,
        };
        for _ in 0..14 {
            model.add_random_tile();
        }

        let tiles_container = model.tiles.widget().clone();
        let widgets = view_output!();

        // Drag to reorder: presses on a tile's buttons stay with the buttons. Capture phase:
        // a drag from a tile is ours before the container's rubber band sees it; from the
        // gaps it selects.
        let gesture = gtk::GestureDrag::new();
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        let s = sender.clone();
        gesture.connect_drag_begin(move |_, x, y| s.input(AppMsg::DragBegin(x, y)));
        let s = sender.clone();
        gesture.connect_drag_update(glib::clone!(#[weak] tiles_container, move |g, dx, dy| {
            // Only a drag that started on a tile (not on its buttons, not in a gap) is ours.
            let on_tile = g.start_point().is_some_and(|(x, y)| {
                let picked = tiles_container.pick(x, y, gtk::PickFlags::DEFAULT);
                let in_item = picked.as_ref().is_some_and(|w| w.ancestor(AnimatedLayoutItem::static_type()).is_some() || w.is::<AnimatedLayoutItem>());
                let on_button = picked.is_some_and(|w| std::iter::successors(Some(w), |w| w.parent()).any(|w| w.is::<gtk::Button>()));
                in_item && !on_button
            });
            if !on_tile {
                return;
            }
            if dx.hypot(dy) >= DRAG_THRESHOLD {
                g.set_state(gtk::EventSequenceState::Claimed);
            }
            s.input(AppMsg::DragUpdate(dx, dy));
        }));
        let s = sender.clone();
        gesture.connect_drag_end(move |_, _, _| s.input(AppMsg::DragEnd));
        let s = sender.clone();
        gesture.connect_cancel(move |_, _| s.input(AppMsg::DragEnd));
        tiles_container.add_controller(gesture);

        // Keyboard reordering (Alt+Shift+arrows on a focused tile): the factory owns the
        // order, so move the tile there; the container animates it when relm4 tells it.
        let s = sender.clone();
        tiles_container.connect_reorder(move |layout, item, position| {
            let from = Iterator::position(&mut layout.layout_children().iter(), |w| Some(w) == item.child().as_ref());
            if let Some(from) = from {
                s.input(AppMsg::Move(from, position as usize));
            }
            true
        });

        let s = sender.clone();
        tiles_container.connect_selected_children_changed(move |layout| s.input(AppMsg::Selected(layout.selected_children().len())));
        let s = sender.clone();
        tiles_container.connect_child_activated(move |_, item| {
            if item.index() >= 0 {
                s.input(AppMsg::Activated(item.index() as usize));
            }
        });

        if let Some(path) = std::env::var_os("PROTO_SHOWCASE") {
            run_showcase(&root, &sender, path.into());
        }
        ComponentParts { model, widgets }
    }

    fn update(&mut self, msg: AppMsg, _sender: ComponentSender<Self>) {
        match msg {
            AppMsg::SetKind(kind) => {
                self.container().set_spring(normal_spring());
                self.kind = kind;
            }
            AppMsg::SetColumns(columns) => {
                self.container().set_spring(normal_spring());
                self.columns = columns;
            }
            AppMsg::Shuffle => {
                self.container().set_spring(normal_spring());
                let mut guard = self.tiles.guard();
                for i in (1..guard.len()).rev() {
                    let j = self.rng.below(i + 1);
                    guard.swap(i, j);
                }
            }
            AppMsg::Add => self.add_random_tile(),
            AppMsg::Remove(index) => {
                self.container().set_spring(normal_spring());
                self.tiles.guard().remove(index.current_index());
            }
            AppMsg::RemoveAt(index) => {
                if index < self.tiles.len() {
                    self.container().set_spring(normal_spring());
                    self.tiles.guard().remove(index);
                }
            }
            AppMsg::Move(from, to) => {
                if from < self.tiles.len() && to < self.tiles.len() {
                    self.container().set_spring(normal_spring());
                    self.tiles.guard().move_to(from, to);
                }
            }
            AppMsg::Tile(index, msg) => {
                if index < self.tiles.len() {
                    self.tiles.send(index, msg);
                }
            }
            AppMsg::DragBegin(x, y) => {
                self.drag = self.tile_at(x, y).map(|widget| Drag {
                    tile_start: self.container().position_of(&widget).unwrap_or_default(),
                    widget,
                    pointer_start: (x, y),
                    active: false,
                    last_swap: None,
                });
            }
            AppMsg::DragUpdate(dx, dy) => {
                let Some(drag) = self.drag.as_mut() else { return };
                if !drag.active {
                    if dx.hypot(dy) < DRAG_THRESHOLD {
                        return;
                    }
                    drag.active = true;
                    drag.widget.add_css_class("dragging");
                }
                let container = self.tiles.widget().clone();
                container.set_pinned(&drag.widget, Some((drag.tile_start.0 + dx, drag.tile_start.1 + dy)));

                // Over another tile's slot: take its place in the factory; the others move.
                let pointer = (drag.pointer_start.0 + dx, drag.pointer_start.1 + dy);
                let hovered = container.child_at_slot(pointer.0, pointer.1).filter(|w| w != &drag.widget);
                let Some(hovered) = hovered else {
                    drag.last_swap = None;
                    return;
                };
                if drag.last_swap.as_ref() == Some(&hovered) {
                    return;
                }
                drag.last_swap = Some(hovered.clone());
                let dragged = drag.widget.clone();
                if let (Some(from), Some(to)) = (self.index_of(&dragged), self.index_of(&hovered)) {
                    container.set_spring(drag_spring());
                    self.tiles.guard().move_to(from, to);
                }
            }
            AppMsg::Selected(n) => self.n_selected = n,
            AppMsg::Activated(index) => self.activated = self.tiles.get(index).map(|t| t.number),
            AppMsg::RemoveSelected => {
                // From the end, so the indices stay valid. Each removal fades out and leaves
                // the selection (the container says so, which updates `selected`).
                // The container's child order is the factory order.
                self.container().set_spring(normal_spring());
                let items = self.container().layout_children_items();
                let selected: Vec<usize> = (0..items.len()).filter(|&n| items[n].is_selected()).collect();
                let mut guard = self.tiles.guard();
                for index in selected.into_iter().rev() {
                    if index < guard.len() {
                        guard.remove(index);
                    }
                }
            }
            AppMsg::DragEnd => {
                let Some(drag) = self.drag.take() else { return };
                if drag.active {
                    drag.widget.remove_css_class("dragging");
                    self.container().set_spring(drag_spring());
                    self.container().set_pinned(&drag.widget, None);
                }
            }
        }
    }
}

/// Scripted run for `PROTO_SHOWCASE`: everything is sent as app messages.
fn run_showcase(window: &adw::ApplicationWindow, sender: &ComponentSender<App>, path: std::path::PathBuf) {
    use gtk_smth_prototype::record::Recorder;
    use std::cell::RefCell;
    use std::rc::Rc;

    const DRAG_START: u64 = 9600;
    const PATH: [(f64, f64); 4] = [(0.0, 0.0), (640.0, 40.0), (600.0, 420.0), (200.0, 300.0)];
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let send = |ms: u64, msg: fn() -> AppMsg| {
        let s = sender.clone();
        at(ms, Box::new(move || s.input(msg())));
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    at(0, Box::new(move || match Recorder::start(&w, &path) {
        Ok(rec) => *r.borrow_mut() = Some(rec),
        Err(err) => eprintln!("can't start ffmpeg: {err}"),
    }));
    send(600, || AppMsg::Shuffle);
    send(1700, || AppMsg::Tile(2, TileMsg::ToggleWidth));
    send(2700, || AppMsg::Tile(5, TileMsg::ToggleHeight));
    send(3700, || AppMsg::Shuffle);
    send(3850, || AppMsg::Shuffle);
    send(5000, || AppMsg::SetColumns(3));
    send(6000, || AppMsg::SetKind(LayoutKind::List));
    send(7100, || AppMsg::SetKind(LayoutKind::Masonry));
    send(8200, || AppMsg::SetColumns(4));
    send(8300, || AppMsg::SetKind(LayoutKind::Grid));
    send(9000, || AppMsg::Add);

    let s = sender.clone();
    at(DRAG_START, Box::new(move || {
        // Press 40 px right and 20 px down of the first tile's top-left corner (grid padding 12).
        s.input(AppMsg::DragBegin(52.0, 32.0));
        let step = Rc::new(Cell::new(0u32));
        let s = s.clone();
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let n = step.get();
            step.set(n + 1);
            if n >= 150 {
                s.input(AppMsg::DragEnd);
                return glib::ControlFlow::Break;
            }
            let t = n as f64 / 150.0 * 3.0;
            let (i, f) = ((t as usize).min(2), t.fract());
            let (a, b) = (PATH[i], PATH[i + 1]);
            s.input(AppMsg::DragUpdate(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f));
            glib::ControlFlow::Continue
        });
    }));
    // Removal: the tiles fade out while the others close the gap.
    send(DRAG_START + 2700, || AppMsg::RemoveAt(0));
    send(DRAG_START + 2900, || AppMsg::RemoveAt(3));
    // Keyboard reordering of the focused tile, through the factory.
    let w = window.clone();
    at(DRAG_START + 3800, Box::new(move || {
        w.set_focus_visible(true);
        let layout = find_layout(w.upcast_ref());
        if let Some(item) = layout.as_ref().and_then(|l| l.child_at_index(0)) {
            item.grab_focus();
        }
    }));
    for (n, action) in ["move-right", "move-right", "move-down"].into_iter().enumerate() {
        let w = window.clone();
        at(DRAG_START + 4200 + 500 * n as u64, Box::new(move || {
            if let Some(layout) = find_layout(w.upcast_ref()) {
                let _ = layout.activate_action(&format!("animated-layout.{action}"), None);
            }
        }));
    }
    // Selection: a rubber band from the left padding, Ctrl+click one more, shuffle (the
    // selection rides along), keyboard reorder of a selected tile, remove the selected.
    let w = window.clone();
    at(DRAG_START + 6400, Box::new(move || {
        let Some(layout) = find_layout(w.upcast_ref()) else { return };
        let Some(target) = layout.child_at_index(5) else { return };
        let (tx, ty) = layout.position_of(&target).unwrap_or_default();
        let to = (tx + target.width() as f64 / 2.0, ty + target.height() as f64 / 2.0);
        layout.script_rubberband_begin((4.0, 4.0), gtk::gdk::ModifierType::empty());
        let step = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let n = step.get();
            step.set(n + 1);
            let f = (n as f64 / 50.0).min(1.0);
            layout.script_rubberband_to((4.0 + (to.0 - 4.0) * f, 4.0 + (to.1 - 4.0) * f));
            if n >= 65 {
                layout.script_rubberband_end(true);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }));
    shot(window, DRAG_START + 7000, "relm4-rubberband.png");
    let w = window.clone();
    at(DRAG_START + 7900, Box::new(move || {
        let Some(layout) = find_layout(w.upcast_ref()) else { return };
        if let Some(item) = layout.child_at_index(8) {
            let (x, y) = layout.position_of(&item).unwrap_or_default();
            layout.script_click(x + 20.0, y + 20.0, 1, gtk::gdk::ModifierType::CONTROL_MASK);
        }
    }));
    shot(window, DRAG_START + 8200, "relm4-selected.png");
    send(DRAG_START + 8700, || AppMsg::Shuffle);
    shot(window, DRAG_START + 8850, "relm4-shuffle-mid.png");
    send(DRAG_START + 10000, || AppMsg::RemoveSelected);
    shot(window, DRAG_START + 10150, "relm4-remove-selected.png");
    shot(window, DRAG_START + 11000, "relm4-after-remove.png");
    let w = window.clone();
    at(DRAG_START + 11400, Box::new(move || {
        if let (Some(rec), Some(clock)) = (recorder.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        if let Some(app) = w.application() {
            app.quit();
        }
    }));
}

/// `PROTO_CAPTURE=<dir>`: save a PNG of the window at `ms`.
fn shot(window: &adw::ApplicationWindow, ms: u64, name: &'static str) {
    if let Some(dir) = std::env::var_os("PROTO_CAPTURE") {
        let w = window.clone();
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), move || {
            gtk_smth_prototype::demo::capture(&w, &std::path::Path::new(&dir).join(name));
        });
    }
}

/// The `AnimatedLayout` in a widget tree.
fn find_layout(widget: &gtk::Widget) -> Option<AnimatedLayout> {
    if let Some(layout) = widget.downcast_ref::<AnimatedLayout>() {
        return Some(layout.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = find_layout(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn main() {
    let scripted = std::env::var_os("PROTO_SHOWCASE").is_some();
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.TilesRelm4").flags(flags).build();
    // The display exists only once the application has started.
    app.connect_startup(|_| {
        relm4::set_global_css(gtk_smth_prototype::demo::CSS);
        if std::env::var_os("PROTO_RTL").is_some() {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
    });
    RelmApp::from_app(app).with_args(Vec::new()).run::<App>(());
}
