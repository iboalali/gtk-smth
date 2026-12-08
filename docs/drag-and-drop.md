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

**Lists.** A stock list view run by a `ListAnimator` has no `begin_drop`: a list view
can't make room for a stand-in widget (only the app can, with an item of its own in the
model). A drop into one flies the item from where it was let go: in the list's
`GtkDropTarget`, `Departure::from_bounds(&list, rect, picture)` at the dropped box (in
the list's coordinates), then `expect(&item)` (or the animator's `arrive_with`), then
insert the item; the rows glide apart as it lands. A drag out of a list is the app's
`GtkDragSource` on the row; for a cancel, `DragReturn::departure()` and `expect(&item)`
put it back the same way.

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
