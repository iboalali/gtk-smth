# gtk-smth

Smooth GTK: animation and performance for the GTK4 / libadwaita / relm4 stack. Animated
layout changes that can be retargeted mid-flight, and the work underneath that keeps them
smooth on low-end hardware, down to a [Pango shaping cache](shaping-cache.md) published
as a fork, [iboalali/pango](https://github.com/iboalali/pango).

What's left: [TODO.md](TODO.md). Changes per version: [CHANGELOG.md](CHANGELOG.md).

License: LGPL-2.1-or-later (see [COPYING](COPYING)).

## What's here

A Cargo workspace:

| Path | What |
|---|---|
| [gtk-smth/](gtk-smth/) | The library, crate `gtk-smth` (`gtk_smth`): `AnimatedContainer`, a container that animates its children to wherever its layout puts them, with the stock-container behaviour of `GtkFlowBox` ([parity table](#prototype-results)); the layout objects (`AnimatedLayoutManager` and the built-in `GridLayout`, `FlowLayout`, `ListLayout`, `MasonryLayout`, `FeaturedLayout`, `PaneLayout`, `TabStripLayout`); children that fly from one container to another (`Departure`, `move_child_to`, `TransitionLayer` to draw them above every clip); shared element transitions between screens (`SharedElement`, `SharedTransition`), container transforms among them (a row or a button opening into a page: `SharedMode::Bounds`, `ContainerTransform`), and children with expensive layout moved laid out once and scaled (`SizeMode::Scale`, `move-as-picture`); `ListAnimator`, which animates a stock `GtkListView` / `GtkGridView` from outside for long lists; the springs on their own (`gtk_smth::spring`) and timed curves next to them (`gtk_smth::timed`: Material 3's easing, the emphasized path, additive retargeting); motion presets, reduced motion (crossfades) and the frame-pacing clock (`gtk_smth::motion`); relm4 support behind the `relm4` feature; `FastLabel`, a measuring stick for text cost |
| [demos/](demos/) | Crate `gtk-smth-demos`: the tile demos (stock libadwaita vs `AnimatedContainer`, relm4, a list model), the panes demo, a board whose cards fly between columns, a photo gallery with shared element transitions, a mail list whose rows open into pages (container transforms), a page of expensive children (long documents) with a mode switch, the springs-and-curves demo (every easing preset plotted and played, slow first frames on purpose), a long list (5000 rows) in an animated stock list or grid view, the Pango benchmarks and the scripted runs. How to run them, the container's features and the layout interface in detail: [demos/README.md](demos/README.md) |
| [shaping-cache.md](shaping-cache.md), [pango-patches/](pango-patches/) | The Pango shaping cache, published as the [fork](https://github.com/iboalali/pango) |
| [shared-elements.md](shared-elements.md), [shared-element-design.md](shared-element-design.md) | Research for shared element transitions, and the design, with what was built and how it differs (phases 0 to 3: explicit transitions, following a navigation view, the container transform) |

## Using it in an app

Add the library as a git dependency pinned to a tag, with the GTK, libadwaita and relm4
feature levels your app uses (the library itself asks only for GTK 4.14):

```toml
[dependencies]
gtk-smth = { git = "https://github.com/iboalali/gtk-smth", tag = "v0.1.0" }
# with relm4: features = ["relm4"]
gtk = { package = "gtk4", version = "0.11", features = ["gnome_50"] }
adw = { package = "libadwaita", version = "0.9", features = ["v1_9"] }
relm4 = { version = "0.11", features = ["gnome_50", "libadwaita", "macros"] }
```

```rust
use gtk::prelude::*;
use gtk_smth::prelude::*;
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, MasonryLayout};

let container = AnimatedContainer::new();
let masonry = MasonryLayout::new();
masonry.set_columns(3);
container.set_layout(masonry.upcast_ref::<AnimatedLayoutManager>());
container.set_reorderable(true);
container.append(&gtk::Label::new(Some("One")), ChildLayout::default());
container.append(&gtk::Label::new(Some("Wide")), ChildLayout { columns: 2, ..Default::default() });
scrolled_window.set_child(Some(&container));
```

With relm4, `AnimatedContainer` is a factory view: `FactoryVecDeque::builder().launch(AnimatedContainer::new())`,
and each component's `Position` is its `ChildLayout`. A spring on its own, for a custom-drawn
canvas:

```rust
let zoom = gtk_smth::spring::SpringAnimation::new(&drawing_area, 1.0_f64);
zoom.set_precision(0.0005);
zoom.connect_value_changed(glib::clone!(#[weak] drawing_area, move |_| drawing_area.queue_draw()));
zoom.animate_to(2.0); // again mid-flight: it turns around, keeping its speed
```

A timed curve works the same way, for transitions a design specifies by duration and easing
(Material 3's tokens are in `gtk_smth::motion`). The container and `ListAnimator` can run
on one too, instead of their springs:

```rust
use gtk_smth::motion::DurationToken;
use gtk_smth::timed::{Easing, TimedAnimation, TimedParams};

let emphasized = TimedParams::new(DurationToken::Long2.seconds(), Easing::EMPHASIZED);
let offset = TimedAnimation::new(&drawing_area, 0.0_f64);
offset.set_params(emphasized);
offset.animate_to(240.0); // a new target mid-flight adds a curve on top: no jump, no jolt
container.set_timed(Some(emphasized)); // or `timed-duration` / `timed-easing` in a .ui file
```

Drag to reorder keeps the container's reorder spring even with a timed curve set: the
children making room and the drop follow the pointer, which a fixed duration can't. A
layout can bring its own timing (`motion()`, used while the container's `layout-motion` is
on): `TabStripLayout` times everything like libadwaita's tab bar, 200 ms of `ease` and 250
ms for reorders, drags included. Setting a spring or a timed curve on the container turns
`layout-motion` off, so the app's choice wins.
`timed-easing` names a preset; a curve set from code that is none of them reads `custom`
(read only).

Everything follows the desktop's motion settings: with reduced motion the container and
`ListAnimator` crossfade instead of moving (a re-layout caused by a resize alone, such
as a grid getting another column count, changes at once), with animations off they change
at once. Time
starts with the first frame that shows a change, so a slow first frame (building many
widgets, decoding a picture) doesn't make an animation skip its start.

A child that moves to another container flies there from where it was, drawn above both
(put a `TransitionLayer` around the window's content, so scrolled windows and pages on
the way don't cut it off), and keeps its speed if it is sent on mid-flight. Between two
`AnimatedContainer`s it needs nothing more than the move; with bound models, moving the
same item object from one model to the other does it:

```rust
let layer = gtk_smth::TransitionLayer::new();
layer.set_child(Some(&content)); // the columns, in their scrolled windows
window.set_content(Some(&layer));

todo.move_child_to(&card, &done, 0); // or todo.remove(&card); done.append(&card, ...)
gtk_smth::Departure::remember(&widget); // leaving a plain GtkBox: remember where it was
sidebar.remove(&widget);
done.append(&widget, ChildLayout::default()); // flies from the sidebar
```

Flying is the default; the receiving container can turn it off (`accept-arrivals`: what
comes in grows in like a new child while the old place fades out), and one move can opt
out with `Departure::forget(&card)` between the removal and the insertion.

Every layout can hand a dragged child over to a drag and drop: with the container's
`can-drag-out` on (it stays when the layout is swapped; the layout decides where "out"
is, and a tab strip never lets a pinned tab go), a drag well past the container ends in
its `drag-out` signal, where the app starts a `gdk::Drag` and takes the child away (no
picture is left behind; the drag icon carries it). Over another container, in the same
window or another one, `begin_drop` from a `GtkDropTarget` makes room where it would
land, the others glide apart, and `finish_drop` (or `finish_drop_with`, for a bound
model or a relm4 factory) keeps it there, settling from where the pointer let it go. The
stand-in that holds the gap is invisible to screen readers too. A cancelled drag (Escape,
dropped nowhere, a refused drop) flies the child back into its place from where the
pointer let it go (`DragReturn`), and GTK's own cancel animation doesn't run on top:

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
ends in `dnd-finished` instead of `cancel`; other windows refuse it as before. Other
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

A child whose layout is expensive (a long document, markdown rendered into many labels)
can move laid out once at its final size and scaled into its moving box, like Compose's
`ScaleToBounds`, instead of being laid out at every in-between size;
`move-as-picture` draws it as a texture while it moves:

```rust
let item = container.append(&document, ChildLayout::default()).unwrap();
item.set_size_mode(gtk_smth::SizeMode::Scale); // just this child; or the container's size-mode
item.set_scale_fit(gtk_smth::ScaleFit::FillWidth);
item.set_move_as_picture(true);
```

A long list stays a stock `GtkListView` (or `GtkGridView`), so GTK keeps creating widgets
only for the visible rows, scrolling, selecting and reporting it to screen readers;
`ListAnimator` makes its model changes glide:

```rust
let selection = gtk::MultiSelection::new(Some(filter_model));
let list = gtk::ListView::new(Some(selection), Some(signal_factory)); // a GtkSignalListItemFactory
let scrolled = gtk::ScrolledWindow::builder().child(&list).build();
let animator = gtk_smth::ListAnimator::new();
animator.set_child(Some(&scrolled));
animator.set_list(Some(&list)); // wraps the list's model in a pass-through ListAnimatorModel
// put `animator` where the scrolled window would go
```

With relm4, pass a `TypedListView`'s or `TypedGridView`'s `view` to `set_list`. What it
can't do (and why a virtualized `AnimatedContainer` may still be needed for some apps) is
in [TODO.md](TODO.md).

The API docs: `cargo doc -p gtk-smth --features relm4 --open`. They start with an overview
and both examples in full. In `.ui` files the types are `SmthAnimatedContainer`,
`SmthAnimatedContainerItem`, `SmthGridLayout`, ... (call `gtk_smth::init()` before building).

Requirements: GTK ≥ 4.14 and gtk4-rs 0.11 (any feature level up to `v4_22` / `gnome_50`);
libadwaita isn't needed by the library; relm4 0.11 with the `relm4` feature. Rust ≥ 1.92
(gtk4-rs 0.11's minimum), ≥ 1.93 with the `relm4` feature (relm4 0.11's).
One behaviour needs a newer GTK: a screen reader is told that focus moved to a canvas
box (`SharedBounds`) only with GTK ≥ 4.18; with 4.14–4.16 the box is still reachable
but the move isn't announced (the function is looked up at run time).

**Versions.** Releases are git tags (`v0.1.0`, ...), listed in [CHANGELOG.md](CHANGELOG.md).
While the version is 0.x, a breaking change bumps the minor version (0.1 → 0.2) and
everything else the patch version (0.1.0 → 0.1.1), as Cargo reads 0.x versions: pin a tag
and read the changelog before moving to a new minor version. Items marked `#[doc(hidden)]`
and `gtk_smth::__private` are for this repository's demos and tests, not part of the API.

### Shared element transitions

An element (a photo, a title) that is on two screens moves from its place on one to its
place on the other instead of the old view cutting to the new one. Wrap each end in a
`SharedElement` with the same key, under one `TransitionLayer`. With libadwaita's
`AdwNavigationView`, tell the layer which view to follow and push:

```rust
use gtk_smth::{ScaleFit, SharedElement, TransitionLayer};

let layer = TransitionLayer::new();
layer.set_child(Some(&nav_view));            // both pages are under it
layer.set_navigation_view(Some(&nav_view));

let tile = SharedElement::new("photo-42");   // in the grid, on the root page
tile.set_child(Some(thumbnail));
let hero = SharedElement::new("photo-42");   // on the detail page: the same key
hero.set_child(Some(picture));
hero.set_scale_fit(ScaleFit::Cover);

nav_view.push(&detail_page);                 // the photo flies with the page
```

The elements move on the view's own progress: in step with the page sliding in, under
the fingers of a swipe back, back to the detail page if the swipe is let go early. (The
library doesn't link libadwaita: the view is found by its type name, and its progress is
read from how far it has slid its page.) Anywhere else (a `GtkStack`, a revealer, a
panel), begin the transition yourself, then change what is shown:

```rust
let transition = layer.begin_transition_for(["photo-42"]); // remembers where it is…
stack.set_visible_child_name("detail");                    // …and flies to where it is now
```

The element is laid out once, at its final size, and scaled into the moving box (or
clipped: `SharedResize::Clip`), drawn above both pages by the layer, live; content with
text is drawn from a picture of it whenever the layer has one that is up to date, and
`picture` set to `always` flies a picture from the start (`never`: always live). Beginning another transition mid-flight (or the
navigation view turning around) turns the elements around from where they are, with
their speed. `transition.seek(progress)` follows an app's own gesture,
`finish(commit, velocity)` lets go of it. A target that isn't there yet, or is
`postponed` (its picture still loading), is waited for. Keys can be names, model items
(`key-item`, for list rows) or both. Reduced motion crossfades in place.

What it costs (the `gallery` demo's benchmark on the reference laptop, GTK's GPU
renderer, CPU time per frame of a navigation, four interleaved rounds, the machine
shared with a VM): 2.5–3.0 ms without shared elements, 0–0.2 ms more with the photo
flying, and never a layout of the flying content. Text is what costs: each label scaled
live is drawn again at every size, so all five of the gallery's elements (three labels)
always live are 0.7–1.3 ms more. Pictures take that away: a picture of an element is one
rendering (1–2.5 ms) and stays good until the element is drawn again, so the way back
costs none. By default text flies from a picture only when one is there: taken after
the element has landed, or on the way a little per frame, never in a frame that would
wait for it (five elements: 0.4–0.6 ms more than no elements). With `picture` `always`
five elements are 0.2–0.4 ms more. With the Cairo renderer the navigation costs the
same with and without the elements (17–20 ms a frame).

**Container transforms.** A list row that opens into its page, or a button that becomes
an editor, isn't one thing in two places: the two ends look nothing alike. Put both in
`Bounds` mode and one rounded box goes from the row's box to the page's with both
contents in it, the one fading into the other, above a scrim and with a shadow around
it:

```rust
use gtk_smth::{ContainerTransform, FadeMode, SharedElement, SharedMode};

let row = SharedElement::new("message-42");     // the row's card, in the list
row.set_mode(SharedMode::Bounds);
row.set_radius(12.0);                           // its corners, as its CSS draws them

let page = SharedElement::new("message-42");    // around the whole page it opens
page.set_mode(SharedMode::Bounds);
page.set_container(ContainerTransform::default().with_fade(FadeMode::Through));

nav_view.push(&message_page);                   // the row opens into the page
```

The look is the larger end's `container`: the fade (`in`, `out`, `cross`, `through`),
how the contents are fitted into the box (by `width`, by `height`, `auto`), the scrim
(`clear_scrim()` for none),
the shadow, a colour of its own behind the contents, and the part of the way each of
them takes (`ProgressRanges`); the defaults are Material's. All of it is a function of
how far open the box is: a pop is the push in reverse, a swipe back scrubs it, and a
turn in the middle goes on from the look it has. Following a navigation view, a
transform that is the whole page takes the place of the view's slide (the list stays
where it is under the scrim). For an app's own transitions
(`begin_transition_for`), `ContainerTransform::material_curve()` is Material's motion,
300 ms on the emphasized curve; the screen that opens has to be shown above the one it
opens from (an overlay, not a stack page that replaces it) for the list to be seen
under the scrim. Text in the two contents is drawn from pictures taken in the first
frame. What it costs (the `mail` demo's benchmark, same machine, four interleaved
rounds; the navigation without shared elements 2.3–2.4 ms a frame): 0.0–0.3 ms more,
0.2–0.5 with both contents drawn all the way (`in`), and 2.7–3.5 ms more with
`picture` `never` (two screens of text scaled live). With the Cairo renderer the
shadow costs: 9.5–10.1 ms a frame against 7.2–7.9 without the transform, and 7.0–7.5
with the scrim and the shadow left out.

**In a list.** A row of a `GtkListView` or `GtkGridView` (with or without a
`ListAnimator`), or a cell of a `GtkColumnView` (made by a column's factory), is an end
like any other, with its model item for a key: set it when the factory binds the row
and clear it when it unbinds, because the list view uses the
row's widget for another item as soon as it is scrolled away. Pairing is by key in
every frame, never by widget.

```rust
use gtk_smth::{Resolve, SharedElement};

factory.connect_setup(|_, item| {
    let item = item.downcast_ref::<gtk::ListItem>().unwrap();
    let element = SharedElement::unkeyed();
    element.set_child(Some(gtk::Picture::new()));
    item.set_child(Some(&element));
});
factory.connect_bind(|_, item| {
    let item = item.downcast_ref::<gtk::ListItem>().unwrap();
    let element = item.child().and_downcast::<SharedElement>().unwrap();
    element.set_key_item(item.item().as_ref());        // the item, not the row
});
factory.connect_unbind(|_, item| {
    let item = item.downcast_ref::<gtk::ListItem>().unwrap();
    item.child().and_downcast::<SharedElement>().unwrap().clear_shared_key();
});
// On the page: hero.set_key_item(Some(&photo)) for the item it shows.

// Optional: where an element goes when its row has no widget.
layer.connect_resolve(|_, _key| Resolve::Reveal);      // scroll the list to the row
```

Going back, the element flies to where its row is *now*: scrolled, another widget,
sorted somewhere else. A row that has no widget (the list was scrolled far, the page
went on to another item) is flown to anyway: the layer finds the item in the list's
model, works out from the rows that are built which side and column it is in, and the
element leaves over that edge of the list, cut off by it. Nothing is scrolled.
`Resolve::Reveal` from the layer's `resolve` signal scrolls the list to the row instead
and lands in it (`ScrollTo { list, position }` when the app knows where; `Wait` when it
scrolls itself; `Widget` and `Bounds` for a place that isn't an element; `Lost` for
nowhere). An item that is gone from the list doesn't fly: following a navigation view
the page leaves with it as it would without shared elements, and in an app's own
transition it fades out (`TransitionLayer::set_fallback`: `RiseAndFade` or `Fade`). A
row widget that is given another item in the middle of a flight draws that item at
once and the flight goes on to the key's new place. The keyboard focus is where
libadwaita puts it, with or without the layer. What it costs (the `long-list` demo,
5000 rows, same machine, four interleaved rounds, the frames of the navigation; 1.8–1.9
ms without shared elements): 0.1–0.4 ms more for an element of a row, 0.1–0.5 over the
edge to a row that isn't built, 0.2–0.7 and one long frame with `Reveal` (the list
view builds its rows), 0.3–0.6 for a row that opens as a container.

**On a canvas.** An item a widget draws itself (a shape on a canvas, a bar of a chart)
is an end too: `TransitionLayer::register_bounds` takes its box in the widget and a
drawing of it (a render node, its top left corner at 0, 0; without one the box is a
place the other end's content flies into) and gives a handle. Keep the handle while
the item is there, `update` it when the item moves or changes, and leave the item out
of the drawing while the layer draws it elsewhere (`element-hidden`, or the handle's
`is_hidden`). The flight follows the box wherever it moves in the meantime.

```rust
use gtk_smth::{Rect, SharedMode};

let shape = layer.register_bounds("shape-7", &canvas, Rect::new(40.0, 60.0, 64.0, 64.0), Some(&drawing));
shape.element().set_mode(SharedMode::Bounds);       // it opens into a page
shape.element().set_radius(12.0);
let c = canvas.clone();
layer.connect_element_hidden(move |_, _key, _hidden| c.queue_draw());
// In the canvas's draw: skip the item while shape.is_hidden().
// When it moves: shape.update(new_rect, Some(&new_drawing)). Dropping it takes it away.
```

The signal comes while the layer draws, before the canvas is drawn, so the canvas
leaves the item out of the very frame the flight starts in: queue a draw there and
nothing else. What it costs (`springs`, a box opening into a whole page): what any
container transform costs (within the budget with the GPU renderer; over with Cairo,
the scrim and the shadow); keeping the handles up to date as the items move costs
nothing measurable.

With software rendering (GTK's Cairo renderer) a container transform that opens into
a whole page costs more than with a GPU: its scrim and shadow change pixels all over
the window in every frame, so the whole window is drawn again each frame.
`layer.set_software_effects(SharedEffects::Light)` keeps the shadow from frame to frame
instead of blurring it again (a few pixels differ by a few steps of 255); it changes
nothing with a GPU renderer, and the full look is the default.

Into and out of libadwaita's dialogs too: a window made with `SmthApplicationWindow`
(or `SmthWindow`, or a window subclass of the app's own that calls
`TransitionLayer::snapshot_window` after its snapshot) draws a photo flying into a
details dialog above the dialog, in step with the dialog's own opening, closing and
swipe down. Nothing else is needed: an element in the dialog with the key of one on the
page.

**In a `.ui` file.** Every setting is a property, so a `.ui` file (or Blueprint, which
writes the same XML) declares shared elements like any widget. Call `gtk_smth::init()`
once before building one (it registers the `Smth` types). The layer names its
navigation view by `id`; a list item template binds each row's `key-item` to its item
(a recycled row takes the new item's key, an unbound one has none), and the page's
element is bound to whatever says which item is open:

```xml
<object class="SmthTransitionLayer">
  <property name="navigation-view">nav</property>
  <child>
    <object class="AdwNavigationView" id="nav">
      <!-- In the grid's GtkBuilderListItemFactory template: -->
      <!--   <object class="SmthSharedElement">                                     -->
      <!--     <binding name="key-item"><lookup name="item">GtkListItem</lookup></binding> -->
      <child>
        <object class="AdwNavigationPage">
          <property name="tag">photo</property>
          <property name="child">
            <object class="SmthSharedElement">
              <property name="scale-fit">cover</property>
              <binding name="key-item"><lookup name="opened" type="MyWindow"/></binding>
              <child><object class="GtkPicture"/></child>
            </object>
          </property>
        </object>
      </child>
    </object>
  </child>
</object>
```

The container transform's whole look is properties too (`mode`, `fade-mode`, `fit-mode`,
`radius`, `scrim`, `elevation`, `container-color`, and its progress ranges,
`fade-range-start` to `shape-mask-range-end`); a colour can't be unset in a `.ui` file,
so `rgba(0,0,0,0)` is none (no scrim). `SmthApplicationWindow` and `SmthWindow` can be
named in a file and be the parent of an app's composite template
(`<template class="MyWindow" parent="SmthApplicationWindow">`, `ParentType =
SmthApplicationWindow`; `prelude::SmthApplicationWindowExt` has `set_content` for the
subclass), so flights into dialogs need nothing else.

**With relm4.** The widgets fit `view!` as they are, and with the `relm4` feature a
widget nested in an element, the layer or the windows is their child (their content),
as for `adw::Bin`:

```rust
view! {
    gtk_smth::SmthApplicationWindow {
        #[name = "layer"]
        gtk_smth::TransitionLayer {
            set_navigation_view: Some(&nav),
            #[name = "nav"]
            adw::NavigationView {
                add = &adw::NavigationPage {
                    set_tag: Some("photo"),
                    #[wrap(Some)]
                    set_child = &gtk_smth::SharedElement {
                        set_scale_fit: ScaleFit::Cover,
                        #[watch]
                        set_key_item: model.opened.as_ref(),   // keyed before the push
                        gtk::Picture { #[watch] set_paintable: Some(&model.texture) },
                    },
                },
            },
        },
    }
}
```

A factory component keys its root from its model (`#[watch] set_key:
Some(format!("card-{}", self.id))`); a `TypedListView` or `TypedGridView` row keys
itself in `RelmListItem::setup` with `element.bind_list_item(list_item)`, which follows
the rows as they are recycled and makes relm4's item (in the view's model) the key, so
the way back to a row that has no widget goes over the list's edge as for any list. An
app's own transition is begun in `update_with_view` before the change it animates, kept
in the model for the messages that drive it (`seek`, `finish`), and its end comes back
as a message from `connect_finished`. (The transition itself doesn't go into a message:
relm4 wants messages that can cross threads, a factory's forwarded output for one, and
a `SharedTransition` lives on the main thread.)

Neither costs anything per frame: a binding or a `#[watch]` sets a key when the app
changes what is open, and the layer's work in a flight is the same whoever built the
elements. The `declarative` demo, one app built from a `.ui` file, with relm4 and in
Rust, measures the same for the three (CPU per frame of a photo opening, an album
opening as a container transform and the details dialog, GL and Cairo, interleaved
rounds: the median difference to the Rust build between −0.3 and +0.13 ms, inside the
spread between rounds; nothing drawn and 0.1–0.2 ms of CPU a second while idle).

The `gallery`, `mail`, `long-list`, `columns`, `springs` and `declarative` demos show all
of it; the design, and what was built and measured, is in
[shared-element-design.md](shared-element-design.md).

## Research

The rest of this page is the original research. It calls the container by its current
name, `AnimatedContainer` (it was `AnimatedGrid`, then `AnimatedLayout`); paths point to
the current crates.

**Goal:** change a layout (move, resize, reorder or show/hide widgets), animate from the old
state to the new one, and allow the target to change while an animation is still running.
The animation then has to head for the new target from where it is right now, without a jump.
It has to stay smooth on low-end hardware too (see
[Smooth on low-end devices](#smooth-on-low-end-devices)).

Status: research done, first prototype in `prototype/` (2026-12-01; now the [library](gtk-smth/) and the [demos](demos/)). Checked
against GTK 4.22.4 and libadwaita 1.9.1 (installed on this laptop).

## What the goal needs

Every framework that does this well solves the same three problems:

1. **Know the target layout.** Run layout with the new state to get each widget's final
   position and size, before anything is drawn there.
2. **Draw the in-between state.** Each frame, show each widget somewhere between where it was
   and where it is going.
3. **Retarget mid-flight.** When the state changes again, start the new animation from the
   current *drawn* position **and its current velocity**. Keeping the velocity is what makes a
   retarget look smooth. Without it the widget stops dead and changes direction.

Point 3 is why springs are the right default. A spring is defined by physics, not by a
duration and a curve, so "start from here, at this speed, towards there" is its normal input.
A timed curve (ease-in-out over 300 ms) has no good answer to that question.

## Reference frameworks

| Framework | Target layout | In-between state | Retarget mid-flight |
|---|---|---|---|
| **Jetpack Compose** (`LookaheadScope`, `Modifier.animateBounds`, `approachLayout`) | A *lookahead* layout pass computes the final layout first | An *approach* pass lays the widget out at the interpolated size and position each frame | `Animatable.animateTo` continues from the current value and velocity |
| **Framer Motion** (`layout` prop) | Real DOM layout is applied straight away | FLIP: the element is drawn with a transform that makes it look like it is still at the old spot, and the transform animates to identity | Starts from the current drawn bounds. Velocity handling has changed between versions |
| **SwiftUI** (`withAnimation`, `matchedGeometryEffect`) | The layout system computes the new layout | Interpolated per frame by the framework | Springs are the default since iOS 17 and keep velocity when retargeted |
| **Android Views** (`TransitionManager.beginDelayedTransition`, `ChangeBounds`) | Captures bounds before and after the change | Animates real bounds | Weak: a new transition mostly restarts from current bounds, with no velocity |
| **Clutter** (GNOME Shell, `ease` / implicit transitions) | Property is set; Clutter animates to it | Interpolated property | Changing the property mid-flight retargets from the current value |

**Best reference: Jetpack Compose**, for the model (lookahead + approach) and its API shape. Use
Framer Motion's FLIP / "layout projection" as the cheap drawing trick, and libadwaita's springs
for the physics. Clutter is worth reading because it is GNOME code with the same object model
(GObject) and already does implicit retargeting.

### Compose in more detail

- `LookaheadScope { … }` makes every layout inside it run twice: a lookahead pass that finds
  the destination layout, then an approach pass that decides what is actually shown.
- `Modifier.approachLayout` (stable) is the low-level hook for the approach pass. It gets the
  lookahead size and position and can measure and place at anything in between.
  `isMeasurementApproachInProgress` / `isPlacementApproachInProgress` say when it is done.
- `Modifier.animateBounds(lookaheadScope)` is the high-level version: it animates position and
  size changes inside the scope, using a `BoundsTransform` to choose the animation spec.
  It was added as `@ExperimentalSharedTransitionApi`; check whether it is still experimental.
- Shared element transitions (`SharedTransitionLayout`, `Modifier.sharedElement`) are built on
  the same machinery.

## What GTK4 and libadwaita have today

**GTK4**

- No general layout animation. Window resize animations are also missing
  ([gtk#6365](https://gitlab.gnome.org/GNOME/gtk/-/issues/6365)).
- Only widget-specific transitions: `GtkStack`, `GtkRevealer`. `GtkStack` applies its
  transitions during size-allocate.
- The building blocks are there:
  - `GtkLayoutManager` measures and allocates a widget's children. It can be subclassed and
    swapped in without subclassing the widget.
  - `gtk_widget_allocate (child, width, height, baseline, GskTransform *transform)` lets a
    parent allocate a child at its final size and draw it at another position or scale. This
    is FLIP built into the API.
  - `gtk_widget_add_tick_callback` / `GdkFrameClock` for per-frame updates.
  - `gtk_widget_compute_bounds` / `compute_transform` to read where a widget is drawn now.
- A 2016-era [strawman proposal](https://discourse.gnome.org/t/gtk4-animations-a-strawman-proposal/239)
  for a GTK4 animation API was never shipped. Worth reading for the design discussion.

**libadwaita**

- `AdwAnimation` (base), `AdwTimedAnimation`, `AdwSpringAnimation`, with
  `AdwCallbackAnimationTarget` / `AdwPropertyAnimationTarget`.
- Each animation drives **one double**. A rectangle needs four (x, y, width, height), or one
  progress value 0→1 for the whole layout.
- `AdwSpringAnimation` has what retargeting needs: `value-from`, `value-to`,
  `initial-velocity`, `velocity` (current), and since 1.3 `calculate_value(t)` /
  `calculate_velocity(t)`. Retarget = read `value` and `velocity`, then start a new spring with
  `value_from = value`, `initial_velocity = velocity`, `value_to = new target`.
- Follows the system "reduce animations" setting
  (`follow-enable-animations-setting`, 1.3).
- Its own widgets (`AdwNavigationView`, `AdwCarousel`, swipes) use springs this way.

## Two ways to draw the in-between state in GTK

**A. Transform only (FLIP).** Allocate every child at its final size and position at once.
Pass a `GskTransform` that translates (and scales) it back to its old bounds, and animate that
transform to identity.
- Cheap: no layout work per frame.
- Size changes are drawn as a *scale*, so text and borders stretch during the animation.
  Framer Motion has the same problem and corrects children with counter-scaling, which is
  fiddly.

**B. Real allocation per frame.** Each frame, allocate each child at the interpolated
size and position.
- Content reflows correctly (text wraps, borders stay crisp).
- Costs a child measure/allocate per frame. Only the animated container's children need
  `queue_allocate`, not a full `queue_resize` of the window, because the container's own
  size is already final.

**C. Clip.** Allocate the child once at its final size (or the larger of old and new) and
animate a clip rectangle around it. This is how `GtkRevealer` works.
- Cheap: no layout work per frame, and content neither stretches nor reflows.
- Fits growing and shrinking containers (expanding rows, cards, panels). It doesn't fit a
  widget whose content has to rearrange at the in-between size.

**Proposed: A + C by default, B only when asked for.** Animate position with the transform
and size with a clip, so a frame normally costs no layout at all. Real per-frame allocation
(B) is an opt-in per child, for content that has to reflow while it animates. Compose gives
the same advice: animate in `graphicsLayer` (draw only) where possible and leave layout
alone. See the next section for why.

## Smooth on low-end devices

A low-end device has a weak CPU, a weak integrated GPU, or no GPU (software rendering). At
60 Hz each frame has 16.7 ms for everything. The animation stays smooth if a frame does as
little work as possible and dropped frames don't slow it down.

**Keep layout out of the frame.**
- Layout (measure + allocate) is the expensive part, especially text: every label that
  changes width is re-shaped and re-wrapped by Pango.
- With transform (A) and clip (C), the layout is computed **once** when the state changes.
  Each frame after that only changes numbers in the parent's snapshot.
- Per-frame allocation (B) re-measures every animated child on every frame. Keep it opt-in
  and avoid it for anything holding wrapping text.
- The animated container must not change its own size per frame. That would `queue_resize`
  up to the window and lay out everything. Give it its final size at once and animate its
  look with a clip instead.

**Let GTK reuse what's already drawn.**
- GTK4 keeps each widget's last render node and reuses it when the widget hasn't asked to be
  redrawn. If only the transform a parent passes to `gtk_widget_allocate` changes, the
  child's drawing should be reusable and only the parent re-snapshots. *To verify* in
  `gtk_widget_allocate` (`gtkwidget.c`) and with the GTK Inspector recorder: does a
  transform-only change keep the child's cached node?
- Avoid effects that render to an offscreen buffer each frame: opacity on a widget with
  children, blur, shadows that change size. Fade leaf widgets only, or keep fades short.

**Cheap maths.**
- `AdwSpringAnimation` computes the spring with a formula
  (`adw_spring_animation_calculate_value (t)`), not step-by-step simulation. Cost per frame
  is a few floating-point operations per value, even after retargeting.
- One progress value (0→1) per child is cheaper to manage than four separate values, but
  retargeting each axis separately keeps the velocity right. Benchmark before choosing.

**Time-based, not frame-based.**
- Drive everything from `GdkFrameClock` (tick callback, `gdk_frame_clock_get_frame_time`).
  If a frame is dropped, the next one jumps to the right place; the animation never runs
  slower, and it ends on time.
- Start the animation on the frame after the state change, so the layout pass and the first
  animated frame don't land in the same 16.7 ms.

**Fallback.** When the system's "reduce animations" setting is on, jump straight to the final
layout. `AdwAnimation` does this already (`follow-enable-animations-setting`).

**How to test on a slow machine without one.**
- Software rendering: `GSK_RENDERER=cairo`.
- Slow CPU: pin to one core and cap it, e.g.
  `systemd-run --user --scope -p CPUQuota=25% taskset -c 0 ./app`.
- Measure: GTK Inspector (Ctrl+Shift+D) shows the frame rate and records render nodes per
  frame; Sysprof shows where frame time goes, including GTK's own marks.
- Pass criterion: no dropped frames for a list of ~50 items being reordered and retargeted
  repeatedly, under both limits at once. Also try a real low-end device (e.g. a Raspberry
  Pi or an old laptop) once the prototype works.

## Which layer to build it in

**Start outside both forks.** All the pieces above are public API, so the first prototype can
be a standalone container in Rust (gtk4-rs + libadwaita-rs):

- `AnimatedBox` (or a reusable `AnimatedContainer` layout manager) that wraps a normal layout
  manager (box, grid, flow).
- On every allocate it asks the wrapped layout manager for the target layout (the lookahead
  pass), compares it with what each child currently shows, and starts or retargets one spring
  per child per axis.
- A tick callback updates each child's transform and clip from the current spring values
  (the approach pass) until all springs settle. Per-frame allocation only for children that
  opt in.

Only fork when the prototype hits a wall. Likely walls:

- **libadwaita:** a multi-value spring (animate a rectangle or a transform as one animation)
  and an implicit "animate any property change" API. This is the natural home for the
  container itself once it works.
- **GTK4:** anything that needs to animate *across* containers, like a shared element moving
  from one parent to another, or animating every widget's allocation without wrapping it.
  That needs GTK to remember each widget's previous drawn bounds.
- **relm4:** probably nothing. Relm4's `view!` macro updates widget properties on state
  change. The animated container reacts to the resulting relayout, so relm4 code just puts
  children in an `AnimatedBox`. A relm4 change would only make sense for sugar like a
  `#[animate]` attribute.

## Prototype results

The [demos](demos/) have a tile demo (tiles with text, buttons and a toggle that change
size, reorder and change column count) built twice: `tiles-libadwaita` uses stock
`AdwSpringAnimation` in a `gtk::Fixed`, `tiles-prototype` uses the new `AnimatedGrid` (since generalized into `AnimatedContainer`).
Both retarget mid-flight with the current velocity.

Benchmark: 34 tiles, a shuffle, resize or column change every 120 ms for 6 s, in a headless
GNOME Shell (60 Hz virtual monitor), release build. Two runs per low-end row; the numbers
are noisy, look at the size of the gaps rather than the exact values.

| Setup | libadwaita (stock) | prototype (transform + clip) | prototype (reflow) |
|---|---|---|---|
| GL, full CPU | 57 fps, 20 dropped, 7.1 ms/frame | 58 fps, 17 dropped, **2.9 ms/frame** | 58 fps, 9 dropped, 7.0 ms/frame |
| Cairo, 50% of one core | 12–18 fps, 44–54 ms/frame | **46–57 fps**, 10–17 ms/frame | 38–46 fps, 18–33 ms/frame |
| Cairo, 25% of one core | 5–11 fps, 121–131 ms/frame | 10–17 fps, 50–58 ms/frame | 10–22 fps, 40–94 ms/frame |

ms/frame is wall-clock time from the start of the frame's update phase to the end of
painting, so under a CPU cap it includes time spent waiting for CPU.

Findings:

- **Retargeting works with stock libadwaita too.** `AdwSpringAnimation` exposes `velocity`
  and takes `initial-velocity`, so "new spring from the current value and speed" is enough.
  The weak part of stock libadwaita is not retargeting, it's the cost of drawing the
  in-between layout.
- **Transform + clip is about 2.5× cheaper per frame** than real resizing (both the stock
  variant and reflow mode), because frames do no layout inside the tiles. On the 50% core
  setup that is the difference between smooth and not.
- **At 25% of a core with software rendering nothing is smooth.** Layout is no longer the
  bottleneck there: cairo re-rasterises most of the window every frame because moving tiles
  damage most of it. Getting further needs cheaper drawing, not cheaper layout (next steps).
- **One tick callback beats one animation object per value.** The stock variant runs 4
  `AdwAnimation`s per moving tile, each with its own tick callback and its own
  `set_size_request`/`move` calls. The prototype evaluates all springs in one pass.
- **Clip trade-off is visible.** While a tile grows, its content appears from the top; while
  it narrows, text is cut instead of re-wrapping until the tile settles. Fixed by the
  "reflow text" mode below, now the default.
- **`gtk::Fixed` pitfall.** It measures itself from its children, so tiles moving past the
  right edge widened the scrolled window, which changed the layout width every frame and
  made GTK give up with "layout continuously requested". The stock variant needs
  `PolicyType::External` on the scrolled window. A purpose-built container avoids this.

**Text reflow during the animation** (added later). Compose and macOS re-wrap text while a
box changes size; clip mode didn't. Profiling the prototype's reflow mode showed the cost
is not text layout (0.9 ms vs 0.2 ms per frame) but painting: a child whose size changes
is re-snapshotted completely (4.6 ms of snapshot per frame for 34 tiles, ~0.14 ms per tile),
while a child that only moves or is clipped keeps its cached render nodes (0.5 ms). That
also answers the old question: yes, a transform-only change reuses the child's drawing.

The prototype got three size modes; reflow text was the default at first (but see the
settle jump below, which made **exact** the default):

| Mode | What happens | GPU, full CPU | Cairo, 50% of one core |
|---|---|---|---|
| Clip | size is a clip; text re-wraps only at the end | 1.7 ms/frame | 57 fps, 16 dropped |
| Reflow all | real width and height every frame | 6.7 ms/frame | 35 fps, 146 dropped |
| **Reflow text** | real width in 12 px steps, staggered per tile; height on the clip | **4.2 ms/frame** | **48 fps, ~73 dropped** |
| (stock libadwaita) | real width and height every frame | 6.1 ms/frame | 24 fps, 222 dropped |

Reflow text: wrapping depends only on width, so height changes stay on the cheap path. The
real width changes in 12 px steps (rounded up, with the clip drawing the exact edge); text
only re-wraps between words anyway, and 12 px is the tile padding, so the clip never cuts
content. Each tile's step grid is offset so they don't all re-snapshot in the same frame.
This benchmark is the worst case (a column change every 480 ms keeps every tile changing
width); on this laptop's GPU it stays far inside the 16.7 ms of a 60 Hz frame.

**Drag to reorder** (added after the first results): both variants. Under the 50%-core,
software-rendering setup, a scripted 2.4 s drag across the grid ran at 56 fps with 53
dropped frames and 15.6 ms/frame on stock libadwaita, against 60 fps, 10 dropped and
8.3 ms/frame on the prototype. With the GPU and full CPU both are smooth.

**FastLabel: text that re-wraps cheaply** (added later). Turning parts of a tile off one at
a time showed the body label was ~85% of the re-snapshot cost of a resized tile. A
micro-benchmark ([demos/examples/pango_cost.rs](demos/examples/pango_cost.rs)) put
the cause in Pango: a new width on a `PangoLayout` re-itemizes and re-shapes the whole text,
**~100 µs** for a 150-character paragraph, while drawing it costs ~4 µs and the same width
again ~0.1 µs. Compose avoids this the way Android's `PrecomputedText` does: shape once, and
on a width change only re-run line breaking. `FastLabel` does the same for the demo: it
shapes the text once as one line, keeps each word's x range, breaks lines with arithmetic,
draws each line as a clipped slice of the one shaped line, and builds that line's render
node once. Limits: left-to-right only, breaks after whitespace only (Pango's break table
isn't in the Rust bindings), no selection or markup.

This is a real finding for the "which layer" question: **continuous text reflow is cheap
only if shaping is cached across widths**. GTK/Pango don't do that today; a `GtkLabel`
(or Pango) that keeps the shaped runs and only re-breaks lines would make every resizing
animation with text cheaper, in any container.

**Layout variants** (added later): the container became `AnimatedContainer`, which animates
to whatever rectangles a layout function returns. The demo now has Grid, List, Masonry
(content heights, shortest column) and Featured (starred tiles large on top), shared by
both binaries. Switching layout mid-animation retargets like any other change.

**Results with FastLabel and layout changes.** Benchmark as before, now alternating column
and layout changes, 8 s, release build, headless GNOME Shell at 60 Hz:

| Variant | GPU, full CPU | Cairo, 50% of one core | Cairo, 25% of one core |
|---|---|---|---|
| stock libadwaita, `GtkLabel` | 5.1 ms/frame | 27 fps, 258 dropped | 13 fps |
| stock libadwaita, `FastLabel` | 2.2 ms/frame | 31 fps, 201 dropped | |
| prototype reflow text, `GtkLabel` | 3.4 ms/frame | 56 fps, 80 dropped | |
| **prototype reflow text, `FastLabel`** | **2.0 ms/frame** | **59 fps, 35 dropped** | **33 fps** |
| prototype clip, `FastLabel` | 1.4 ms/frame | 59 fps, 26 dropped | 30 fps |
| prototype reflow all, `FastLabel` | 2.2 ms/frame | 59 fps, 35 dropped | |

With `FastLabel`, re-wrapping text costs almost nothing extra: reflow text, reflow all and
clip are within a few tenths of a millisecond. On the stock variant `FastLabel` halves the
GPU frame time but barely helps under software rendering, where its per-frame resizing
(`set_size_request` on 4 values per tile) and repainting dominate. At 25% of a core nothing
holds 60 fps yet; the prototype stays at 2.5× the stock frame rate.

**Settle jump** (found in the relm4 video). In reflow-text and clip mode a moving tile is
laid out *bigger* than what's visible: up to one 12 px width step wider, and at its old
height while it shrinks, with the clip hiding the extra. Right-aligned content (the size
label, ✕) and bottom-aligned content (the button row) therefore sit under the clip during
the animation and snap into place on the frame the tile settles, about 8 px in the List
change, and text can re-wrap on that frame too. It reads as a final "re-layout". Frame
differencing of the recording shows the jump, and shows it gone with **exact** mode (exact
in-between width and height every frame, like Compose), which is now the default; what's
left at the end is only the spring's last sub-pixel movement.

Exact costs more with `GtkLabel`, because every frame re-shapes the text of every resizing
tile. Benchmark as above (column and layout changes, 34 tiles):

| Prototype size mode, `GtkLabel` | GPU, full CPU | Cairo, 50% of one core |
|---|---|---|
| **Exact (default)** | 5.3 ms/frame | 41 fps, 125 dropped |
| Reflow text | 3.6 ms/frame | 55 fps, 83 dropped |
| Clip | 1.8 ms/frame | 59 fps, 25 dropped |
| Exact with `FastLabel` (measuring stick) | | 58 fps, 47 dropped |
| (stock libadwaita) | 5.0 ms/frame | 26 fps |

Exact is well inside a 60 Hz frame on this laptop's GPU. On the low-end setup, the line
with `FastLabel` is what a Pango/`GtkLabel` shaping cache would give: exact layout at the
cost of the jumpy modes. That makes the shaping cache the top performance item.

**Shadow pop.** Every moving tile used to be drawn through a rounded clip at its current
size. The clip also cut off the libadwaita `.card` shadow (it is drawn outside the tile),
so the shadows popped back in when the tiles settled, and the drag shadow never showed in
the prototype. Now a tile only gets the clip when it is allocated bigger than it is drawn
(reflow-text and clip modes, or a new tile below its minimum size). In exact mode moving
tiles are drawn unclipped, with their shadow. The cheaper modes still cut the shadow.

**Software rendering split** (added later). On the low-end setup (Cairo, half a core,
patched Pango) the bench splits each frame's CPU time: in Exact mode 12.3 of 15.3 ms is
rendering, 2.1 building render nodes and 0.8 layout. Drawing the frames' nodes again with
Cairo one node type left out at a time puts ~75% of the rendering in the cards' blurred
shadows (three per `.card`). Moving cards are now drawn from cached images while their
drawing doesn't change (Cairo renderer only, live again on any change): 15.3 → 13.8 ms
in Exact mode, 8.8 → 7.5 ms in Clip mode. Cards that resize still draw their shadows every
frame; making that cheaper is GTK's Cairo shadow code. The benches also count the frames
the display presented now, not only the frames drawn.

**Matching stock widgets.** This is meant to become the base of real desktop apps, so every
building block has to match the stock GTK/libadwaita widgets in functionality. That rules
out `FastLabel` for real use (it stays as a measuring stick; tiles use `GtkLabel` again) and
makes the Pango/GTK shaping cache the real fix for text reflow cost. For `AnimatedContainer`:

| Stock-container behaviour | Status |
|---|---|
| Child order = layout order = GTK sibling order (focus order follows the screen) | done |
| Hidden children take no space | done; tested hiding and showing mid-animation, and hiding the focused child |
| Right-to-left: layout mirrors | done; tested with drag, keyboard reordering (Left moves forward) and switching direction mid-run |
| relm4 factory parent (`FactoryView`), `#[watch]`able properties | done, `tiles-relm4` |
| GObject properties (`layout`, `size-mode`, `spring-*`, `timed-duration`, `timed-easing`, `time-scale`; `columns`, `homogeneous`, spacing and children per line on the layout object; `column-span`, `row-span`, `featured` per item) with notify, `.ui` / `GtkBuildable` support (a layout object inside `<property name="layout">`), bindings | done; tested from a `.ui` file and with bindings |
| Children wrapped in an item widget, like `GtkFlowBoxChild`: focusable, Enter/Space emit `child-activated` | done |
| Accessible roles (`list` / `list-item` by default; the layout decides, and they change with it while shown), position in set (layouts with list semantics), key shortcuts; keyboard reordering (Alt+Shift+arrows, Home, End) through a `reorder` signal, announced | done; checked over AT-SPI |
| Scroll a focused child into view (its final place, also while it moves) | done |
| Proper size measurement (height-for-width; no child below its minimum) | done; works in a box, a window, a pane |
| Removal animation (a picture of the child fades out; adding it back mid-fade turns it around) | done, also through relm4's factory |
| Motion settings (`gtk-enable-animations`, `gtk-interface-reduced-motion`): reduced motion crossfades (a picture of the old place fades out while the child fades in at the new one; insertions, removals and filtering fade), animations off changes at once; springs or a timed curve (Material 3's easing and durations); a slow first frame doesn't skip the start | done; tested, also in `ListAnimator` |
| Selection like `GtkFlowBox`: `selection-mode` (none, single, browse, multiple), `selected-children`, select / unselect / select-all / unselect-all, `selected-children-changed`, `child-activated`, `activate-on-single-click`; Ctrl/Shift click; keyboard (arrows, Home/End, Page Up/Down, Shift extends, Ctrl moves only, Ctrl+Space, Ctrl+A, Shift+Ctrl+A); `:selected` | done; ported from GTK 4.22's `gtkflowbox.c`; tested through moves, reorders, removal and re-adding, hidden children and right to left |
| Rubber band selection (stock `rubberband` CSS node, Shift adds, Ctrl toggles, Escape cancels, autoscroll past the view's edge) | done; by area like `GtkGridView` rather than `GtkFlowBox`'s child-order range (see below) |
| Accessible selection: `selected` / `selectable` on items, `multiselectable` on the container | done; checked over AT-SPI. The AT-SPI `Selection` interface is not possible: GTK implements it only for its own widget types |
| List model: `bind_model(model, create_widget_func)` like `GtkFlowBox::bind_model`, following `items-changed` | done; insertions grow in, removals fade out, an item removed and re-added in one change or one main loop turn moves (same widget, selection and focus kept); keyboard reordering moves the item in a bound `GListStore`; a child dragged in from outside makes room with a stand-in and the app inserts it into the model on the drop (`finish_drop_with`) |
| Filter and sort functions (`set_filter_func`, `set_sort_func`, `invalidate_*`, `AnimatedContainerItem::changed`) like `GtkFlowBox`; with a bound model ignored with `GtkFlowBox`'s warning | done; filtering animates like removal (fade out, grow back in, turns around mid-fade), sorting moves; filtered-out children keep their selection and leave keyboard navigation, the rubber band and the accessibility tree (checked over AT-SPI) |
| `homogeneous`, `min/max-children-per-line` (with `columns` 0: `GtkFlowBox`'s line length), `row-spacing` / `column-spacing` | done, on the layout objects; spacing changes animate. `GridLayout` keeps all rows alike (its existing look; columns are equal cells because children span cells, see below); `FlowLayout` is `GtkFlowBox`'s own allocation (each line sized on its own, aligned columns, both orientations), tested against a real `GtkFlowBox` |
| Drag to reorder (`reorderable`, opt-in) | done; through `reorder` (factory, bound `GListStore`, or the container), autoscroll, right to left, Escape, rubber band from the gaps, touch via long press; all demos use it |
| Drags between containers and windows | done, for every layout: the container's `can-drag-out` ends a drag well past it in `drag-out` for the app's `gdk::Drag`; the receiving container makes room live (`begin_drop`, `drop_motion`; the stand-in is hidden from screen readers) and keeps the drop where the pointer let it go (`finish_drop`, `finish_drop_with` with a model); a cancelled drag flies back from where it was let go (`DragReturn`); the `board` demo drags cards between columns and windows, also tried with a simulated real pointer |
| Any layout, like `GtkLayoutManager`: a public layout object (`AnimatedLayoutManager`) apps subclass, swappable at run time with animation | done; measure in both directions, a box plus a full transform, opacity and drawing order per child (all animated), keyboard navigation, accessible roles and which tile features apply are up to the layout. Built in: Grid, Flow, List, Masonry, Featured, Panes (side by side, a snap-scrolling row when narrow); the `tiles-prototype` demo adds its own ring layout. Wrapping GTK's own layout managers: not directly possible (see TODO.md) |

Details for the last round (2026-12-02):

- **Measure.** The minimum width gives every child at least its minimum width in its
  cell (for the fixed column count), the natural width its natural width; the height at a
  width is the layout's height there. Grid rows grow (all alike, like a homogeneous
  `GtkGrid`) so that no child gets less than its minimum height; list rows and featured
  children too. Without a scrolled window the window follows the container's size.
- **Items.** Each child sits in an `AnimatedContainerItem` (CSS name `animatedcontaineritem`),
  which carries the span as properties, the `list-item` role and a focus ring. Methods take
  either the app's widget or its item, and `layout_children()` returns the app's widgets.
- **Roles.** `list` / `list-item` rather than `GtkFlowBox`'s `grid` / `grid-cell`: grid
  cells need row and column indices, which Masonry and Featured don't have, while "item 3
  of 14" works for every layout kind and is what a reorder changes.
- **Keyboard reordering** goes through the `reorder(item, position) -> bool` signal (like
  `GtkLabel::activate-link`): an app that owns the order (the demo's list, a relm4
  factory) moves the child in its model and returns true; otherwise the container moves
  it. Once the move has landed, the new position is announced (`gtk_accessible_announce`,
  GTK 4.14) and the item's final place is scrolled into view.
- **Removal.** A removed child is unparented at once, like in any stock container, so the
  app can reuse it right away. The container keeps drawing a still image of it
  (`GtkWidgetPaintable`) that fades and shrinks to 80 % where it was, with a non-bouncy
  version of the container's spring, while the others close the gap.
- **Cost.** `SMTH_SEED=7 SMTH_BENCH=6`, 5 interleaved runs each, CPU per frame: system
  Pango 4.72 → 4.85 ms (about +3 %, the extra item widget per tile), the Pango fork 3.35 →
  3.33 ms (no change).

Details for the rest of `GtkFlowBox` and drag to reorder (2026-12-02):

- **Filter and sort** are `GtkFlowBox`'s (`gtkflowbox.c` from GTK 4.22): the filter runs
  for every child when set, for each child added, on `invalidate_filter` and when an item
  says it `changed()`; the sort puts new children in their place (ties after equals) and
  re-sorts on `invalidate_sort` and `changed()`. What `GtkFlowBox` does with a bound model
  is copied too: both are ignored with the same warning ("… with a model will ignore sort
  and filter functions"), and the app filters or sorts the model, whose changes the
  container animates. Filtering animates like removal: a picture of the child fades and
  shrinks away, letting it back in grows it, and that turns around mid-fade. Filtered
  children stay selected, as in `GtkFlowBox`, but keyboard navigation, `select_all` and
  the rubber band skip them, and they get the accessible hidden state (`GtkFlowBox` hides
  them with `child-visible`, which screen readers don't see): over AT-SPI the list shows
  only the shown children, numbered 1…n of n. While a sort is set the container refuses
  moves and unhandled reorders, since the next sort would undo them.
- **Lines.** `columns` stays (default 4, fixed). `columns` 0 is `GtkFlowBox`'s behaviour:
  as many columns as fit at the widest natural width per cell, between
  `min-children-per-line` and `max-children-per-line` (default 7); setting either switches
  to 0. Measure follows `GtkFlowBox` too, including its height for an unknown width (the
  height at the natural width; asking for the minimum width's height made GTK warn while a
  window was sized).
- **Homogeneous and columns.** Columns are always equal cells: a tile spans cells, so a
  2-wide tile has to be two cells and the spacing. `GtkFlowBox` without `homogeneous` sizes
  each column to its widest child (it has no spans); with spans that makes a column of
  2-wide children narrower than a column of 1-wide ones, so a 2-wide tile could be
  narrower than two 1-wide ones (tried, and visible in the captures). For the same reason
  the Grid stays as it was, every row as tall as the tallest needs, which is
  `homogeneous` already; per-line heights would change every existing grid.
  `homogeneous` changes the layouts where children have their own sizes: List rows all
  alike, Masonry children all one height per row of span, Featured's featured children all
  alike.
- **Spacing and padding.** `row-spacing` and `column-spacing` replace the constants and
  animate. The padding is CSS now (`animatedcontainer { padding: 12px; }` at the lowest
  priority), like stock containers, so `width()` is the content box.
- **Drag to reorder** moved into the container (`reorderable`, off by default, as no stock
  container reorders on its own). Each place the dragged child takes goes through
  `reorder`, so a relm4 factory, a bound `GListStore` (also under a `GtkFilterListModel`,
  or a `GtkSortListModel` without a sorter: the item moves in the store) or the container
  itself moves it; the demos lost their own drag code (only the libadwaita variant keeps
  it, as it has no container). It keeps what the demos did (the dragged child follows the
  pointer, the others make room, the SwiftUI-like spring, the drop settles from where it
  was let go) and adds autoscroll past the view's edge, right to left, Escape to put it
  back, a `dragging` style class with a bigger shadow, and refusal while sorted. It starts
  past the drag threshold anywhere on a child, buttons included (like `GtkDragSource`); a
  drag from a gap is still the rubber band. On a touchscreen a swipe scrolls and a long
  press starts it. Drags between containers would need `GtkDragSource` /
  `GtkDropTarget`; that is a separate item.
- **Cost.** `SMTH_SEED=7 SMTH_BENCH=6`, 6 interleaved runs each against the previous
  commit, CPU per frame (median): system Pango 4.15 → 4.21 ms, the Pango fork 2.95 →
  2.87 ms; the spread between runs was ±0.2 ms, so no change. Nothing runs per frame for
  filter, sort or drag unless they change something.

Details for selection and list models (2026-12-02):

- **Selection** follows `GtkFlowBox` rule for rule (`gtkflowbox.c` from GTK 4.22 was the
  reference): the same defaults (single, activate on single click), the same click,
  Ctrl/Shift and touch behaviour, the same key bindings and keybinding signals
  (`move-cursor`, `toggle-cursor-child`, `activate-cursor-child`, `select-all`,
  `unselect-all`), the same rules for when the selection is cleared (switching to none or
  away from multiple) and signalled, and focus entering the container lands on the
  selected child. Left/right step through the child order (mirrored for right to left);
  up/down go to the nearest child above or below on screen, which also works in Masonry and
  Featured, where rows aren't a fixed number of children. The selection is a flag on each
  item, so it rides along through animations, drag and keyboard reordering, shuffles and
  relm4 factory moves.
- **Rubber band.** `GtkFlowBox` selects a range in child order between the first and last
  child the band touched, and draws it like a text selection. That only makes sense when
  the order runs row by row; in Masonry and Featured it would select children far away from
  the band. So the band selects by area, like `GtkGridView`'s: every child it touches (where
  the child is drawn right now). Modifiers and the rest are `GtkFlowBox`'s: no modifier
  replaces the selection, Shift adds, Ctrl toggles; it is applied on release; Escape
  cancels; dragging past the view's edge scrolls (at `GtkFlowBox`'s speeds). While it is
  dragged, the outcome is previewed: the children it would select get `:active` (and the
  container the `rubberband-active` class). Like `GtkGridView`'s band it runs in the bubble
  phase, so an app's own drag (to reorder, say) claims first by using the capture phase or
  a gesture on the item; the demos drag tiles that way, and a drag from the gaps selects.
- **Accessibility.** Items carry the `selected` state (so AT-SPI shows them `selectable`),
  the container `multiselectable` in multiple mode, checked over AT-SPI while a scripted run
  clicks, extends, rubber-bands, removes and undoes. GTK only implements the AT-SPI
  `Selection` interface for its own widgets (`gtkatspiselection.c` checks the type), and
  `GtkAccessible` has no way for another widget to provide it.
- **List models.** `bind_model` replaces the children with widgets made by the app's
  function and follows `items-changed`. A model item that is removed and added again in the
  same `items-changed` keeps its widget and moves (a shuffle or sort as one `splice` moves
  every tile); one that comes back later in the same main loop turn does too, because
  `GListStore` has no move and apps remove and insert. A moved item keeps its selection and
  focus. While bound, the container's own mutators refuse (`GtkFlowBox` calls that
  undefined). Keyboard reordering still goes through `reorder`; with a bound `GListStore`
  and no handler that takes it, the container moves the item in the store (one `splice`),
  with another model the app does it. `request_reorder` sends an app's own drag the same
  way.
- **`GtkSelectionModel`: not used.** `GtkFlowBox` and `GtkListBox` keep the selection on
  their children; `GtkListView` and `GtkGridView` keep it in a `GtkSelectionModel`, whose
  type sets the mode (`GtkNoSelection`, `GtkSingleSelection`, `GtkMultiSelection`). Taking
  one in `bind_model` would mean two owners of the selection and two ways to set the mode,
  and a model update would have to be mapped back onto the children (or the other way
  round) on every change. The `GtkFlowBox` API is what this container copies, so the
  selection stays on the items; an app that needs it in its model mirrors it from
  `selected-children-changed` (each item's `index()` is its model position).
- **Cost.** Nothing runs per frame for selection unless a rubber band is being dragged.
  `SMTH_SEED=7 SMTH_BENCH=6`, 5 interleaved runs each against the previous commit, CPU
  per frame: system Pango 4.58 → 4.55 ms (medians 4.52 → 4.54), the Pango fork 3.12 →
  3.11 ms: no change. (Fixing `tiles-relm4`'s startup warnings needed each child's minimum
  width in the layout pass; it reuses the one the frame measured anyway, so it costs
  nothing.) The +3 % the item wrapper cost in the last round (4.72 → 4.85 ms) is not
  recovered: no cheap change showed up. Today the wrapped version measured 4.58 ms, below
  both of that round's numbers, so day-to-day machine state is larger than that 3 %; only
  interleaved runs compare.

**relm4** (added later): `tiles-relm4` is the same demo as a relm4 app, with a
`FactoryVecDeque` of tile components inside `AnimatedContainer`. Factory moves, inserts and
removes animate; spans are the factory position; layout and columns are watched properties.
It works without changes to relm4. Selection needs nothing from relm4 either: it lives on
the container's items, which follow the factory's moves, and the container's child order is
the factory order, so the app reads factory indices from the container when it needs them
("Remove selected" in `tiles-relm4`).

**Layouts** (2026-12-02): the arrangement moved out of the container into a layout object.
`AnimatedContainer` keeps the machinery (springs, size modes, removal fade, selection,
keyboard, drag, accessibility, model binding, filter and sort) and asks its `layout` for
sizes, places and the rest; swapping the layout animates every child to its new place. The
built-in tile layouts keep their settings (`columns`, spacing, ...) as their own
properties. A layout can return a full transform per child (rotation, scale, skew, a 3D tilt
with perspective, around a pivot), an opacity and a drawing order; the springs animate all
of them, clicks and the rubber band hit what is drawn. It names its main direction (paging,
scrolling the focus into view, autoscroll), can size by what the scrolling view shows, ask
for snapping, answer keyboard navigation and the accessible roles, and turn tile features
(selection, rubber band, reordering, spans, positions in a set) on or off. `PaneLayout` and
the demo's ring are the proof that it isn't only for tiles. The interface, the built-in
layouts and how to move existing code over are in the [prototype README](demos/README.md).

**Tab strip** (2026-12-03): `TabStripLayout`, a row of tabs like libadwaita's `AdwTabBar`
(its behaviour read from libadwaita 1.9's source, not its code), as a test of the layout
interface: tabs share the width, shrink to a minimum and then scroll; a tab closed with the
pointer leaves the others' widths until the pointer goes; pinned tabs; groups with a header,
a colour line and collapse; a live drag on the row with the others gliding, dragging out into
another window; libadwaita's shortcuts; smooth scrolling to the selected tab; `tab-list` /
`tab` roles. It needed hooks the interface didn't have (the layout installing controllers on
its container, hiding children, roles per child, how children enter and leave, where a
dragged child goes and is drawn, decorations, smooth scrolling); what changed and why is in
[TODO.md](TODO.md#findings-from-the-tab-strip). Demo: `tabs`.

**Tab strip, round two** (2026-12-03): pinned tabs stay in view while the others scroll
(sticky placement in the layout interface, like CSS `position: sticky`, also good for
section headers); screen readers count tabs only, not group headers (positions in the set
from the layout); edge fades and "needs attention" marks with an indicator at the edge
while such a tab is scrolled out of view; dragging a tab over another strip opens a live
placeholder that follows the pointer, between windows in the demo; and libadwaita's timing
(200 ms of `ease`, 250 ms for reorders), which an app's own spring or curve overrides. New
hooks and why: [TODO.md](TODO.md#findings-from-the-tab-strip-round-two). Moving whole
groups and dragging tabs into or out of groups are left open.

**Tab strip, round three** (2026-12-03): a tab dragged into a strip bound to a list model
(or driven by a relm4 factory) makes room with a stand-in, and on the drop the app inserts
it into its model at the position the drop made (`finish_drop_with`); the new tab takes
over the stand-in's place without a jump, between windows in the demo
(`SMTH_TABS_MODEL=1`). The attention mark is sized from the tab's content like `AdwTab`'s
(`set_tab_content`); the strip a tab is dragged out of scrolls back by half the tab and
holds the widths, and a tab that opens is scrolled into view, both as in `AdwTabBox`. A
role changed by the layout now reads back right without a screen reader running (the
group header test failed in a headless session). Details:
[TODO.md](TODO.md#findings-from-the-tab-strip-round-three).

**Moving children** (2026-12-03): a child that moves to another container flies there
from where it was drawn, keeping its speed (sent on mid-flight, it turns without a jump),
drawn above both containers by a `TransitionLayer` (outside the clips of their scrolled
windows); between two `AnimatedContainer`s, and for an item moved between two bound models,
nothing but the move is needed. Where it was is captured before it leaves (`Departure`) and
resolved by the receiver in its first mapped layout pass. Children with expensive layout can
move laid out once and scaled (`SizeMode::Scale`, Compose's `ScaleToBounds` with its fits),
or as a texture (`move-as-picture`): with four documents of 150 labels, layout drops from
about three document layouts per frame to none; live scaling of that much text still costs
rendering, the picture doesn't. Numbers, design and what shared elements can reuse:
[TODO.md](TODO.md#findings-from-moving-children). Demos: `board`, `expensive`.

**Drag out, drop in, opt-out** (2026-12-03): every layout (not only the tab strip) can
end a drag that goes well past the container in `drag-out` (`can-drag-out`, then on the
layout base class, since 2026-12-04 on the container), and a child the handler takes away leaves no picture behind; the
`board` demo drags cards with the container's own drag (within a column, out of it into
another column, into a second window, Escape puts it back). Flying between containers
stays the default; the receiver can turn it off (`accept-arrivals`), one move can opt out
(`Departure::forget`). The demos' scripted tours wait for each check's condition instead
of a fixed time, so a recording or a busy machine no longer fails them. Details:
[TODO.md](TODO.md#findings-from-drag-out-drop-in-and-the-tours).

**Drag cancel, the container's drag-out, the stand-in for screen readers** (2026-12-04):
`can-drag-out` is the container's now (like `reorderable`, it survives a layout swap); a
cancelled drag flies the child back from where the pointer let it go (`DragReturn`), with
GTK's X11 slide-back turned off and GNOME Shell's fading copy going the same way; the
drop's stand-in is out of the accessibility tree (checked over AT-SPI). Driving the board
with a simulated real pointer found that a drop into another column of the same app was
refused (the demos cleared their drag state on `drop-performed`); fixed. Later the same
day: touch drags start from the touch, the held child is drawn above everything, Escape
cancels on X11, and two follow-ups: a tab dropped on no window opens in a window of its
own on GNOME's Wayland too (the compositor's `application/x-rootwindow-drop`, as in
`GtkNotebook`), and a drag cancelled over another window of the app flies back from where
it was let go there. Details:
[TODO.md](TODO.md#findings-from-drag-cancel-the-containers-drag-out-and-the-stand-in).

**List model** (added with selection): `tiles-model` is the same demo for apps without
relm4: `TileObject`s in a `gio::ListStore`, shown through `bind_model`. Shuffle and sort are
one `splice` each, "move first to last" is a remove and an insert, keyboard reordering and
dragging change the store through `reorder`; spans live on the objects and are bound to the
items.

## Next steps

The to-do list is in [TODO.md](TODO.md). Work on the text reflow cost (Pango shaping
cache) is in [shaping-cache.md](shaping-cache.md).

## Sources

- Compose: [`animateBounds`](https://developer.android.com/reference/kotlin/androidx/compose/animation/animateBounds.modifier),
  [`ApproachLayoutModifierNode`](https://developer.android.com/reference/kotlin/androidx/compose/ui/layout/ApproachLayoutModifierNode),
  [`LookaheadScope`](https://developer.android.com/reference/kotlin/androidx/compose/ui/layout/LookaheadScope.composable),
  [commit adding animateBounds](https://android.googlesource.com/platform/frameworks/support/+/94b9394bd96f2c5b261551679c8d3e33dbe2b65a),
  [release notes](https://developer.android.com/jetpack/androidx/releases/compose-animation),
  [Animations with Lookahead](https://proandroiddev.com/animations-with-lookahead-in-jetpack-compose-60423fe0d1a7)
- Framer Motion: [layout animations](https://motion.dev/docs/react-layout-animations),
  [The Secrets of Framer's Magic Motion](https://buttondown.com/nan/archive/the-secrets-of-framers-magic-motion),
  [Layout projection](https://gist.github.com/taowen/e102cf5731e527cb9ac02574783c4119)
- GTK: [Layout managers in GTK 4](https://blog.gtk.org/2019/03/27/layout-managers-in-gtk-4/),
  [gtk#6365 no resize animations](https://gitlab.gnome.org/GNOME/gtk/-/issues/6365),
  [GTK4 animations strawman](https://discourse.gnome.org/t/gtk4-animations-a-strawman-proposal/239),
  [animating screen transitions in GTK4](https://discourse.gnome.org/t/how-to-animate-screen-transitions-in-gtk4-can-i-vector-screenshot-a-widget-and-animate-a-lookalike-vector-graphik/14608)
- libadwaita: [`AdwSpringAnimation`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.SpringAnimation.html),
  [libadwaita-rs `SpringAnimation`](https://world.pages.gitlab.gnome.org/Rust/libadwaita-rs/git/docs/libadwaita/struct.SpringAnimation.html),
  local headers in `/usr/include/libadwaita-1/`
