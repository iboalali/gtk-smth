//! The tile demo, shared by both binaries. Tiles, controls, packing and spring settings
//! are identical; only the way layout changes are animated differs:
//!
//! - `Variant::Libadwaita`: what an app can do today with stock libadwaita. Tiles sit
//!   in a `gtk::Fixed`; each tile has one `AdwSpringAnimation` per edge value (x, y,
//!   width, height). A retarget starts a new spring from the current value with the old
//!   spring's velocity. Size changes are real (`set_size_request`), so every animation
//!   frame re-lays out every moving tile.
//! - `Variant::Prototype`: `AnimatedContainer`; text re-wraps every frame by default, with a
//!   choice of clip or full reflow. Dragging a tile is the container's own
//!   (`reorderable`), and so are filtering, sorting, homogeneous cells, spacing and
//!   children per line (the ⋮ menu and the search button).
//!
//! Layouts (Grid, List, Masonry, Featured) live in `layouts.rs` and are shared.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::glib;

use gtk_smth::__private as layouts;
use gtk_smth::prelude::*;
use gtk_smth::spring::SpringParams;
use gtk_smth::{
    AnimatedContainer, AnimatedLayoutManager, ChildLayout, ContentFade, FastLabel, FlowLayout, GridLayout, Rect, SizeMode,
    TileLayout, TileLayoutKind,
};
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

pub const CSS: &str = "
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
    /// Seeded from `SMTH_SEED` if set (same tiles and choices in both variants),
    /// otherwise from the clock.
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

/// A tile's text: stock `gtk::Label`, or `FastLabel` (shaped once, cheap to re-wrap).
enum Body {
    Gtk(gtk::Label),
    Fast(FastLabel),
}

impl Body {
    fn new(text: &str, fast: bool) -> Self {
        if fast {
            let label = FastLabel::new(text);
            label.set_vexpand(true);
            Body::Fast(label)
        } else {
            // Small max-width-chars keeps the label's natural width small, so the tile's
            // width is decided by the container, not by the length of the text.
            Body::Gtk(
                gtk::Label::builder()
                    .label(text)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .max_width_chars(10)
                    .xalign(0.0)
                    .yalign(0.0)
                    .vexpand(true)
                    .build(),
            )
        }
    }

    fn widget(&self) -> &gtk::Widget {
        match self {
            Body::Gtk(l) => l.upcast_ref(),
            Body::Fast(l) => l.upcast_ref(),
        }
    }

    fn set_lines(&self, lines: u32) {
        match self {
            Body::Gtk(l) => l.set_lines(lines as i32),
            Body::Fast(l) => l.set_lines(lines),
        }
    }
}

struct Tile {
    number: u32,
    root: gtk::Box,
    star: gtk::ToggleButton,
    size_label: gtk::Label,
    text: &'static str,
    body: RefCell<Body>,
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

    fn title(&self) -> String {
        format!("Tile {}", self.number)
    }

    fn child_layout(&self) -> ChildLayout {
        ChildLayout { columns: self.columns.get(), rows: self.rows.get(), featured: self.star.is_active() }
    }

    /// Set the tile's span; the content adapts (more text lines when taller).
    fn set_span(&self, columns: u32, rows: u32) {
        self.columns.set(columns);
        self.rows.set(rows);
        self.size_label.set_label(&format!("{columns}×{rows}"));
        self.body.borrow().set_lines(self.lines());
    }

    fn lines(&self) -> u32 {
        if self.rows.get() > 1 { 9 } else { 2 }
    }

    /// Swap the text widget between `gtk::Label` and `FastLabel`.
    fn set_fast_text(&self, fast: bool) {
        if matches!(*self.body.borrow(), Body::Fast(_)) == fast {
            return;
        }
        let new = Body::new(self.text, fast);
        new.set_lines(self.lines());
        let old = self.body.replace(new);
        self.body.borrow().widget().insert_after(&self.root, Some(old.widget()));
        old.widget().unparent();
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
    fn layout(&self, tiles: &[Rc<Tile>], rects: &[Rect], height: f64, animate: bool, spec: SpringSpec, dragged: Option<&Rc<Tile>>) {
        self.fixed.set_size_request(-1, height.ceil() as i32);

        for (tile, r) in tiles.iter().zip(rects) {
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
    Prototype(AnimatedContainer),
}

/// A press on a tile that may turn into a drag (libadwaita variant; `AnimatedContainer`
/// drags its children itself).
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
    /// Scripted drags in the prototype: where the press was (the container does the rest).
    drag_origin: Cell<Option<(f64, f64)>>,
    /// Tiles use `FastLabel` for their text instead of `gtk::Label`.
    fast_text: Cell<bool>,
    layout_kind: Cell<TileLayoutKind>,
    /// Prototype: the layout objects the drop-down picks from (Grid, List, Masonry,
    /// Featured, Flow, then any the binary adds, like its own `RadialLayout`), and which
    /// one is in use. Grid's settings (homogeneous, spacing, children per line) are the
    /// ones the menu changes; the other tile layouts follow them.
    layouts: Vec<(String, AnimatedLayoutManager)>,
    layout_index: Cell<usize>,
    /// Tiles hidden by "Hide every third tile".
    hidden: RefCell<Vec<Rc<Tile>>>,
    /// Where removal toasts (with Undo) go.
    toasts: adw::ToastOverlay,
    /// Prototype: the filter field and the sort choice, for scripted runs.
    search: RefCell<Option<gtk::SearchEntry>>,
    sort_choice: RefCell<Option<gtk::DropDown>>,
}

impl Demo {
    fn new(variant: Variant, extra: Vec<(String, AnimatedLayoutManager)>) -> Rc<Self> {
        let layouts: Vec<(String, AnimatedLayoutManager)> = match variant {
            Variant::Libadwaita => Vec::new(),
            Variant::Prototype => {
                let tiles: Vec<(String, AnimatedLayoutManager)> = TileLayoutKind::ALL.iter().map(|k| (k.label().to_string(), k.create())).collect();
                let master = tiles[0].1.clone().downcast::<TileLayout>().expect("grid");
                for (_, other) in &tiles[1..] {
                    for property in ["columns", "min-children-per-line", "max-children-per-line", "homogeneous", "row-spacing", "column-spacing"] {
                        master.bind_property(property, other, property).sync_create().build();
                    }
                }
                let flow = FlowLayout::new();
                for property in ["homogeneous", "row-spacing", "column-spacing"] {
                    master.bind_property(property, &flow, property).sync_create().build();
                }
                tiles.into_iter().chain([("Flow".to_string(), flow.upcast())]).chain(extra).collect()
            }
        };
        let host = match variant {
            Variant::Libadwaita => Host::Libadwaita(AdwHost {
                fixed: gtk::Fixed::builder().hexpand(true).build(),
                width: Cell::new(0.0),
                running: Rc::default(),
                time_scale: Cell::new(1.0),
            }),
            Variant::Prototype => Host::Prototype(AnimatedContainer::default()),
        };
        Rc::new(Self {
            host,
            tiles: RefCell::default(),
            columns: Cell::new(4),
            rng: Rng::new(),
            next_number: Cell::new(1),
            drag: RefCell::default(),
            drag_origin: Cell::new(None),
            // Stock GtkLabel by default: FastLabel lacks GtkLabel features (RTL, selection,
            // markup, full line breaking) and is only a measuring stick. SMTH_TEXT=fast.
            fast_text: Cell::new(std::env::var("SMTH_TEXT").as_deref() == Ok("fast")),
            layout_kind: Cell::new(TileLayoutKind::default()),
            layouts,
            layout_index: Cell::new(0),
            hidden: RefCell::default(),
            toasts: adw::ToastOverlay::new(),
            search: RefCell::default(),
            sort_choice: RefCell::default(),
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
            Host::Prototype(grid) => grid.is_animating() || grid.dragged_child().is_some(),
        }
    }

    fn set_time_scale(&self, scale: f64) {
        match &self.host {
            Host::Libadwaita(h) => h.time_scale.set(scale),
            Host::Prototype(grid) => grid.set_time_scale(scale),
        }
    }

    /// The current layout's rectangle for every tile (in order) and the total height.
    fn compute_rects(&self, width: f64) -> (Vec<Rect>, f64) {
        let tiles = self.tiles.borrow();
        let items: Vec<ChildLayout> = tiles
            .iter()
            .map(|t| t.child_layout())
            .collect();
        let widths: Vec<layouts::SizeRange> = tiles.iter().map(|t| self.size_range(t, gtk::Orientation::Horizontal, -1.0)).collect();
        let height = |index: usize, w: f64| self.size_range(&tiles[index], gtk::Orientation::Vertical, w);
        layouts::compute(&layouts::Config::new(self.layout_kind.get(), self.columns.get()), &items, &widths, width, &height)
    }

    /// A tile's minimum and natural size (its width, or its height at a width). In the
    /// libadwaita variant the tile carries its animated size as a size request, which
    /// measure would report back, so it's lifted while measuring.
    fn size_range(&self, tile: &Tile, orientation: gtk::Orientation, for_size: f64) -> (f64, f64) {
        let widget = tile.widget();
        let saved = matches!(self.host, Host::Libadwaita(_)).then(|| {
            let request = widget.size_request();
            widget.set_size_request(-1, -1);
            request
        });
        let (min, nat, _, _) = widget.measure(orientation, for_size as i32);
        if let Some((w, h)) = saved {
            widget.set_size_request(w, h);
        }
        (min as f64, nat as f64)
    }

    fn relayout_full(&self, animate: bool, spec: SpringSpec) {
        match &self.host {
            Host::Libadwaita(h) => {
                let width = h.width.get();
                if width <= 0.0 {
                    return;
                }
                let (rects, height) = self.compute_rects(width);
                let tiles = self.tiles.borrow();
                let drag = self.drag.borrow();
                let dragged = drag.as_ref().filter(|d| d.active).map(|d| &d.tile);
                h.layout(&tiles, &rects, height, animate, spec, dragged);
            }
            Host::Prototype(container) => {
                // The container owns the layout: hand it the order, spans and settings.
                container.set_spring(SpringParams::new(spec.damping, 1.0, spec.stiffness));
                let tiles = self.tiles.borrow();
                container.set_order(tiles.iter().map(|t| t.widget()));
                for tile in tiles.iter() {
                    container.set_child_layout(tile.widget(), tile.child_layout());
                }
                let columns = self.columns.get();
                let master = self.master_layout().expect("prototype layouts");
                master.set_columns(columns);
                // Flow has no column count: a count is that many children per line.
                if let Some(flow) = self.layouts.iter().find_map(|(_, l)| l.downcast_ref::<FlowLayout>()) {
                    let (min, max) = if columns == 0 { (master.min_children_per_line(), master.max_children_per_line()) } else { (columns, columns) };
                    flow.set_min_children_per_line(min);
                    flow.set_max_children_per_line(max);
                }
                let (_, layout) = &self.layouts[self.layout_index.get().min(self.layouts.len() - 1)];
                container.set_layout(layout);
                container.relayout();
            }
        }
    }

    /// Pick a layout by its place in the drop-down (the first four are the
    /// `TileLayoutKind`s, in both variants).
    fn set_layout_index(&self, index: usize) {
        self.layout_index.set(index);
        if let Some(&kind) = TileLayoutKind::ALL.get(index) {
            self.layout_kind.set(kind);
        }
        self.relayout();
    }

    /// The Grid layout, whose settings the other tile layouts follow (prototype only).
    fn master_layout(&self) -> Option<GridLayout> {
        self.layouts.first().and_then(|(_, l)| l.clone().downcast::<GridLayout>().ok())
    }

    /// The layout in use is Featured.
    fn featured_in_use(&self) -> bool {
        self.layout_index.get() == 3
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
        // AnimatedContainer wraps each tile in an item.
        if let Some(item) = widget.downcast_ref::<gtk_smth::AnimatedContainerItem>() {
            widget = item.child()?;
        }
        self.tiles.borrow().iter().find(|t| t.widget() == &widget).cloned()
    }

    // Drag and drop. The dragged tile follows the pointer; when the pointer is over
    // another tile's slot, the dragged tile takes that place in the order and the
    // others move to make room, all with the 400 ms drag spring. `AnimatedContainer` does
    // this itself (`reorderable`, through `reorder`); for scripted runs these feed it the
    // pointer. The libadwaita variant has no container that could, so it is done here.

    fn drag_begin(&self, x: f64, y: f64) {
        if let Host::Prototype(grid) = &self.host {
            grid.script_drag_begin((x, y));
            self.drag_origin.set(Some((x, y)));
            return;
        }
        // Presses on a tile's buttons stay with the buttons.
        let on_button = self.widget().pick(x, y, gtk::PickFlags::DEFAULT).is_some_and(|w| {
            std::iter::successors(Some(w), |w| w.parent()).any(|w| w.is::<gtk::Button>())
        });
        let drag = self.tile_at(x, y).filter(|_| !on_button).map(|tile| Drag {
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
        if let Host::Prototype(grid) = &self.host {
            if let Some((x, y)) = self.drag_origin.get() {
                grid.script_drag_to((x + dx, y + dy));
            }
            return grid.dragged_child().is_some();
        }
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
            Host::Prototype(_) => unreachable!("the container drags"),
        }

        // Which slot is the pointer over?
        let pointer = (drag.pointer_start.0 + dx, drag.pointer_start.1 + dy);
        let hovered_widget = {
            let (rects, _) = self.compute_rects(self.layout_width());
            let tiles = self.tiles.borrow();
            tiles.iter().zip(&rects).find(|(_, r)| r.contains(pointer.0, pointer.1)).map(|(t, _)| t.widget().clone())
        };
        let mut tiles = self.tiles.borrow_mut();
        let hovered =
            hovered_widget.and_then(|w| tiles.iter().position(|t| t.widget() == &w && !Rc::ptr_eq(t, &drag.tile)));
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
        if let Host::Prototype(grid) = &self.host {
            grid.script_drag_end(true);
            self.drag_origin.set(None);
            return;
        }
        let Some(drag) = self.drag.take() else { return };
        if !drag.active {
            return;
        }
        drag.tile.root.remove_css_class("dragging");
        if let Host::Libadwaita(h) = &self.host {
            // Settle from where it was dropped into its slot.
            for axis in 0..2 {
                h.animate_axis(&drag.tile, axis, drag.tile.targets[axis].get(), drag_spring());
            }
        }
    }

    /// The tile shown by a container item.
    fn tile_of(&self, item: &gtk_smth::AnimatedContainerItem) -> Option<Rc<Tile>> {
        let child = item.child()?;
        self.tiles.borrow().iter().find(|t| t.widget() == &child).cloned()
    }

    fn add_tile(self: &Rc<Self>, columns: u32, rows: u32) {
        let number = self.next_number.get();
        self.next_number.set(number + 1);
        let tile = self.build_tile(number);
        tile.set_span(columns, rows);
        match &self.host {
            Host::Libadwaita(h) => h.fixed.put(tile.widget(), 0.0, 0.0),
            Host::Prototype(container) => {
                container.append(tile.widget(), tile.child_layout());
            }
        }
        self.tiles.borrow_mut().push(tile);
        self.relayout();
    }

    fn add_random_tile(self: &Rc<Self>) {
        let (c, r) = [(1, 1), (1, 1), (1, 1), (2, 1), (1, 2), (2, 2)][self.rng.below(6)];
        self.add_tile(c, r);
    }

    fn remove_tile(self: &Rc<Self>, tile: &Rc<Tile>) {
        let Some(index) = self.tiles.borrow().iter().position(|t| Rc::ptr_eq(t, tile)) else { return };
        // A removed child leaves the container's selection (like GtkFlowBox); Undo puts it
        // back selected if it was.
        let was_selected = match &self.host {
            Host::Prototype(grid) => grid.item_for(tile.widget()).is_some_and(|i| i.is_selected()),
            Host::Libadwaita(_) => false,
        };
        self.tiles.borrow_mut().remove(index);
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

        // Undo puts the same widget back; in AnimatedContainer, mid-fade it turns around.
        let toast = adw::Toast::builder()
            .title(format!("{} removed", tile.title()))
            .button_label("Undo")
            .timeout(4)
            .build();
        let (d, t) = (Rc::downgrade(self), tile.clone());
        toast.connect_button_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.restore_tile(&t, index, was_selected);
            }
        });
        self.toasts.add_toast(toast);
    }

    /// Put a removed tile back at `index` (and select it again).
    fn restore_tile(&self, tile: &Rc<Tile>, index: usize, select: bool) {
        if self.tiles.borrow().iter().any(|t| Rc::ptr_eq(t, tile)) {
            return;
        }
        let index = index.min(self.tiles.borrow().len());
        self.tiles.borrow_mut().insert(index, tile.clone());
        match &self.host {
            Host::Libadwaita(h) => {
                tile.placed.set(false);
                h.fixed.put(tile.widget(), 0.0, 0.0);
            }
            Host::Prototype(grid) => {
                grid.insert(tile.widget(), index as i32, tile.child_layout());
                if select {
                    grid.select_child(tile.widget());
                }
            }
        }
        self.relayout();
    }

    /// Keyboard reordering in the prototype: the demo owns the order, so it moves the tile
    /// in its own list and hands the container the new order.
    fn move_tile(&self, widget: &gtk::Widget, position: usize) {
        let mut tiles = self.tiles.borrow_mut();
        let Some(from) = tiles.iter().position(|t| t.widget() == widget) else { return };
        let tile = tiles.remove(from);
        let at = position.min(tiles.len());
        tiles.insert(at, tile);
        drop(tiles);
        self.relayout();
    }

    /// Hide every third tile, or show the hidden ones again. Hidden tiles take no space.
    fn set_hide_some(&self, hide: bool) {
        if hide {
            let tiles = self.tiles.borrow();
            let mut hidden = self.hidden.borrow_mut();
            for tile in tiles.iter().skip(2).step_by(3) {
                tile.root.set_visible(false);
                hidden.push(tile.clone());
            }
        } else {
            for tile in self.hidden.take() {
                tile.root.set_visible(true);
            }
        }
        self.relayout();
    }

    fn tile_at_index(&self, index: usize) -> Option<Rc<Tile>> {
        self.tiles.borrow().get(index).cloned()
    }

    fn shuffle(&self) {
        let mut tiles = self.tiles.borrow_mut();
        for i in (1..tiles.len()).rev() {
            tiles.swap(i, self.rng.below(i + 1));
        }
        drop(tiles);
        self.relayout();
    }

    fn set_fast_text(&self, fast: bool) {
        self.fast_text.set(fast);
        self.tiles.borrow().iter().for_each(|t| t.set_fast_text(fast));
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

        let text = TEXTS[self.rng.below(TEXTS.len())];
        let body = Body::new(text, self.fast_text.get());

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
        root.append(body.widget());
        root.append(&actions);

        let tile = Rc::new(Tile {
            number,
            root,
            star: star.clone(),
            size_label,
            text,
            body: RefCell::new(body),
            columns: Cell::new(1),
            rows: Cell::new(1),
            values: Default::default(),
            targets: Default::default(),
            springs: Default::default(),
            placed: Cell::new(false),
        });
        let (demo, weak_tile): (Weak<Demo>, Weak<Tile>) = (Rc::downgrade(self), Rc::downgrade(&tile));
        let with = move |f: fn(&Rc<Demo>, &Rc<Tile>)| {
            let (demo, tile) = (demo.clone(), weak_tile.clone());
            move |_: &gtk::Button| {
                if let (Some(demo), Some(tile)) = (demo.upgrade(), tile.upgrade()) {
                    f(&demo, &tile);
                }
            }
        };
        wider.connect_clicked(with(|d, t| d.toggle_width(t)));
        // Starred tiles are the featured ones in the Featured layout.
        let d = Rc::downgrade(self);
        star.connect_toggled(move |_| {
            if let Some(d) = d.upgrade().filter(|d| d.featured_in_use()) {
                d.relayout();
            }
        });
        taller.connect_clicked(with(|d, t| d.toggle_height(t)));
        remove.connect_clicked(with(|d, t| d.remove_tile(t)));
        tile
    }
}

pub fn run(variant: Variant) -> glib::ExitCode {
    run_with_layouts(variant, Vec::new())
}

/// The demo with more layouts in the drop-down, after the built-in ones: how an app adds
/// its own `AnimatedLayoutManager` (the `tiles-prototype` binary adds `RadialLayout`).
pub fn run_with_layouts(variant: Variant, extra: Vec<(String, AnimatedLayoutManager)>) -> glib::ExitCode {
    let id = match variant {
        Variant::Libadwaita => "org.example.TilesLibadwaita",
        Variant::Prototype => "org.example.TilesPrototype",
    };
    // Scripted runs must not hand off to an already open instance of the same app.
    let scripted =
        ["SMTH_BENCH", "SMTH_DRAG", "SMTH_SHOWCASE", "SMTH_FEATURES", "SMTH_SELECTION", "SMTH_FLOWBOX", "SMTH_LAYOUTS", "SMTH_HIDE_TOUR", "SMTH_FADE_TOUR"].iter().any(|v| std::env::var_os(v).is_some());
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id(id).flags(flags).build();
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
    });
    app.connect_activate(move |app| build_ui(app, variant, extra.clone()));
    let code = app.run_with_args::<&str>(&[]);
    if TOUR_FAILED.get() { glib::ExitCode::FAILURE } else { code }
}

thread_local! {
    /// A check of `SMTH_HIDE_TOUR` or `SMTH_FADE_TOUR` failed: the process exits with 1.
    static TOUR_FAILED: Cell<bool> = const { Cell::new(false) };
}

fn build_ui(app: &adw::Application, variant: Variant, extra: Vec<(String, AnimatedLayoutManager)>) {
    if std::env::var_os("SMTH_RTL").is_some() {
        gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    }
    let demo = Demo::new(variant, extra);
    // SMTH_TIMED: a timed curve instead of the springs; SMTH_SLOW_FIRST_FRAME: the first
    // frame of each animation is slow (see `toggles`).
    let slow_start = crate::toggles::SlowStart::from_env();
    crate::toggles::raster_cache_from_env();
    crate::toggles::reduced_motion_from_env();
    if let Host::Prototype(grid) = &demo.host {
        if let Some(timed) = crate::toggles::timed_from_env() {
            grid.set_timed(Some(timed));
        }
        let g = grid.clone();
        slow_start.watch(grid, move || g.is_animating());
    }
    let scrolled = gtk::ScrolledWindow::builder()
        // External: the viewport width never follows the content's width. gtk::Fixed
        // measures itself from its children, so with Never a tile moving past the right
        // edge would widen the window and change the layout width every frame.
        .hscrollbar_policy(gtk::PolicyType::External)
        .vexpand(true)
        .child(&demo.widget())
        .build();

    // gtk::Fixed doesn't lay out by width, so the libadwaita variant follows the
    // viewport width itself (and snaps, like AnimatedContainer does, when it changes).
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

    // Keyboard reordering (Alt+Shift+arrows on a focused tile): the demo keeps its own
    // tile order, so it does the move and tells the container that it did.
    if let Host::Prototype(grid) = &demo.host {
        let d = Rc::downgrade(&demo);
        grid.connect_reorder(move |_, item, position| {
            if let (Some(d), Some(child)) = (d.upgrade(), item.child()) {
                d.move_tile(&child, position as usize);
            }
            true
        });
    }

    // Drag a tile to move it: `AnimatedContainer` does it itself (a drag from a tile reorders,
    // from the gaps it is a rubber band). The libadwaita variant's tiles are in a
    // gtk::Fixed, so the demo does it there; presses on a tile's buttons stay with the
    // buttons.
    if let Host::Prototype(grid) = &demo.host {
        grid.set_reorderable(true);
    }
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
    if matches!(demo.host, Host::Libadwaita(_)) {
        demo.widget().add_controller(gesture);
    }

    // Header controls, the same in both variants.
    let names: Vec<String> = match demo.host {
        Host::Libadwaita(_) => TileLayoutKind::ALL.iter().map(|k| k.label().to_string()).collect(),
        Host::Prototype(_) => demo.layouts.iter().map(|(name, _)| name.clone()).collect(),
    };
    let layout = gtk::DropDown::from_strings(&names.iter().map(String::as_str).collect::<Vec<_>>());
    layout.set_tooltip_text(Some("Layout"));
    let (d, n) = (demo.clone(), names.len());
    layout.connect_selected_notify(move |dd| d.set_layout_index((dd.selected() as usize).min(n - 1)));

    // The prototype also has 0: as many columns as fit (children per line, in the ⋮ menu).
    let lowest = if matches!(demo.host, Host::Prototype(_)) { 0.0 } else { 1.0 };
    let columns = gtk::SpinButton::with_range(lowest, 5.0, 1.0);
    columns.set_value(demo.columns.get() as f64);
    columns.set_tooltip_text(Some("Columns (Fit: as many as fit, see children per line in the ⋮ menu)"));
    columns.connect_output(|s| {
        let text = if s.value() == 0.0 { "Fit".to_string() } else { format!("{}", s.value() as u32) };
        if s.text() != text {
            s.set_text(&text);
        }
        glib::Propagation::Stop
    });
    // "Fit" typed in counts as 0.
    columns.connect_input(|s| {
        let text = s.text();
        Some(Ok(if text.eq_ignore_ascii_case("fit") { 0.0 } else { text.parse().unwrap_or(s.value()) }))
    });
    columns.set_width_chars(3);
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
    for w in [layout.upcast_ref::<gtk::Widget>(), columns.upcast_ref(), shuffle.upcast_ref(), add.upcast_ref(), add_many.upcast_ref()] {
        header.pack_start(w);
    }
    header.pack_end(&slow);

    let fast_text = gtk::ToggleButton::builder()
        .label("Fast text")
        .active(demo.fast_text.get())
        .tooltip_text("Tile text as FastLabel (shaped once, cheap re-wrap) instead of GtkLabel")
        .build();
    let d = demo.clone();
    fast_text.connect_toggled(move |b| d.set_fast_text(b.is_active()));
    header.pack_end(&fast_text);

    // Content: the tiles in a scrolled window, or directly in the window ("Scrolled" off,
    // prototype only), where the window follows the container's measured size.
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    holder.append(&scrolled);
    let mut view_menu = None;
    let mut fade_controls = None;
    let mut search_bar: Option<gtk::SearchBar> = None;
    if let Host::Prototype(grid) = &demo.host {
        let rtl = gtk::CheckButton::with_label("Right to left");
        rtl.connect_toggled(|b| {
            gtk::Widget::set_default_direction(if b.is_active() { gtk::TextDirection::Rtl } else { gtk::TextDirection::Ltr });
        });
        let hide = gtk::CheckButton::with_label("Hide every third tile");
        let d = demo.clone();
        hide.connect_toggled(move |b| d.set_hide_some(b.is_active()));
        let scroll = gtk::CheckButton::builder().label("Scrolled").active(true).build();
        scroll.connect_toggled(glib::clone!(#[weak] grid, #[weak] scrolled, #[weak] holder, move |b| {
            if b.is_active() {
                holder.remove(&grid);
                scrolled.set_child(Some(&grid));
                holder.append(&scrolled);
            } else {
                scrolled.set_child(None::<&gtk::Widget>);
                holder.remove(&scrolled);
                grid.set_vexpand(true);
                holder.append(&grid);
            }
        }));
        let menu = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        for w in [&rtl, &hide, &scroll] {
            menu.append(w);
        }

        // Like GtkFlowBox: homogeneous, spacing, children per line (columns 0), all
        // container properties (bound here, so they also show changes made elsewhere).
        // On the Grid layout object, which the other tile layouts follow.
        let master = demo.master_layout().expect("prototype layouts");
        let homogeneous = gtk::CheckButton::with_label("Homogeneous");
        master.bind_property("homogeneous", &homogeneous, "active").bidirectional().sync_create().build();
        let spin = |label: &str, property: &str, lo: f64, hi: f64, step: f64| {
            let row = gtk::Box::builder().spacing(6).build();
            row.append(&gtk::Label::builder().label(label).xalign(0.0).hexpand(true).build());
            let spin = gtk::SpinButton::with_range(lo, hi, step);
            master.bind_property(property, &spin.adjustment(), "value").bidirectional().sync_create().build();
            row.append(&spin);
            (row, spin)
        };
        let (row_spacing, _) = spin("Row spacing", "row-spacing", 0.0, 64.0, 4.0);
        let (column_spacing, _) = spin("Column spacing", "column-spacing", 0.0, 64.0, 4.0);
        let (min_line, _) = spin("Min. per line", "min-children-per-line", 0.0, 8.0, 1.0);
        let (max_line, _) = spin("Max. per line", "max-children-per-line", 1.0, 8.0, 1.0);
        // Changing the children per line switches the container to fitting columns.
        master.connect_columns_notify(glib::clone!(#[weak] demo, #[weak] columns, move |g| {
            demo.columns.set(g.columns());
            columns.set_value(g.columns() as f64);
            demo.relayout();
        }));
        menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        for w in [homogeneous.upcast_ref::<gtk::Widget>(), row_spacing.upcast_ref(), column_spacing.upcast_ref(), min_line.upcast_ref(), max_line.upcast_ref()] {
            menu.append(w);
        }

        // Sorting with the container's sort function, like GtkFlowBox. "Own order" unsets
        // it, and the demo's own order comes back with its next layout.
        const SORTS: [&str; 3] = ["Own order", "Sort by number", "Sort by size"];
        let sort = gtk::DropDown::from_strings(&SORTS);
        sort.set_tooltip_text(Some("Sort function (the container's)"));
        sort.connect_selected_notify(glib::clone!(#[weak] demo, #[weak] grid, move |dd| {
            let d = Rc::downgrade(&demo);
            let number = move |item: &gtk_smth::AnimatedContainerItem| d.upgrade().and_then(|d| d.tile_of(item)).map_or(0, |t| t.number);
            match dd.selected() {
                1 => grid.set_sort_func(move |a, b| number(a).cmp(&number(b))),
                2 => grid.set_sort_func(move |a, b| {
                    let size = |i: &gtk_smth::AnimatedContainerItem| i.column_span() * i.row_span();
                    size(b).cmp(&size(a)).then(number(a).cmp(&number(b)))
                }),
                _ => grid.unset_sort_func(),
            }
            demo.relayout();
        }));
        menu.append(&sort);
        demo.sort_choice.replace(Some(sort));
        // Selection, as in GtkFlowBox. The demo starts like a file manager: multiple
        // selection (click, Ctrl/Shift click, rubber band from the gaps), double click
        // activates.
        const SELECTION: [gtk::SelectionMode; 4] =
            [gtk::SelectionMode::None, gtk::SelectionMode::Single, gtk::SelectionMode::Browse, gtk::SelectionMode::Multiple];
        let selection = gtk::DropDown::from_strings(&["No selection", "Single", "Browse", "Multiple"]);
        selection.set_tooltip_text(Some("Selection mode"));
        selection.connect_selected_notify(glib::clone!(#[weak] grid, move |d| {
            grid.set_selection_mode(SELECTION[(d.selected() as usize).min(3)]);
        }));
        // SMTH_SELECTION_MODE=none|single|browse|multiple (default multiple).
        let start_mode = match std::env::var("SMTH_SELECTION_MODE").as_deref() {
            Ok("none") => 0,
            Ok("single") => 1,
            Ok("browse") => 2,
            _ => 3,
        };
        selection.set_selected(start_mode);
        let single_click = gtk::CheckButton::with_label("Activate on single click");
        grid.bind_property("activate-on-single-click", &single_click, "active").bidirectional().sync_create().build();
        grid.set_activate_on_single_click(false);
        menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        menu.append(&selection);
        menu.append(&single_click);

        // How a tile's content goes from its old look to its new one when it changes as
        // the tile moves (a tile shows its span and more lines of text when taller): the
        // container's `content-fade`. SMTH_CONTENT_FADE=in|out|cross|through.
        let content_fade = gtk::DropDown::from_strings(&CONTENT_FADES.map(|(_, label)| label));
        content_fade.set_tooltip_text(Some(
            "What a tile's content does when it changes while the tile moves or resizes:\n\
             Jump: the new content shows at once (or when it settles, as a picture)\n\
             Fade in, fade out, crossfade, fade through: the old look fades into the new one",
        ));
        content_fade.connect_selected_notify(glib::clone!(#[weak] grid, move |d| {
            grid.set_content_fade(CONTENT_FADES[(d.selected() as usize).min(CONTENT_FADES.len() - 1)].0);
        }));
        if let Some(k) = std::env::var("SMTH_CONTENT_FADE").ok().and_then(|v| CONTENT_FADES.iter().position(|(m, _)| content_fade_name(*m) == v)) {
            content_fade.set_selected(k as u32);
        }
        menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        menu.append(&content_fade);
        let popover = gtk::Popover::builder().child(&menu).build();
        let button = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("View").popover(&popover).build();
        header.pack_end(&button);

        // Filtering with the container's filter function, like GtkFlowBox: tiles whose
        // title or text don't match fade out, the others close the gap.
        // In a search bar under the header (the header has no room left for a field: the
        // window would get wider than its default for the longer layout names).
        let search = gtk::SearchEntry::builder().placeholder_text("Filter tiles").build();
        let query: Rc<RefCell<String>> = Rc::default();
        let (q, d) = (query.clone(), Rc::downgrade(&demo));
        grid.set_filter_func(move |item| {
            let q = q.borrow();
            if q.is_empty() {
                return true;
            }
            let Some(tile) = d.upgrade().and_then(|d| d.tile_of(item)) else { return true };
            format!("{} {}", tile.title(), tile.text).to_lowercase().contains(q.as_str())
        });
        search.connect_search_changed(glib::clone!(#[weak] grid, move |e| {
            query.replace(e.text().to_lowercase());
            grid.set_spring(SpringParams::new(NORMAL.damping, 1.0, NORMAL.stiffness));
            grid.invalidate_filter();
        }));
        let bar = gtk::SearchBar::builder().child(&search).show_close_button(true).build();
        bar.connect_entry(&search);
        let toggle = gtk::ToggleButton::builder().icon_name("system-search-symbolic").tooltip_text("Filter (the container's filter function)").build();
        bar.bind_property("search-mode-enabled", &toggle, "active").bidirectional().sync_create().build();
        // Closing the bar clears the filter.
        bar.connect_search_mode_enabled_notify(glib::clone!(#[weak] search, move |b| {
            if !b.is_search_mode() {
                search.set_text("");
            }
        }));
        header.pack_end(&toggle);
        search_bar = Some(bar);
        demo.search.replace(Some(search));
        view_menu = Some((rtl, hide, scroll));

        // Size mode: index 0 = exact (default), 1 = reflow text, 2 = clip, 3 = scale, 4 =
        // scale as a picture (`move-as-picture`).
        const MODES: [(SizeMode, bool); 5] =
            [(SizeMode::ReflowAll, false), (SizeMode::ReflowWidth, false), (SizeMode::Clip, false), (SizeMode::Scale, false), (SizeMode::Scale, true)];
        let size_mode = gtk::DropDown::from_strings(&["Exact", "Reflow text", "Clip", "Scale", "Picture"]);
        size_mode.set_tooltip_text(Some(
            "Exact: width and height laid out every frame; nothing jumps when tiles settle\n\
             Reflow text: width in 12 px steps, height clipped; cheaper, small jump on settle\n\
             Clip: sizes drawn as a clip; cheapest, content snaps into place on settle\n\
             Scale: laid out once at the final size and scaled into the moving box\n\
             Picture: scaled, and drawn as a texture while it moves",
        ));
        size_mode.connect_selected_notify(glib::clone!(#[weak] grid, move |d| {
            let (mode, picture) = MODES[(d.selected() as usize).min(MODES.len() - 1)];
            grid.set_size_mode(mode);
            grid.set_move_as_picture(picture);
        }));
        header.pack_end(&size_mode);
        match std::env::var("SMTH_SIZE_MODE").as_deref() {
            Ok("text") => size_mode.set_selected(1),
            Ok("clip") => size_mode.set_selected(2),
            Ok("scale") => size_mode.set_selected(3),
            Ok("picture") => size_mode.set_selected(4),
            _ => {}
        }
        fade_controls = Some((size_mode.clone(), content_fade.clone()));
        // SMTH_ANIMATE_HIDING=0: hidden tiles go at once and no drawings are kept (to
        // compare the cost).
        if std::env::var("SMTH_ANIMATE_HIDING").as_deref() == Ok("0") {
            grid.set_animate_hiding(false);
        }
    }

    // Frame stats, measured the same way for both variants.
    let d = Rc::downgrade(&demo);
    let stats = FrameStats::attach(&demo.widget(), move || d.upgrade().is_some_and(|d| d.is_animating()));
    // Labels ellipsize, so longer text never makes the window wider.
    let stats_label = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["caption", "numeric"])
        .build();
    let reset = gtk::Button::builder().label("Reset stats").css_classes(["flat"]).build();
    let s = stats.clone();
    reset.connect_clicked(move |_| s.reset());
    let bottom = gtk::Box::builder().spacing(6).margin_start(12).margin_end(12).margin_top(3).margin_bottom(3).build();
    bottom.append(&stats_label);
    if let Host::Prototype(grid) = &demo.host {
        // What's selected, and the last tile activated.
        let selection_label = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption", "numeric"]).build();
        let activated: Rc<RefCell<String>> = Rc::default();
        let update = glib::clone!(#[weak] selection_label, #[strong] activated, move |grid: &AnimatedContainer| {
            let n = grid.selected_children().len();
            let mut text = if n == 0 { "nothing selected".to_string() } else { format!("{n} selected") };
            if !activated.borrow().is_empty() {
                text.push_str(&format!(" · activated {}", activated.borrow()));
            }
            selection_label.set_label(&text);
        });
        update(grid);
        let u = update.clone();
        grid.connect_selected_children_changed(move |g| u(g));
        let (a, d) = (activated.clone(), Rc::downgrade(&demo));
        grid.connect_child_activated(move |g, item| {
            let title = d.upgrade().and_then(|d| d.tiles.borrow().iter().find(|t| Some(t.widget()) == item.child().as_ref()).map(|t| t.title()));
            a.replace(title.unwrap_or_default());
            update(g);
        });
        bottom.append(&selection_label);
        let hint = gtk::Label::builder()
            .label("Alt+Shift+arrows move the focused tile · Ctrl+A selects all")
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label"])
            .build();
        bottom.append(&hint);
    }
    bottom.append(&reset);
    let (d, s) = (Rc::downgrade(&demo), stats.clone());
    glib::timeout_add_local(Duration::from_millis(250), glib::clone!(#[weak] stats_label, #[upgrade_or] glib::ControlFlow::Break, move || {
        let tiles = d.upgrade().map_or(0, |d| d.tiles.borrow().len());
        stats_label.set_label(&format!("{tiles} tiles · {}", s.get().summary()));
        glib::ControlFlow::Continue
    }));

    demo.toasts.set_child(Some(&holder));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    if let Some(bar) = &search_bar {
        view.add_top_bar(bar);
    }
    view.set_content(Some(&demo.toasts));
    view.add_bottom_bar(&bottom);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(match variant {
            Variant::Libadwaita => "Tiles — libadwaita",
            Variant::Prototype => "Tiles — prototype",
        })
        .default_width(960)
        .default_height(820)
        .content(&stats.meter(&view))
        .build();

    if let Some(seconds) = std::env::var("SMTH_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        run_bench(app, &window, &demo, &stats, &columns, &layout, seconds);
    } else if std::env::var_os("SMTH_DRAG").is_some() {
        run_drag_test(app, &window, &demo, &stats);
    } else if let Some(path) = std::env::var_os("SMTH_SHOWCASE") {
        run_showcase(app, &window, &demo, &columns, &layout, path.into());
    } else if let (Some(path), Some(menu)) = (std::env::var_os("SMTH_FEATURES"), view_menu.clone()) {
        run_features(app, &window, &demo, menu, path.into());
    } else if let (Some(path), Some((rtl, _, _))) = (std::env::var_os("SMTH_SELECTION"), view_menu.clone()) {
        run_selection(app, &window, &demo, rtl, path.into());
    } else if let Some(path) = std::env::var_os("SMTH_FLOWBOX") {
        run_flowbox(app, &window, &demo, &columns, &layout, path.into());
    } else if let Some(path) = std::env::var_os("SMTH_LAYOUTS") {
        run_layouts(app, &window, &demo, &layout, path.into());
    } else if let (Some(path), Some((_, hide, _))) = (std::env::var_os("SMTH_HIDE_TOUR"), view_menu) {
        run_hide_tour(app, &window, &demo, hide, path.into());
    } else if let (Some(path), Some((size_mode, content_fade))) = (std::env::var_os("SMTH_FADE_TOUR"), fade_controls) {
        run_fade_tour(app, &window, &demo, size_mode, content_fade, path.into());
    }
    window.present();
}

/// `SMTH_DRAG=1`: drag the first tile along a path across the grid for 2.4 s, drop it,
/// print the stats and quit. `SMTH_CAPTURE=<dir>` saves frames during and after the drag.
fn run_drag_test(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, stats: &Rc<FrameStats>) {
    const STEP_MS: u64 = 16;
    const STEPS: u32 = 150;
    // Offsets from the press point; the pointer moves linearly between them.
    const PATH: [(f64, f64); 4] = [(0.0, 0.0), (640.0, 40.0), (600.0, 420.0), (200.0, 300.0)];
    let (d, s) = (demo.clone(), stats.clone());
    glib::timeout_add_local_once(Duration::from_millis(800), glib::clone!(#[weak] app, #[weak] window, move || {
        let tile = d.tiles.borrow()[0].clone();
        let (x, y) = d.tile_position(&tile);
        // Right to left: the first tile is on the right, so the path is mirrored.
        let rtl = d.widget().direction() == gtk::TextDirection::Rtl;
        let sign = if rtl { -1.0 } else { 1.0 };
        d.drag_begin(if rtl { x + tile.root.width() as f64 - 40.0 } else { x + 40.0 }, y + 20.0);
        s.reset();
        let step = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(STEP_MS), move || {
            let n = step.get();
            step.set(n + 1);
            let capture_dir = std::env::var_os("SMTH_CAPTURE");
            if let Some(dir) = capture_dir.as_ref().filter(|_| n % 30 == 15) {
                capture(&window, &std::path::Path::new(dir).join(format!("drag-{n:03}.png")));
            }
            if n < STEPS {
                let t = n as f64 / STEPS as f64 * (PATH.len() - 1) as f64;
                let (i, f) = ((t as usize).min(PATH.len() - 2), t.fract());
                let (a, b) = (PATH[i], PATH[i + 1]);
                d.drag_update(sign * (a.0 + (b.0 - a.0) * f), a.1 + (b.1 - a.1) * f);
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

/// `SMTH_SHOWCASE=<file.mp4>`: record a scripted ~16 s run into a video and quit:
/// shuffle, widen a tile, make one taller, two shuffles 150 ms apart (retarget
/// mid-flight), 3 then 4 columns, List, Masonry, star a tile and switch to Featured, back
/// to Grid, then drag the first tile across the grid and drop it.
fn run_showcase(
    app: &adw::Application,
    window: &adw::ApplicationWindow,
    demo: &Rc<Demo>,
    columns: &gtk::SpinButton,
    layout: &gtk::DropDown,
    path: std::path::PathBuf,
) {
    use crate::record::Recorder;
    const DRAG_START: u64 = 12000;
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
    let select = |ms: u64, kind: TileLayoutKind| {
        let l = layout.clone();
        let index = TileLayoutKind::ALL.iter().position(|k| *k == kind).expect("known layout") as u32;
        at(ms, Box::new(move || l.set_selected(index)));
    };
    select(7000, TileLayoutKind::List);
    select(8200, TileLayoutKind::Masonry);
    let d = demo.clone();
    at(9300, Box::new(move || {
        let tile = d.tiles.borrow()[4].clone();
        tile.star.set_active(true);
    }));
    select(9400, TileLayoutKind::Featured);
    select(10700, TileLayoutKind::Grid);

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

/// `SMTH_FEATURES=<file.mp4>` (`tiles-prototype`): record the container features that
/// aren't about layout changes, then quit. `SMTH_CAPTURE=<dir>` also saves PNGs.
/// Removal (one tile fades out, another is put back mid-fade with Undo), hiding and
/// showing tiles mid-animation, keyboard reordering of a focused tile, scrolling a focused
/// tile into view, right to left, and the container outside a scrolled window.
fn run_features(
    app: &adw::Application,
    window: &adw::ApplicationWindow,
    demo: &Rc<Demo>,
    (rtl, hide, scroll): (gtk::CheckButton, gtk::CheckButton, gtk::CheckButton),
    path: std::path::PathBuf,
) {
    use crate::record::Recorder;
    let Host::Prototype(grid) = &demo.host else { return };
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let shot = |ms: u64, name: &'static str| {
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = window.clone();
            at(ms, Box::new(move || capture(&w, &std::path::Path::new(&dir).join(name))));
        }
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    at(0, Box::new(move || match Recorder::start(&w, &path) {
        Ok(rec) => *r.borrow_mut() = Some(rec),
        Err(err) => eprintln!("can't start ffmpeg: {err}"),
    }));

    // Removal: tile 2 fades away; tile 5 too, but Undo brings it back 150 ms later.
    let removed: Rc<RefCell<Option<Rc<Tile>>>> = Rc::default();
    let d = demo.clone();
    at(500, Box::new(move || d.remove_tile(&d.tile_at_index(1).expect("tiles"))));
    shot(650, "remove-1-fading.png");
    let (d, rm) = (demo.clone(), removed.clone());
    at(1600, Box::new(move || {
        let tile = d.tile_at_index(4).expect("tiles");
        d.remove_tile(&tile);
        rm.replace(Some(tile));
    }));
    let (d, rm) = (demo.clone(), removed.clone());
    at(1750, Box::new(move || {
        if let Some(tile) = rm.take() {
            d.restore_tile(&tile, 4, false);
        }
    }));
    shot(1800, "remove-2-undo.png");

    // Hidden tiles take no space; hide, show and hide again while they move.
    for (ms, on) in [(2800, true), (2950, false), (3150, true), (4200, false)] {
        let h = hide.clone();
        at(ms, Box::new(move || h.set_active(on)));
    }
    shot(3300, "hide-mid-animation.png");

    // Keyboard: focus a tile and move it with Alt+Shift+arrows (the actions they trigger).
    let (g, w) = (grid.clone(), window.clone());
    at(5200, Box::new(move || {
        w.set_focus_visible(true);
        if let Some(item) = g.child_at_index(0) {
            item.grab_focus();
        }
    }));
    let keys = [(5700, "right"), (6200, "right"), (6700, "down"), (7200, "down"), (7700, "left")];
    for (ms, direction) in keys {
        let (g, w) = (grid.clone(), window.clone());
        at(ms, Box::new(move || {
            w.set_focus_visible(true);
            let _ = g.activate_action(&format!("animated-layout.move-{direction}"), None);
        }));
    }
    shot(7250, "keyboard-move.png");
    // Focus the last tile (off screen): it scrolls into view. Then move it to the start:
    // the view follows it to the top.
    let (g, w) = (grid.clone(), window.clone());
    at(8600, Box::new(move || {
        // A key press would turn focus rings back on (GTK hides them after a while).
        w.set_focus_visible(true);
        if let Some(item) = g.child_at_index(g.layout_children().len() - 1) {
            item.grab_focus();
        }
    }));
    shot(8900, "focus-scrolled-into-view.png");
    let (g, w) = (grid.clone(), window.clone());
    at(9800, Box::new(move || {
        w.set_focus_visible(true);
        let _ = g.activate_action("animated-layout.move-start", None);
    }));
    shot(10300, "moved-to-start.png");

    // Right to left: the layout mirrors, and Left moves forward.
    let r = rtl.clone();
    at(11200, Box::new(move || r.set_active(true)));
    shot(12200, "rtl.png");
    let (g, w) = (grid.clone(), window.clone());
    at(12600, Box::new(move || {
        w.set_focus_visible(true);
        let _ = g.activate_action("animated-layout.move-left", None);
    }));
    shot(12800, "rtl-move-left.png");
    let r = rtl.clone();
    at(13800, Box::new(move || r.set_active(false)));

    // Outside a scrolled window (after the video: the window changes size). Narrow, so the
    // container's height-for-width shows.
    let (r, w, sc) = (recorder, window.clone(), scroll.clone());
    at(15000, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        sc.set_active(false);
    }));
    shot(15600, "unscrolled.png");
    let (g, w) = (grid.clone(), window.clone());
    at(15700, Box::new(move || {
        let (min, nat, _, _) = g.measure(gtk::Orientation::Horizontal, -1);
        let (h_min, _, _, _) = g.measure(gtk::Orientation::Vertical, g.width());
        println!(
            "unscrolled: container min width {min}, natural {nat}, allocated {}x{}, height for that width {h_min}; window {}x{}",
            g.width(),
            g.height(),
            w.width(),
            w.height()
        );
    }));
    let app = app.clone();
    at(16000, Box::new(move || app.quit()));
}

/// `SMTH_SELECTION=<file.mp4>` (`tiles-prototype`): record selection, then quit.
/// `SMTH_CAPTURE=<dir>` also saves PNGs. Clicks with Ctrl and Shift, a rubber band from the
/// gaps (plain, then adding with Shift), the selection riding along while tiles shuffle,
/// are dragged and moved with the keyboard, keyboard selection (arrows, Shift+arrows,
/// Ctrl+Space, Ctrl+A), removing a selected tile and Undo, right to left, and a rubber band
/// dragged past the bottom of the view, which scrolls.
fn run_selection(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, rtl: gtk::CheckButton, path: std::path::PathBuf) {
    use crate::record::Recorder;
    use gtk::gdk::ModifierType as Mods;
    let Host::Prototype(grid) = &demo.host else { return };
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let shot = |ms: u64, name: &'static str| {
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = window.clone();
            at(ms, Box::new(move || capture(&w, &std::path::Path::new(&dir).join(name))));
        }
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    at(0, Box::new(move || match Recorder::start(&w, &path) {
        Ok(rec) => *r.borrow_mut() = Some(rec),
        Err(err) => eprintln!("can't start ffmpeg: {err}"),
    }));
    // Where the tile at `index` is drawn now (its centre), in container coordinates.
    fn center(d: &Demo, index: usize) -> (f64, f64) {
        let tile = d.tile_at_index(index).expect("tiles");
        let (x, y) = d.tile_position(&tile);
        (x + tile.root.width() as f64 / 2.0, y + tile.root.height() as f64 / 2.0)
    }
    let click = |ms: u64, index: usize, mods: Mods| {
        let (d, g) = (demo.clone(), grid.clone());
        at(ms, Box::new(move || {
            let (x, y) = center(&d, index);
            g.script_click(x, y, 1, mods);
        }));
    };
    // A rubber band from `from` (worked out when it starts) towards `to`, over `ms`
    // milliseconds, then let go.
    type Point = Box<dyn Fn(&Demo) -> (f64, f64)>;
    let band = |start: u64, ms: u64, from: Point, to: Point, mods: Mods| {
        let (d, g) = (demo.clone(), grid.clone());
        let (from, to) = (Rc::new(from), Rc::new(to));
        at(start, Box::new(move || {
            let from = from(&d);
            g.script_rubberband_begin(from, mods);
            let (d, g, to) = (d.clone(), g.clone(), to.clone());
            let step = Rc::new(Cell::new(0u64));
            glib::timeout_add_local(Duration::from_millis(16), move || {
                let n = step.get();
                step.set(n + 1);
                let f = ((n * 16) as f64 / ms as f64).min(1.0);
                let (tx, ty) = to(&d);
                g.script_rubberband_to((from.0 + (tx - from.0) * f, from.1 + (ty - from.1) * f));
                if n * 16 >= ms + 250 {
                    g.script_rubberband_end(true);
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }));
    };

    // Clicks: plain, Ctrl adds, Shift extends from the first in child order.
    click(300, 0, Mods::empty());
    click(900, 2, Mods::CONTROL_MASK);
    click(1400, 5, Mods::CONTROL_MASK);
    shot(1600, "1-ctrl-click.png");
    click(2100, 6, Mods::SHIFT_MASK);
    shot(2300, "2-shift-click.png");
    // A rubber band from the left padding (CSS padding: negative coordinates), then Shift
    // adds a second one.
    band(3000, 900, Box::new(|_| (-8.0, -8.0)), Box::new(|d| center(d, 5)), Mods::empty());
    shot(3700, "3-rubberband.png");
    shot(4300, "4-rubberband-selected.png");
    band(4800, 700, Box::new(|d| (-8.0, center(d, 8).1)), Box::new(|d| center(d, 9)), Mods::SHIFT_MASK);
    shot(5400, "5-rubberband-shift.png");
    // The selection rides along: shuffle, drag a selected tile, keyboard reorder.
    let d = demo.clone();
    at(6300, Box::new(move || d.shuffle()));
    shot(6450, "6-shuffle-mid.png");
    let (d, g) = (demo.clone(), grid.clone());
    at(7600, Box::new(move || {
        let Some(item) = g.selected_children().into_iter().next() else { return };
        let Some(index) = g.layout_children().iter().position(|w| Some(w) == item.child().as_ref()) else { return };
        let (x, y) = center(&d, index);
        d.drag_begin(x, y);
        let (d, step) = (d.clone(), Rc::new(Cell::new(0u32)));
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let n = step.get();
            step.set(n + 1);
            if n >= 70 {
                d.drag_end();
                return glib::ControlFlow::Break;
            }
            d.drag_update(n as f64 * 6.0, n as f64 * 3.0);
            glib::ControlFlow::Continue
        });
    }));
    shot(8500, "7-drag-selected.png");
    // Keyboard: Home, Right selects the next, Shift+Right twice extends, Ctrl+Right moves
    // the cursor only, Ctrl+Space adds it, Alt+Shift+Down moves a selected tile.
    let key = |ms: u64, f: fn(&AnimatedContainer)| {
        let (g, w) = (grid.clone(), window.clone());
        at(ms, Box::new(move || {
            w.set_focus_visible(true);
            f(&g);
        }));
    };
    fn cursor(g: &AnimatedContainer, step: gtk::MovementStep, count: i32, extend: bool, modify: bool) {
        g.emit_by_name::<bool>("move-cursor", &[&step, &count, &extend, &modify]);
    }
    key(9800, |g| cursor(g, gtk::MovementStep::BufferEnds, -1, false, false));
    key(10300, |g| cursor(g, gtk::MovementStep::VisualPositions, 1, false, false));
    key(10800, |g| cursor(g, gtk::MovementStep::VisualPositions, 1, true, false));
    key(11300, |g| cursor(g, gtk::MovementStep::VisualPositions, 1, true, false));
    key(11800, |g| cursor(g, gtk::MovementStep::DisplayLines, 1, false, true));
    key(12300, |g| g.emit_by_name::<()>("toggle-cursor-child", &[]));
    shot(12500, "8-keyboard.png");
    key(13000, |g| {
        let _ = g.activate_action("animated-layout.move-down", None);
    });
    shot(13600, "9-keyboard-reorder.png");
    // Ctrl+A, then remove a selected tile and undo: it comes back selected.
    key(14300, |g| g.emit_by_name::<()>("select-all", &[]));
    let removed: Rc<RefCell<Option<Rc<Tile>>>> = Rc::default();
    let (d, rm) = (demo.clone(), removed.clone());
    at(15000, Box::new(move || {
        let tile = d.tile_at_index(1).expect("tiles");
        d.remove_tile(&tile);
        rm.replace(Some(tile));
    }));
    shot(15150, "10-remove-selected.png");
    let (d, rm) = (demo.clone(), removed.clone());
    at(15900, Box::new(move || {
        if let Some(tile) = rm.take() {
            d.restore_tile(&tile, 1, true);
        }
    }));
    shot(16500, "11-undo-selected.png");
    // Right to left: the selection stays, the band selects what it covers.
    key(17000, |g| g.emit_by_name::<()>("unselect-all", &[]));
    let r = rtl.clone();
    at(17300, Box::new(move || r.set_active(true)));
    // From the right edge's padding: the first tiles are on the right.
    band(18400, 800, Box::new(|d| (d.layout_width() + 8.0, -8.0)), Box::new(|d| center(d, 4)), Mods::empty());
    shot(19000, "12-rtl-rubberband.png");
    shot(19700, "13-rtl-selected.png");
    let r = rtl.clone();
    at(20200, Box::new(move || r.set_active(false)));
    // Past the bottom of the view the band scrolls it.
    let d = demo.clone();
    at(21000, Box::new(move || (0..20).for_each(|_| d.add_random_tile())));
    let (d, g) = (demo.clone(), grid.clone());
    at(22300, Box::new(move || {
        let Some(adjustment) = g.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>().map(|s| s.vadjustment()) else { return };
        let (g, d) = (g.clone(), d.clone());
        // The padding is CSS: the content box starts 12 px into the view.
        g.script_rubberband_begin((-8.0, adjustment.value() - 8.0), Mods::empty());
        let step = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let n = step.get();
            step.set(n + 1);
            let x = -8.0 + (n.min(60) as f64 / 60.0) * (d.layout_width() * 0.6);
            // 40 px below the view, wherever the content has scrolled to.
            g.script_rubberband_to((x, adjustment.value() + adjustment.page_size() + 28.0));
            if n >= 190 {
                g.script_rubberband_end(true);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }));
    shot(24000, "14-autoscroll.png");
    shot(27800, "15-autoscroll-selected.png");
    let (r, w, app) = (recorder, window.clone(), app.clone());
    at(28400, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        app.quit();
    }));
}

/// `SMTH_LAYOUTS=<file.mp4>` (`tiles-prototype`): swap the one container through every
/// layout in the drop-down, the app's own ones too, then quit. `SMTH_CAPTURE=<dir>` also
/// saves PNGs: each swap mid-animation and settled. On a layout that follows the
/// selection (the Ring), select a few tiles in turn so it turns, once mid-turn.
fn run_layouts(
    app: &adw::Application,
    window: &adw::ApplicationWindow,
    demo: &Rc<Demo>,
    layout: &gtk::DropDown,
    path: std::path::PathBuf,
) {
    use crate::record::Recorder;
    let Host::Prototype(grid) = &demo.host else { return };
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let shot = |ms: u64, name: String| {
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = window.clone();
            at(ms, Box::new(move || capture(&w, &std::path::Path::new(&dir).join(&name))));
        }
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    at(0, Box::new(move || match Recorder::start(&w, &path) {
        Ok(rec) => *r.borrow_mut() = Some(rec),
        Err(err) => eprintln!("can't start ffmpeg: {err}"),
    }));
    let n = layout.model().map(|m| m.n_items()).unwrap_or(0);
    let mut t = 300;
    for i in (1..n).chain([0]) {
        let l = layout.clone();
        at(t, Box::new(move || l.set_selected(i)));
        shot(t + 150, format!("{i}-swap.png"));
        shot(t + 1200, format!("{i}-settled.png"));
        let (g, d) = (grid.clone(), demo.clone());
        at(t + 1300, Box::new(move || {
            let lm = g.layout();
            println!(
                "{}: {}, roles {:?}/{:?}, features {:?}, {} placed",
                d.layouts[i as usize].0,
                lm.type_().name(),
                lm.accessible_role(),
                lm.child_accessible_role(),
                lm.features(),
                g.final_rects().len()
            );
        }));
        t += 1500;
        if d_is_ring(demo, i as usize) {
            for (k, child) in [3usize, 7, 1].into_iter().enumerate() {
                let g = grid.clone();
                at(t, Box::new(move || {
                    if let Some(c) = g.child_at_index(child) {
                        g.select_child(&c);
                    }
                }));
                if k == 1 {
                    shot(t + 200, format!("{i}-turning.png"));
                }
                shot(t + 1200, format!("{i}-front-{child}.png"));
                t += 1500;
            }
            let g = grid.clone();
            at(t, Box::new(move || g.unselect_all()));
        }
    }
    let (r, w, app) = (recorder, window.clone(), app.clone());
    at(t + 300, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        app.quit();
    }));
}

/// Whether drop-down entry `i` is a layout that follows the selection (the demo's Ring).
fn d_is_ring(demo: &Demo, i: usize) -> bool {
    demo.layouts.get(i).is_some_and(|(_, l)| l.find_property("turn").is_some())
}

/// `SMTH_FLOWBOX=<file.mp4>` (`tiles-prototype`): record what came from `GtkFlowBox`, then
/// quit. `SMTH_CAPTURE=<dir>` also saves PNGs. Filtering by text (tiles fade out, the rest
/// close the gap; cleared mid-fade they turn around), sorting by number and by size and
/// back to the demo's order, homogeneous Masonry, spacing, children per line (columns
/// that fit), and dragging a tile with the container's own drag to reorder, past the
/// bottom of the view so it scrolls, then Escape puts it back.
fn run_flowbox(
    app: &adw::Application,
    window: &adw::ApplicationWindow,
    demo: &Rc<Demo>,
    columns: &gtk::SpinButton,
    layout: &gtk::DropDown,
    path: std::path::PathBuf,
) {
    use crate::record::Recorder;
    let Host::Prototype(grid) = &demo.host else { return };
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(800 + ms), f);
    };
    let shot = |ms: u64, name: &'static str| {
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = window.clone();
            at(ms, Box::new(move || capture(&w, &std::path::Path::new(&dir).join(name))));
        }
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    let (r, w) = (recorder.clone(), window.clone());
    at(0, Box::new(move || match Recorder::start(&w, &path) {
        Ok(rec) => *r.borrow_mut() = Some(rec),
        Err(err) => eprintln!("can't start ffmpeg: {err}"),
    }));
    let search = |ms: u64, text: &'static str| {
        let d = demo.clone();
        at(ms, Box::new(move || {
            if let Some(entry) = d.search.borrow().as_ref() {
                if let Some(bar) = entry.ancestor(gtk::SearchBar::static_type()).and_downcast::<gtk::SearchBar>() {
                    bar.set_search_mode(true);
                }
                entry.set_text(text);
                // Don't wait for the search delay.
                entry.emit_by_name::<()>("search-changed", &[]);
            }
        }));
    };
    let shown = |g: &AnimatedContainer| g.layout_children_items().iter().filter(|i| !i.is_filtered_out()).count();
    // Filter: tiles mentioning "wrap" stay.
    search(300, "wrap");
    shot(450, "1-filter-fading.png");
    shot(1400, "2-filtered.png");
    let g = grid.clone();
    at(1500, Box::new(move || println!("filter \"wrap\": {} of {} tiles shown", shown(&g), g.layout_children().len())));
    search(2000, "");
    shot(2150, "3-filter-cleared-growing.png");
    // Filtered and cleared again mid-fade: they turn around.
    search(3000, "short");
    search(3150, "");
    shot(3250, "4-filter-turned-around.png");
    // Sort with the container's sort function: by number, by size, back to own order.
    let d = demo.clone();
    at(4000, Box::new(move || d.shuffle()));
    let pick = |ms: u64, n: u32| {
        let d = demo.clone();
        at(ms, Box::new(move || {
            if let Some(dd) = d.sort_choice.borrow().as_ref() {
                dd.set_selected(n);
            }
        }));
    };
    pick(5200, 1);
    shot(5350, "5-sort-number-moving.png");
    shot(6200, "6-sorted-by-number.png");
    pick(6800, 2);
    shot(7700, "7-sorted-by-size.png");
    pick(8400, 0);
    shot(9300, "8-own-order.png");
    // Homogeneous Masonry: every tile as tall as the tallest.
    let l = layout.clone();
    let index = TileLayoutKind::ALL.iter().position(|k| *k == TileLayoutKind::Masonry).expect("masonry") as u32;
    at(9800, Box::new(move || l.set_selected(index)));
    shot(10800, "9-masonry.png");
    let master = demo.master_layout().expect("prototype layouts");
    let g = master.clone();
    at(11100, Box::new(move || g.set_homogeneous(true)));
    shot(12000, "10-masonry-homogeneous.png");
    let g = master.clone();
    at(12400, Box::new(move || g.set_homogeneous(false)));
    let l = layout.clone();
    at(13200, Box::new(move || l.set_selected(0)));
    // Spacing, animated.
    let g = master.clone();
    at(14200, Box::new(move || {
        g.set_row_spacing(36);
        g.set_column_spacing(36);
    }));
    shot(14330, "11-spacing-moving.png");
    shot(15200, "12-spacing-36.png");
    let g = master.clone();
    at(15600, Box::new(move || {
        g.set_row_spacing(12);
        g.set_column_spacing(12);
    }));
    // Children per line: as many as fit, between 2 and 6.
    let g = master.clone();
    at(16600, Box::new(move || {
        g.set_min_children_per_line(2);
        g.set_max_children_per_line(6);
        println!("children per line 2..6: columns {} (columns in use {})", g.columns(), g.columns_in_use());
    }));
    shot(17600, "13-children-per-line.png");
    let c = columns.clone();
    at(18200, Box::new(move || c.set_value(4.0)));
    // Drag the first tile down past the bottom of the view: the view scrolls, the others
    // make room. Then Escape: it goes back to the start.
    let (d, g) = (demo.clone(), grid.clone());
    at(19400, Box::new(move || {
        let tile = d.tile_at_index(0).expect("tiles");
        let (x, y) = d.tile_position(&tile);
        let start = (x + 40.0, y + 30.0);
        g.script_drag_begin(start);
        let Some(adjustment) = g.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>().map(|s| s.vadjustment()) else { return };
        let (g, n) = (g.clone(), Rc::new(Cell::new(0u32)));
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let k = n.get();
            n.set(k + 1);
            // Down to 30 px below the view, wherever it has scrolled to; held there.
            let f = (k as f64 / 60.0).min(1.0);
            let bottom = adjustment.value() + adjustment.page_size() + 18.0;
            g.script_drag_to((start.0 + 200.0 * f, start.1 + (bottom - start.1) * f));
            if k == 150 {
                println!("drag: scrolled to {:.0}, dragging {:?}", adjustment.value(), g.dragged_child().is_some());
                g.script_drag_end(false);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }));
    shot(20600, "14-drag-autoscroll.png");
    shot(22400, "15-drag-escaped.png");
    let (r, w, app) = (recorder, window.clone(), app.clone());
    at(23400, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        app.quit();
    }));
}

/// Render the window into a PNG once it has painted its next frame (a widget with a
/// pending allocation draws nothing into a `GtkWidgetPaintable`).
pub fn capture(window: &impl IsA<gtk::Window>, path: &std::path::Path) {
    let window = window.clone().upcast::<gtk::Window>();
    let Some(clock) = window.frame_clock() else { return };
    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let (h, w, path) = (handler.clone(), window.clone(), path.to_owned());
    let id = clock.connect_after_paint(move |clock| {
        capture_now(&w, &path);
        if let Some(id) = h.take() {
            clock.disconnect(id);
        }
    });
    handler.replace(Some(id));
    window.queue_draw();
}

fn capture_now(window: &gtk::Window, path: &std::path::Path) {
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let (w, h) = (window.width() as f64, window.height() as f64);
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, w, h);
    let (Some(node), Some(renderer)) = (snapshot.to_node(), window.renderer()) else {
        eprintln!("capture failed: nothing drawn for {}", path.display());
        return;
    };
    if let Err(err) = renderer.render_texture(&node, None).save_to_png(path) {
        eprintln!("capture failed: {err}");
    }
}

/// What one frame of a watched step showed.
enum Frame {
    Going,
    Done,
    Wrong(String),
}

/// Check every frame painted from now on with `frame` (given the frame's number, from 1)
/// until it says `Done` (reported as ok) or `Wrong` (reported as failed, with why).
fn every_frame(window: &adw::ApplicationWindow, tour: &crate::tour::Tour, what: &str, frame: impl FnMut(u32) -> Frame + 'static) {
    let Some(clock) = window.frame_clock() else {
        tour.report(what, false);
        return;
    };
    let id: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let (i, w, t, what) = (id.clone(), window.clone(), tour.clone(), what.to_string());
    let (n, frame) = (Cell::new(0u32), RefCell::new(frame));
    *id.borrow_mut() = Some(clock.connect_after_paint(move |clock| {
        n.set(n.get() + 1);
        let result = if n.get() > 900 { Frame::Wrong("it never ended".into()) } else { (frame.borrow_mut())(n.get()) };
        let end = |ok: bool, why: String| {
            if let Some(id) = i.borrow_mut().take() {
                clock.disconnect(id);
            }
            t.report(&if ok { format!("{what} ({} frames)", n.get()) } else { format!("{what}: {why}") }, ok);
        };
        match result {
            Frame::Going => w.queue_draw(),
            Frame::Done => end(true, String::new()),
            Frame::Wrong(why) => end(false, why),
        }
    }));
    window.queue_draw();
}

/// The pictures of hidden tiles, watched frame by frame: each tile that was in view leaves
/// exactly one picture that is drawn from the first frame on and fades all the way out,
/// none is drawn live meanwhile, and tiles out of sight leave none. `from` is where each
/// was drawn in the last frame before it hid: a tile at rest leaves its picture there; a
/// moving one (`before`: where they were drawn a frame earlier) leaves it further along its
/// way, between there and where it was heading.
struct HideWatch {
    grid: AnimatedContainer,
    tiles: Vec<(gtk::Widget, bool, Option<Rect>)>,
    last: Vec<f64>,
    ended: Vec<bool>,
    /// Whether each tile was moving, and where it was heading.
    moving: Vec<bool>,
    target: Vec<Option<Rect>>,
    /// Pictures of each tile already fading before it hid (at reduced motion a tile that
    /// changed place leaves one where it was while it fades in at its new place): not
    /// the hide's.
    earlier: Vec<Vec<Rect>>,
    falling: Vec<bool>,
}

impl HideWatch {
    /// The places of `widgets` as drawn now, and the animation time: for `before`.
    fn places(grid: &AnimatedContainer, widgets: &[gtk::Widget]) -> (f64, Vec<Option<Rect>>) {
        (grid.animation_time(), widgets.iter().map(|w| grid.drawn_placement(w).map(|p| p.rect)).collect())
    }

    fn new(grid: &AnimatedContainer, widgets: Vec<gtk::Widget>, before: Option<(f64, Vec<Option<Rect>>)>) -> Self {
        let seen = grid.visible_area();
        let tiles: Vec<(gtk::Widget, bool, Option<Rect>)> = widgets
            .into_iter()
            .map(|w| {
                let drawn = grid.drawn_placement(&w).map(|p| p.rect);
                let in_view = drawn.is_some_and(|r| r.intersects(&seen));
                (w, in_view, drawn)
            })
            .collect();
        let n = tiles.len();
        let moving = match before {
            Some((_, rects)) => tiles.iter().zip(rects).map(|((_, _, from), r)| from.zip(r).is_some_and(|(a, b)| a != b)).collect(),
            None => vec![false; n],
        };
        let (children, finals) = (grid.layout_children(), grid.final_rects());
        let target = tiles.iter().map(|(w, _, _)| children.iter().position(|c| c == w).and_then(|k| finals.get(k).copied().flatten())).collect();
        let earlier = tiles.iter().map(|(w, _, _)| grid.fading_of(w).into_iter().map(|(r, _)| r).collect()).collect();
        HideWatch { grid: grid.clone(), tiles, last: vec![1.0; n], ended: vec![false; n], moving, target, earlier, falling: vec![false; n] }
    }

    fn frame(&mut self, n: u32) -> Frame {
        for (k, (w, in_view, from)) in self.tiles.iter().enumerate() {
            let pictures: Vec<(Rect, f64)> = self.grid.fading_of(w).into_iter().filter(|(r, _)| !self.earlier[k].contains(r)).collect();
            if self.grid.item_for(w).is_some_and(|i| i.is_mapped()) {
                return Frame::Wrong(format!("frame {n}: a hidden tile is drawn live"));
            }
            if pictures.len() > 1 {
                return Frame::Wrong(format!("frame {n}: {} pictures of one tile", pictures.len()));
            }
            if !in_view {
                if !pictures.is_empty() {
                    return Frame::Wrong(format!("frame {n}: a picture of a tile out of sight"));
                }
                continue;
            }
            match (pictures.first(), self.ended[k]) {
                (Some(_), true) => return Frame::Wrong(format!("frame {n}: a picture came back")),
                (Some(&(r, shown)), false) => {
                    if n == 1
                        && let Some(f) = from
                    {
                        let d = |a: &Rect, b: &Rect| (a.x - b.x).hypot(a.y - b.y);
                        let ok = match (self.moving[k], self.target[k]) {
                            // On the way from where it was drawn to where it was going
                            // (the way round through the picture no longer than the
                            // straight one, give or take a few pixels).
                            (true, Some(t)) => d(f, &r) + d(&r, &t) <= d(f, &t) * 1.05 + 4.0,
                            _ => d(f, &r) <= 1.0,
                        };
                        if !ok {
                            return Frame::Wrong(format!("its picture starts at {r:?}, the tile was drawn at {f:?} heading for {:?}", self.target[k]));
                        }
                    }
                    // (A tile still fading in when it hid carries that speed for a moment,
                    // like a removed one: only once it fades may it not come back.)
                    if self.falling[k] && shown > self.last[k] + 1e-6 {
                        return Frame::Wrong(format!("frame {n}: a picture got more visible ({} → {shown})", self.last[k]));
                    }
                    self.falling[k] |= n > 1 && shown < self.last[k];
                    self.last[k] = shown;
                }
                (None, false) if n == 1 => return Frame::Wrong("a tile in view left no picture in the first frame".into()),
                (None, false) if self.last[k] > 0.05 => return Frame::Wrong(format!("frame {n}: a picture cut short at {:.2}", self.last[k])),
                (None, false) => self.ended[k] = true,
                (None, true) => {}
            }
        }
        let all_gone = self.tiles.iter().zip(&self.ended).all(|((_, in_view, _), ended)| !in_view || *ended);
        if all_gone && !self.grid.is_animating() {
            if !self.tiles.iter().any(|t| t.1) {
                return Frame::Wrong("no hidden tile was in view".into());
            }
            Frame::Done
        } else {
            Frame::Going
        }
    }
}

/// `SMTH_HIDE_TOUR=<file.mp4>` (`tiles-prototype`): hidden tiles fade out as pictures
/// (`AnimatedContainer:animate-hiding`). Hides every third tile, shows them again (they
/// grow in), hides them and shows them again mid-fade (they turn around), hides them while
/// the tiles move, and hides one tile and removes it at once; every painted frame checked
/// (one picture per tile in view, drawn from the first frame where the tile was, fading
/// all the way out, never two, never the tile live meanwhile). `-` for no video. Ends with
/// `checks: N ok, M failed`, exit status 1 if one failed.
fn run_hide_tour(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, hide: gtk::CheckButton, path: std::path::PathBuf) {
    use crate::record::Recorder;
    use crate::tour::Tour;
    let Host::Prototype(grid) = &demo.host else { return };
    let tour = Tour::new(800);
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path.as_os_str() != "-" {
        let (r, w) = (recorder.clone(), window.clone());
        tour.at(0, move || match Recorder::start(&w, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    let to_hide = |d: &Demo| -> Vec<gtk::Widget> { d.tiles.borrow().iter().skip(2).step_by(3).map(|t| t.widget().clone()).collect() };
    let settled = |g: &AnimatedContainer| {
        let g = g.clone();
        move || !g.is_animating() && g.n_fading() == 0
    };
    tour.check(300, "settled at the start", settled(grid));

    // Every third tile hides: a picture of each tile in view fades out where it was.
    let (g, d, h, w, t) = (grid.clone(), demo.clone(), hide.clone(), window.clone(), tour.clone());
    tour.at(400, move || {
        let mut watch = HideWatch::new(&g, to_hide(&d), None);
        h.set_active(true);
        every_frame(&w, &t, "hidden tiles fade out as pictures where they were", move |n| watch.frame(n));
    });
    tour.check(500, "the hide settles", settled(grid));

    // Shown again: they grow in, drawn live, no picture.
    let (g, d, h, w, t) = (grid.clone(), demo.clone(), hide.clone(), window.clone(), tour.clone());
    tour.at(600, move || {
        let shown = to_hide(&d);
        h.set_active(false);
        every_frame(&w, &t, "shown again: drawn live, no picture", move |n| {
            for tile in &shown {
                if !g.fading_of(tile).is_empty() {
                    return Frame::Wrong(format!("frame {n}: a picture of a shown tile"));
                }
                if !g.item_for(tile).is_some_and(|i| i.is_mapped()) {
                    return Frame::Wrong(format!("frame {n}: a shown tile isn't drawn"));
                }
            }
            if g.is_animating() { Frame::Going } else { Frame::Done }
        });
    });
    tour.check(700, "the show settles", settled(grid));

    // Hidden, and shown again while the pictures fade: they turn around from there.
    let (g, d, h, w, t) = (grid.clone(), demo.clone(), hide.clone(), window.clone(), tour.clone());
    tour.at(800, move || {
        let tiles = to_hide(&d);
        let seen = g.visible_area();
        let watched = tiles.iter().find(|t| g.drawn_placement(*t).is_some_and(|p| p.rect.intersects(&seen))).cloned();
        let Some(watched) = watched else {
            t.report("a tile to hide in view", false);
            return;
        };
        h.set_active(true);
        let (mut back, mut before) = (false, 1.0);
        let h = h.clone();
        every_frame(&w, &t, "shown again mid-fade: it turns around from its picture", move |n| {
            let pictures = g.fading_of(&watched);
            let live = g.item_for(&watched).is_some_and(|i| i.is_mapped());
            if !back {
                match pictures.first() {
                    None => return Frame::Wrong(format!("frame {n}: no picture while hidden")),
                    Some(_) if live => return Frame::Wrong(format!("frame {n}: drawn twice")),
                    Some(&(_, shown)) if shown < 0.6 => {
                        before = shown;
                        back = true;
                        h.set_active(false);
                    }
                    Some(_) => {}
                }
                return Frame::Going;
            }
            if !pictures.is_empty() {
                return Frame::Wrong(format!("frame {n}: the picture is still there after the show"));
            }
            let Some(now) = g.shown_fraction(&watched) else { return Frame::Wrong("not placed".into()) };
            if before >= 0.0 {
                if (now - before).abs() > 0.25 {
                    return Frame::Wrong(format!("it jumped from {before:.2} to {now:.2}"));
                }
                before = -1.0;
            }
            if g.is_animating() { Frame::Going } else { Frame::Done }
        });
    });
    tour.check(900, "the turn settles", settled(grid));

    // Hidden while the tiles move: each picture starts where its tile was drawn.
    let (g, d, h, w, t) = (grid.clone(), demo.clone(), hide.clone(), window.clone(), tour.clone());
    tour.at(1000, move || {
        d.shuffle();
        let (mut k, mut watch, mut before) = (0, None::<HideWatch>, None);
        let (d, h, g) = (d.clone(), h.clone(), g.clone());
        every_frame(&w, &t, "hidden mid-flight: the pictures start where the tiles were drawn and fade out", move |n| {
            k += 1;
            match &mut watch {
                None if k < 4 => {
                    before = Some(HideWatch::places(&g, &to_hide(&d)));
                    Frame::Going
                }
                None => {
                    watch = Some(HideWatch::new(&g, to_hide(&d), before.take()));
                    h.set_active(true);
                    Frame::Going
                }
                Some(watch) => watch.frame(n - 4),
            }
        });
    });
    tour.check(1100, "the mid-flight hide settles", settled(grid));
    let h = hide.clone();
    tour.at(1200, move || h.set_active(false));
    tour.check(1300, "shown again", settled(grid));

    // Hidden and removed in one turn: its picture fades out all the same.
    let (g, d, w, t) = (grid.clone(), demo.clone(), window.clone(), tour.clone());
    tour.at(1400, move || {
        let Some(tile) = d.tile_at_index(0) else { return };
        let mut watch = HideWatch::new(&g, vec![tile.widget().clone()], None);
        tile.root.set_visible(false);
        d.remove_tile(&tile);
        every_frame(&w, &t, "hidden and removed: its picture fades out", move |n| watch.frame(n));
    });
    tour.check(1500, "the removal settles", settled(grid));

    let (r, w, app, t) = (recorder, window.clone(), app.clone(), tour.clone());
    tour.at(1700, move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        t.summary();
        TOUR_FAILED.set(t.results().1 > 0);
        app.quit();
    });
    tour.start();
}

/// The container's `content-fade` modes as the ⋮ menu offers them.
const CONTENT_FADES: [(ContentFade, &str); 5] = [
    (ContentFade::None, "Content: jump"),
    (ContentFade::In, "Content: fade in"),
    (ContentFade::Out, "Content: fade out"),
    (ContentFade::Cross, "Content: crossfade"),
    (ContentFade::Through, "Content: fade through"),
];

/// A mode's name in `SMTH_CONTENT_FADE`.
fn content_fade_name(mode: ContentFade) -> &'static str {
    match mode {
        ContentFade::In => "in",
        ContentFade::Out => "out",
        ContentFade::Cross => "cross",
        ContentFade::Through => "through",
        _ => "none",
    }
}

/// Whether a tile's content must crossfade in a step of `SMTH_FADE_TOUR`, must not, or
/// may (if it does, it is checked all the same).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Expect {
    Must,
    MustNot,
    May,
}

/// One tile's content crossfade, watched frame by frame: in every frame both looks are
/// drawn with the opacities its mode gives (`Cross` summing to one, `In` the old look
/// whole, `Out` the new one whole, `Through` one of them at nothing), each crossfade
/// begins on the old look as it was drawn (also one that begins in the middle of
/// another, from the mix), goes one way without a jump (no more than 0.6 of the way in a
/// frame's time: a 300 ms timed curve's steepest frames go 0.4 of it), ends on the new look
/// whole and then on the live tile (no crossfade, no picture) when it settles. `hook` runs
/// after each frame's check (to change the content mid-way).
struct FadeWatch {
    grid: AnimatedContainer,
    widget: gtk::Widget,
    mode: ContentFade,
    expect: Expect,
    /// How many crossfades must begin (with `Must`), and how many had begun before.
    fades: u32,
    begun: u32,
    last_begun: u32,
    last: Option<(f64, f64)>,
    last_time: f64,
    drawn: u32,
    #[allow(clippy::type_complexity)]
    hook: Box<dyn FnMut(&AnimatedContainer, u32, Option<(f64, f64)>) -> Option<String>>,
}

impl FadeWatch {
    fn new(grid: &AnimatedContainer, widget: &gtk::Widget, expect: Expect, fades: u32) -> Self {
        let begun = grid.content_fades_begun(widget);
        FadeWatch {
            grid: grid.clone(),
            widget: widget.clone(),
            mode: grid.content_fade(),
            expect,
            fades,
            begun,
            last_begun: begun,
            last: None,
            last_time: grid.animation_time(),
            drawn: 0,
            hook: Box::new(|_, _, _| None),
        }
    }

    fn with_hook(mut self, hook: impl FnMut(&AnimatedContainer, u32, Option<(f64, f64)>) -> Option<String> + 'static) -> Self {
        self.hook = Box::new(hook);
        self
    }

    fn frame(&mut self, n: u32) -> Frame {
        let g = &self.grid;
        let drawn = g.content_fade_drawn(&self.widget);
        let begun = g.content_fades_begun(&self.widget);
        let restarted = begun != self.last_begun;
        self.last_begun = begun;
        let time = g.animation_time();
        // How far one frame may go: 0.6, or more for a frame that took longer.
        let step = 0.6 * ((time - self.last_time) / (1.0 / 60.0)).max(1.0);
        self.last_time = time;
        if let Some((old, new)) = drawn {
            if self.expect == Expect::MustNot {
                return Frame::Wrong(format!("frame {n}: its content crossfades ({old:.2}, {new:.2})"));
            }
            // An explicit request without a mode of its own fades in.
            let mode = if self.mode == ContentFade::None { ContentFade::In } else { self.mode };
            let ok = match mode {
                ContentFade::Cross => (old + new - 1.0).abs() < 1e-9,
                ContentFade::In => old == 1.0,
                ContentFade::Out => new == 1.0,
                _ => old == 0.0 || new == 0.0,
            };
            if !ok {
                return Frame::Wrong(format!("frame {n}: {mode:?} drew the looks at {old:.3} and {new:.3}"));
            }
            match self.last.filter(|_| !restarted) {
                Some((o, w)) => {
                    if new < w - 1e-9 || old > o + 1e-9 {
                        return Frame::Wrong(format!("frame {n}: went back ({o:.2}, {w:.2}) → ({old:.2}, {new:.2})"));
                    }
                    // How far through the crossfade each frame is (`Through` changes one
                    // look in a part of the way).
                    let fraction = |old: f64, new: f64| match mode {
                        ContentFade::Out => 1.0 - old,
                        ContentFade::Through if new > 0.0 => 0.35 + 0.65 * new,
                        ContentFade::Through => 0.35 * (1.0 - old),
                        _ => new,
                    };
                    if fraction(old, new) - fraction(o, w) > step {
                        return Frame::Wrong(format!("frame {n}: jumped ({o:.2}, {w:.2}) → ({old:.2}, {new:.2})"));
                    }
                }
                None => {
                    if old < 0.85 || (mode != ContentFade::Out && new > 0.15) {
                        return Frame::Wrong(format!("frame {n}: a crossfade began at ({old:.2}, {new:.2}), not on the old look"));
                    }
                }
            }
            self.drawn += 1;
            self.last = Some((old, new));
        } else if let Some((old, new)) = self.last.take() {
            // Ended on the new look whole (`In`: above the old one), then the live tile.
            let mode = if self.mode == ContentFade::None { ContentFade::In } else { self.mode };
            if new < 0.95 || (old > 0.05 && mode != ContentFade::In) {
                return Frame::Wrong(format!("frame {n}: the crossfade ended at ({old:.2}, {new:.2})"));
            }
            if g.is_drawn_as_picture(&self.widget) || !g.item_for(&self.widget).is_some_and(|i| i.is_mapped()) {
                return Frame::Wrong(format!("frame {n}: the crossfade ended, but not on the live tile"));
            }
        }
        if let Some(why) = (self.hook)(g, n, drawn) {
            return Frame::Wrong(format!("frame {n}: {why}"));
        }
        if n > 1 && !g.is_animating() {
            if drawn.is_some() || g.is_drawn_as_picture(&self.widget) {
                return Frame::Wrong("settled, but not on the live tile".into());
            }
            if self.expect == Expect::Must {
                if self.drawn < 3 {
                    return Frame::Wrong(format!("crossfaded in {} frames only", self.drawn));
                }
                if begun - self.begun != self.fades {
                    return Frame::Wrong(format!("{} crossfades began, not {}", begun - self.begun, self.fades));
                }
            }
            return Frame::Done;
        }
        Frame::Going
    }
}

/// `SMTH_FADE_TOUR=<file.mp4>` (`tiles-prototype`): a tile's content crossfades as it
/// moves (`AnimatedContainer:content-fade`; a tile's content changes with its span: the
/// span it shows, more lines when taller). Resizes a tile in each size mode with each
/// fade mode (exact and crossfade, scale and fade in, clip and fade through, exact and
/// fade out), moves it as a picture and changes its content twice on the way (a new
/// picture, then live), resizes it and back mid-crossfade (from the mix), resizes it with
/// the option off (no crossfade), and changes its content at rest with
/// `crossfade_content`; every painted frame checked ([`FadeWatch`]). At reduced motion
/// resizes don't crossfade content (the tile crossfades from its old place) and
/// `crossfade_content` still does. `-` for no video. Ends with `checks: N ok, M failed`,
/// exit status 1 if one failed.
fn run_fade_tour(
    app: &adw::Application,
    window: &adw::ApplicationWindow,
    demo: &Rc<Demo>,
    size_mode: gtk::DropDown,
    content_fade: gtk::DropDown,
    path: std::path::PathBuf,
) {
    use crate::record::Recorder;
    use crate::tour::Tour;
    use gtk_smth::motion::MotionLevel;
    let Host::Prototype(grid) = &demo.host else { return };
    let tour = Tour::new(800);
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path.as_os_str() != "-" {
        let (r, w) = (recorder.clone(), window.clone());
        tour.at(0, move || match Recorder::start(&w, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    let reduced = gtk_smth::motion::level(grid) == MotionLevel::Reduced;
    let resizes = if reduced { Expect::MustNot } else { Expect::Must };
    let settled = |g: &AnimatedContainer| {
        let g = g.clone();
        move || !g.is_animating() && g.n_fading() == 0
    };
    // The tile watched: a single-cell one in view, not the first (it moves to the front).
    let watched = |d: &Demo, g: &AnimatedContainer| -> Option<Rc<Tile>> {
        let seen = g.visible_area();
        let tiles = d.tiles.borrow();
        tiles
            .iter()
            .skip(1)
            .find(|t| t.columns.get() == 1 && t.rows.get() == 1 && g.drawn_placement(t.widget()).is_some_and(|p| p.rect.intersects(&seen)))
            .cloned()
    };
    tour.check(300, "settled at the start", settled(grid));
    let tile: Rc<RefCell<Option<Rc<Tile>>>> = Rc::default();
    let (g, d, tl, t) = (grid.clone(), demo.clone(), tile.clone(), tour.clone());
    tour.at(350, move || {
        *tl.borrow_mut() = watched(&d, &g);
        t.report("a single-cell tile in view to watch", tl.borrow().is_some());
    });

    // A resize in each size mode, with each fade mode.
    let steps: [(u32, ContentFade, &str, bool); 4] = [
        (0, ContentFade::Cross, "exact size, crossfade", true),
        (3, ContentFade::In, "scale, fade in", false),
        (2, ContentFade::Through, "clip, fade through", true),
        (0, ContentFade::Out, "exact size, fade out", false),
    ];
    let mut at = 400;
    for (mode_index, fade, what, wide) in steps {
        let (g, d, tl, w, t, sm, cf) = (grid.clone(), demo.clone(), tile.clone(), window.clone(), tour.clone(), size_mode.clone(), content_fade.clone());
        tour.at(at, move || {
            let Some(tile) = tl.borrow().clone() else { return };
            sm.set_selected(mode_index);
            cf.set_selected(CONTENT_FADES.iter().position(|(m, _)| *m == fade).unwrap_or(0) as u32);
            let mut watch = FadeWatch::new(&g, tile.widget(), resizes, 1);
            if wide { d.toggle_width(&tile) } else { d.toggle_height(&tile) }
            let does = if resizes == Expect::Must { "crossfades" } else { "doesn't crossfade at reduced motion" };
            every_frame(&w, &t, &format!("resized ({what}): the content {does}"), move |n| watch.frame(n));
        });
        tour.check(at + 100, "the resize settles", settled(grid));
        at += 200;
    }

    // Moved as a picture, its content changes on the way: it crossfades to a new picture;
    // again in the middle of that: from the mix to the live tile.
    let (g, d, tl, w, t, sm, cf) = (grid.clone(), demo.clone(), tile.clone(), window.clone(), tour.clone(), size_mode.clone(), content_fade.clone());
    tour.at(at, move || {
        let Some(tile) = tl.borrow().clone() else { return };
        sm.set_selected(4);
        cf.set_selected(3);
        g.set_time_scale(0.4);
        let label = tile.size_label.clone();
        let widget = tile.widget().clone();
        let (mut changes, mut first) = (0, 0);
        let expect = if reduced { Expect::May } else { Expect::Must };
        let mut watch = FadeWatch::new(&g, &widget, expect, 2).with_hook(move |g, n, drawn| {
            let as_picture = g.is_drawn_as_picture(&widget);
            match changes {
                0 if n >= 3 && as_picture => {
                    first = g.content_fades_begun(&widget);
                    label.set_label("new");
                    changes = 1;
                }
                1 if g.content_fades_begun(&widget) > first => {
                    if !as_picture && n > 0 && drawn.is_some_and(|(_, new)| new > 0.05) {
                        return Some("the new content isn't a picture".into());
                    }
                    if drawn.is_some_and(|(_, new)| new > 0.3) {
                        label.set_label("newer");
                        changes = 2;
                    }
                }
                2 if g.content_fades_begun(&widget) > first + 1 && drawn.is_some_and(|(_, new)| new > 0.05) && as_picture => {
                    return Some("content that keeps changing is still a picture".into());
                }
                _ => {}
            }
            None
        });
        d.move_tile(tile.widget(), 0);
        let reset = g.clone();
        every_frame(&w, &t, "moved as a picture, new content twice: a new picture, then live", move |n| {
            let f = watch.frame(n);
            if !matches!(f, Frame::Going) {
                reset.set_time_scale(1.0);
            }
            f
        });
    });
    tour.check(at + 100, "the move settles", settled(grid));
    at += 200;

    // Resized, and back in the middle of the crossfade: from the mix as drawn.
    let (g, d, tl, w, t, sm) = (grid.clone(), demo.clone(), tile.clone(), window.clone(), tour.clone(), size_mode.clone());
    tour.at(at, move || {
        let Some(tile) = tl.borrow().clone() else { return };
        sm.set_selected(0);
        let back = tile.clone();
        let dd = d.clone();
        let mut turned = false;
        let mut watch = FadeWatch::new(&g, tile.widget(), resizes, 2).with_hook(move |_, _, drawn| {
            if !turned && drawn.is_some_and(|(_, new)| new > 0.4) {
                turned = true;
                dd.toggle_width(&back);
            }
            None
        });
        d.toggle_width(&tile);
        every_frame(&w, &t, "resized and back mid-crossfade: from the mix", move |n| watch.frame(n));
    });
    tour.check(at + 100, "the turn settles", settled(grid));
    at += 200;

    // Off: no crossfade.
    let (g, d, tl, w, t, cf) = (grid.clone(), demo.clone(), tile.clone(), window.clone(), tour.clone(), content_fade.clone());
    tour.at(at, move || {
        let Some(tile) = tl.borrow().clone() else { return };
        cf.set_selected(0);
        let mut watch = FadeWatch::new(&g, tile.widget(), Expect::MustNot, 0);
        d.toggle_height(&tile);
        every_frame(&w, &t, "resized with content-fade off: no crossfade", move |n| watch.frame(n));
    });
    tour.check(at + 100, "the resize settles", settled(grid));
    at += 200;

    // At rest, asked by the app (no mode set: it fades in).
    let (g, tl, w, t) = (grid.clone(), tile.clone(), window.clone(), tour.clone());
    tour.at(at, move || {
        let Some(tile) = tl.borrow().clone() else { return };
        let mut watch = FadeWatch::new(&g, tile.widget(), Expect::Must, 1);
        tile.size_label.set_label("at rest");
        g.crossfade_content(tile.widget());
        every_frame(&w, &t, "new content at rest, crossfade_content: it fades in", move |n| watch.frame(n));
    });
    tour.check(at + 100, "the crossfade settles", settled(grid));
    at += 200;

    let (r, w, app, t) = (recorder, window.clone(), app.clone(), tour.clone());
    tour.at(at, move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        t.summary();
        TOUR_FAILED.set(t.results().1 > 0);
        app.quit();
    });
    tour.start();
}

thread_local! {
    /// The change the benchmark made last, for `SMTH_FRAME_LOG` (taken by the next frame).
    static BENCH_OP: Rc<RefCell<String>> = Rc::default();
}

/// `SMTH_BENCH=<seconds>`: add 20 tiles, then every 120 ms shuffle, change the column
/// count or resize a random tile (so most changes land mid-animation), print the stats
/// and quit. `SMTH_CAPTURE=<dir>` also saves a few mid-animation frames as PNGs.
/// `SMTH_FRAME_LOG=1` prints the long frames and those right after each change, by
/// phase, with the change, the CPU's clock when it was made and how the scaled children
/// were drawn (`SMTH_FRAME_LOG=all`: every frame).
fn run_bench(
    app: &adw::Application,
    window: &adw::ApplicationWindow,
    demo: &Rc<Demo>,
    stats: &Rc<FrameStats>,
    columns: &gtk::SpinButton,
    layout: &gtk::DropDown,
    seconds: u64,
) {
    let step = Rc::new(Cell::new(0u32));
    let (d, s) = (demo.clone(), stats.clone());
    glib::timeout_add_local_once(Duration::from_millis(500), glib::clone!(#[weak] window, #[weak] columns, #[weak] layout, move || {
        (0..20).for_each(|_| d.add_random_tile());
        s.reset();
        if std::env::var_os("SMTH_FRAME_LOG").is_some()
            && let Host::Prototype(grid) = &d.host
        {
            // Each frame: the change made just before it (with the CPU's clock then), and
            // how the scaled children were drawn in it.
            let grid = grid.clone();
            let last = Cell::new(((0u64, 0u64, 0u64), (0u64, 0u64, 0u64)));
            let op = BENCH_OP.with(|o| o.clone());
            s.log_frames(move || {
                let now = (grid.scaled_cache_counts(), gtk_smth::__private::scaled_cache_gpu());
                let (a, b) = last.replace(now);
                Some(format!(
                    "{} scaled: kept {} rendered {} live {} · GPU renders {} textures {} waited {}",
                    op.replace(String::new()),
                    now.0.0 - a.0, now.0.1 - a.1, now.0.2 - a.2,
                    now.1.0 - b.0, now.1.1 - b.1, now.1.2 - b.2,
                ))
            });
        }
        glib::timeout_add_local(Duration::from_millis(120), move || {
            let n = step.get();
            step.set(n + 1);
            if std::env::var_os("SMTH_FRAME_LOG").is_some() {
                // (The clock of the CPU this runs on: the frame after a change costs about
                // three times as much at 0.9 GHz as at 2.8.)
                // SAFETY: no arguments; returns the CPU this thread runs on.
                let cpu = unsafe { libc::sched_getcpu() };
                let khz = std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{cpu}/cpufreq/scaling_cur_freq")).ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0);
                let what = ["shuffle", "width", "height", if (n / 4).is_multiple_of(2) { "columns" } else { "layout" }][(n % 4) as usize];
                BENCH_OP.with(|o| o.replace(format!("#{n} {what} at {} MHz", khz / 1000)));
            }
            match n % 4 {
                0 => d.shuffle(),
                1 => d.toggle_width(&d.random_tile().expect("tiles")),
                2 => d.toggle_height(&d.random_tile().expect("tiles")),
                // Alternate a column change and a layout change.
                _ if (n / 4).is_multiple_of(2) => columns.set_value(2.0 + ((n / 8) % 3) as f64),
                _ => layout.set_selected(((n / 8) % TileLayoutKind::ALL.len() as u32 + 1) % TileLayoutKind::ALL.len() as u32),
            }
            if let Some(dir) = std::env::var_os("SMTH_CAPTURE").filter(|_| n < 4) {
                let path = std::path::Path::new(&dir).join(format!("frame-{n}.png"));
                glib::timeout_add_local_once(Duration::from_millis(60), glib::clone!(#[weak] window, move || capture(&window, &path)));
            }
            glib::ControlFlow::Continue
        });
    }));
    let (d, s) = (demo.clone(), stats.clone());
    glib::timeout_add_local_once(Duration::from_millis(500 + seconds * 1000), glib::clone!(#[weak] app, #[weak] window, move || {
        let snapshot = match &d.host {
            Host::Prototype(grid) => {
                let (hits, renders) = grid.raster_cache_counts();
                let (kept, rendered, live) = grid.scaled_cache_counts();
                let (ahead, ahead_us, put_off) = gtk_smth::__private::scaled_cache_ahead();
                let (in_frame, in_frame_us) = gtk_smth::__private::scaled_cache_cairo_in_frame();
                let (gpu_renders, gpu_textures, gpu_off) = gtk_smth::__private::scaled_cache_gpu();
                let (shadows, shadowed) = gtk_smth::__private::scaled_shadows();
                format!(
                    " · snapshot {:.2} ms/frame · cached moving children drawn {hits}, rendered {renders} · scaled children from a texture {kept}, rendered {rendered}, live {live} (shadows from images {shadowed}, {shadows} rendered) · between frames (Cairo): {ahead} rendered in {:.1} ms, put off {put_off} times, inside a frame after waiting {in_frame} in {:.1} ms · GPU: {gpu_textures} textures in {gpu_renders} renders, {gpu_off} times drawn another way waiting for one",
                    grid.avg_snapshot_ms(),
                    ahead_us as f64 / 1000.0,
                    in_frame_us as f64 / 1000.0
                )
            }
            Host::Libadwaita(_) => String::new(),
        };
        let st = s.get();
        println!("tiles={} {}{snapshot}", d.tiles.borrow().len(), st.summary());
        println!("{}", st.phases_summary());
        println!("{}", st.presented_summary());
        println!("{}", s.tail_summary());
        // `SMTH_FRAME_LOG`: the frames longer than a refresh and those right after a
        // change (`all`: every frame), split by phase (CPU ms; render is paint less
        // snapshot).
        let log = s.take_log();
        let all = std::env::var("SMTH_FRAME_LOG").is_ok_and(|v| v == "all");
        for (i, f) in log.iter().enumerate() {
            if all || f.wall_us > 16_667 || f.label.starts_with('#') {
                let since = if i == 0 { 0.0 } else { (f.frame_time - log[i - 1].frame_time) as f64 / 1000.0 };
                println!(
                    "frame {i:4} +{since:5.1} ms · wall {:6.2} · update {:5.2} layout {:5.2} snapshot {:5.2} render {:6.2} · {}",
                    f.wall_us as f64 / 1000.0, f.update_us as f64 / 1000.0, f.layout_us as f64 / 1000.0,
                    f.snapshot_us as f64 / 1000.0, f.paint_us.saturating_sub(f.snapshot_us) as f64 / 1000.0, f.label
                );
            }
        }
        if std::env::var_os("SMTH_RENDER_PROFILE").is_some() {
            let snapshot = gtk::Snapshot::new();
            gtk::WidgetPaintable::new(Some(&window)).snapshot(&snapshot, window.width() as f64, window.height() as f64);
            let window_node = snapshot.to_node();
            println!("{}", crate::render_profile::report(&s.take_samples(), window_node.as_ref()));
        }
        app.quit();
    }));
}
