//! The tile demo, shared by both binaries. Tiles, controls, packing and spring settings
//! are identical; only the way layout changes are animated differs:
//!
//! - `Variant::Libadwaita`: what an app can do today with stock libadwaita. Tiles sit
//!   in a `gtk::Fixed`; each tile has one `AdwSpringAnimation` per edge value (x, y,
//!   width, height). A retarget starts a new spring from the current value with the old
//!   spring's velocity. Size changes are real (`set_size_request`), so every animation
//!   frame re-lays out every moving tile.
//! - `Variant::Prototype`: `AnimatedGrid`; text re-wraps every frame by default, with a
//!   choice of clip or full reflow.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::glib;

use crate::animated_grid::{AnimatedGrid, Placement, Rect, SizeMode, cell_rect, grid_height};
use crate::spring::SpringParams;
use crate::stats::FrameStats;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    Libadwaita,
    Prototype,
}

/// Spring settings, the same in both variants (mass is always 1).
#[derive(Clone, Copy, Debug)]
struct SpringSpec {
    damping: f64,
    stiffness: f64,
}

/// Buttons, shuffle, columns: a slightly bouncy spring.
const NORMAL: SpringSpec = SpringSpec { damping: 0.75, stiffness: 300.0 };

/// Drag and drop: tiles making room, and the dropped tile settling, use a 400 ms spring
/// with a little bounce (SwiftUI-style `spring(duration: 0.4, bounce: 0.05)`).
const DRAG_DURATION: f64 = 0.4;
const DRAG_BOUNCE: f64 = 0.05;

fn drag_spring() -> SpringSpec {
    SpringSpec { damping: 1.0 - DRAG_BOUNCE, stiffness: SpringParams::stiffness_for(DRAG_DURATION) }
}

/// Pointer movement before a press on a tile turns into a drag.
const DRAG_THRESHOLD: f64 = 8.0;

const TEXTS: [&str; 5] = [
    "Short note.",
    "A medium-length text that wraps onto a second line when the tile is narrow.",
    "A longer text. It wraps over several lines, so a taller tile shows more of it and a \
     short tile cuts it off with an ellipsis at the end of the last line that fits.",
    "Use the ↔ and ↕ buttons to change this tile's size. Press them again before the tiles \
     settle to change the target mid-animation.",
    "Tiles hold ordinary widgets: labels, buttons and toggle buttons all keep working while \
     the tiles move.",
];

const CSS: &str = "
/* Opaque base plus a tint, so overlapping tiles don't show through each other. */
.tile { padding: 12px; background-color: var(--window-bg-color); }
.tile.dragging { box-shadow: 0 10px 28px rgba(0, 0, 0, 0.28); }
.tile-0 { background-image: linear-gradient(rgba(53, 132, 228, 0.16), rgba(53, 132, 228, 0.16)); }
.tile-1 { background-image: linear-gradient(rgba(51, 209, 122, 0.16), rgba(51, 209, 122, 0.16)); }
.tile-2 { background-image: linear-gradient(rgba(246, 211, 45, 0.20), rgba(246, 211, 45, 0.20)); }
.tile-3 { background-image: linear-gradient(rgba(255, 120, 0, 0.16), rgba(255, 120, 0, 0.16)); }
.tile-4 { background-image: linear-gradient(rgba(224, 27, 36, 0.12), rgba(224, 27, 36, 0.12)); }
.tile-5 { background-image: linear-gradient(rgba(145, 65, 172, 0.14), rgba(145, 65, 172, 0.14)); }
";

/// Small xorshift generator, so the demo needs no extra crates.
struct Rng(Cell<u64>);

impl Rng {
    /// Seeded from `PROTO_SEED` if set (same tiles and choices in both variants),
    /// otherwise from the clock.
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

struct Tile {
    root: gtk::Box,
    size_label: gtk::Label,
    body: gtk::Label,
    columns: Cell<u32>,
    rows: Cell<u32>,
    // Libadwaita variant only: per axis (x, y, width, height) the drawn value, the
    // target and the running spring.
    values: [Cell<f64>; 4],
    targets: [Cell<f64>; 4],
    springs: RefCell<[Option<adw::SpringAnimation>; 4]>,
    placed: Cell<bool>,
}

impl Tile {
    fn widget(&self) -> &gtk::Widget {
        self.root.upcast_ref()
    }

    /// Set the tile's span; the content adapts (more text lines when taller).
    fn set_span(&self, columns: u32, rows: u32) {
        self.columns.set(columns);
        self.rows.set(rows);
        self.size_label.set_label(&format!("{columns}×{rows}"));
        self.body.set_lines(if rows > 1 { 9 } else { 2 });
    }
}

/// The libadwaita variant's container state.
struct AdwHost {
    fixed: gtk::Fixed,
    width: Cell<f64>,
    /// Springs currently playing, for the frame stats.
    running: Rc<Cell<usize>>,
    time_scale: Cell<f64>,
}

impl AdwHost {
    fn apply(fixed: &gtk::Fixed, tile: &Tile) {
        let [x, y, w, h] = tile.values.each_ref().map(Cell::get);
        fixed.move_(tile.widget(), x, y);
        tile.root.set_size_request(w.max(1.0).round() as i32, h.max(1.0).round() as i32);
    }

    fn stop(&self, tile: &Tile, axis: usize) -> f64 {
        let mut velocity = 0.0;
        if let Some(old) = tile.springs.borrow_mut()[axis].take()
            && old.state() == adw::AnimationState::Playing
        {
            velocity = old.velocity();
            old.pause();
            self.running.set(self.running.get().saturating_sub(1));
        }
        velocity
    }

    /// Retarget one axis: a new spring from the current value, keeping the old velocity.
    fn animate_axis(&self, tile: &Rc<Tile>, axis: usize, to: f64, spec: SpringSpec) {
        let velocity = self.stop(tile, axis);
        let from = tile.values[axis].get();
        let (weak_tile, weak_fixed) = (Rc::downgrade(tile), self.fixed.downgrade());
        let target = adw::CallbackAnimationTarget::new(move |value| {
            if let (Some(tile), Some(fixed)) = (weak_tile.upgrade(), weak_fixed.upgrade()) {
                tile.values[axis].set(value);
                Self::apply(&fixed, &tile);
            }
        });
        // Slow motion: scaling stiffness by s² slows the same spring down by 1/s.
        let s = self.time_scale.get();
        let params = adw::SpringParams::new(spec.damping, 1.0, spec.stiffness * s * s);
        let spring = adw::SpringAnimation::new(&self.fixed, from, to, params, target);
        spring.set_initial_velocity(velocity);
        let running = self.running.clone();
        spring.connect_done(move |_| running.set(running.get().saturating_sub(1)));
        self.running.set(self.running.get() + 1);
        spring.play();
        tile.springs.borrow_mut()[axis] = Some(spring);
    }

    /// `dragged`: this tile follows the pointer, so its x and y are left alone.
    fn layout(&self, tiles: &[Rc<Tile>], placements: &[Placement], columns: u32, animate: bool, spec: SpringSpec, dragged: Option<&Rc<Tile>>) {
        let width = self.width.get();
        if width <= 0.0 {
            return;
        }
        let rows = placements.iter().map(|p| p.row + p.rows).max().unwrap_or(0);
        self.fixed.set_size_request(-1, grid_height(rows));

        for (tile, p) in tiles.iter().zip(placements) {
            let r = cell_rect(*p, columns, width);
            let target = [r.x, r.y, r.w, r.h];
            if !tile.placed.get() {
                tile.placed.set(true);
                for (axis, &value) in target.iter().enumerate() {
                    tile.values[axis].set(value);
                    tile.targets[axis].set(value);
                }
                if animate {
                    // New tile: grow from zero height at its final spot.
                    tile.values[3].set(0.0);
                    self.animate_axis(tile, 3, target[3], spec);
                }
            } else {
                let is_dragged = dragged.is_some_and(|d| Rc::ptr_eq(d, tile));
                for (axis, &value) in target.iter().enumerate() {
                    if tile.targets[axis].get() == value {
                        continue;
                    }
                    tile.targets[axis].set(value);
                    if is_dragged && axis < 2 {
                        continue;
                    }
                    if animate {
                        self.animate_axis(tile, axis, value, spec);
                    } else {
                        self.stop(tile, axis);
                        tile.values[axis].set(value);
                    }
                }
            }
            Self::apply(&self.fixed, tile);
        }
    }
}

enum Host {
    Libadwaita(AdwHost),
    Prototype(AnimatedGrid),
}

/// A press on a tile that may turn into a drag.
struct Drag {
    tile: Rc<Tile>,
    /// Where the tile was drawn when the press started.
    tile_start: (f64, f64),
    /// Pointer position at the press, in container coordinates.
    pointer_start: (f64, f64),
    active: bool,
    /// The tile we last swapped places with; no swap back until the pointer leaves it.
    last_swap: Option<Weak<Tile>>,
}

struct Demo {
    host: Host,
    tiles: RefCell<Vec<Rc<Tile>>>,
    columns: Cell<u32>,
    rng: Rng,
    next_number: Cell<u32>,
    drag: RefCell<Option<Drag>>,
}

impl Demo {
    fn new(variant: Variant) -> Rc<Self> {
        let host = match variant {
            Variant::Libadwaita => Host::Libadwaita(AdwHost {
                fixed: gtk::Fixed::builder().hexpand(true).build(),
                width: Cell::new(0.0),
                running: Rc::default(),
                time_scale: Cell::new(1.0),
            }),
            Variant::Prototype => Host::Prototype(AnimatedGrid::default()),
        };
        Rc::new(Self {
            host,
            tiles: RefCell::default(),
            columns: Cell::new(4),
            rng: Rng::new(),
            next_number: Cell::new(1),
            drag: RefCell::default(),
        })
    }

    fn widget(&self) -> gtk::Widget {
        match &self.host {
            Host::Libadwaita(h) => h.fixed.clone().upcast(),
            Host::Prototype(grid) => grid.clone().upcast(),
        }
    }

    fn is_animating(&self) -> bool {
        if self.drag.borrow().as_ref().is_some_and(|d| d.active) {
            return true;
        }
        match &self.host {
            Host::Libadwaita(h) => h.running.get() > 0,
            Host::Prototype(grid) => grid.is_animating(),
        }
    }

    fn set_time_scale(&self, scale: f64) {
        match &self.host {
            Host::Libadwaita(h) => h.time_scale.set(scale),
            Host::Prototype(grid) => grid.set_time_scale(scale),
        }
    }

    /// First-fit packing: each tile goes to the first free spot, scanning row by row.
    fn placements(&self) -> Vec<Placement> {
        let cols = self.columns.get();
        let mut taken: Vec<Vec<bool>> = Vec::new();
        let mut result = Vec::new();
        for tile in self.tiles.borrow().iter() {
            let (w, h) = (tile.columns.get().min(cols), tile.rows.get());
            let fits = |taken: &Vec<Vec<bool>>, row: u32, col: u32| {
                (row..row + h).all(|r| (col..col + w).all(|c| !taken.get(r as usize).is_some_and(|line| line[c as usize])))
            };
            let mut row = 0;
            let (row, col) = loop {
                if let Some(col) = (0..=cols - w).find(|&c| fits(&taken, row, c)) {
                    break (row, col);
                }
                row += 1;
            };
            for r in row..row + h {
                while taken.len() <= r as usize {
                    taken.push(vec![false; cols as usize]);
                }
                for c in col..col + w {
                    taken[r as usize][c as usize] = true;
                }
            }
            result.push(Placement { column: col, row, columns: w, rows: h });
        }
        result
    }

    fn relayout_full(&self, animate: bool, spec: SpringSpec) {
        let tiles = self.tiles.borrow();
        let placements = self.placements();
        match &self.host {
            Host::Libadwaita(h) => {
                let drag = self.drag.borrow();
                let dragged = drag.as_ref().filter(|d| d.active).map(|d| &d.tile);
                h.layout(&tiles, &placements, self.columns.get(), animate, spec, dragged);
            }
            Host::Prototype(grid) => {
                grid.set_spring(SpringParams::new(spec.damping, 1.0, spec.stiffness));
                grid.set_layout(self.columns.get(), tiles.iter().map(|t| t.widget()).zip(placements));
            }
        }
    }

    fn relayout_with(&self, animate: bool) {
        self.relayout_full(animate, NORMAL);
    }

    fn relayout(&self) {
        self.relayout_with(true);
    }

    fn layout_width(&self) -> f64 {
        match &self.host {
            Host::Libadwaita(h) => h.width.get(),
            Host::Prototype(grid) => grid.width() as f64,
        }
    }

    /// Where a tile is drawn right now, in container coordinates.
    fn tile_position(&self, tile: &Tile) -> (f64, f64) {
        match &self.host {
            Host::Libadwaita(_) => (tile.values[0].get(), tile.values[1].get()),
            Host::Prototype(grid) => grid.position_of(tile.widget()).unwrap_or_default(),
        }
    }

    /// The tile under a point of the container, if any.
    fn tile_at(&self, x: f64, y: f64) -> Option<Rc<Tile>> {
        let container = self.widget();
        let mut widget = container.pick(x, y, gtk::PickFlags::DEFAULT)?;
        while widget.parent().as_ref() != Some(&container) {
            widget = widget.parent()?;
        }
        self.tiles.borrow().iter().find(|t| t.widget() == &widget).cloned()
    }

    // Drag and drop. The dragged tile follows the pointer; when the pointer is over
    // another tile's slot, the dragged tile takes that place in the order and the
    // others move to make room, all with the 400 ms drag spring.

    fn drag_begin(&self, x: f64, y: f64) {
        let drag = self.tile_at(x, y).map(|tile| Drag {
            tile_start: self.tile_position(&tile),
            tile,
            pointer_start: (x, y),
            active: false,
            last_swap: None,
        });
        self.drag.replace(drag);
    }

    /// Returns true once the press has turned into a drag.
    fn drag_update(&self, dx: f64, dy: f64) -> bool {
        let mut guard = self.drag.borrow_mut();
        let Some(drag) = guard.as_mut() else { return false };
        if !drag.active {
            if dx.hypot(dy) < DRAG_THRESHOLD {
                return false;
            }
            drag.active = true;
            drag.tile.root.add_css_class("dragging");
            if let Host::Libadwaita(h) = &self.host {
                h.stop(&drag.tile, 0);
                h.stop(&drag.tile, 1);
                // Last child is drawn on top.
                drag.tile.widget().insert_before(&h.fixed, None::<&gtk::Widget>);
            }
        }

        let (x, y) = (drag.tile_start.0 + dx, drag.tile_start.1 + dy);
        match &self.host {
            Host::Libadwaita(h) => {
                drag.tile.values[0].set(x);
                drag.tile.values[1].set(y);
                AdwHost::apply(&h.fixed, &drag.tile);
            }
            Host::Prototype(grid) => grid.set_pinned(drag.tile.widget(), Some((x, y))),
        }

        // Which slot is the pointer over?
        let pointer = (drag.pointer_start.0 + dx, drag.pointer_start.1 + dy);
        let (columns, width) = (self.columns.get(), self.layout_width());
        let placements = self.placements();
        let mut tiles = self.tiles.borrow_mut();
        let hovered = tiles.iter().zip(&placements).position(|(t, p)| {
            let r: Rect = cell_rect(*p, columns, width);
            !Rc::ptr_eq(t, &drag.tile) && pointer.0 >= r.x && pointer.0 < r.x + r.w && pointer.1 >= r.y && pointer.1 < r.y + r.h
        });
        let Some(to) = hovered else {
            drag.last_swap = None;
            return true;
        };
        if drag.last_swap.as_ref().and_then(Weak::upgrade).is_some_and(|t| Rc::ptr_eq(&t, &tiles[to])) {
            return true;
        }
        drag.last_swap = Some(Rc::downgrade(&tiles[to]));
        let from = tiles.iter().position(|t| Rc::ptr_eq(t, &drag.tile)).expect("dragged tile is in the grid");
        let tile = tiles.remove(from);
        tiles.insert(to, tile);
        drop(tiles);
        drop(guard);
        self.relayout_full(true, drag_spring());
        true
    }

    fn drag_end(&self) {
        let Some(drag) = self.drag.take() else { return };
        if !drag.active {
            return;
        }
        drag.tile.root.remove_css_class("dragging");
        match &self.host {
            Host::Libadwaita(h) => {
                // Settle from where it was dropped into its slot.
                for axis in 0..2 {
                    h.animate_axis(&drag.tile, axis, drag.tile.targets[axis].get(), drag_spring());
                }
            }
            Host::Prototype(grid) => {
                let spec = drag_spring();
                grid.set_spring(SpringParams::new(spec.damping, 1.0, spec.stiffness));
                grid.set_pinned(drag.tile.widget(), None);
            }
        }
    }

    fn add_tile(self: &Rc<Self>, columns: u32, rows: u32) {
        let number = self.next_number.get();
        self.next_number.set(number + 1);
        let tile = self.build_tile(number);
        tile.set_span(columns, rows);
        match &self.host {
            Host::Libadwaita(h) => h.fixed.put(tile.widget(), 0.0, 0.0),
            Host::Prototype(grid) => grid.append(tile.widget(), Placement { column: 0, row: 0, columns: 1, rows: 1 }),
        }
        self.tiles.borrow_mut().push(tile);
        self.relayout();
    }

    fn add_random_tile(self: &Rc<Self>) {
        let (c, r) = [(1, 1), (1, 1), (1, 1), (2, 1), (1, 2), (2, 2)][self.rng.below(6)];
        self.add_tile(c, r);
    }

    fn remove_tile(&self, tile: &Rc<Tile>) {
        self.tiles.borrow_mut().retain(|t| !Rc::ptr_eq(t, tile));
        match &self.host {
            Host::Libadwaita(h) => {
                (0..4).for_each(|axis| {
                    h.stop(tile, axis);
                });
                h.fixed.remove(tile.widget());
            }
            Host::Prototype(grid) => grid.remove(tile.widget()),
        }
        self.relayout();
    }

    fn shuffle(&self) {
        let mut tiles = self.tiles.borrow_mut();
        for i in (1..tiles.len()).rev() {
            tiles.swap(i, self.rng.below(i + 1));
        }
        drop(tiles);
        self.relayout();
    }

    fn set_columns(&self, columns: u32) {
        self.columns.set(columns);
        self.relayout();
    }

    fn toggle_width(&self, tile: &Tile) {
        tile.set_span(3 - tile.columns.get(), tile.rows.get());
        self.relayout();
    }

    fn toggle_height(&self, tile: &Tile) {
        tile.set_span(tile.columns.get(), 3 - tile.rows.get());
        self.relayout();
    }

    fn random_tile(&self) -> Option<Rc<Tile>> {
        let tiles = self.tiles.borrow();
        (!tiles.is_empty()).then(|| tiles[self.rng.below(tiles.len())].clone())
    }

    fn build_tile(self: &Rc<Self>, number: u32) -> Rc<Tile> {
        let title = gtk::Label::builder()
            .label(format!("Tile {number}"))
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        let size_label = gtk::Label::builder().css_classes(["caption", "dim-label", "numeric"]).build();
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.append(&title);
        header.append(&size_label);

        // Small max-width-chars keeps the label's natural width small, so the tile's
        // width is decided by the container, not by the length of the text.
        let body = gtk::Label::builder()
            .label(TEXTS[self.rng.below(TEXTS.len())])
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(10)
            .xalign(0.0)
            .yalign(0.0)
            .vexpand(true)
            .build();

        let wider = gtk::Button::builder().label("↔").tooltip_text("Wider / narrower").css_classes(["flat"]).build();
        let taller = gtk::Button::builder().label("↕").tooltip_text("Taller / shorter").css_classes(["flat"]).build();
        let star = gtk::ToggleButton::builder().icon_name("starred-symbolic").tooltip_text("Star").css_classes(["flat"]).build();
        let remove = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Remove")
            .css_classes(["flat", "circular"])
            .build();
        let spacer = gtk::Box::builder().hexpand(true).build();
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        for w in [wider.upcast_ref::<gtk::Widget>(), taller.upcast_ref(), star.upcast_ref(), spacer.upcast_ref(), remove.upcast_ref()] {
            actions.append(w);
        }

        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["card", "tile", &format!("tile-{}", number % 6)])
            .build();
        root.append(&header);
        root.append(&body);
        root.append(&actions);

        let tile = Rc::new(Tile {
            root,
            size_label,
            body,
            columns: Cell::new(1),
            rows: Cell::new(1),
            values: Default::default(),
            targets: Default::default(),
            springs: Default::default(),
            placed: Cell::new(false),
        });
        let (demo, weak_tile): (Weak<Demo>, Weak<Tile>) = (Rc::downgrade(self), Rc::downgrade(&tile));
        let with = move |f: fn(&Demo, &Rc<Tile>)| {
            let (demo, tile) = (demo.clone(), weak_tile.clone());
            move |_: &gtk::Button| {
                if let (Some(demo), Some(tile)) = (demo.upgrade(), tile.upgrade()) {
                    f(&demo, &tile);
                }
            }
        };
        wider.connect_clicked(with(|d, t| d.toggle_width(t)));
        taller.connect_clicked(with(|d, t| d.toggle_height(t)));
        remove.connect_clicked(with(|d, t| d.remove_tile(t)));
        tile
    }
}

pub fn run(variant: Variant) -> glib::ExitCode {
    let id = match variant {
        Variant::Libadwaita => "org.example.TilesLibadwaita",
        Variant::Prototype => "org.example.TilesPrototype",
    };
    // Scripted runs must not hand off to an already open instance of the same app.
    let scripted = ["PROTO_BENCH", "PROTO_DRAG", "PROTO_SHOWCASE"].iter().any(|v| std::env::var_os(v).is_some());
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id(id).flags(flags).build();
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
    });
    app.connect_activate(move |app| build_ui(app, variant));
    app.run_with_args::<&str>(&[])
}

fn build_ui(app: &adw::Application, variant: Variant) {
    let demo = Demo::new(variant);
    let scrolled = gtk::ScrolledWindow::builder()
        // External: the viewport width never follows the content's width. gtk::Fixed
        // measures itself from its children, so with Never a tile moving past the right
        // edge would widen the window and change the layout width every frame.
        .hscrollbar_policy(gtk::PolicyType::External)
        .vexpand(true)
        .child(&demo.widget())
        .build();

    // gtk::Fixed doesn't lay out by width, so the libadwaita variant follows the
    // viewport width itself (and snaps, like AnimatedGrid does, when it changes).
    if let Host::Libadwaita(h) = &demo.host {
        let d = Rc::downgrade(&demo);
        let fixed = h.fixed.clone();
        scrolled.hadjustment().connect_page_size_notify(move |adj| {
            let Some(d) = d.upgrade() else { return };
            if let Host::Libadwaita(h) = &d.host {
                h.width.set(adj.page_size());
            }
            d.relayout_with(false);
            fixed.queue_allocate();
        });
    }

    for _ in 0..14 {
        demo.add_random_tile();
    }

    // Drag a tile to move it. Presses on the tile's buttons stay with the buttons.
    let gesture = gtk::GestureDrag::new();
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
    demo.widget().add_controller(gesture);

    // Header controls, the same in both variants.
    let columns = gtk::SpinButton::with_range(1.0, 5.0, 1.0);
    columns.set_value(demo.columns.get() as f64);
    columns.set_tooltip_text(Some("Columns"));
    let d = demo.clone();
    columns.connect_value_changed(move |s| d.set_columns(s.value() as u32));

    let shuffle = gtk::Button::builder().icon_name("media-playlist-shuffle-symbolic").tooltip_text("Shuffle").build();
    let d = demo.clone();
    shuffle.connect_clicked(move |_| d.shuffle());

    let add = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("Add a tile").build();
    let d = demo.clone();
    add.connect_clicked(move |_| d.add_random_tile());

    let add_many = gtk::Button::builder().label("+20").tooltip_text("Add 20 tiles (stress test)").build();
    let d = demo.clone();
    add_many.connect_clicked(move |_| (0..20).for_each(|_| d.add_random_tile()));

    let slow = gtk::ToggleButton::builder().label("Slow").tooltip_text("Run animations at 20% speed").build();
    let d = demo.clone();
    slow.connect_toggled(move |b| d.set_time_scale(if b.is_active() { 0.2 } else { 1.0 }));

    let header = adw::HeaderBar::new();
    for w in [columns.upcast_ref::<gtk::Widget>(), shuffle.upcast_ref(), add.upcast_ref(), add_many.upcast_ref()] {
        header.pack_start(w);
    }
    header.pack_end(&slow);

    if let Host::Prototype(grid) = &demo.host {
        // Size mode: index 0 = reflow text (default), 1 = clip, 2 = reflow all.
        const MODES: [SizeMode; 3] = [SizeMode::ReflowWidth, SizeMode::Clip, SizeMode::ReflowAll];
        let size_mode = gtk::DropDown::from_strings(&["Reflow text", "Clip", "Reflow all"]);
        size_mode.set_tooltip_text(Some(
            "Reflow text: width resized every frame, so text re-wraps; height clipped\n\
             Clip: sizes drawn as a clip, cheapest, text re-wraps only at the end\n\
             Reflow all: width and height resized every frame",
        ));
        size_mode.connect_selected_notify(glib::clone!(#[weak] grid, move |d| {
            grid.set_size_mode(MODES[(d.selected() as usize).min(2)]);
        }));
        header.pack_end(&size_mode);
        match std::env::var("PROTO_SIZE_MODE").as_deref() {
            Ok("clip") => size_mode.set_selected(1),
            Ok("all") => size_mode.set_selected(2),
            _ => {}
        }
    }

    // Frame stats, measured the same way for both variants.
    let d = Rc::downgrade(&demo);
    let stats = FrameStats::attach(&demo.widget(), move || d.upgrade().is_some_and(|d| d.is_animating()));
    let stats_label = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["caption", "numeric"]).build();
    let reset = gtk::Button::builder().label("Reset stats").css_classes(["flat"]).build();
    let s = stats.clone();
    reset.connect_clicked(move |_| s.reset());
    let bottom = gtk::Box::builder().spacing(6).margin_start(12).margin_end(12).margin_top(3).margin_bottom(3).build();
    bottom.append(&stats_label);
    bottom.append(&reset);
    let (d, s) = (Rc::downgrade(&demo), stats.clone());
    glib::timeout_add_local(Duration::from_millis(250), glib::clone!(#[weak] stats_label, #[upgrade_or] glib::ControlFlow::Break, move || {
        let tiles = d.upgrade().map_or(0, |d| d.tiles.borrow().len());
        stats_label.set_label(&format!("{tiles} tiles · {}", s.get().summary()));
        glib::ControlFlow::Continue
    }));

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&scrolled));
    view.add_bottom_bar(&bottom);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(match variant {
            Variant::Libadwaita => "Tiles — libadwaita",
            Variant::Prototype => "Tiles — prototype",
        })
        .default_width(960)
        .default_height(820)
        .content(&view)
        .build();

    if let Some(seconds) = std::env::var("PROTO_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        run_bench(app, &window, &demo, &stats, &columns, seconds);
    } else if std::env::var_os("PROTO_DRAG").is_some() {
        run_drag_test(app, &window, &demo, &stats);
    } else if let Some(path) = std::env::var_os("PROTO_SHOWCASE") {
        run_showcase(app, &window, &demo, &columns, path.into());
    }
    window.present();
}

/// `PROTO_DRAG=1`: drag the first tile along a path across the grid for 2.4 s, drop it,
/// print the stats and quit. `PROTO_CAPTURE=<dir>` saves frames during and after the drag.
fn run_drag_test(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, stats: &Rc<FrameStats>) {
    const STEP_MS: u64 = 16;
    const STEPS: u32 = 150;
    // Offsets from the press point; the pointer moves linearly between them.
    const PATH: [(f64, f64); 4] = [(0.0, 0.0), (640.0, 40.0), (600.0, 420.0), (200.0, 300.0)];
    let (d, s) = (demo.clone(), stats.clone());
    glib::timeout_add_local_once(Duration::from_millis(800), glib::clone!(#[weak] app, #[weak] window, move || {
        let tile = d.tiles.borrow()[0].clone();
        let (x, y) = d.tile_position(&tile);
        d.drag_begin(x + 40.0, y + 20.0);
        s.reset();
        let step = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(STEP_MS), move || {
            let n = step.get();
            step.set(n + 1);
            let capture_dir = std::env::var_os("PROTO_CAPTURE");
            if let Some(dir) = capture_dir.as_ref().filter(|_| n % 30 == 15) {
                capture(&window, &std::path::Path::new(dir).join(format!("drag-{n:03}.png")));
            }
            if n < STEPS {
                let t = n as f64 / STEPS as f64 * (PATH.len() - 1) as f64;
                let (i, f) = ((t as usize).min(PATH.len() - 2), t.fract());
                let (a, b) = (PATH[i], PATH[i + 1]);
                d.drag_update(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
                return glib::ControlFlow::Continue;
            }
            if n == STEPS {
                d.drag_end();
            }
            if let Some(dir) = capture_dir.as_ref().filter(|_| n == STEPS + 6) {
                capture(&window, &std::path::Path::new(dir).join("drop-100ms.png"));
            }
            if n < STEPS + 40 {
                return glib::ControlFlow::Continue;
            }
            println!("drag test: {}", s.get().summary());
            app.quit();
            glib::ControlFlow::Break
        });
    }));
}

/// `PROTO_SHOWCASE=<file.mp4>`: record a scripted ~11 s run into a video and quit:
/// shuffle, widen a tile, make one taller, two shuffles 150 ms apart (retarget
/// mid-flight), 3 then 4 columns, then drag the first tile across the grid and drop it.
fn run_showcase(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, columns: &gtk::SpinButton, path: std::path::PathBuf) {
    use crate::record::Recorder;
    const DRAG_START: u64 = 7000;
    const DRAG_STEPS: u32 = 150;
    const PATH: [(f64, f64); 4] = [(0.0, 0.0), (640.0, 40.0), (600.0, 420.0), (200.0, 300.0)];

    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    at(0, Box::new(move || match Recorder::start(&w, &path) {
        Ok(rec) => *r.borrow_mut() = Some(rec),
        Err(err) => eprintln!("can't start ffmpeg: {err}"),
    }));
    let d = demo.clone();
    at(600, Box::new(move || d.shuffle()));
    let d = demo.clone();
    at(1700, Box::new(move || {
        let tile = d.tiles.borrow()[2].clone();
        d.toggle_width(&tile);
    }));
    let d = demo.clone();
    at(2700, Box::new(move || {
        let tile = d.tiles.borrow()[5].clone();
        d.toggle_height(&tile);
    }));
    let d = demo.clone();
    at(3700, Box::new(move || d.shuffle()));
    let d = demo.clone();
    at(3850, Box::new(move || d.shuffle()));
    let c = columns.clone();
    at(5000, Box::new(move || c.set_value(3.0)));
    let c = columns.clone();
    at(6000, Box::new(move || c.set_value(4.0)));

    let d = demo.clone();
    at(DRAG_START, Box::new(move || {
        let tile = d.tiles.borrow()[0].clone();
        let (x, y) = d.tile_position(&tile);
        d.drag_begin(x + 40.0, y + 20.0);
        let step = Rc::new(Cell::new(0u32));
        let d = d.clone();
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let n = step.get();
            step.set(n + 1);
            if n >= DRAG_STEPS {
                d.drag_end();
                return glib::ControlFlow::Break;
            }
            let t = n as f64 / DRAG_STEPS as f64 * (PATH.len() - 1) as f64;
            let (i, f) = ((t as usize).min(PATH.len() - 2), t.fract());
            let (a, b) = (PATH[i], PATH[i + 1]);
            d.drag_update(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
            glib::ControlFlow::Continue
        });
    }));

    let (r, w, app) = (recorder, window.clone(), app.clone());
    at(DRAG_START + 2400 + 1300, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        app.quit();
    }));
}

/// Render the window as it looks right now into a PNG.
fn capture(window: &adw::ApplicationWindow, path: &std::path::Path) {
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let (w, h) = (window.width() as f64, window.height() as f64);
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, w, h);
    let (Some(node), Some(renderer)) = (snapshot.to_node(), window.renderer()) else { return };
    if let Err(err) = renderer.render_texture(&node, None).save_to_png(path) {
        eprintln!("capture failed: {err}");
    }
}

/// `PROTO_BENCH=<seconds>`: add 20 tiles, then every 120 ms shuffle, change the column
/// count or resize a random tile (so most changes land mid-animation), print the stats
/// and quit. `PROTO_CAPTURE=<dir>` also saves a few mid-animation frames as PNGs.
fn run_bench(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, stats: &Rc<FrameStats>, columns: &gtk::SpinButton, seconds: u64) {
    let step = Rc::new(Cell::new(0u32));
    let (d, s) = (demo.clone(), stats.clone());
    glib::timeout_add_local_once(Duration::from_millis(500), glib::clone!(#[weak] window, #[weak] columns, move || {
        (0..20).for_each(|_| d.add_random_tile());
        s.reset();
        glib::timeout_add_local(Duration::from_millis(120), move || {
            let n = step.get();
            step.set(n + 1);
            match n % 4 {
                0 => d.shuffle(),
                1 => d.toggle_width(&d.random_tile().expect("tiles")),
                2 => d.toggle_height(&d.random_tile().expect("tiles")),
                _ => columns.set_value(2.0 + ((n / 4) % 3) as f64),
            }
            if let Some(dir) = std::env::var_os("PROTO_CAPTURE").filter(|_| n < 4) {
                let path = std::path::Path::new(&dir).join(format!("frame-{n}.png"));
                glib::timeout_add_local_once(Duration::from_millis(60), glib::clone!(#[weak] window, move || capture(&window, &path)));
            }
            glib::ControlFlow::Continue
        });
    }));
    let (d, s) = (demo.clone(), stats.clone());
    glib::timeout_add_local_once(Duration::from_millis(500 + seconds * 1000), glib::clone!(#[weak] app, move || {
        let snapshot = match &d.host {
            Host::Prototype(grid) => format!(" · snapshot {:.2} ms/frame", grid.avg_snapshot_ms()),
            Host::Libadwaita(_) => String::new(),
        };
        println!("tiles={} {}{snapshot}", d.tiles.borrow().len(), s.get().summary());
        app.quit();
    }));
}
