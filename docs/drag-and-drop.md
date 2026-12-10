# Drag out, drop in and drag back

How `AnimatedContainer` hands a child over to a drag and drop, takes one in, and flies it
back when the drag is cancelled. The `board` and `tabs` demos use all of it.

- **Drag out.** With the container's `can-drag-out` on (it stays when the layout is
  swapped; the layout decides where "out" is, and a tab strip never lets a pinned tab
  go), a drag well past the container ends in its `drag-out` signal, where the app starts
  a `gdk::Drag` and takes the child away. No picture is left behind; the drag icon
  carries it. Every layout can do this.
- **Drop in.** Over another container, in the same window or another one, `begin_drop`
  from a `GtkDropTarget` makes room where it would land, the others glide apart, and
  `finish_drop` (or `finish_drop_with`, for a bound model or a relm4 factory) keeps it
  there, settling from where the pointer let it go. The stand-in that holds the gap is
  invisible to screen readers too.
- **Drag back.** A cancelled drag (Escape, dropped nowhere, a refused drop) flies the
  child back into its place from where the pointer let it go (`DragReturn`), and GTK's own
  cancel animation doesn't run on top.

```rust
column.set_reorderable(true);
column.set_can_drag_out(true);
column.connect_drag_out(|column, item, x, y| {
    let hotspot = column.drag_out_hotspot().unwrap();
    // start a gdk::Drag with a GtkDragIcon showing the card (hotspot), then:
    let back = gtk_smth::DragReturn::new(column, x, y, hotspot, size);
    back.track(&drag);
    column.remove(item);
    // on the drag's `cancel`: column.insert_from(&card, index, layout, back.departure()?)
});
// In the other column's GtkDropTarget: enter → begin_drop(&stand_in, x, y, hotspot),
// motion → drop_motion(x, y), leave → cancel_drop(), drop → finish_drop().
// Clear the app's drag state on the drag's `dnd-finished`, not `drop-performed`: GTK
// emits that before a drop target in the same app gets its `drop`.
```

**Lists.** A stock list view run by a `ListAnimator` makes room too, the same way:
`begin_drop(&stand_in, x, y, hotspot)` on the list's `GtkDropTarget` (in the animator's
coordinates), `drop_motion`, `cancel_drop`, and on the drop `finish_drop_with(|position|
store.insert(position, &item))`. A list view only shows its model's items, so the
stand-in is an item: one the list's factory can bind (its own item type; relm4's typed
views take a `glib::BoxedAnyObject`), put into the animator's pass-through model only,
never into the app's. The list lays its row out like any other (in a grid, in a section,
at the end, while it scrolls) and keeps it empty: not drawn, not targeted, hidden from
screen readers, not focusable, selectable or activatable. The rows around glide apart
with the animator's spring, follow the pointer, and close the gap on leave or cancel;
selection and sections are mapped around the gap, so the app's model and selection never
see it. On the drop the item flies from the box under the pointer into the gap, drawn
once (the row put aside while it flies), and the rows stay where they are: the gap was
there already. Over a sorted list (a `GtkSortListModel` with a sorter, or a section
sorter) the gap opens where the sorter puts the item and doesn't follow the pointer: a
drop can't change the order a sorter makes. A list sorted by the app's own rule (a
position it keeps for each item) sets `set_drop_order(DropOrder::Pointer)`: the gap
follows the pointer there too, and on the drop the app gives the item the sort key for
the position `finish_drop_with` gets (between the items now at `position - 1` and
`position` of the sorted model) and the section `drop_section` says, then puts it into
its store; the sorter puts it into the gap. A `GtkFilterListModel` whose filter refuses
the stand-in gets no gap (the drop still flies in). GTK's list view scrolls by itself near
its edges during a drag and drop; the gap follows. Several items: `begin_drop_many` and
`finish_drop_many_with`. When the drag icon isn't drawn like the list's row (a card
dragged onto a backlog list), `set_drop_icon` gives its picture and size: the gap opens
where the icon's middle is, and the dropped item flies from the icon's box, crossfading
from the icon into its row (cross, or the animator's `content-fade` mode when it has one).
The animator's `size-mode` says how the row is sized on the way from the icon's box to the
gap: cut to the box (`clip`, the default), laid out at the box's size (`reflow-all`), or
scaled into it (`scale`, with `scale-fit`; `move-as-picture` for a texture), as in [the
container guide](animated-container.md#listanimator-a-stock-list-view-animated). Reduced
motion crossfades, animations off jump, as for a container.

In a list with sections the gap joins the section it is in: with a section sorter (and
the default order) the one the sorter puts the item in, or one of its own; where the
pointer places it, the section of the row before it (the first section at the start).
`set_drop_sections` changes that for a list view with headers: `DropSections::Headers`
passes a header like a row (before a header's middle the gap ends the section above,
past it it starts the header's section), and `DropSections::Open` also opens a section
of its own, with a header of its own (the header factory's, or the stand-in header
factory's): before the first header's middle, and between two sections once the box's
middle is past the last row of the section above. `drop_section` says which
(`Previous`, `Next`, `Own`); on the drop the app puts the item there (for `Own`, a new
list in its `GtkFlattenListModel`, a new section key), and the new section's header
takes the gap's place.

When the list's factory can't bind a stand-in (relm4's typed views take every item for
their own type; a `bind` with side effects, such as loading a picture or counting rows),
give the animator a factory of its own for the gap's row: `set_stand_in_factory` (a
`GtkSignalListItemFactory`, or a `GtkBuilderListItemFactory` from a `.ui` template; the
`stand-in-factory` property). The stand-in can then be any object, and the list's
factory gets only its own items, `bind` and `unbind` in pairs, its row widgets back as
it left them when the list view recycles a row between the gap and an item. Its row gives
the gap its size and is kept empty like any gap. The list's sorters and filters still
see the stand-in (they place it). A list with sections whose header factory can't bind
it either sets `set_stand_in_header_factory` for the header of a section the stand-in
starts. While a stand-in factory is set, the list view's `factory` is the animator's,
handing every other row to the app's (as its `model` is the animator's); `None` gives
the app's back. The `board` demo's backlog does this.

```rust
use gtk::{gdk, gio, glib, prelude::*};
use gtk_smth::ListAnimator;

/// What the drag carries: a type only this app knows.
#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "MyAppItemDrag")]
pub struct ItemDrag(pub glib::Object);

/// Drops on the list view `animator` runs, over `store` (of `gtk::StringObject`s): its
/// rows part where the item would land, and the item flies into the gap. `hotspot` is
/// where the pointer holds the dragged row (from the drag source).
pub fn list_drops(animator: &ListAnimator, store: &gio::ListStore, hotspot: (f64, f64)) {
    let target = gtk::DropTarget::new(ItemDrag::static_type(), gdk::DragAction::MOVE);
    let a = animator.clone();
    target.connect_enter(move |_, x, y| {
        // A stand-in the list's factory can bind; its row is kept empty while it holds
        // the gap. (With a drag icon that isn't the row, a card, say: set_drop_icon.)
        let stand_in = gtk::StringObject::new("");
        if a.begin_drop(&stand_in, x, y, hotspot) { gdk::DragAction::MOVE } else { gdk::DragAction::empty() }
    });
    let a = animator.clone();
    target.connect_motion(move |_, x, y| {
        a.drop_motion(x, y);
        gdk::DragAction::MOVE
    });
    let a = animator.clone();
    target.connect_leave(move |_| a.cancel_drop());
    let (a, store) = (animator.clone(), store.clone());
    target.connect_drop(move |_, value, _, _| {
        let Ok(ItemDrag(item)) = value.get::<ItemDrag>() else { return false };
        // Into the store where the gap is: it flies from where it was let go.
        a.finish_drop_with(|position| store.insert(position, &item)).is_some()
    });
    // On the animator: x and y are in its coordinates, as begin_drop takes them.
    animator.add_controller(target);
}
```

A drag out of a list is the app's `GtkDragSource` on the row; for a cancel,
`DragReturn::departure()` and `expect(&item)` put it back with a flight.

`DragReturn` follows the pointer over every window of the app, so a drag cancelled over
another of its windows flies back from where it was let go there (from outside the
window, if that place is outside it); windows don't know where they are on screen, so it
works out where the other window sits as the pointer crosses into it.

**Dropped on nothing** (a tab torn off into a window of its own, say). On X11 a cancel
says why: `NoTarget` for a drop where no window is, `UserCancelled` for Escape. On Wayland
every failed drag is the same `cancelled` event (GDK reports `Error`), and nothing in the
protocol tells Escape from "dropped nowhere". GNOME's compositor has one signal, the one
`GtkNotebook` uses for detaching tabs: a drag that offers `application/x-rootwindow-drop`
and is let go over no window ends as a drop the compositor took.
`DragReturn::with_drop_on_nothing(&content)` adds that format, and
`dropped_on_nothing()` says, in `dnd-finished`, whether it was asked for:

```rust
let back = gtk_smth::DragReturn::new(column, x, y, hotspot, size);
let content = back.with_drop_on_nothing(&gdk::ContentProvider::for_value(&value));
// gdk::Drag::begin(.., &content, ..); back.track(&drag);
// dnd-finished, not taken by the app: back.dropped_on_nothing() → a new window,
//   otherwise put the child back (a GTK window took the format and did nothing).
// cancel: NoTarget (X11) → a new window, anything else → put it back.
```

Over a window it changes little: every `GtkWindow` (this app's or another GTK app's) takes
that format where nothing else takes the drag and does nothing with it, so a drop there
ends in `dnd-finished` instead of `cancel`; other windows still refuse it. Other
Wayland compositors never ask for it, and there "dropped nowhere" stays a cancel that
puts the child back (libadwaita's tab bar has the same limit).

The desktop counts as "no window" only when nothing draws it as a window. Ubuntu's
Desktop Icons NG extension (`ding@rastersoft.com`) draws the desktop's icons in a GTK
window, so a drop on the desktop there is a drop on another app's GTK window: it takes
the format and does nothing, Wayland doesn't say which client took it, and the child
flies back instead of opening a window. `GtkNotebook`'s detach behaves the same. Without
such an extension (and on the top bar) the desktop drop opens a window.

**Give the drag a content type of your own.** What the drag offers decides who can take
the child away. A plain string (`ContentProvider::for_value(&"card".to_value())`) is
offered to every app as `text/plain`, so dropping the card into a text editor or a
terminal ends the drag as a success and the card is gone. Offer a type only your app
knows instead, and have the drop targets ask for that type: a boxed type (or a GObject
subclass) has no serializer, so it never turns into a mime type on the drag offer;
other apps see nothing they can accept, while a drop in your own process, in any of its
windows, gets the value directly (GDK hands a local drag's content over without a round
trip, on Wayland and on X11). The `board` and `tabs` demos do this:

```rust
#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "MyAppCardDrag")]
struct CardDrag(glib::Object); // whatever the drop needs: the item, an id

// drag-out handler:
let content = gdk::ContentProvider::for_value(&CardDrag(item.clone()).to_value());
// each column:
let drop = gtk::DropTarget::new(CardDrag::static_type(), gdk::DragAction::MOVE);
drop.connect_drop(|_, value, _, _| value.get::<CardDrag>().is_ok_and(|CardDrag(item)| /* take it */ true));
```

Only if the app really wants to export the item (a card as text into a mail, say), add
the text as a second format with `ContentProvider::new_union` and decide what a drop
elsewhere means for the source (a copy, `DragAction::COPY`, rather than a move that
deletes the card).
