//! The tile arrangements. Each one turns the children (in order) and the available width
//! into one rectangle per child plus the total height. `AnimatedContainer` uses them through
//! the tile layout objects (`tile_layouts.rs`: `GridLayout`, `ListLayout`,
//! `MasonryLayout`, `FeaturedLayout`), and the libadwaita demo calls them directly, so
//! both put tiles in exactly the same places and only differ in how they animate there.
//! Lines sized on their own, exactly like `GtkFlowBox`, are `FlowLayout` (`flow.rs`).
//!
//! What `GtkFlowBox` has, ported from GTK 4.22's `gtkflowbox.c` (`size_allocate`,
//! `measure`, `fit_aligned_item_requests`):
//!
//! - **Children per line.** A fixed column count (`Columns::Fixed`), or as many columns as
//!   fit at the children's natural width, between a minimum and a maximum
//!   (`Columns::Fit`, `min-children-per-line` / `max-children-per-line`). The minimum
//!   width asks for the minimum count at the minimum widths, the natural width for the
//!   maximum count at the natural widths.
//! - **Homogeneous.** Grid is homogeneous whatever the property says: every cell the same
//!   size, every row as tall as the tallest needs (what the Grid always did). A tall child
//!   makes every row taller rather than only its own, like `GtkGrid` with
//!   `row-homogeneous`, so the grid stays a grid (and a tile that spans two rows is
//!   always two cells tall). `GtkFlowBox` off (its default) sizes each line on its own;
//!   doing that here would change how every existing Grid looks, so the property applies
//!   to the layouts where children have their own sizes (below), and `FlowLayout` is the
//!   layout for lines sized on their own.
//! - **Columns are equal cells** either way, sharing the width evenly (like `GtkFlowBox`
//!   with `halign: fill` when homogeneous), because children span cells: a 2-wide tile is
//!   two cells and the spacing between them. `GtkFlowBox` without `homogeneous` makes each
//!   column as wide as its widest child (it has no spans); with spans that makes a column
//!   holding only 2-wide children half as wide as one holding 1-wide ones, so a 2-wide tile
//!   is narrower than two 1-wide ones (`GtkGrid` without `column-homogeneous` does that
//!   too). The column count that fits uses the widest child per cell, like a homogeneous
//!   `GtkFlowBox`.
//! - **Spacing.** `row_spacing` between rows, `column_spacing` between columns.
//!
//! What that means for the other layouts:
//!
//! - List: one column; homogeneous makes every row as tall as the tallest.
//! - Masonry: columns are always of equal width (that is the layout); homogeneous gives
//!   every child the same height (the tallest natural height, per row of span), which
//!   turns it into a packed grid.
//! - Featured: the featured children span the width on top; homogeneous makes them all as
//!   tall as the tallest, and the grid below follows the Grid rules.

use gtk::glib;

use crate::animated_container::Rect;

/// The default spacing between children, both ways.
pub const SPACING: f64 = 12.0;
/// The padding around the children: `AnimatedContainer`'s default CSS padding, and what the
/// libadwaita demo passes in `Config::padding`.
pub const PADDING: f64 = 12.0;
/// The shortest row in Grid and Featured (and what List and Masonry derive their sizes
/// from).
pub const ROW_HEIGHT: f64 = 150.0;
/// `GtkFlowBox`'s default `max-children-per-line`.
pub const DEFAULT_MAX_CHILDREN_PER_LINE: u32 = 7;

/// The arrangements of the [`TileLayout`](crate::TileLayout) family, one per class
/// ([`TileLayoutKind::create`] makes one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, glib::Enum)]
#[enum_type(name = "SmthTileLayoutKind")]
pub enum TileLayoutKind {
    /// Cells in columns and rows; tiles span 1–2 columns and rows (first-fit packing).
    #[default]
    Grid,
    /// One tile per row, full width; taller tiles get taller rows.
    List,
    /// Columns of equal width; each tile is as tall as its content, placed in the
    /// shortest column (2-wide tiles in the lowest pair of columns).
    Masonry,
    /// Starred tiles (or the first tile) full width and large on top, the rest in a grid.
    Featured,
}

impl TileLayoutKind {
    /// Every kind, in the order above.
    pub const ALL: [TileLayoutKind; 4] = [TileLayoutKind::Grid, TileLayoutKind::List, TileLayoutKind::Masonry, TileLayoutKind::Featured];

    /// The kind's name in English, for menus ("Grid", "List", ...).
    pub fn label(self) -> &'static str {
        match self {
            TileLayoutKind::Grid => "Grid",
            TileLayoutKind::List => "List",
            TileLayoutKind::Masonry => "Masonry",
            TileLayoutKind::Featured => "Featured",
        }
    }
}

/// What a layout needs to know about a child: how many cells it spans and whether it is
/// featured. Kept on its `AnimatedContainerItem` (`column-span`, `row-span`, `featured`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChildLayout {
    /// Columns (cells across) it spans, 1 or more.
    pub columns: u32,
    /// Rows (cells down) it spans, 1 or more.
    pub rows: u32,
    /// Shown large in the Featured layout.
    pub featured: bool,
}

impl Default for ChildLayout {
    fn default() -> Self {
        Self { columns: 1, rows: 1, featured: false }
    }
}

/// How many columns (Grid, Masonry, and the grid part of Featured; List has one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Columns {
    /// Exactly this many.
    Fixed(u32),
    /// As many as fit at the children's natural width, at least `min` (0 counts as 1) and
    /// at most `max`, like `GtkFlowBox`'s children per line.
    Fit { min: u32, max: u32 },
}

impl Columns {
    /// The column counts the minimum and the natural width ask for (`GtkFlowBox`'s
    /// `min_items` and `nat_items`).
    fn range(self) -> (u32, u32) {
        match self {
            Columns::Fixed(n) => (n.max(1), n.max(1)),
            Columns::Fit { min, max } => {
                let lo = min.max(1);
                (lo, max.max(lo))
            }
        }
    }
}

/// Everything about a layout except the children.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    /// The arrangement.
    pub kind: TileLayoutKind,
    /// How many columns.
    pub columns: Columns,
    /// Every child the same size.
    pub homogeneous: bool,
    /// Between rows.
    pub row_spacing: f64,
    /// Between columns.
    pub column_spacing: f64,
    /// Around the children. `AnimatedContainer` passes 0: its padding is CSS.
    pub padding: f64,
}

impl Config {
    /// `columns` fixed columns, not homogeneous, the default spacing and padding.
    pub fn new(kind: TileLayoutKind, columns: u32) -> Self {
        Self {
            kind,
            columns: Columns::Fixed(columns),
            homogeneous: false,
            row_spacing: SPACING,
            column_spacing: SPACING,
            padding: PADDING,
        }
    }
}

/// Where a tile sits on a grid, in cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    pub column: u32,
    pub row: u32,
    pub columns: u32,
    pub rows: u32,
}

/// Minimum and natural size of a child in one orientation.
pub type SizeRange = (f64, f64);

/// Whole pixels, forgiving float error just below a whole number.
fn floor_px(v: f64) -> f64 {
    (v + 1e-6).floor()
}

/// Width of each of `columns` equal cells in `width`.
fn cell_width(cfg: &Config, columns: u32, width: f64) -> f64 {
    let cols = columns.max(1) as f64;
    floor_px((width - 2.0 * cfg.padding - cfg.column_spacing * (cols - 1.0)) / cols).max(1.0)
}

/// First-fit packing: each tile goes to the first free spot, scanning row by row.
pub fn pack(items: impl IntoIterator<Item = (u32, u32)>, columns: u32) -> Vec<Placement> {
    let cols = columns.max(1);
    let mut taken: Vec<Vec<bool>> = Vec::new();
    let mut result = Vec::new();
    for (w, h) in items {
        let w = w.clamp(1, cols);
        let h = h.max(1);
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

/// The per-cell size a child spanning `span` cells needs for `size` of its own.
fn per_cell(size: f64, span: u32, spacing: f64) -> f64 {
    ((size - (span as f64 - 1.0) * spacing) / span as f64).max(0.0)
}

/// The equal cell width that gives every child at least `size` of its width (`(min,
/// nat)` picks which one), for an effective span of `min(span, columns)` cells.
fn cell_width_for(items: &[ChildLayout], widths: &[SizeRange], columns: u32, spacing: f64, size: fn(SizeRange) -> f64) -> f64 {
    items
        .iter()
        .zip(widths)
        .map(|(i, &w)| per_cell(size(w), i.columns.clamp(1, columns.max(1)), spacing))
        .fold(0.0, f64::max)
        .ceil()
}

/// Which children are featured: the starred ones, or the first if none is starred.
fn featured_flags(items: &[ChildLayout]) -> Vec<bool> {
    let any_starred = items.iter().any(|i| i.featured);
    items.iter().enumerate().map(|(n, i)| if any_starred { i.featured } else { n == 0 }).collect()
}

/// The children on the grid: all of them, but in Featured only those that aren't featured.
fn grid_subset(kind: TileLayoutKind, items: &[ChildLayout]) -> Vec<usize> {
    match kind {
        TileLayoutKind::Featured => {
            let featured = featured_flags(items);
            (0..items.len()).filter(|&n| !featured[n]).collect()
        }
        _ => (0..items.len()).collect(),
    }
}

/// The width of `columns` equal columns of the children in `subset`, giving each child
/// `size` of its width (minimum or natural), with padding.
fn grid_line_width(cfg: &Config, items: &[ChildLayout], widths: &[SizeRange], subset: &[usize], columns: u32, size: fn(SizeRange) -> f64) -> f64 {
    let sp = cfg.column_spacing;
    let (sub_items, sub_widths): (Vec<ChildLayout>, Vec<SizeRange>) = subset.iter().map(|&n| (items[n], widths[n])).unzip();
    let cells = columns as f64 * cell_width_for(&sub_items, &sub_widths, columns, sp, size);
    2.0 * cfg.padding + cells + (columns.max(1) - 1) as f64 * sp
}

/// The number of columns at `width`: `GtkFlowBox`'s line length. With a fixed count, that
/// count; to fit, as many cells of the widest natural child (per cell) as fit, between
/// the minimum and the maximum. List has one column.
pub fn columns_at(cfg: &Config, items: &[ChildLayout], widths: &[SizeRange], width: f64) -> u32 {
    if cfg.kind == TileLayoutKind::List {
        return 1;
    }
    let Columns::Fit { max, .. } = cfg.columns else { return cfg.columns.range().0 };
    let (lo, hi) = (cfg.columns.range().0, max.max(1));
    let subset = grid_subset(cfg.kind, items);
    let sp = cfg.column_spacing;
    let avail = width - 2.0 * cfg.padding;
    let nat_cell = subset.iter().map(|&n| per_cell(widths[n].1, items[n].columns.clamp(1, hi), sp)).fold(0.0, f64::max);
    if nat_cell <= 0.0 {
        return lo.min(hi);
    }
    // By default flow at the natural item width; then check whether one more fits.
    let mut n = (avail / (nat_cell + sp)).floor().max(0.0) as u32;
    if n as f64 * sp + (n + 1) as f64 * nat_cell <= avail {
        n += 1;
    }
    n.max(lo).min(hi)
}

/// Minimum and natural width of the whole layout, from each child's minimum and natural
/// width (`widths`, in the order of `items`). It doesn't depend on the height: at its
/// minimum width every child gets at least its minimum width (in the minimum number of
/// columns), at the natural width its natural width (in the maximum number).
pub fn width_range(cfg: &Config, items: &[ChildLayout], widths: &[SizeRange]) -> SizeRange {
    let pad = 2.0 * cfg.padding;
    let full_width = |items: &mut dyn Iterator<Item = SizeRange>| {
        items.fold((0.0_f64, 0.0_f64), |(a, b), (min, nat)| (a.max(min), b.max(nat)))
    };
    let grid = |subset: &[usize]| {
        let (lo, hi) = cfg.columns.range();
        let min = grid_line_width(cfg, items, widths, subset, lo, |w| w.0);
        let nat = grid_line_width(cfg, items, widths, subset, hi, |w| w.1);
        (min, nat.max(min))
    };
    let (min, nat) = match cfg.kind {
        TileLayoutKind::Grid | TileLayoutKind::Masonry => grid(&(0..items.len()).collect::<Vec<_>>()),
        TileLayoutKind::List => {
            let (min, nat) = full_width(&mut widths.iter().copied());
            (min + pad, nat + pad)
        }
        TileLayoutKind::Featured => {
            let featured = featured_flags(items);
            let (top_min, top_nat) = full_width(&mut widths.iter().zip(&featured).filter(|(_, f)| **f).map(|(w, _)| *w));
            let (grid_min, grid_nat) = grid(&grid_subset(cfg.kind, items));
            ((top_min + pad).max(grid_min), (top_nat + pad).max(grid_nat))
        }
    };
    (min.ceil(), nat.max(min).ceil())
}

/// Rectangles for `items` (in order) and the total height. `widths` are the children's
/// minimum and natural widths, `height(index, width)` a child's minimum and natural height
/// at a width. No child gets less than its minimum size: grid rows grow (all alike), list
/// rows and featured children too. Masonry uses the
/// natural height.
pub fn compute(
    cfg: &Config,
    items: &[ChildLayout],
    widths: &[SizeRange],
    width: f64,
    height: &dyn Fn(usize, f64) -> SizeRange,
) -> (Vec<Rect>, f64) {
    let (pad, rsp, csp) = (cfg.padding, cfg.row_spacing, cfg.column_spacing);
    let columns = columns_at(cfg, items, widths, width);
    let (rects, bottom) = match cfg.kind {
        TileLayoutKind::Grid => {
            let all: Vec<usize> = (0..items.len()).collect();
            grid_layout(cfg, items, &all, columns, width, pad, height)
        }
        TileLayoutKind::List => {
            let w = width - 2.0 * pad;
            let heights: Vec<f64> = items
                .iter()
                .enumerate()
                .map(|(index, i)| {
                    let h = if i.rows > 1 { ROW_HEIGHT * 1.4 } else { ROW_HEIGHT * 0.8 };
                    h.max(height(index, w).0)
                })
                .collect();
            let tallest = heights.iter().copied().fold(0.0, f64::max);
            let mut y = pad;
            let rects = heights
                .iter()
                .map(|&h| {
                    let h = if cfg.homogeneous { tallest } else { h };
                    let r = Rect { x: pad, y, w, h };
                    y += h + rsp;
                    r
                })
                .collect();
            (rects, y - rsp)
        }
        TileLayoutKind::Masonry => {
            let cols = columns.max(1) as usize;
            let cell_w = cell_width(cfg, columns, width);
            let span_w = |span: usize| span as f64 * cell_w + (span as f64 - 1.0) * csp;
            let natural = |index: usize, i: &ChildLayout| {
                let (min, nat) = height(index, span_w((i.columns as usize).clamp(1, cols)));
                nat.max(min)
            };
            // Homogeneous: every cell as tall as the tallest child needs per row of span.
            let cell_h = cfg.homogeneous.then(|| {
                items.iter().enumerate().map(|(n, i)| per_cell(natural(n, i), i.rows.max(1), rsp).ceil()).fold(0.0, f64::max)
            });
            let mut heights = vec![pad; cols];
            let rects = items
                .iter()
                .enumerate()
                .map(|(index, i)| {
                    let span = (i.columns as usize).clamp(1, cols);
                    // Lowest run of `span` columns.
                    let (col, top) = (0..=cols - span)
                        .map(|c| (c, heights[c..c + span].iter().cloned().fold(0.0, f64::max)))
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .expect("at least one column");
                    let h = match cell_h {
                        Some(cell) => {
                            let rows = i.rows.max(1) as f64;
                            rows * cell + (rows - 1.0) * rsp
                        }
                        None => natural(index, i) + if i.rows > 1 { ROW_HEIGHT * 0.6 } else { 0.0 },
                    };
                    heights[col..col + span].iter_mut().for_each(|hh| *hh = top + h + rsp);
                    Rect { x: pad + col as f64 * (cell_w + csp), y: top, w: span_w(span), h }
                })
                .collect();
            (rects, heights.iter().cloned().fold(0.0, f64::max) - rsp)
        }
        TileLayoutKind::Featured => {
            let featured = featured_flags(items);
            let w = width - 2.0 * pad;
            let tops: Vec<(usize, f64)> =
                (0..items.len()).filter(|&n| featured[n]).map(|n| (n, (2.0 * ROW_HEIGHT + rsp).max(height(n, w).0))).collect();
            let tallest = tops.iter().map(|t| t.1).fold(0.0, f64::max);
            let mut y = pad;
            let mut rects = vec![Rect::default(); items.len()];
            for (n, h) in tops {
                let h = if cfg.homogeneous { tallest } else { h };
                rects[n] = Rect { x: pad, y, w, h };
                y += h + rsp;
            }
            let rest = grid_subset(cfg.kind, items);
            let (grid, bottom) = grid_layout(cfg, items, &rest, columns, width, y, height);
            for (&n, r) in rest.iter().zip(grid) {
                rects[n] = r;
            }
            (rects, if rest.is_empty() { y - rsp } else { bottom })
        }
    };
    (rects, bottom.max(pad) + pad)
}

/// Grid layout of `items[subset]` from `top` in `columns` equal columns: first-fit
/// packing, rows at least `ROW_HEIGHT` and tall enough for every child's minimum height
/// (all alike: Grid is always homogeneous, see the module docs).
#[allow(clippy::too_many_arguments)]
fn grid_layout(
    cfg: &Config,
    items: &[ChildLayout],
    subset: &[usize],
    columns: u32,
    width: f64,
    top: f64,
    height: &dyn Fn(usize, f64) -> SizeRange,
) -> (Vec<Rect>, f64) {
    let (csp, rsp) = (cfg.column_spacing, cfg.row_spacing);
    let columns = columns.max(1);
    let placements = pack(subset.iter().map(|&n| (items[n].columns, items[n].rows)), columns);
    let col_w = vec![cell_width(cfg, columns, width); columns as usize];
    let mut col_x = Vec::with_capacity(col_w.len());
    let mut x = cfg.padding;
    for w in &col_w {
        col_x.push(x);
        x += w + csp;
    }
    let span = |sizes: &[f64], from: u32, n: u32, spacing: f64| {
        sizes[from as usize..(from + n) as usize].iter().sum::<f64>() + (n as f64 - 1.0) * spacing
    };
    let mins: Vec<f64> =
        subset.iter().zip(&placements).map(|(&n, p)| height(n, span(&col_w, p.column, p.columns, csp)).0).collect();
    let n_rows = placements.iter().map(|p| p.row + p.rows).max().unwrap_or(0) as usize;
    let h = placements.iter().zip(&mins).fold(ROW_HEIGHT, |h, (p, &min)| h.max(per_cell(min, p.rows, rsp).ceil()));
    let row_h = vec![h; n_rows];
    let mut row_y = Vec::with_capacity(n_rows);
    let mut y = top;
    for h in &row_h {
        row_y.push(y);
        y += h + rsp;
    }
    let rects = placements
        .iter()
        .map(|p| Rect {
            x: col_x[p.column as usize],
            y: row_y[p.row as usize],
            w: span(&col_w, p.column, p.columns, csp),
            h: span(&row_h, p.row, p.rows, rsp),
        })
        .collect();
    let bottom = if n_rows == 0 { top - rsp } else { y - rsp };
    (rects, bottom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(columns: u32, rows: u32) -> ChildLayout {
        ChildLayout { columns, rows, featured: false }
    }

    fn cfg(kind: TileLayoutKind, columns: u32) -> Config {
        Config::new(kind, columns)
    }

    fn homogeneous(kind: TileLayoutKind, columns: u32) -> Config {
        Config { homogeneous: true, ..Config::new(kind, columns) }
    }

    /// Children whose minimum height grows as they get narrower, like wrapped text.
    fn text_height(index: usize, width: f64) -> SizeRange {
        let min = 60.0 + 4000.0 / width.max(1.0) + index as f64;
        (min, min + 20.0)
    }

    fn overlaps(a: &Rect, b: &Rect) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    fn check(cfg: &Config, items: &[ChildLayout], widths: &[SizeRange], width: f64) {
        let (rects, total) = compute(cfg, items, widths, width, &text_height);
        assert_eq!(rects.len(), items.len());
        for (n, r) in rects.iter().enumerate() {
            // Every child gets at least its minimum size, inside the layout.
            assert!(r.w + 1e-9 >= widths[n].0, "{cfg:?} at {width}: child {n} is {} wide, min {}", r.w, widths[n].0);
            assert!(r.h + 1e-9 >= text_height(n, r.w).0, "{cfg:?} at {width}: child {n} too short");
            assert!(r.x >= 0.0 && r.x + r.w <= width + 1e-9, "{cfg:?} at {width}: child {n} outside {r:?}");
            assert!(r.y >= 0.0 && r.y + r.h <= total + 1e-9, "{cfg:?}: child {n} below the total height");
            for (m, other) in rects.iter().enumerate().skip(n + 1) {
                assert!(!overlaps(r, other), "{cfg:?} at {width}: children {n} and {m} overlap");
            }
        }
    }

    /// Every configuration the tests sweep: each kind, fixed and fitted columns, both
    /// homogeneous settings, two spacings.
    fn configs() -> Vec<Config> {
        let mut all = Vec::new();
        for kind in TileLayoutKind::ALL {
            for columns in (1..=5).map(Columns::Fixed).chain([Columns::Fit { min: 0, max: 7 }, Columns::Fit { min: 2, max: 3 }]) {
                for homogeneous in [false, true] {
                    for (row_spacing, column_spacing) in [(SPACING, SPACING), (4.0, 20.0)] {
                        all.push(Config { kind, columns, homogeneous, row_spacing, column_spacing, padding: PADDING });
                    }
                }
            }
        }
        all
    }

    #[test]
    fn at_the_minimum_width_every_child_gets_its_minimum_size() {
        let items = [item(1, 1), item(2, 1), item(1, 2), item(2, 2), item(3, 1), ChildLayout { featured: true, ..item(1, 1) }];
        let widths: Vec<SizeRange> = (0..items.len()).map(|n| (90.0 + 17.0 * n as f64, 150.0 + 9.0 * n as f64)).collect();
        for cfg in configs() {
            let (min, nat) = width_range(&cfg, &items, &widths);
            assert!(min <= nat, "{cfg:?}: {min} > {nat}");
            for width in [min, min + 1.0, min + 37.0, nat, nat * 2.0] {
                check(&cfg, &items, &widths, width);
            }
            // One pixel less is too narrow for some child (the minimum is tight).
            let (rects, _) = compute(&cfg, &items, &widths, min - 1.0, &text_height);
            assert!(rects.iter().zip(&widths).any(|(r, w)| r.w < w.0), "{cfg:?}: minimum not tight");
        }
    }

    #[test]
    fn natural_width_gives_every_child_its_natural_width() {
        let items = [item(1, 1), item(2, 1), item(1, 1)];
        let widths = [(80.0, 200.0), (100.0, 300.0), (50.0, 120.0)];
        for c in [cfg(TileLayoutKind::Grid, 3), homogeneous(TileLayoutKind::Grid, 3)] {
            let (_, nat) = width_range(&c, &items, &widths);
            let (rects, _) = compute(&c, &items, &widths, nat, &text_height);
            for (r, w) in rects.iter().zip(&widths) {
                assert!(r.w >= w.1, "{c:?}: {} < {}", r.w, w.1);
            }
        }
        // List: the widest child plus padding.
        assert_eq!(width_range(&cfg(TileLayoutKind::List, 3), &items, &widths), (100.0 + 2.0 * PADDING, 300.0 + 2.0 * PADDING));
    }

    #[test]
    fn spans_wider_than_the_grid_count_as_the_full_width() {
        // A 3-column child in a 2-column grid takes both columns, so its width is shared.
        for c in [cfg(TileLayoutKind::Grid, 2), homogeneous(TileLayoutKind::Grid, 2)] {
            let (min, _) = width_range(&c, &[item(3, 1)], &[(212.0, 212.0)]);
            assert_eq!(min, 2.0 * PADDING + 2.0 * 100.0 + SPACING);
        }
    }

    #[test]
    fn grid_rows_grow_for_tall_children() {
        let tall = |n: usize, _w: f64| if n == 1 { (400.0, 400.0) } else { (10.0, 10.0) };
        let w = [(10.0, 10.0); 3];
        let items = [item(1, 1), item(1, 2), item(1, 1)];
        for c in [cfg(TileLayoutKind::Grid, 2), homogeneous(TileLayoutKind::Grid, 2)] {
            let (rects, total) = compute(&c, &items, &w, 500.0, &tall);
            // Spanning two rows, the child needs (400 - spacing) / 2 per row.
            let row = ((400.0 - SPACING) / 2.0_f64).ceil();
            assert_eq!(rects[0].h, row);
            assert_eq!(rects[1].h, 2.0 * row + SPACING);
            assert_eq!(total, 2.0 * PADDING + 2.0 * row + SPACING);
        }
        // Short children keep the default row height.
        let (rects, _) = compute(&cfg(TileLayoutKind::Grid, 2), &[item(1, 1)], &w, 500.0, &|_, _| (10.0, 10.0));
        assert_eq!(rects[0].h, ROW_HEIGHT);

        // One tall child in the first row: every row grows (Grid is always homogeneous).
        let first_tall = |n: usize, _w: f64| if n == 0 { (300.0, 300.0) } else { (10.0, 10.0) };
        let items = [item(1, 1), item(1, 1), item(1, 1)];
        for c in [cfg(TileLayoutKind::Grid, 2), homogeneous(TileLayoutKind::Grid, 2)] {
            let (rects, _) = compute(&c, &items, &w, 500.0, &first_tall);
            assert_eq!((rects[0].h, rects[1].h, rects[2].h), (300.0, 300.0, 300.0));
        }
    }

    #[test]
    fn columns_are_equal_cells_whatever_their_children_need() {
        // Narrow children in the first column, wide ones in the second: equal columns,
        // wide enough for the widest; a 2-wide child is two cells and the spacing.
        let items = [item(1, 1), item(1, 1), item(2, 1)];
        let widths = [(50.0, 50.0), (150.0, 150.0), (100.0, 100.0)];
        for c in [cfg(TileLayoutKind::Grid, 2), homogeneous(TileLayoutKind::Grid, 2)] {
            let (min, nat) = width_range(&c, &items, &widths);
            assert_eq!((min, nat), (2.0 * PADDING + 300.0 + SPACING, 2.0 * PADDING + 300.0 + SPACING));
            let (rects, _) = compute(&c, &items, &widths, nat + 100.0, &text_height);
            assert_eq!(rects[0].w, rects[1].w);
            assert_eq!(rects[2].w, 2.0 * rects[0].w + SPACING);
        }
    }

    #[test]
    fn children_per_line_like_flowbox() {
        let items = [item(1, 1); 10];
        let widths = [(60.0, 100.0); 10];
        let fit = |min, max| Config { columns: Columns::Fit { min, max }, ..cfg(TileLayoutKind::Grid, 1) };
        // As many natural cells as fit: 476 px inside the padding holds four of 100 + 12.
        assert_eq!(columns_at(&fit(0, 7), &items, &widths, 500.0), 4);
        // One more if the last needs no spacing after it: 4 × 112 + 100 = 548.
        assert_eq!(columns_at(&fit(0, 7), &items, &widths, 548.0 + 2.0 * PADDING), 5);
        // At least min, at most max.
        assert_eq!(columns_at(&fit(6, 7), &items, &widths, 500.0), 6);
        assert_eq!(columns_at(&fit(0, 3), &items, &widths, 2000.0), 3);
        assert_eq!(columns_at(&fit(0, 7), &items, &widths, 50.0), 1);
        // A fixed count is the count; List always has one column.
        assert_eq!(columns_at(&cfg(TileLayoutKind::Grid, 5), &items, &widths, 300.0), 5);
        assert_eq!(columns_at(&Config { kind: TileLayoutKind::List, ..fit(3, 7) }, &items, &widths, 2000.0), 1);
        // The minimum width is min children at their minimum width, the natural width max
        // children at their natural width (as in GtkFlowBox, not capped by the count).
        let (min, nat) = width_range(&fit(2, 7), &items, &widths);
        assert_eq!(min, 2.0 * PADDING + 2.0 * 60.0 + SPACING);
        assert_eq!(nat, 2.0 * PADDING + 7.0 * 100.0 + 6.0 * SPACING);
        // A 2-wide child counts per cell.
        let items = [item(2, 1), item(1, 1)];
        let widths = [(100.0, 212.0), (60.0, 100.0)];
        assert_eq!(columns_at(&fit(0, 7), &items, &widths, 500.0), 4);
    }

    #[test]
    fn spacing_separates_rows_and_columns() {
        let items = [item(1, 1); 4];
        let widths = [(50.0, 50.0); 4];
        let c = Config { row_spacing: 30.0, column_spacing: 5.0, padding: 0.0, ..cfg(TileLayoutKind::Grid, 2) };
        let (rects, total) = compute(&c, &items, &widths, 205.0, &|_, _| (10.0, 10.0));
        assert_eq!(rects[1].x - (rects[0].x + rects[0].w), 5.0);
        assert_eq!(rects[2].y - (rects[0].y + rects[0].h), 30.0);
        assert_eq!(total, 2.0 * ROW_HEIGHT + 30.0);
        assert_eq!(width_range(&c, &items, &widths).0, 105.0);
        // List and Masonry rows, Featured's band.
        for kind in [TileLayoutKind::List, TileLayoutKind::Masonry, TileLayoutKind::Featured] {
            let (rects, _) = compute(&Config { kind, ..c }, &items, &widths, 205.0, &|_, _| (10.0, 10.0));
            let gaps: Vec<f64> =
                rects.iter().flat_map(|a| rects.iter().map(move |b| b.y - (a.y + a.h))).filter(|g| *g >= 0.0).collect();
            assert!(gaps.iter().all(|g| *g >= 30.0 - 1e-9), "{kind:?}: {gaps:?}");
        }
    }

    #[test]
    fn homogeneous_gives_every_child_the_same_size() {
        let items = [item(1, 1), item(1, 1), item(1, 1), ChildLayout { featured: true, ..item(1, 1) }, ChildLayout { featured: true, ..item(1, 1) }];
        let widths = [(50.0, 50.0); 5];
        let height = |n: usize, _w: f64| (40.0 + 100.0 * n as f64, 60.0 + 100.0 * n as f64);
        for kind in TileLayoutKind::ALL {
            let (rects, _) = compute(&homogeneous(kind, 2), &items, &widths, 400.0, &height);
            // In Featured the starred children (3 and 4) form their own group.
            let starred = |n: usize| kind == TileLayoutKind::Featured && n >= 3;
            let top: Vec<&Rect> = rects.iter().enumerate().filter(|(n, _)| starred(*n)).map(|(_, r)| r).collect();
            let rest: Vec<&Rect> = rects.iter().enumerate().filter(|(n, _)| !starred(*n)).map(|(_, r)| r).collect();
            for group in [top, rest] {
                assert!(group.windows(2).all(|p| p[0].w == p[1].w && p[0].h == p[1].h), "{kind:?}: {group:?}");
            }
            // Not homogeneous, they differ (each as tall as it needs), except in Grid,
            // which is homogeneous either way.
            let (plain, _) = compute(&cfg(kind, 2), &items, &widths, 400.0, &height);
            if kind == TileLayoutKind::Grid {
                assert_eq!(plain, rects);
            } else {
                assert!(plain.windows(2).any(|p| p[0].h != p[1].h), "{kind:?}");
            }
        }
        // Masonry: the tallest natural height, per row of span.
        let (rects, _) = compute(&homogeneous(TileLayoutKind::Masonry, 2), &[item(1, 1), item(1, 2)], &widths, 400.0, &height);
        assert_eq!(rects[0].h, ((160.0 - SPACING) / 2.0_f64).ceil().max(60.0));
        assert_eq!(rects[1].h, 2.0 * rects[0].h + SPACING);
    }

    #[test]
    fn height_for_width_is_consistent() {
        // Narrower never makes the layout shorter here (text gets taller as it wraps).
        let items = [item(1, 1), item(2, 1), item(1, 1), item(1, 1), item(1, 2)];
        let widths = [(40.0, 120.0); 5];
        for kind in TileLayoutKind::ALL {
            for c in [cfg(kind, 3), homogeneous(kind, 3)] {
                let heights: Vec<f64> =
                    (0..10).map(|n| compute(&c, &items, &widths, 400.0 + 60.0 * n as f64, &text_height).1).collect();
                assert!(heights.windows(2).all(|h| h[1] <= h[0] + 1e-9), "{c:?}: {heights:?}");
            }
        }
    }

    #[test]
    fn empty_layouts_are_just_padding() {
        for kind in TileLayoutKind::ALL {
            assert_eq!(compute(&cfg(kind, 3), &[], &[], 300.0, &text_height).1, 2.0 * PADDING);
            let expected = match kind {
                TileLayoutKind::List => 2.0 * PADDING,
                _ => 2.0 * PADDING + 2.0 * SPACING,
            };
            assert_eq!(width_range(&cfg(kind, 3), &[], &[]).0, expected);
            // Without padding (AnimatedContainer's padding is CSS), nothing at all.
            let c = Config { padding: 0.0, ..cfg(kind, 3) };
            assert_eq!(compute(&c, &[], &[], 300.0, &text_height).1, 0.0);
        }
    }

    #[test]
    fn featured_children_are_full_width_on_top() {
        let items = [item(1, 1), ChildLayout { featured: true, ..item(1, 1) }, item(1, 1)];
        let (rects, _) = compute(&cfg(TileLayoutKind::Featured, 2), &items, &[(10.0, 10.0); 3], 500.0, &text_height);
        assert_eq!(rects[1], Rect { x: PADDING, y: PADDING, w: 500.0 - 2.0 * PADDING, h: 2.0 * ROW_HEIGHT + SPACING });
        assert!(rects[0].y > rects[1].y + rects[1].h);
    }
}
