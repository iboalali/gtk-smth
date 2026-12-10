//! Where a shared element flies when its other end isn't there: [`Resolve`], what a
//! [`TransitionLayer`](crate::TransitionLayer) is told by its `resolve` signal, and what
//! it does by itself for the rows of a `GtkListView`, `GtkGridView` or `GtkColumnView`.
//!
//! A list view only has widgets for the rows near the part of it that shows. The row a
//! page was opened from may have none when the page closes: the list was scrolled, the
//! page went on to another item, the model was sorted. Its item is still in the list's
//! model, though, and the rows that do have widgets say where the others are: on a grid
//! of lines a fixed distance apart ([`Lattice`]). So the element can fly towards where
//! its row is, out over the edge of the list ([`edge_place`]), or the list can be
//! scrolled to the row first ([`reveal`]).

use std::collections::{HashMap, HashSet};

use gtk::{gio, glib, prelude::*};

use crate::layout_manager::Rect;
use crate::list_animator::{Lattice, ListAnimator};

/// Where a shared element goes when the other end of its key isn't shown: the answer to
/// a [`TransitionLayer`](crate::TransitionLayer)'s `resolve` signal
/// ([`connect_resolve`](crate::TransitionLayer::connect_resolve)).
///
/// The usual reason is a list: the row a page was opened from has no widget any more
/// when the page closes (a `GtkListView`, a `GtkGridView` and a `GtkColumnView` only
/// have widgets for the rows near what they show; in a column view an element is in a
/// cell, made by a column's factory). Elements are paired by key, never by widget, so a row
/// widget that shows another item now is not the target.
///
/// GObject type: `SmthResolve` (boxed).
#[derive(Clone, Debug, Default, PartialEq, glib::Boxed)]
#[boxed_type(name = "SmthResolve", nullable)]
#[non_exhaustive]
pub enum Resolve {
    /// What the layer does when nobody answers. If the key has an
    /// [item](crate::SharedKey::as_item) and a list view on the screen that is shown
    /// next has it in its model, the element flies towards where its row is, out over
    /// the edge of the list, and is cut off by the list's visible area on the way:
    /// nothing is scrolled, nothing but the drawing changes. Otherwise as
    /// [`Lost`](Self::Lost) (a key that was named in
    /// [`begin_transition_for`](crate::TransitionLayer::begin_transition_for) is waited
    /// for first, as ever).
    #[default]
    Auto,
    /// Scroll the list view that has the key's item, by the least it takes to show its
    /// row, and fly to the row. The list stays scrolled. If no list has the item, as
    /// [`Lost`](Self::Lost).
    Reveal,
    /// The same, for a list and a position the app knows (a list with very many items:
    /// [`Reveal`](Self::Reveal) looks for the item from the start of the model).
    ScrollTo {
        /// A `GtkListView`, a `GtkGridView`, a `GtkColumnView` or the [`ListAnimator`]
        /// around a list or grid view.
        list: gtk::Widget,
        /// The item's position in the list's model.
        position: u32,
    },
    /// The app brings the other end itself (it scrolled its list, it is building the
    /// row): wait for an element with the key, for the layer's
    /// [`postpone-timeout`](crate::TransitionLayer::set_postpone_timeout) at most, then
    /// as [`Auto`](Self::Auto).
    Wait,
    /// Fly to where this widget is (measured in every frame), with the content the
    /// element has: for a place that isn't a [`SharedElement`](crate::SharedElement).
    Widget(gtk::Widget),
    /// Fly to this box, in the layer's coordinates.
    Bounds(Rect),
    /// Nothing to fly to. Following a navigation view, the element stays part of its
    /// page (the page leaves as it would without shared elements); in a transition of
    /// the app's own it fades out where it is; an element that loses its target on the
    /// way goes on to where it was going and fades out (see
    /// [`SharedFallback`]).
    Lost,
}

/// What a shared element looks like when it fades out because it has nothing to fly to
/// (its target was never there, or went away in the middle): the layer's
/// [`fallback`](crate::TransitionLayer::set_fallback).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthSharedFallback")]
#[non_exhaustive]
pub enum SharedFallback {
    /// It grows a little while it fades out, as if lifted off. The default.
    #[default]
    RiseAndFade,
    /// It fades out as it is.
    Fade,
}

impl SharedFallback {
    /// How much larger the element is drawn when it is all gone.
    pub(crate) fn rise(self) -> f64 {
        match self {
            SharedFallback::RiseAndFade => 0.06,
            SharedFallback::Fade => 0.0,
        }
    }
}

/// An object's identity.
pub(crate) fn ptr(object: &glib::Object) -> usize {
    object.as_ptr() as usize
}

/// The list views (`GtkListView`, `GtkGridView`, `GtkColumnView`) shown under `root`,
/// `root` included.
pub(crate) fn lists_under(root: &gtk::Widget) -> Vec<gtk::Widget> {
    fn walk(widget: &gtk::Widget, found: &mut Vec<gtk::Widget>, depth: u32) {
        if is_list(widget) {
            // (Its rows are the app's.)
            found.push(widget.clone());
            return;
        }
        if depth == 0 {
            return;
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            if c.is_mapped() {
                walk(&c, found, depth - 1);
            }
        }
    }
    let mut found = Vec::new();
    if root.is_mapped() {
        walk(root, &mut found, 64);
    }
    found
}

/// The list views under `root`, a page that is hidden (not mapped): those that are shown
/// when it is (every widget on the way visible and not hidden by its parent).
pub(crate) fn lists_in_hidden(root: &gtk::Widget) -> Vec<gtk::Widget> {
    fn walk(widget: &gtk::Widget, found: &mut Vec<gtk::Widget>, depth: u32) {
        if is_list(widget) {
            found.push(widget.clone());
            return;
        }
        if depth == 0 {
            return;
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            if c.is_visible() && c.is_child_visible() {
                walk(&c, found, depth - 1);
            }
        }
    }
    let mut found = Vec::new();
    walk(root, &mut found, 64);
    found
}

fn is_list(widget: &gtk::Widget) -> bool {
    // (A column view's rows are a list view inside it: the column view is the list.)
    widget.is::<gtk::ColumnView>() || ((widget.is::<gtk::ListView>() || widget.is::<gtk::GridView>()) && !widget.parent().is_some_and(|p| p.is::<gtk::ColumnView>()))
}

/// The part of `list` that its rows are drawn in: a column view's rows are below its
/// header, in a list view of its own (allocated as wide as all the columns, and cut
/// off by the column view); any other list is that itself.
pub(crate) fn rows_area(list: &gtk::Widget) -> gtk::Widget {
    if list.is::<gtk::ColumnView>() {
        let mut child = list.first_child();
        while let Some(c) = child {
            if c.is::<gtk::ListView>() {
                return c;
            }
            child = c.next_sibling();
        }
    }
    list.clone()
}

/// The list view `widget` is, or (a [`ListAnimator`]) animates.
pub(crate) fn list_of(widget: &gtk::Widget) -> Option<gtk::Widget> {
    if is_list(widget) {
        return Some(widget.clone());
    }
    widget.downcast_ref::<ListAnimator>().and_then(|a| a.list()).filter(is_list)
}

/// The model a list view shows.
pub(crate) fn model_of(list: &gtk::Widget) -> Option<gio::ListModel> {
    if let Some(list) = list.downcast_ref::<gtk::ListView>() {
        return list.model().map(|m| m.upcast());
    }
    if let Some(columns) = list.downcast_ref::<gtk::ColumnView>() {
        return columns.model().map(|m| m.upcast());
    }
    list.downcast_ref::<gtk::GridView>()?.model().map(|m| m.upcast())
}

/// The positions in `model` of the items in `wanted` (their identities), in one pass.
pub(crate) fn positions(model: &gio::ListModel, wanted: &HashSet<usize>) -> HashMap<usize, u32> {
    let mut found = HashMap::new();
    if wanted.is_empty() {
        return found;
    }
    for position in 0..model.n_items() {
        if let Some(item) = model.item(position)
            && wanted.contains(&ptr(&item))
        {
            found.insert(ptr(&item), position);
            if found.len() == wanted.len() {
                break;
            }
        }
    }
    found
}

/// Whether `list` is a list view (or the animator around one) with a row at `position`.
pub(crate) fn can_reveal(list: &gtk::Widget, position: u32) -> bool {
    list_of(list).and_then(|list| model_of(&list)).is_some_and(|m| position < m.n_items())
}

/// Scroll `list` (a list view, or the animator around one) by the least it takes to show
/// the row at `position`. `false` if it isn't a list view or has no such row.
pub(crate) fn reveal(list: &gtk::Widget, position: u32) -> bool {
    if !can_reveal(list, position) {
        return false;
    }
    let Some(list) = list_of(list) else { return false };
    if let Some(list) = list.downcast_ref::<gtk::ListView>() {
        list.scroll_to(position, gtk::ListScrollFlags::NONE, None);
    } else if let Some(grid) = list.downcast_ref::<gtk::GridView>() {
        grid.scroll_to(position, gtk::ListScrollFlags::NONE, None);
    } else if let Some(columns) = list.downcast_ref::<gtk::ColumnView>() {
        // (Its row; the columns stay where they are scrolled to.)
        columns.scroll_to(position, None::<&gtk::ColumnViewColumn>, gtk::ListScrollFlags::NONE, None);
    }
    true
}

/// Whether a list view runs top to bottom.
pub(crate) fn is_vertical(list: &gtk::Widget) -> bool {
    list.dynamic_cast_ref::<gtk::Orientable>().is_none_or(|o| o.orientation() == gtk::Orientation::Vertical)
}

/// Where the element of the row at `position` is, for a list that shows `view` of
/// itself and has the elements `rows` (their rows' positions and their boxes, in the
/// coordinates of `view`): just outside `view`, on the side its row is on, so a flight
/// there leaves over that edge. `None` without rows to go by.
pub(crate) fn edge_place(view: Rect, rows: &[(u32, Rect)], position: u32, vertical: bool, rtl: bool) -> Option<Rect> {
    let lattice = Lattice::new(rows, vertical, rtl)?;
    let (x, y) = lattice.estimate(position);
    // (As large as the row nearest to it.)
    let (_, like) = rows.iter().min_by_key(|(p, _)| p.abs_diff(position))?;
    let mut place = Rect::new(x, y, like.w, like.h);
    let (start, length, at, size) = if vertical { (view.y, view.h, place.y, place.h) } else { (view.x, view.w, place.x, place.w) };
    let end = start + length;
    // Which side: where the guess is, or (a guess inside the part that shows, where the
    // row can't be) the side of the rows it comes before or after.
    let before = if at + size <= start {
        true
    } else if at >= end {
        false
    } else {
        let main = |r: &Rect| if vertical { r.y } else { r.x };
        let first = rows.iter().min_by_key(|(p, _)| *p).expect("rows");
        let last = rows.iter().max_by_key(|(p, _)| *p).expect("rows");
        let forwards = main(&last.1) >= main(&first.1);
        let earlier = position.abs_diff(first.0) <= position.abs_diff(last.0) && position < last.0;
        earlier == forwards
    };
    let main = if before { start - size } else { end };
    if vertical {
        place.y = main;
        place.x = place.x.clamp(view.x.min(view.x + view.w - place.w), view.x.max(view.x + view.w - place.w));
    } else {
        place.x = main;
        place.y = place.y.clamp(view.y.min(view.y + view.h - place.h), view.y.max(view.y + view.h - place.h));
    }
    Some(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(from: u32, n: u32, y0: f64) -> Vec<(u32, Rect)> {
        (0..n).map(|i| (from + i, Rect::new(10.0, y0 + i as f64 * 40.0, 300.0, 36.0))).collect()
    }

    #[test]
    fn a_row_further_down_is_below_the_edge() {
        let view = Rect::new(0.0, 100.0, 320.0, 400.0);
        let place = edge_place(view, &rows(20, 10, 100.0), 500, true, false).unwrap();
        assert_eq!(place, Rect::new(10.0, 500.0, 300.0, 36.0));
    }

    #[test]
    fn a_row_further_up_is_above_the_edge() {
        let view = Rect::new(0.0, 100.0, 320.0, 400.0);
        let place = edge_place(view, &rows(20, 10, 100.0), 3, true, false).unwrap();
        assert_eq!(place, Rect::new(10.0, 64.0, 300.0, 36.0));
        // The row just before the first that shows, too.
        assert_eq!(edge_place(view, &rows(20, 10, 100.0), 19, true, false).unwrap().y, 64.0);
        assert_eq!(edge_place(view, &rows(20, 10, 100.0), 30, true, false).unwrap().y, 500.0);
    }

    #[test]
    fn a_grid_keeps_the_column() {
        let view = Rect::new(0.0, 0.0, 400.0, 300.0);
        let cells: Vec<(u32, Rect)> = (0..12).map(|i| (40 + i, Rect::new((i % 4) as f64 * 100.0, (i / 4) as f64 * 100.0, 90.0, 90.0))).collect();
        // Position 402: column 2, far below.
        assert_eq!(edge_place(view, &cells, 402, true, false).unwrap(), Rect::new(200.0, 300.0, 90.0, 90.0));
        assert_eq!(edge_place(view, &cells, 7, true, false).unwrap(), Rect::new(300.0, -90.0, 90.0, 90.0));
        // Right to left, the columns run the other way.
        let mirrored: Vec<(u32, Rect)> = cells.iter().map(|(p, r)| (*p, Rect::new(300.0 - r.x, r.y, r.w, r.h))).collect();
        assert_eq!(edge_place(view, &mirrored, 402, true, true).unwrap(), Rect::new(100.0, 300.0, 90.0, 90.0));
    }

    #[test]
    fn a_horizontal_list() {
        let view = Rect::new(50.0, 0.0, 300.0, 80.0);
        let cells: Vec<(u32, Rect)> = (0..3).map(|i| (10 + i, Rect::new(50.0 + i as f64 * 100.0, 5.0, 90.0, 70.0))).collect();
        assert_eq!(edge_place(view, &cells, 90, false, false).unwrap(), Rect::new(350.0, 5.0, 90.0, 70.0));
        assert_eq!(edge_place(view, &cells, 2, false, false).unwrap(), Rect::new(-40.0, 5.0, 90.0, 70.0));
    }

    #[test]
    fn nothing_to_go_by() {
        assert_eq!(edge_place(Rect::new(0.0, 0.0, 100.0, 100.0), &[], 5, true, false), None);
    }

    #[test]
    fn one_row_only() {
        let view = Rect::new(0.0, 0.0, 320.0, 400.0);
        let one = [(7, Rect::new(0.0, 120.0, 320.0, 40.0))];
        assert_eq!(edge_place(view, &one, 8, true, false).unwrap().y, 400.0);
        assert_eq!(edge_place(view, &one, 2, true, false).unwrap().y, -40.0);
    }
}
