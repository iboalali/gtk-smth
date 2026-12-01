//! The demo's layouts. Each one turns the tiles (in order) and the available width into
//! one rectangle per tile plus the total height. Both demo variants use these, so they
//! put tiles in exactly the same places and only differ in how they animate there.

use crate::animated_layout::Rect;

pub const SPACING: f64 = 12.0;
pub const PADDING: f64 = 12.0;
pub const ROW_HEIGHT: f64 = 150.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LayoutKind {
    /// Homogeneous cells; tiles span 1–2 columns and rows (first-fit packing).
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

impl LayoutKind {
    pub const ALL: [LayoutKind; 4] = [LayoutKind::Grid, LayoutKind::List, LayoutKind::Masonry, LayoutKind::Featured];

    pub fn label(self) -> &'static str {
        match self {
            LayoutKind::Grid => "Grid",
            LayoutKind::List => "List",
            LayoutKind::Masonry => "Masonry",
            LayoutKind::Featured => "Featured",
        }
    }
}

/// What a layout needs to know about a child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub columns: u32,
    pub rows: u32,
    /// Shown large in the Featured layout.
    pub featured: bool,
}

impl Default for Item {
    fn default() -> Self {
        Self { columns: 1, rows: 1, featured: false }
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

fn cell_width(columns: u32, width: f64) -> f64 {
    let cols = columns.max(1) as f64;
    ((width - 2.0 * PADDING - SPACING * (cols - 1.0)) / cols).floor().max(1.0)
}

/// First-fit packing: each tile goes to the first free spot, scanning row by row.
pub fn pack(items: impl IntoIterator<Item = (u32, u32)>, columns: u32) -> Vec<Placement> {
    let cols = columns.max(1);
    let mut taken: Vec<Vec<bool>> = Vec::new();
    let mut result = Vec::new();
    for (w, h) in items {
        let w = w.min(cols);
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

fn grid_rects(placements: &[Placement], columns: u32, width: f64, top: f64) -> (Vec<Rect>, f64) {
    let cell_w = cell_width(columns, width);
    let rects: Vec<Rect> = placements
        .iter()
        .map(|p| Rect {
            x: PADDING + p.column as f64 * (cell_w + SPACING),
            y: top + p.row as f64 * (ROW_HEIGHT + SPACING),
            w: p.columns as f64 * cell_w + (p.columns as f64 - 1.0) * SPACING,
            h: p.rows as f64 * ROW_HEIGHT + (p.rows as f64 - 1.0) * SPACING,
        })
        .collect();
    let rows = placements.iter().map(|p| p.row + p.rows).max().unwrap_or(0) as f64;
    let bottom = top + rows * ROW_HEIGHT + (rows - 1.0).max(0.0) * SPACING;
    (rects, bottom)
}

/// Rectangles for `items` (in order) and the total height.
/// `natural_height(index, width)` is a tile's natural height at a width (for Masonry).
pub fn compute(
    kind: LayoutKind,
    items: &[Item],
    columns: u32,
    width: f64,
    natural_height: &dyn Fn(usize, f64) -> f64,
) -> (Vec<Rect>, f64) {
    let (rects, bottom) = match kind {
        LayoutKind::Grid => grid_rects(&pack(items.iter().map(|i| (i.columns, i.rows)), columns), columns, width, PADDING),
        LayoutKind::List => {
            let mut y = PADDING;
            let rects = items
                .iter()
                .map(|i| {
                    let h = if i.rows > 1 { ROW_HEIGHT * 1.4 } else { ROW_HEIGHT * 0.8 };
                    let r = Rect { x: PADDING, y, w: width - 2.0 * PADDING, h };
                    y += h + SPACING;
                    r
                })
                .collect();
            (rects, y - SPACING)
        }
        LayoutKind::Masonry => {
            let cols = columns.max(1) as usize;
            let cell_w = cell_width(columns, width);
            let mut heights = vec![PADDING; cols];
            let rects = items
                .iter()
                .enumerate()
                .map(|(index, i)| {
                    let span = (i.columns as usize).min(cols);
                    let w = span as f64 * cell_w + (span as f64 - 1.0) * SPACING;
                    // Lowest run of `span` columns.
                    let (col, top) = (0..=cols - span)
                        .map(|c| (c, heights[c..c + span].iter().cloned().fold(0.0, f64::max)))
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .expect("at least one column");
                    let h = natural_height(index, w) + if i.rows > 1 { ROW_HEIGHT * 0.6 } else { 0.0 };
                    heights[col..col + span].iter_mut().for_each(|hh| *hh = top + h + SPACING);
                    Rect { x: PADDING + col as f64 * (cell_w + SPACING), y: top, w, h }
                })
                .collect();
            (rects, heights.iter().cloned().fold(0.0, f64::max) - SPACING)
        }
        LayoutKind::Featured => {
            let any_starred = items.iter().any(|i| i.featured);
            let featured = |index: usize, i: &Item| if any_starred { i.featured } else { index == 0 };
            let mut y = PADDING;
            let mut rects = vec![Rect::default(); items.len()];
            for (index, i) in items.iter().enumerate().filter(|(n, i)| featured(*n, i)) {
                let _ = i;
                let h = 2.0 * ROW_HEIGHT + SPACING;
                rects[index] = Rect { x: PADDING, y, w: width - 2.0 * PADDING, h };
                y += h + SPACING;
            }
            let rest: Vec<usize> = (0..items.len()).filter(|&n| !featured(n, &items[n])).collect();
            let placements = pack(rest.iter().map(|&n| (items[n].columns, items[n].rows)), columns);
            let (grid, bottom) = grid_rects(&placements, columns, width, y);
            for (n, r) in rest.into_iter().zip(grid) {
                rects[n] = r;
            }
            (rects, if placements.is_empty() { y - SPACING } else { bottom })
        }
    };
    (rects, bottom + PADDING)
}
