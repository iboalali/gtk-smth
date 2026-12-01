//! The demo's layouts. Each one turns the tiles (in order) and the available width into
//! one rectangle per tile plus the total height. Both demo variants use these, so they
//! put tiles in exactly the same places and only differ in how they animate there.

use gtk::glib;

use crate::animated_layout::Rect;

pub const SPACING: f64 = 12.0;
pub const PADDING: f64 = 12.0;
pub const ROW_HEIGHT: f64 = 150.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, glib::Enum)]
#[enum_type(name = "ProtoLayoutKind")]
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

fn grid_rects(placements: &[Placement], columns: u32, width: f64, top: f64, row_height: f64) -> (Vec<Rect>, f64) {
    let cell_w = cell_width(columns, width);
    let rects: Vec<Rect> = placements
        .iter()
        .map(|p| Rect {
            x: PADDING + p.column as f64 * (cell_w + SPACING),
            y: top + p.row as f64 * (row_height + SPACING),
            w: p.columns as f64 * cell_w + (p.columns as f64 - 1.0) * SPACING,
            h: p.rows as f64 * row_height + (p.rows as f64 - 1.0) * SPACING,
        })
        .collect();
    let rows = placements.iter().map(|p| p.row + p.rows).max().unwrap_or(0) as f64;
    let bottom = if rows == 0.0 { top - SPACING } else { top + rows * row_height + (rows - 1.0) * SPACING };
    (rects, bottom)
}

/// Minimum and natural size of a child in one orientation.
pub type SizeRange = (f64, f64);

/// The cell width that gives every child at least `size` of its width (`(min, nat)`
/// picks which one), for an effective span of `min(span, columns)` cells.
fn cell_width_for(items: &[Item], widths: &[SizeRange], columns: u32, size: fn(SizeRange) -> f64) -> f64 {
    items
        .iter()
        .zip(widths)
        .map(|(i, &w)| {
            let span = i.columns.clamp(1, columns.max(1)) as f64;
            ((size(w) - (span - 1.0) * SPACING) / span).max(0.0)
        })
        .fold(0.0, f64::max)
        .ceil()
}

/// Width of `columns` cells of `cell` px, with spacing and padding.
fn grid_width(columns: u32, cell: f64) -> f64 {
    let cols = columns.max(1) as f64;
    2.0 * PADDING + cols * cell + (cols - 1.0) * SPACING
}

/// Minimum and natural width of the whole layout, from each child's minimum and natural
/// width (`widths`, in the order of `items`). The column count is fixed, so this doesn't
/// depend on the height: at its minimum width every child gets at least its minimum
/// width, at the natural width its natural width.
pub fn width_range(kind: LayoutKind, items: &[Item], columns: u32, widths: &[SizeRange]) -> SizeRange {
    let full_width = |items: &mut dyn Iterator<Item = SizeRange>| {
        items.fold((0.0_f64, 0.0_f64), |(a, b), (min, nat)| (a.max(min), b.max(nat)))
    };
    let grid = |items: &[Item], widths: &[SizeRange]| {
        let min = grid_width(columns, cell_width_for(items, widths, columns, |w| w.0));
        let nat = grid_width(columns, cell_width_for(items, widths, columns, |w| w.1));
        (min, nat.max(min))
    };
    let (min, nat) = match kind {
        LayoutKind::Grid | LayoutKind::Masonry => grid(items, widths),
        LayoutKind::List => {
            let (min, nat) = full_width(&mut widths.iter().copied());
            (min + 2.0 * PADDING, nat + 2.0 * PADDING)
        }
        LayoutKind::Featured => {
            let featured = featured_flags(items);
            let (top_min, top_nat) = full_width(&mut widths.iter().zip(&featured).filter(|(_, f)| **f).map(|(w, _)| *w));
            let (rest, rest_widths): (Vec<Item>, Vec<SizeRange>) =
                items.iter().zip(widths).zip(&featured).filter(|(_, f)| !**f).map(|((i, w), _)| (*i, *w)).unzip();
            let (grid_min, grid_nat) = grid(&rest, &rest_widths);
            ((top_min + 2.0 * PADDING).max(grid_min), (top_nat + 2.0 * PADDING).max(grid_nat))
        }
    };
    (min.ceil(), nat.max(min).ceil())
}

/// Which children are featured: the starred ones, or the first if none is starred.
fn featured_flags(items: &[Item]) -> Vec<bool> {
    let any_starred = items.iter().any(|i| i.featured);
    items.iter().enumerate().map(|(n, i)| if any_starred { i.featured } else { n == 0 }).collect()
}

/// Rectangles for `items` (in order) and the total height.
/// `height(index, width)` is a child's minimum and natural height at a width. No child
/// gets less than its minimum height: grid rows grow (all rows alike, like a homogeneous
/// `GtkGrid`), list rows and featured children too. Masonry uses the natural height.
pub fn compute(
    kind: LayoutKind,
    items: &[Item],
    columns: u32,
    width: f64,
    height: &dyn Fn(usize, f64) -> SizeRange,
) -> (Vec<Rect>, f64) {
    let (rects, bottom) = match kind {
        LayoutKind::Grid => {
            let all: Vec<usize> = (0..items.len()).collect();
            grid_layout(items, &all, columns, width, PADDING, height)
        }
        LayoutKind::List => {
            let mut y = PADDING;
            let w = width - 2.0 * PADDING;
            let rects = items
                .iter()
                .enumerate()
                .map(|(index, i)| {
                    let h = if i.rows > 1 { ROW_HEIGHT * 1.4 } else { ROW_HEIGHT * 0.8 };
                    let h = h.max(height(index, w).0);
                    let r = Rect { x: PADDING, y, w, h };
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
                    let span = (i.columns as usize).clamp(1, cols);
                    let w = span as f64 * cell_w + (span as f64 - 1.0) * SPACING;
                    // Lowest run of `span` columns.
                    let (col, top) = (0..=cols - span)
                        .map(|c| (c, heights[c..c + span].iter().cloned().fold(0.0, f64::max)))
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .expect("at least one column");
                    let (min, nat) = height(index, w);
                    let h = nat.max(min) + if i.rows > 1 { ROW_HEIGHT * 0.6 } else { 0.0 };
                    heights[col..col + span].iter_mut().for_each(|hh| *hh = top + h + SPACING);
                    Rect { x: PADDING + col as f64 * (cell_w + SPACING), y: top, w, h }
                })
                .collect();
            (rects, heights.iter().cloned().fold(0.0, f64::max) - SPACING)
        }
        LayoutKind::Featured => {
            let featured = featured_flags(items);
            let mut y = PADDING;
            let w = width - 2.0 * PADDING;
            let mut rects = vec![Rect::default(); items.len()];
            for index in (0..items.len()).filter(|&n| featured[n]) {
                let h = (2.0 * ROW_HEIGHT + SPACING).max(height(index, w).0);
                rects[index] = Rect { x: PADDING, y, w, h };
                y += h + SPACING;
            }
            let rest: Vec<usize> = (0..items.len()).filter(|&n| !featured[n]).collect();
            let (grid, bottom) = grid_layout(items, &rest, columns, width, y, height);
            for (&n, r) in rest.iter().zip(grid) {
                rects[n] = r;
            }
            (rects, if rest.is_empty() { y - SPACING } else { bottom })
        }
    };
    (rects, bottom.max(PADDING) + PADDING)
}

/// Grid layout of `items[subset]` from `top`: first-fit packing, homogeneous rows at least
/// `ROW_HEIGHT` tall and tall enough for every child's minimum height.
fn grid_layout(
    items: &[Item],
    subset: &[usize],
    columns: u32,
    width: f64,
    top: f64,
    height: &dyn Fn(usize, f64) -> SizeRange,
) -> (Vec<Rect>, f64) {
    let placements = pack(subset.iter().map(|&n| (items[n].columns, items[n].rows)), columns);
    let cell_w = cell_width(columns, width);
    let row_h = subset.iter().zip(&placements).fold(ROW_HEIGHT, |row_h, (&n, p)| {
        let w = p.columns as f64 * cell_w + (p.columns as f64 - 1.0) * SPACING;
        let min = height(n, w).0;
        row_h.max(((min - (p.rows as f64 - 1.0) * SPACING) / p.rows as f64).ceil())
    });
    grid_rects(&placements, columns, width, top, row_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(columns: u32, rows: u32) -> Item {
        Item { columns, rows, featured: false }
    }

    /// Children whose minimum height grows as they get narrower, like wrapped text.
    fn text_height(index: usize, width: f64) -> SizeRange {
        let min = 60.0 + 4000.0 / width.max(1.0) + index as f64;
        (min, min + 20.0)
    }

    fn overlaps(a: &Rect, b: &Rect) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    fn check(kind: LayoutKind, items: &[Item], widths: &[SizeRange], columns: u32, width: f64) {
        let (rects, total) = compute(kind, items, columns, width, &text_height);
        assert_eq!(rects.len(), items.len());
        for (n, r) in rects.iter().enumerate() {
            // Every child gets at least its minimum size, inside the layout.
            assert!(r.w + 1e-9 >= widths[n].0, "{kind:?} at {width}: child {n} is {} wide, min {}", r.w, widths[n].0);
            assert!(r.h + 1e-9 >= text_height(n, r.w).0, "{kind:?} at {width}: child {n} too short");
            assert!(r.x >= 0.0 && r.x + r.w <= width + 1e-9, "{kind:?} at {width}: child {n} outside {r:?}");
            assert!(r.y >= 0.0 && r.y + r.h <= total + 1e-9, "{kind:?}: child {n} below the total height");
            for (m, other) in rects.iter().enumerate().skip(n + 1) {
                assert!(!overlaps(r, other), "{kind:?} at {width}: children {n} and {m} overlap");
            }
        }
    }

    #[test]
    fn at_the_minimum_width_every_child_gets_its_minimum_size() {
        let items = [item(1, 1), item(2, 1), item(1, 2), item(2, 2), item(3, 1), Item { featured: true, ..item(1, 1) }];
        let widths: Vec<SizeRange> = (0..items.len()).map(|n| (90.0 + 17.0 * n as f64, 150.0 + 9.0 * n as f64)).collect();
        for kind in LayoutKind::ALL {
            for columns in 1..=5 {
                let (min, nat) = width_range(kind, &items, columns, &widths);
                assert!(min <= nat, "{kind:?} {columns}: {min} > {nat}");
                for width in [min, min + 1.0, min + 37.0, nat, nat * 2.0] {
                    check(kind, &items, &widths, columns, width);
                }
                // One pixel less is too narrow for some child (the minimum is tight).
                let (rects, _) = compute(kind, &items, columns, min - 1.0, &text_height);
                assert!(rects.iter().zip(&widths).any(|(r, w)| r.w < w.0), "{kind:?} {columns}: minimum not tight");
            }
        }
    }

    #[test]
    fn natural_width_gives_every_child_its_natural_width() {
        let items = [item(1, 1), item(2, 1), item(1, 1)];
        let widths = [(80.0, 200.0), (100.0, 300.0), (50.0, 120.0)];
        let (_, nat) = width_range(LayoutKind::Grid, &items, 3, &widths);
        let (rects, _) = compute(LayoutKind::Grid, &items, 3, nat, &text_height);
        for (r, w) in rects.iter().zip(&widths) {
            assert!(r.w >= w.1);
        }
        // List: the widest child plus padding.
        assert_eq!(width_range(LayoutKind::List, &items, 3, &widths), (100.0 + 2.0 * PADDING, 300.0 + 2.0 * PADDING));
    }

    #[test]
    fn spans_wider_than_the_grid_count_as_the_full_width() {
        // A 3-column child in a 2-column grid takes both columns, so its width is shared.
        let (min, _) = width_range(LayoutKind::Grid, &[item(3, 1)], 2, &[(212.0, 212.0)]);
        assert_eq!(min, 2.0 * PADDING + 2.0 * 100.0 + SPACING);
    }

    #[test]
    fn grid_rows_grow_for_tall_children() {
        let tall = |n: usize, _w: f64| if n == 1 { (400.0, 400.0) } else { (10.0, 10.0) };
        let (rects, total) = compute(LayoutKind::Grid, &[item(1, 1), item(1, 2), item(1, 1)], 2, 500.0, &tall);
        // Spanning two rows, the child needs (400 - spacing) / 2 per row; rows are homogeneous.
        let row = ((400.0 - SPACING) / 2.0_f64).ceil();
        assert_eq!(rects[0].h, row);
        assert_eq!(rects[1].h, 2.0 * row + SPACING);
        assert_eq!(total, 2.0 * PADDING + 2.0 * row + SPACING);
        // Short children keep the default row height.
        let (rects, _) = compute(LayoutKind::Grid, &[item(1, 1)], 2, 500.0, &|_, _| (10.0, 10.0));
        assert_eq!(rects[0].h, ROW_HEIGHT);
    }

    #[test]
    fn height_for_width_is_consistent() {
        // Narrower never makes the layout shorter here (text gets taller as it wraps).
        let items = [item(1, 1), item(2, 1), item(1, 1), item(1, 1), item(1, 2)];
        for kind in LayoutKind::ALL {
            let heights: Vec<f64> = (0..10).map(|n| compute(kind, &items, 3, 400.0 + 60.0 * n as f64, &text_height).1).collect();
            assert!(heights.windows(2).all(|h| h[1] <= h[0] + 1e-9), "{kind:?}: {heights:?}");
        }
    }

    #[test]
    fn empty_layouts_are_just_padding() {
        for kind in LayoutKind::ALL {
            assert_eq!(compute(kind, &[], 3, 300.0, &text_height).1, 2.0 * PADDING);
            assert_eq!(width_range(kind, &[], 3, &[]).0, grid_width_or_list(kind));
        }
    }

    fn grid_width_or_list(kind: LayoutKind) -> f64 {
        match kind {
            LayoutKind::List => 2.0 * PADDING,
            _ => grid_width(3, 0.0),
        }
    }

    #[test]
    fn featured_children_are_full_width_on_top() {
        let items = [item(1, 1), Item { featured: true, ..item(1, 1) }, item(1, 1)];
        let (rects, _) = compute(LayoutKind::Featured, &items, 2, 500.0, &text_height);
        assert_eq!(rects[1], Rect { x: PADDING, y: PADDING, w: 500.0 - 2.0 * PADDING, h: 2.0 * ROW_HEIGHT + SPACING });
        assert!(rects[0].y > rects[1].y + rects[1].h);
    }
}
