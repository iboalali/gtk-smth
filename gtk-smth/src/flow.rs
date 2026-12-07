//! `GtkFlowBox`'s lines, ported from GTK 4.22's `gtkflowbox.c` (`gtk_flow_box_measure`,
//! `gtk_flow_box_size_allocate` and their helpers) and `gtk_distribute_natural_allocation`
//! from `gtksizerequest.c`, in the same integer arithmetic, so `FlowLayout` puts children
//! exactly where a `GtkFlowBox` with the same settings would (the widget tests compare
//! the two). Each line is sized on its own; without `homogeneous` the children are
//! aligned in columns (rows, for a vertical box) as wide as the widest child in them.
//!
//! As in `GtkFlowBox`, the alignment of items within a line and of the lines follows the
//! box's own `halign` and `valign` (`fill` spreads the extra space). `orientation`
//! horizontal (the default) flows children left to right in rows; vertical flows them top
//! to bottom in columns, which then scroll sideways.

use gtk::Align;
use gtk::Orientation;

use crate::layout_manager::Rect;

/// The settings of a `GtkFlowBox` that decide where children go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowConfig {
    pub orientation: Orientation,
    pub homogeneous: bool,
    pub min_children_per_line: u32,
    pub max_children_per_line: u32,
    pub row_spacing: i32,
    pub column_spacing: i32,
    /// The box's own `halign` and `valign`.
    pub halign: Align,
    pub valign: Align,
}

impl Default for FlowConfig {
    /// `GtkFlowBox`'s defaults.
    fn default() -> Self {
        Self {
            orientation: Orientation::Horizontal,
            homogeneous: false,
            min_children_per_line: 0,
            max_children_per_line: 7,
            row_spacing: 0,
            column_spacing: 0,
            halign: Align::Fill,
            valign: Align::Fill,
        }
    }
}

/// The children of the box, all visible, in order.
pub trait FlowChildren {
    fn len(&self) -> usize;
    #[allow(dead_code)]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Minimum and natural size of child `k` in `orientation` for `for_size` (-1: none).
    fn measure(&self, k: usize, orientation: Orientation, for_size: i32) -> (i32, i32);
}

#[derive(Clone, Copy, Debug, Default)]
struct Requested {
    min: i32,
    nat: i32,
}

fn opposite(o: Orientation) -> Orientation {
    if o == Orientation::Horizontal { Orientation::Vertical } else { Orientation::Horizontal }
}

impl FlowConfig {
    fn orientation_align(&self) -> Align {
        if self.orientation == Orientation::Horizontal { self.halign } else { self.valign }
    }

    fn opposing_align(&self) -> Align {
        if self.orientation == Orientation::Horizontal { self.valign } else { self.halign }
    }

    fn max_per_line(&self) -> i32 {
        self.max_children_per_line as i32
    }
}

/// `gtk_distribute_natural_allocation`: give `extra` to the sizes, the ones furthest from
/// their natural size first, evenly; returns what is left.
fn distribute_natural_allocation(mut extra: i32, sizes: &mut [Requested]) -> i32 {
    if sizes.is_empty() || extra == 0 {
        return extra;
    }
    let gap = |r: &Requested| (r.nat - r.min).max(0);
    // Sorted descending by gap, then by position (`compare_gap`).
    let mut spreading: Vec<usize> = (0..sizes.len()).collect();
    spreading.sort_by(|&a, &b| gap(&sizes[b]).cmp(&gap(&sizes[a])).then(b.cmp(&a)));
    let mut i = sizes.len() as i32 - 1;
    while extra > 0 && i >= 0 {
        let s = spreading[i as usize];
        let glue = (extra + i) / (i + 1);
        let g = sizes[s].nat - sizes[s].min;
        let e = glue.min(g);
        sizes[s].min += e;
        extra -= e;
        i -= 1;
    }
    extra
}

fn get_max_item_size(ch: &dyn FlowChildren, orientation: Orientation) -> (i32, i32) {
    (0..ch.len()).fold((0, 0), |(a, b), k| {
        let (min, nat) = ch.measure(k, orientation, -1);
        (a.max(min), b.max(nat))
    })
}

fn get_largest_size_for_opposing_orientation(ch: &dyn FlowChildren, orientation: Orientation, item_size: i32) -> (i32, i32) {
    (0..ch.len()).fold((0, 0), |(a, b), k| {
        let (min, nat) = ch.measure(k, opposite(orientation), item_size);
        (a.max(min), b.max(nat))
    })
}

/// Largest min/nat in the opposing orientation for one line from `cursor`; returns the
/// next child.
#[allow(clippy::too_many_arguments)]
fn get_largest_size_for_line_in_opposing_orientation(
    cfg: &FlowConfig,
    ch: &dyn FlowChildren,
    orientation: Orientation,
    cursor: usize,
    line_length: i32,
    item_sizes: &[Requested],
    mut extra_pixels: i32,
) -> (usize, i32, i32) {
    let (mut max_min, mut max_nat) = (0, 0);
    let mut k = cursor;
    let mut i = 0;
    while k < ch.len() && i < line_length {
        let mut this_item_size = item_sizes[i as usize].min;
        if extra_pixels > 0 && cfg.orientation_align() == Align::Fill {
            this_item_size += 1;
            extra_pixels -= 1;
        }
        let (min, nat) = ch.measure(k, opposite(orientation), this_item_size);
        max_min = max_min.max(min);
        max_nat = max_nat.max(nat);
        i += 1;
        k += 1;
    }
    (k, max_min, max_nat)
}

fn gather_aligned_item_requests(
    cfg: &FlowConfig,
    ch: &dyn FlowChildren,
    orientation: Orientation,
    line_length: i32,
    item_spacing: i32,
    n_children: i32,
    item_sizes: &mut [Requested],
) -> i32 {
    let extra_items = n_children % line_length;
    for i in 0..ch.len() as i32 {
        let (min, nat) = ch.measure(i as usize, orientation, -1);
        let mut position = i % line_length;
        if cfg.orientation_align() == Align::End && i >= n_children - extra_items {
            position += line_length - extra_items;
        }
        let r = &mut item_sizes[position as usize];
        r.min = r.min.max(min);
        r.nat = r.nat.max(nat);
    }
    let natural: i32 = item_sizes[..line_length as usize].iter().map(|r| r.nat).sum();
    natural + (line_length - 1) * item_spacing
}

fn fit_aligned_item_requests(
    cfg: &FlowConfig,
    ch: &dyn FlowChildren,
    orientation: Orientation,
    avail_size: i32,
    item_spacing: i32,
    line_length: &mut i32,
    n_children: i32,
) -> Vec<Requested> {
    let items_per_line = cfg.max_per_line();
    let mut sizes = vec![Requested::default(); *line_length as usize];
    let mut try_line_size = gather_aligned_item_requests(cfg, ch, orientation, *line_length, item_spacing, n_children, &mut sizes);
    let mut try_length = *line_length + 1;
    while try_line_size < avail_size && try_length <= items_per_line {
        let mut try_sizes = vec![Requested::default(); try_length as usize];
        try_line_size = gather_aligned_item_requests(cfg, ch, orientation, try_length, item_spacing, n_children, &mut try_sizes);
        if try_line_size <= avail_size {
            *line_length = try_length;
            sizes = try_sizes;
        } else {
            break;
        }
        try_length += 1;
    }
    sizes
}

fn get_largest_aligned_line_length(cfg: &FlowConfig, ch: &dyn FlowChildren, orientation: Orientation, line_length: i32) -> (i32, i32) {
    let spacing = if orientation == Orientation::Horizontal { cfg.column_spacing } else { cfg.row_spacing };
    let mut aligned = vec![Requested::default(); line_length as usize];
    for i in 0..ch.len() {
        let (min, nat) = ch.measure(i, orientation, -1);
        let r = &mut aligned[i % line_length as usize];
        r.min = r.min.max(min);
        r.nat = r.nat.max(nat);
    }
    let (min, nat) = aligned.iter().fold((0, 0), |(a, b), r| (a + r.min, b + r.nat));
    (min + (line_length - 1) * spacing, nat + (line_length - 1) * spacing)
}

/// How many items of natural size `nat_item` fit in `avail_size` with `spacing` between
/// them, as GtkFlowBox counts (in 64 bits: near `i32::MAX` the products overflow).
fn fitting_line_length(avail_size: i32, nat_item: i32, spacing: i32) -> i32 {
    let (avail, nat, spacing) = (i64::from(avail_size), i64::from(nat_item), i64::from(spacing));
    let mut n = avail / (nat + spacing);
    if n * spacing + (n + 1) * nat <= avail {
        n += 1;
    }
    n.min(i64::from(i32::MAX)) as i32
}

fn get_offset_pixels(align: Align, pixels: i32) -> i32 {
    match align {
        Align::Center => pixels / 2,
        Align::End => pixels,
        _ => 0,
    }
}

/// `gtk_flow_box_get_request_mode` (kept with the port; `FlowLayout` decides by its
/// orientation, since it can't ask a single child before it has children).
#[cfg(test)]
pub fn request_mode(cfg: &FlowConfig, ch: &dyn FlowChildren, single_child_mode: impl Fn() -> gtk::SizeRequestMode) -> gtk::SizeRequestMode {
    match ch.len() {
        0 => gtk::SizeRequestMode::ConstantSize,
        1 => single_child_mode(),
        _ if cfg.orientation == Orientation::Horizontal => gtk::SizeRequestMode::HeightForWidth,
        _ => gtk::SizeRequestMode::WidthForHeight,
    }
}

/// `gtk_flow_box_measure`.
pub fn measure(cfg: &FlowConfig, ch: &dyn FlowChildren, orientation: Orientation, for_size: i32) -> (i32, i32) {
    let min_items = (cfg.min_children_per_line as i32).max(1);
    let nat_items = min_items.max(cfg.max_per_line());
    let n_children = ch.len() as i32;
    if orientation == Orientation::Horizontal {
        if for_size < 0 {
            if cfg.orientation == Orientation::Horizontal {
                if !cfg.homogeneous {
                    let (min_line, mut nat_line) = get_largest_aligned_line_length(cfg, ch, Orientation::Horizontal, min_items);
                    if nat_items > min_items {
                        nat_line = get_largest_aligned_line_length(cfg, ch, Orientation::Horizontal, nat_items).1;
                    }
                    (min_line, nat_line)
                } else {
                    let (min_w, nat_w) = get_max_item_size(ch, Orientation::Horizontal);
                    (min_w * min_items + (min_items - 1) * cfg.column_spacing, nat_w * nat_items + (nat_items - 1) * cfg.column_spacing)
                }
            } else {
                // The width for the minimum height.
                let min_height = measure(cfg, ch, Orientation::Vertical, -1).0;
                measure(cfg, ch, Orientation::Horizontal, min_height)
            }
        } else if cfg.orientation == Orientation::Horizontal {
            // Binary search, as GtkFlowBox does. A height below the lowest the box can
            // be (one line at any width) gets the narrowest width at that lowest height.
            let (min_width, nat_width) = measure(cfg, ch, Orientation::Horizontal, -1);
            let for_size = for_size.max(measure(cfg, ch, Orientation::Vertical, i32::MAX).0);
            let (mut min, mut max) = (min_width, i32::MAX);
            while min < max {
                let test = if max != i32::MAX {
                    min + (max - min) / 2
                } else if min == min_width {
                    min
                } else {
                    min.saturating_mul(2)
                };
                let (min_height, _) = measure(cfg, ch, Orientation::Vertical, test);
                if min_height > for_size && test < i32::MAX {
                    min = test + 1;
                } else {
                    max = test;
                }
            }
            (min, min.max(nat_width))
        } else {
            lines_extent(cfg, ch, Orientation::Vertical, for_size, n_children, min_items)
        }
    } else if for_size < 0 {
        if cfg.orientation == Orientation::Horizontal {
            // The height for the natural width.
            let nat_width = measure(cfg, ch, Orientation::Horizontal, -1).1;
            measure(cfg, ch, Orientation::Vertical, nat_width)
        } else if !cfg.homogeneous {
            if min_items == 1 {
                get_max_item_size(ch, Orientation::Vertical)
            } else {
                let (min_line, mut nat_line) = get_largest_aligned_line_length(cfg, ch, Orientation::Vertical, min_items);
                if nat_items > min_items {
                    nat_line = get_largest_aligned_line_length(cfg, ch, Orientation::Vertical, nat_items).1;
                }
                (min_line, nat_line)
            }
        } else {
            let (min_h, nat_h) = get_max_item_size(ch, Orientation::Vertical);
            (min_h * min_items + (min_items - 1) * cfg.row_spacing, nat_h * nat_items + (nat_items - 1) * cfg.row_spacing)
        }
    } else if cfg.orientation == Orientation::Horizontal {
        lines_extent(cfg, ch, Orientation::Horizontal, for_size, n_children, min_items)
    } else {
        // The minimum height.
        measure(cfg, ch, Orientation::Vertical, -1)
    }
}

/// The size across the lines for `for_size` along them (`orientation` is the box's
/// orientation): the height for a width of a horizontal box, the width for a height of a
/// vertical one. Shared by both branches of `gtk_flow_box_measure`, which are mirror
/// images of each other (including where each takes its spacing from).
fn lines_extent(cfg: &FlowConfig, ch: &dyn FlowChildren, orientation: Orientation, for_size: i32, n_children: i32, min_items: i32) -> (i32, i32) {
    let horizontal = orientation == Orientation::Horizontal;
    if n_children <= 0 {
        return (0, 0);
    }
    // Make sure it's no smaller than the minimum.
    let min_along = measure(cfg, ch, orientation, -1).0;
    let mut avail_size = for_size.max(min_along);
    if avail_size <= 0 {
        return (0, 0);
    }
    let (_, nat_item) = get_max_item_size(ch, orientation);
    if nat_item <= 0 {
        return (0, 0);
    }
    // Item spacing along the line; line spacing across. A vertical box takes both from
    // `row_spacing` for the line length, like GtkFlowBox.
    let (item_spacing, line_spacing) = if horizontal { (cfg.column_spacing, cfg.row_spacing) } else { (cfg.row_spacing, cfg.column_spacing) };
    let line_length = fitting_line_length(avail_size, nat_item, item_spacing).max(min_items).min(cfg.max_per_line());
    let mut line_length = line_length;
    let mut item_size = (avail_size - (line_length - 1) * item_spacing) / line_length;
    let own_align = if horizontal { cfg.halign } else { cfg.valign };
    let mut extra_pixels = if own_align != Align::Fill {
        item_size = item_size.min(nat_item);
        0
    } else {
        (avail_size - (line_length - 1) * item_spacing) % line_length
    };
    if cfg.homogeneous {
        let (min_item, nat_item) = get_largest_size_for_opposing_orientation(ch, orientation, item_size);
        let mut lines = n_children / line_length;
        if n_children % line_length > 0 {
            lines += 1;
        }
        (min_item * lines + (lines - 1) * line_spacing, nat_item * lines + (lines - 1) * line_spacing)
    } else {
        let item_sizes =
            fit_aligned_item_requests(cfg, ch, orientation, avail_size, item_spacing, &mut line_length, n_children);
        let mut item_sizes = item_sizes;
        // GtkFlowBox subtracts the column spacing here in both orientations.
        avail_size -= (line_length - 1) * cfg.column_spacing;
        for r in &item_sizes[..line_length as usize] {
            avail_size -= r.min;
        }
        if avail_size > 0 {
            extra_pixels = distribute_natural_allocation(avail_size, &mut item_sizes[..line_length as usize]);
        }
        let (mut min, mut nat) = (0, 0);
        let mut first_line = true;
        let mut k = 0;
        while k < ch.len() {
            let (next, line_min, line_nat) =
                get_largest_size_for_line_in_opposing_orientation(cfg, ch, orientation, k, line_length, &item_sizes, extra_pixels);
            k = next;
            if line_nat > 0 {
                if first_line {
                    first_line = false;
                } else {
                    min += line_spacing;
                    nat += line_spacing;
                }
                min += line_min;
                nat += line_nat;
            }
        }
        (min, nat)
    }
}

/// Where the children go (`gtk_flow_box_size_allocate`), and how many there are per line.
/// Right to left is mirrored here too, as GtkFlowBox does.
pub fn allocate(cfg: &FlowConfig, ch: &dyn FlowChildren, width: i32, height: i32, rtl: bool) -> (Vec<Rect>, i32) {
    let min_items = (cfg.min_children_per_line as i32).max(1);
    let horizontal = cfg.orientation == Orientation::Horizontal;
    let (mut avail_size, mut avail_other_size, item_spacing, line_spacing) =
        if horizontal { (width, height, cfg.column_spacing, cfg.row_spacing) } else { (height, width, cfg.row_spacing, cfg.column_spacing) };
    let item_align = cfg.orientation_align();
    let line_align = cfg.opposing_align();
    let n_children = ch.len() as i32;
    if n_children <= 0 {
        return (Vec::new(), 0);
    }
    let (_, nat_item_size) = get_max_item_size(ch, cfg.orientation);
    if nat_item_size <= 0 {
        return (vec![Rect::default(); ch.len()], 0);
    }
    let mut line_length = fitting_line_length(avail_size, nat_item_size, item_spacing).max(min_items).min(cfg.max_per_line());

    let (mut item_size, mut line_size) = (0, 0);
    let mut item_sizes: Vec<Requested> = Vec::new();
    let mut line_sizes: Vec<Requested> = Vec::new();
    let mut extra_pixels = 0;
    let mut extra_line_pixels = 0;
    let n_lines;
    if cfg.homogeneous {
        let mut lines = n_children / line_length;
        if n_children % line_length > 0 {
            lines += 1;
        }
        n_lines = lines.max(1);
        item_size = (avail_size - (line_length - 1) * item_spacing) / line_length;
        if item_align != Align::Fill {
            item_size = item_size.min(nat_item_size);
        }
        let (_, nat_fixed_line_size) = get_largest_size_for_opposing_orientation(ch, cfg.orientation, item_size);
        line_size = (avail_other_size - (n_lines - 1) * line_spacing) / n_lines;
        if line_align != Align::Fill {
            line_size = line_size.min(nat_fixed_line_size);
        }
        extra_pixels = avail_size - (line_length - 1) * item_spacing - item_size * line_length;
        extra_line_pixels = avail_other_size - (n_lines - 1) * line_spacing - line_size * n_lines;
    } else {
        let mut first_line = true;
        item_sizes = fit_aligned_item_requests(cfg, ch, cfg.orientation, avail_size, item_spacing, &mut line_length, n_children);
        let mut lines = n_children / line_length;
        if n_children % line_length > 0 {
            lines += 1;
        }
        n_lines = lines.max(1);
        line_sizes = vec![Requested::default(); n_lines as usize];
        avail_size -= (line_length - 1) * item_spacing;
        for r in &item_sizes[..line_length as usize] {
            avail_size -= r.min;
        }
        if avail_size > 0 {
            extra_pixels = distribute_natural_allocation(avail_size, &mut item_sizes[..line_length as usize]);
        }
        let mut k = 0;
        for line in line_sizes.iter_mut() {
            if k >= ch.len() {
                break;
            }
            let (next, min, nat) = get_largest_size_for_line_in_opposing_orientation(cfg, ch, cfg.orientation, k, line_length, &item_sizes, extra_pixels);
            k = next;
            line.min = min;
            line.nat = nat;
            if nat > 0 {
                if first_line {
                    first_line = false;
                } else {
                    avail_other_size -= line_spacing;
                }
                avail_other_size -= min;
            }
        }
        if avail_other_size > 0 {
            extra_line_pixels = distribute_natural_allocation(avail_other_size, &mut line_sizes);
        }
    }

    let (mut extra_per_item, mut extra_extra, mut extra_per_line, mut extra_line_extra) = (0, 0, 0, 0);
    if item_align == Align::Fill {
        extra_per_item = extra_pixels / line_length;
        extra_extra = extra_pixels % line_length;
    }
    if line_align == Align::Fill {
        extra_per_line = extra_line_pixels / n_lines;
        extra_line_extra = extra_line_pixels % n_lines;
    }
    let mut item_offset = get_offset_pixels(item_align, extra_pixels);
    let mut line_offset = get_offset_pixels(line_align, extra_line_pixels);
    let line_size_at = |line_count: i32| -> i32 {
        if cfg.homogeneous {
            return line_size;
        }
        let mut s = line_sizes[line_count as usize].min;
        if line_align == Align::Fill {
            s += extra_per_line;
            if line_count < extra_line_extra {
                s += 1;
            }
        }
        s
    };
    let mut this_line_size = line_size_at(0);
    let mut line_count = 0;
    let mut last_line_n_items = n_children % line_length;
    if last_line_n_items == 0 {
        last_line_n_items = line_length;
    }
    let last_line_extra_items = line_length - last_line_n_items;
    let mut rects = Vec::with_capacity(ch.len());
    for i in 0..n_children {
        let mut position = i % line_length;
        if i > 0 && position == 0 {
            line_offset += this_line_size + line_spacing;
            line_count += 1;
            this_line_size = line_size_at(line_count);
            item_offset = 0;
            if item_align == Align::Center {
                item_offset += get_offset_pixels(item_align, extra_pixels);
            } else if item_align == Align::End {
                item_offset += get_offset_pixels(item_align, extra_pixels);
                if line_count == n_lines - 1 {
                    if cfg.homogeneous {
                        item_offset += item_size * last_line_extra_items + item_spacing * last_line_extra_items;
                    } else {
                        for r in &item_sizes[..last_line_extra_items as usize] {
                            item_offset += r.min + item_spacing;
                        }
                    }
                }
            }
        }
        if item_align == Align::End && line_count == n_lines - 1 {
            position += last_line_extra_items;
        }
        let mut this_item_size = if cfg.homogeneous { item_size } else { item_sizes[position as usize].min };
        if item_align == Align::Fill {
            this_item_size += extra_per_item;
            if position < extra_extra {
                this_item_size += 1;
            }
        }
        let mut r = if horizontal {
            Rect::new(item_offset as f64, line_offset as f64, this_item_size as f64, this_line_size as f64)
        } else {
            Rect::new(line_offset as f64, item_offset as f64, this_line_size as f64, this_item_size as f64)
        };
        if rtl {
            r.x = width as f64 - r.x - r.w;
        }
        rects.push(r);
        item_offset += this_item_size + item_spacing;
    }
    (rects, line_length)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Children like wrapped text: narrower makes them taller.
    struct Texts(Vec<(i32, i32)>);

    impl FlowChildren for Texts {
        fn len(&self) -> usize {
            self.0.len()
        }

        fn measure(&self, k: usize, orientation: Orientation, for_size: i32) -> (i32, i32) {
            let (min_w, nat_w) = self.0[k];
            match orientation {
                Orientation::Horizontal => (min_w, nat_w),
                _ => {
                    let w = if for_size < 0 { nat_w } else { for_size.max(min_w) };
                    let h = 20 * ((nat_w + w - 1) / w).max(1);
                    (h, h + 4)
                }
            }
        }
    }

    /// Children of a fixed height: (minimum width, natural width, height).
    struct Blocks(Vec<(i32, i32, i32)>);

    impl FlowChildren for Blocks {
        fn len(&self) -> usize {
            self.0.len()
        }

        fn measure(&self, k: usize, orientation: Orientation, _for_size: i32) -> (i32, i32) {
            let (min_w, nat_w, h) = self.0[k];
            match orientation {
                Orientation::Horizontal => (min_w, nat_w),
                _ => (h, h),
            }
        }
    }

    fn cfg() -> FlowConfig {
        FlowConfig { row_spacing: 6, column_spacing: 6, ..FlowConfig::default() }
    }

    #[test]
    fn distributes_like_gtk() {
        let mut sizes = [Requested { min: 10, nat: 30 }, Requested { min: 10, nat: 12 }, Requested { min: 5, nat: 50 }];
        let left = distribute_natural_allocation(30, &mut sizes);
        assert_eq!(left, 0);
        // The smallest gap is filled first, the rest shared.
        assert_eq!(sizes[1].min, 12);
        assert_eq!(sizes[0].min + sizes[2].min, 10 + 5 + 28);
        // More than all the gaps: what's left comes back.
        let mut sizes = [Requested { min: 0, nat: 5 }];
        assert_eq!(distribute_natural_allocation(9, &mut sizes), 4);
    }

    #[test]
    fn lines_are_sized_on_their_own() {
        // One tall child in the first line makes its line taller, not the second. (Columns
        // fit by natural width, as in GtkFlowBox: two columns of 150 and 60 fit 300, three
        // of 100, 60 and 150 don't.)
        let ch = Blocks(vec![(40, 100, 90), (40, 60, 30), (40, 150, 30), (40, 60, 30)]);
        let (rects, per_line) = allocate(&cfg(), &ch, 300, 500, false);
        assert_eq!(per_line, 2);
        assert!(rects[0].h > rects[2].h, "{rects:?}");
        assert_eq!(rects[0].h, rects[1].h);
        assert_eq!(rects[2].h, rects[3].h);
        // Aligned columns: children in a column share its width.
        assert_eq!(rects[0].w, rects[2].w);
        assert_eq!(rects[1].x, rects[3].x);
    }

    #[test]
    fn rtl_mirrors() {
        let ch = Texts(vec![(40, 60), (40, 60), (40, 60)]);
        let (ltr, _) = allocate(&cfg(), &ch, 300, 100, false);
        let (rtl, _) = allocate(&cfg(), &ch, 300, 100, true);
        for (a, b) in ltr.iter().zip(&rtl) {
            assert_eq!(b.x, 300.0 - a.x - a.w);
        }
    }

    #[test]
    fn measure_is_consistent_with_allocate() {
        let ch = Texts(vec![(30, 120), (50, 80), (20, 200), (60, 90), (40, 40)]);
        for homogeneous in [false, true] {
            for orientation in [Orientation::Horizontal, Orientation::Vertical] {
                let c = FlowConfig { homogeneous, orientation, ..cfg() };
                let (min_w, nat_w) = measure(&c, &ch, Orientation::Horizontal, -1);
                assert!(min_w <= nat_w, "{c:?}");
                if orientation == Orientation::Horizontal {
                    for w in [min_w, (min_w + nat_w) / 2, nat_w, nat_w * 2] {
                        let (min_h, _) = measure(&c, &ch, Orientation::Vertical, w);
                        let (rects, _) = allocate(&FlowConfig { valign: Align::Start, ..c }, &ch, w, min_h, false);
                        let bottom = rects.iter().map(|r| r.y + r.h).fold(0.0, f64::max);
                        assert!(bottom <= min_h as f64 + 1e-9, "{c:?} at {w}: {bottom} > {min_h}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_height_below_one_line_is_answered() {
        // Asked for a width at a height no width fits (below one line of 20): the
        // search must end, with the smallest width that gives the smallest height.
        let ch = Texts(vec![(30, 120), (50, 80), (20, 200)]);
        let c = cfg();
        let (min_w, nat_w) = measure(&c, &ch, Orientation::Horizontal, 5);
        assert!(min_w > 0 && min_w < i32::MAX && min_w <= nat_w, "{min_w} {nat_w}");
        let lowest = measure(&c, &ch, Orientation::Vertical, i32::MAX).0;
        assert_eq!(measure(&c, &ch, Orientation::Vertical, min_w).0, lowest);
        assert!(measure(&c, &ch, Orientation::Vertical, min_w - 1).0 > lowest);
        // Widths and heights near i32::MAX don't overflow.
        for homogeneous in [false, true] {
            for orientation in [Orientation::Horizontal, Orientation::Vertical] {
                let c = FlowConfig { homogeneous, orientation, ..cfg() };
                let _ = measure(&c, &ch, Orientation::Vertical, i32::MAX - 1);
                let _ = measure(&c, &ch, Orientation::Horizontal, i32::MAX - 1);
                let _ = allocate(&c, &ch, i32::MAX - 1, i32::MAX - 1, false);
            }
        }
    }

    #[test]
    fn vertical_boxes_flow_in_columns() {
        let ch = Texts(vec![(40, 60); 5]);
        let c = FlowConfig { orientation: Orientation::Vertical, ..cfg() };
        let (rects, per_line) = allocate(&c, &ch, 400, 60, false);
        // 60 px tall holds two of 24 + 6.
        assert_eq!(per_line, 2);
        assert_eq!(rects[0].x, rects[1].x);
        assert!(rects[2].x > rects[0].x);
        assert_eq!(request_mode(&c, &ch, || gtk::SizeRequestMode::ConstantSize), gtk::SizeRequestMode::WidthForHeight);
    }
}
