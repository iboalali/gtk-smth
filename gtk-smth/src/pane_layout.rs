//! `PaneLayout`: a layout far from tiles, to prove the interface is general. Two to four
//! panes (any number works) side by side, sharing the width; when the view is too narrow
//! for all of them at `min-pane-width`, they become a horizontal row, each pane one view
//! wide, and the view snaps to a pane when scrolling stops. Opening, closing and
//! reordering panes animate, and so does the switch between the two arrangements (the
//! arrangement key changes), while a plain window resize doesn't.
//!
//! The row needs a view that can scroll sideways: a `GtkScrolledWindow` whose horizontal
//! scrollbar policy isn't `never`. Without one the container asks for the width of the
//! panes side by side, as any GTK container asks for what it needs.
//!
//! Panes are groups (container and children have the `group` role), with no selection,
//! rubber band or spans; they can be reordered with Alt+Shift+arrows (and dragged with
//! `reorderable`).

use std::cell::Cell;

use gtk::{glib, prelude::*, subclass::prelude::*};

use crate::layout_manager::{AnimatedLayoutManager, AnimatedLayoutManagerExt, AnimatedLayoutManagerImpl, Arrangement, LayoutChildren, LayoutFeatures, Rect};

/// Widths for panes side by side in `available` (spacing taken out already): as equal
/// as their minimums allow (`minimums[k]`), whole pixels, the spare pixels to the first
/// panes.
pub fn share_width(minimums: &[i32], available: i32) -> Vec<i32> {
    let n = minimums.len();
    if n == 0 {
        return Vec::new();
    }
    // Water filling: the level that, with every pane at least its minimum, uses it all.
    // Largest first: a pane whose minimum is above the even share keeps its minimum.
    let mut sorted: Vec<i32> = minimums.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let mut rest = available;
    let mut level = 0;
    for (k, &m) in sorted.iter().enumerate() {
        let others = (n - k) as i32;
        let even = rest / others;
        if even < m {
            rest -= m;
            continue;
        }
        level = even;
        break;
    }
    let mut widths: Vec<i32> = minimums.iter().map(|&m| m.max(level)).collect();
    let mut spare = available - widths.iter().sum::<i32>();
    for w in widths.iter_mut().filter(|w| **w == level) {
        if spare <= 0 {
            break;
        }
        *w += 1;
        spare -= 1;
    }
    widths
}

/// Where the panes go. `minimums[k]` is pane `k`'s minimum width (at least the layout's
/// minimum pane width), `view` the visible width of a view that scrolls sideways, if
/// any. Returns the boxes (full height) and whether it is the narrow row.
pub fn arrange(minimums: &[i32], spacing: i32, width: i32, height: i32, view: Option<i32>) -> (Vec<Rect>, bool) {
    let n = minimums.len() as i32;
    let gaps = spacing * (n - 1).max(0);
    let side_by_side: i32 = minimums.iter().sum::<i32>() + gaps;
    let narrow = view.is_some_and(|v| v < side_by_side) && n > 1;
    let widths = match (narrow, view) {
        (true, Some(v)) => minimums.iter().map(|&m| m.max(v)).collect(),
        _ => share_width(minimums, width - gaps),
    };
    let mut x = 0;
    let rects = widths
        .iter()
        .map(|&w| {
            let r = Rect::new(x as f64, 0.0, w as f64, height as f64);
            x += w + spacing;
            r
        })
        .collect();
    (rects, narrow)
}

mod imp {
    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::PaneLayout)]
    pub struct PaneLayout {
        /// The narrowest a pane gets side by side; below that they become a row.
        #[property(get, set = Self::set_min_pane_width, minimum = 1, maximum = 10000, default = 320, explicit_notify)]
        pub(super) min_pane_width: Cell<u32>,
        /// Space between panes.
        #[property(get, set = Self::set_spacing, minimum = 0, maximum = 10000, default = 12, explicit_notify)]
        pub(super) spacing: Cell<u32>,
        /// Whether the panes are in the narrow row now.
        #[property(get)]
        pub(super) narrow: Cell<bool>,
    }

    impl Default for PaneLayout {
        fn default() -> Self {
            Self { min_pane_width: Cell::new(320), spacing: Cell::new(12), narrow: Cell::new(false) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PaneLayout {
        const NAME: &'static str = "SmthPaneLayout";
        type Type = super::PaneLayout;
        type ParentType = AnimatedLayoutManager;
    }

    #[glib::derived_properties]
    impl ObjectImpl for PaneLayout {}

    impl PaneLayout {
        fn set_min_pane_width(&self, w: u32) {
            if self.min_pane_width.replace(w) != w {
                self.obj().layout_changed();
                self.obj().notify_min_pane_width();
            }
        }

        fn set_spacing(&self, s: u32) {
            if self.spacing.replace(s) != s {
                self.obj().layout_changed();
                self.obj().notify_spacing();
            }
        }

        /// Each pane's minimum width: the layout's, or the child's if it needs more.
        fn minimums(&self, children: &LayoutChildren) -> Vec<i32> {
            let floor = self.min_pane_width.get() as i32;
            (0..children.len()).map(|k| children.plain(k, gtk::Orientation::Horizontal).0.max(floor)).collect()
        }

        fn view(children: &LayoutChildren) -> Option<i32> {
            children.scroll_extent(gtk::Orientation::Horizontal).map(|v| v.floor() as i32).filter(|&v| v > 0)
        }

        fn set_narrow(&self, narrow: bool) {
            if self.narrow.replace(narrow) != narrow {
                // Not from inside the container's layout pass.
                let obj = self.obj().clone();
                glib::idle_add_local_once(move || obj.notify_narrow());
            }
        }
    }

    impl AnimatedLayoutManagerImpl for PaneLayout {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            // The panes fill the height they are given; the width depends on the view.
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, children: &LayoutChildren, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32) {
            let n = children.len();
            if n == 0 {
                return (0, 0);
            }
            let spacing = self.spacing.get() as i32;
            let gaps = spacing * (n as i32 - 1);
            let minimums = self.minimums(children);
            let view = Self::view(children);
            let side_by_side: i32 = minimums.iter().sum::<i32>() + gaps;
            let narrow = view.is_some_and(|v| v < side_by_side) && n > 1;
            match orientation {
                gtk::Orientation::Horizontal if narrow => {
                    let v = view.unwrap_or(0);
                    let w = minimums.iter().map(|&m| m.max(v)).sum::<i32>() + gaps;
                    (w, w)
                }
                gtk::Orientation::Horizontal => {
                    let floor = self.min_pane_width.get() as i32;
                    let nat = (0..n).map(|k| children.plain(k, orientation).1.max(floor)).sum::<i32>() + gaps;
                    (side_by_side, nat.max(side_by_side))
                }
                _ => {
                    // Tallest pane at its narrowest (the minimum), and at its natural width.
                    let widths: Vec<i32> = match (narrow, view) {
                        (true, Some(v)) => minimums.iter().map(|&m| m.max(v)).collect(),
                        _ => minimums,
                    };
                    let min = (0..n).map(|k| children.measure(k, orientation, widths[k]).0).max().unwrap_or(0);
                    let nat = (0..n).map(|k| children.measure(k, orientation, -1).1).max().unwrap_or(0);
                    (min, nat.max(min))
                }
            }
        }

        fn allocate(&self, children: &LayoutChildren, width: i32, height: i32) -> Arrangement {
            let (rects, narrow) = arrange(&self.minimums(children), self.spacing.get() as i32, width, height, Self::view(children));
            self.set_narrow(narrow);
            Arrangement {
                key: narrow as u64,
                snap: narrow.then_some(gtk::Orientation::Horizontal),
                ..Arrangement::from_rects(rects)
            }
        }

        fn orientation(&self) -> gtk::Orientation {
            gtk::Orientation::Horizontal
        }

        fn accessible_role(&self) -> gtk::AccessibleRole {
            gtk::AccessibleRole::Group
        }

        fn child_accessible_role(&self) -> gtk::AccessibleRole {
            gtk::AccessibleRole::Group
        }

        fn features(&self) -> LayoutFeatures {
            LayoutFeatures::REORDER
        }
    }
}

glib::wrapper! {
    /// Panes side by side, or a snap-scrolling row one view wide when narrow.
    pub struct PaneLayout(ObjectSubclass<imp::PaneLayout>) @extends AnimatedLayoutManager;
}

impl Default for PaneLayout {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl PaneLayout {
    /// A pane layout with the default settings.
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_share_the_width_evenly() {
        assert_eq!(share_width(&[100, 100, 100], 301), vec![101, 100, 100]);
        // A pane that needs more keeps its minimum; the others share the rest.
        assert_eq!(share_width(&[100, 250, 100], 500), vec![125, 250, 125]);
        assert_eq!(share_width(&[], 500), Vec::<i32>::new());
        // Less than the minimums: each gets its minimum (the container overflows).
        assert_eq!(share_width(&[100, 100], 150), vec![100, 100]);
    }

    #[test]
    fn side_by_side_when_wide() {
        let (rects, narrow) = arrange(&[300, 300, 300], 12, 1000, 600, Some(1000));
        assert!(!narrow);
        assert_eq!(rects.len(), 3);
        assert_eq!(rects[1].x, rects[0].w + 12.0);
        let used = rects.last().map(|r| r.x + r.w).unwrap_or_default();
        assert_eq!(used, 1000.0);
        assert!(rects.iter().all(|r| r.h == 600.0 && r.y == 0.0));
    }

    #[test]
    fn a_row_one_view_wide_when_narrow() {
        let (rects, narrow) = arrange(&[300, 300, 300], 12, 3 * 400 + 24, 600, Some(400));
        assert!(narrow);
        assert!(rects.iter().all(|r| r.w == 400.0));
        assert_eq!(rects[2].x, 2.0 * 412.0);
        // Without a scrolling view there is no row: side by side at the given width.
        let (_, narrow) = arrange(&[300, 300, 300], 12, 500, 600, None);
        assert!(!narrow);
        // One pane is never a row.
        let (rects, narrow) = arrange(&[300], 12, 200, 600, Some(200));
        assert!(!narrow);
        assert_eq!(rects[0].w, 300.0);
    }
}
