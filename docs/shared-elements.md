# Shared element transitions: user guide

An element that is on two screens (a photo, a title, a list row) moves from its place on
one to its place on the other, drawn above both, instead of the old screen cutting or
sliding to the new one. Going back runs it in reverse. This guide is how to use it in an
app built with `gtk-smth`; the reasons behind it are in the
[design](../shared-element-design.md), the research in
[shared-elements-research.md](../shared-elements-research.md), and every type and method is in the crate's
rustdoc (`cargo doc -p gtk-smth --open`).

Examples are Rust first, then relm4; `.ui` files come last and briefly (every setting is
a GObject property, so a `.ui` file or Blueprint can say all of it).

- [Requirements](#requirements)
- [Concepts](#concepts)
- [Quick start](#quick-start)
- How-tos: [a navigation view](#following-an-adwnavigationview) ·
  [your own transition](#your-own-transition-a-stack-a-revealer-a-panel) ·
  [container transform](#container-transform-a-row-that-opens-into-a-page) ·
  [a list and a detail pane](#a-list-and-a-detail-pane) · [lists](#in-lists) · [canvases](#on-a-canvas) · [dialogs](#into-and-out-of-dialogs) ·
  [relm4](#relm4) · [`.ui` files](#ui-files-and-blueprint)
- [Motion levels](#motion-levels) · [Text and pictures](#text-and-pictures) ·
  [Software rendering](#software-rendering)
- [Performance](#performance) · [Known limits](#known-limits)

## Requirements

- GTK ≥ 4.14 (the crate builds with gtk4-rs 0.11's `v4_14`; an app may enable any later
  feature level). GTK ≥ 4.18 for a screen reader to be told the box of a
  [canvas](#on-a-canvas) a page closed into (looked up at run time; older GTK works,
  without that announcement). GTK ≥ 4.20 for the reduced-motion setting.
- libadwaita is optional and found at run time: the library doesn't link it. With it, the
  layer follows `AdwNavigationView` and libadwaita's dialogs, and `SmthWindow` /
  `SmthApplicationWindow` are libadwaita's windows; without it they are GTK's.
  Developed and tested against libadwaita 1.9.
- Rust ≥ 1.92; ≥ 1.93 with the `relm4` feature (relm4 0.11).
- Wayland or X11. Flights stay inside one window (see [limits](#known-limits)).

## Concepts

- **Layer** (`TransitionLayer`): the scope. A bin around everything an element can fly
  between: the navigation view, a stack, the whole window content. It keeps the registry
  of elements by key, runs the transitions and draws the flights above its content,
  outside every clip (scrolled windows, the navigation view's pages). One per window is
  usual.
- **Element** (`SharedElement`): a bin around one end, like `AdwBin`. It has a key. While
  it flies its own place is a hole (`keep-source-visible` to keep it drawn) and the
  layer draws it moving; it is never laid out again on the way. With `leave-gap` it
  stays a hole for as long as another element has its key (a row whose item is open in
  a detail pane).
- **Key** (`SharedKey`): what pairs two elements. A name (the `key` property, a string),
  a model item (`key-item`, for list rows) or both. Pairing is by key in every frame,
  never by widget, so a recycled list row never flies the wrong item.
- **Transition** (`SharedTransition`): one change of screens. Begun before the change, it
  remembers where every element is; after the change, in the layer's next frame, it finds
  where each key is now and flies it there on one progress from 0 to 1. It can be
  turned around mid-flight (from where the elements are drawn, keeping their speed),
  sought by a gesture, finished or cancelled. Following a navigation view or a dialog,
  transitions begin by themselves.
- **Mode** (`SharedMode`): `Element` (the default) draws one content moving and scaled:
  the larger end's, laid out once at its size and scaled into the moving box
  (`SharedResize::Scale` with a `ScaleFit`, or `Clip`; text that is only text at both
  ends by its glyphs, see [Text that changes size](#text-that-changes-size)). `Bounds` is the **container
  transform**: one rounded box grows from one end's box to the other's with both
  contents in it, one fading into the other, with a scrim behind and a shadow
  (`ContainerTransform`, Material's motion).
- **Resolve** (`Resolve`, the layer's `resolve` signal): what happens when the other end
  of a key has no widget (a list row scrolled away). By default the element flies over
  the list's edge towards where the row is; the app can have the list scrolled to it,
  name a widget or a box, wait, or call it lost (it fades out: `SharedFallback`).
- **Canvases** (`TransitionLayer::register_bounds`): a box a widget draws itself (a
  shape on a canvas, a bar of a chart) is an end too, with a render node of it for its
  content. The widget leaves the item out while the layer draws it (`element-hidden`).
- **Dialogs**: libadwaita draws its dialogs above the window's content, so a layer
  around the content would be drawn under them. The window's own snapshot draws the
  flight above the dialog: `SmthWindow`, `SmthApplicationWindow`, or
  `TransitionLayer::snapshot_window` in an app's own window class.
- **Motion levels** (`motion::level`): full motion flies; reduced motion crossfades in
  place; animations off changes at once.

## Quick start

A photo grid whose tiles open into a detail page, on libadwaita's `AdwNavigationView`:

```rust
use gtk_smth::{ScaleFit, SharedElement, SmthApplicationWindow, TransitionLayer};

let window = SmthApplicationWindow::new(app);   // or any window, if no dialogs are involved
let layer = TransitionLayer::new();
layer.set_child(Some(&nav_view));               // both pages are under the layer
layer.set_navigation_view(Some(&nav_view));     // follow its pushes, pops and swipes
window.set_content(Some(&layer));

let tile = SharedElement::new("photo-42");      // in the grid, on the root page
tile.set_child(Some(&thumbnail));            // a &gtk::Widget
let hero = SharedElement::new("photo-42");      // on the detail page: the same key
hero.set_child(Some(&picture));
hero.set_scale_fit(ScaleFit::Cover);            // a photo: cover, centred
hero.set_scale_xalign(0.5);
hero.set_scale_yalign(0.5);

nav_view.push(&detail_page);                    // the photo flies with the page
```

That is all: keys present on both pages fly with every push and pop, in step with the
page's slide, under the fingers of a swipe back (let go early, the photo goes back to the
page). The header bar, the back button, the shortcuts and the keyboard focus are
libadwaita's, as without the layer.

The same in relm4 (with the `relm4` feature, a widget nested in an element or the layer
is its child):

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
                        set_key_item: model.opened.as_ref(),   // the open photo's item,
                                                               // keyed before the push
                        gtk::Picture { #[watch] set_paintable: model.texture.as_ref() },
                    },
                },
            },
        },
    }
}
```

## Following an `AdwNavigationView`

`layer.set_navigation_view(Some(&view))` (or the `navigation-view` property) is the whole
setup. What happens:

- **Push and pop**: the elements with a key on both the page that leaves and the page that
  comes fly directly to their resting place while the pages slide under them (set
  `ride-page` on an element to have it ride its page instead). The progress is the
  view's own, read from how far it has slid the page, so the elements are where the page
  is in every frame, also when a pop interrupts a push.
- **Swipe back**: the elements follow the fingers; let go early and they go back with the
  page; all the way and they land.
- **A target that isn't ready**: an element with `postponed` set (its picture still
  loading) is waited for, for the layer's `postpone-timeout` (300 ms by default); then it
  catches up with the page. The page itself is never held back (libadwaita has no way
  to postpone a push).
- **Opting out**: an element without a key doesn't fly; `clear_navigation_view()` stops
  following.
- **Right to left, split views**: followed as they are (a collapsed `AdwNavigationSplitView`
  is a navigation view).

`SharedTransition::follows_navigation()` tells these transitions apart in
`connect_transition_started`.

## Your own transition: a stack, a revealer, a panel

Anywhere else, begin the transition, then change what is shown:

```rust
let transition = layer.begin_transition_for(["photo-42"]); // remembers where it is…
stack.set_visible_child_name("detail");                    // …and flies to where it is now
```

`begin_transition()` takes every registered element; `begin_transition_for(keys)` only
those keys, and waits for a named key that isn't shown yet. It runs on libadwaita's
navigation spring by default (damping 1, stiffness 1000), so it feels like a page push;
`transition.set_curve(...)` takes any spring or timed curve from `gtk_smth::motion` /
`gtk_smth::timed`. Its clock starts with the first frame that shows the change, so a
slow first frame (a big picture decoded) doesn't make the element jump.

- **A gesture of your own**: `transition.seek(progress)` while the fingers move,
  `transition.finish(commit, velocity)` when they let go (`commit: false` runs it back).
- **Interrupting**: beginning another transition mid-flight turns the elements around
  from where they are drawn, with their speed. `skip()` lands at once.
- **The end**: `connect_finished(|t, committed| …)` on the transition, or the layer's
  `connect_transition_finished`.

The screen that comes has to be drawn somewhere under the layer in the frame after the
change (a stack page, a revealed child, a pane); a crossfading `GtkStack` that keeps both
pages mapped works too (the element under the visible page is the target).

## Container transform: a row that opens into a page

When the two ends look nothing alike (a list row and the message page, a Compose button
and the editor), put both in `Bounds` mode: one rounded box grows from the row's box to
the page's, the row's content fading into the page's, above a scrim, with a shadow.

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

The look is the larger end's `container` (`ContainerTransform`), each part also a
property of its own:

| Part | Property | Default |
|---|---|---|
| How the contents cross (`FadeMode`: `In`, `Out`, `Cross`, `Through`) | `fade-mode` | `In` |
| How the contents are fitted (`FitMode`: `Width`, `Height`, `Auto`) | `fit-mode` | `Auto` |
| The scrim behind the box (`clear_scrim()` for none) | `scrim` | Material's (black, 32 %) |
| The shadow that lifts the box | `elevation` | on |
| A colour of its own behind the contents | `container-color` | none |
| The part of the way each takes (`ProgressRanges`) | `fade-range-start` … `shape-mask-range-end` | Material's |
| The corner radius at this end | `radius` | 0 |

All of it is a function of how far open the box is: a pop is the push in reverse, a
swipe back scrubs it, a turn in the middle goes on from the look it has (each end with
its own content, an end not seen yet with its content as it is then). Following a
navigation view, a transform that is the whole page takes the place of the view's slide
(the list stays where it is under the scrim). For your own transitions,
`ContainerTransform::material_curve()` is Material's motion (300 ms on the emphasized
curve); the screen that opens has to be drawn above the one it opens from (an overlay,
not a stack page that replaces it) for the list to be seen under the scrim.

Popups anchored inside an end are surfaces of their own that GTK places from the
widgets' allocations, so they can't be drawn moved and scaled with the box: a text
field's touch carets, an open popover, the emoji chooser, the magnifier. While an end
draws nothing in place (the layer draws it in the box, in any flight) they are
see-through, and they show again where they were when it lands, still open, with the
text's focus, cursor and selection untouched. A popup made or shown while the end
flies (a caret from a tap on the way, a popover popped up) is see-through from its
first frame too.

## A list and a detail pane

Rows beside a pane that shows the item clicked (a `GtkPaned`, a split view that isn't
collapsed): each row is a container transform keyed by its item, the pane is one
element that takes the key of the item it shows, and the parts of an item (its title, a
picture, a status) are elements of their own inside both, flying from the row to the
pane's header while the row grows into the pane. With an item open, a click on another
row does both at once: the pane closes into the old item's row as the new row opens
into it (the `split` demo).

```rust
use gtk_smth::{ContainerTransform, FadeMode, SharedElement, SharedMode};
use gtk_smth::timed::{Easing, TimedParams};

let look = ContainerTransform::default().with_fade(FadeMode::Through).with_scrim(None);
// Each row: row:<id>, with key:<id>, title:<id>, status:<id> elements inside.
let row = SharedElement::new(format!("row:{id}"));
row.set_mode(SharedMode::Bounds);
row.set_container(look);
row.set_leave_gap(true);                         // a gap in the list while it is open
// The pane: unkeyed until it shows an item.
let pane = SharedElement::unkeyed();
pane.set_mode(SharedMode::Bounds);
pane.set_container(look);

// A click on the row of `new`:
let mut keys = keys_of(new);                    // row:new, key:new, title:new, …
if let Some(old) = shown { keys.extend(keys_of(old)); }
let t = layer.begin_transition_for(keys);
t.set_curve(TimedParams::new(0.3, Easing::CubicBezier(0.65, 0.0, 0.35, 1.0)));
pane.set_shared_key(Some(format!("row:{new}")));  // the pane takes the new key…
build_pane_for(new);                              // …and is built again for the item
```

- **One element, two keys.** An element whose key changes between
  `begin_transition_for` and the next frame is the source of its old key, drawn from
  what it showed at the click, and the target of its new key, drawn live. Nothing
  waits for it.
- **Parts above their box.** A flight whose two ends lie in the two ends of a container
  transform (its source in the box's source, its target in the box's target) is a part
  of it: it is drawn right after the box, above it, and cut off by the box's rounded
  outline (as Compose cuts a shared element off by the `sharedBounds` it is in). This
  holds in whatever order the transitions or keys began. The parts' places in both
  ends are holes, also in the picture of an end that is gone (the pane built again
  for another item): it is captured once more at the click without its parts.
- **An empty pane.** While nothing is open, leave the pane without a key and have it
  show its empty page (an `AdwStatusPage`, "Nothing open"). A row that opens into it
  grows over that page: the layer keeps what an unkeyed `Bounds` element shows when a
  transition begins, and if the element takes a key it becomes the target of, what it
  showed is drawn where it was, whole, under every flight, until the box lands over it
  and the pane draws itself again (as Material's container transform grows over the
  screen behind it). Closing with nothing open after, the pane has no key again and
  draws its empty page itself, under the box that shrinks. Another item clicked before
  the first has opened, or a pane opened again while it closes, keeps the empty page
  under the boxes. Nothing to do in the app; an element in `Element` mode leaves a hole
  as before.
- **A gap where the open row was.** The row flew into the pane, so drawing it in the
  list as well looks like a copy. With `leave-gap` on the rows, a row draws nothing in
  place for as long as another element in the layer has its key (the pane, which takes
  `row:<id>`): an empty gap of its size, the other rows where they were. Closing, the
  pane has no key any more and flies back into the gap; the row, the flight's target,
  is drawn again when it lands. Switching, the old pane flies back into its row's gap
  (drawn when it lands) while the new row becomes the gap as it flies into the pane;
  the same switching again mid-way. `is_gap()` tells whether it is one now. Only
  elements without `leave-gap` count as the other one (two lists showing the same item
  don't hide each other's rows); set it on the row, not on its parts (a recording of the
  row draws them). Popups anchored in the row stay as they are (a popover on the row
  points at its gap); a box on a canvas gets `element-hidden` for the gap too.
- **Focus and screen readers with a gap.** The row stays in the list: mapped, sensitive,
  focusable, in the accessible tree with its name and state, only not drawn. The
  library doesn't move the focus. A stock list beside a detail pane (a split view's
  sidebar) keeps the focus on the row that was activated, and so does the `split`
  demo: the focus stays on the row after a click or Enter, arrows and Tab go on from
  it, and a screen reader reads it as before. The ring of a widget inside the gap isn't
  drawn; a focusable row around the element (an `AnimatedContainerItem`, a
  `GtkListBoxRow`) draws its own, around the gap. The demo hides that one with a CSS
  class on the open row's item (`animatedcontaineritem.split-open:focus-visible {
  outline-color: transparent; }`): the pane shows what is focused. An app that wants a
  ring to be seen moves the focus into the pane when an item opens
  (`pane.child_focus(gtk::DirectionType::TabForward)`).
- **Open from the list's activation, not a button's click.** Open an item where the
  list says a row was activated: `AnimatedContainer`'s `child-activated`,
  `GtkListBox`'s `row-activated`, `GtkListView`'s `activate`. Those come from a click
  and from Enter, Space and keypad Enter on the focused row, as in a stock list beside a
  detail pane. A row's content wrapped in a `GtkButton` whose `clicked` opens the item
  opens on a click only: Tab lands on the list's row first (it is focusable) and its
  Enter activates the row, which nothing listens to; the button is a second stop. With the selection off
  (`set_selection_mode(gtk::SelectionMode::None)`), the open row is marked by its gap
  and the pane, and an arrow key moves only the focus.
- **Order otherwise.** Flights that aren't parts of one another are drawn in the order
  their keys were named in `begin_transition_for` (or began), but a container transform
  that opens (towards its larger end) is drawn above one that closes: the screen that
  comes is above the one that goes.

For the titles, which are one ellipsized line in a row and wrap in the pane, see
[text that wraps differently](#text-that-wraps-differently-at-its-two-ends).

## In lists

A row of a `GtkListView` or `GtkGridView` (with or without a `ListAnimator`), a cell of a
`GtkColumnView` (made by a column's factory), or a child of an `AnimatedContainer` is an
end like any other, keyed by its model item. List views give a row's widget to another
item as soon as it scrolls away, so the key follows the binding:

```rust
use gtk_smth::{Resolve, SharedElement};

factory.connect_setup(|_, item| {
    let item = item.downcast_ref::<gtk::ListItem>().unwrap();
    let element = SharedElement::unkeyed();
    element.set_child(Some(gtk::Picture::new().upcast_ref::<gtk::Widget>()));
    element.bind_list_item(item);                      // key-item = the item, always
    item.set_child(Some(&element));
});
// On the page: hero.set_key_item(Some(&photo)) for the item it shows.

// Optional: where an element goes when its row has no widget.
layer.connect_resolve(|_, _key| Resolve::Reveal);      // scroll the list to the row
```

(`bind_list_item` is the same as setting `key-item` in `bind` and clearing it in
`unbind`, which works too.)

Going back, the element flies to where its row is *now*: scrolled, another widget,
sorted elsewhere. What the `resolve` answers do when the row has no widget:

| Answer | What happens |
|---|---|
| `Auto` (nobody answers) | The layer finds the item in the list's model, works out which edge and column it is beyond, and the element leaves over that edge, cut off by the list. Nothing is scrolled. |
| `Reveal` | The list is scrolled (by the least it takes) to the row, and the element lands in it. |
| `ScrollTo { list, position }` | The same for a position the app knows (very long lists). |
| `Wait` | The app brings the row itself; waited for up to `postpone-timeout`. |
| `Widget(w)` / `Bounds(rect)` | Fly to a place that isn't an element. |
| `Lost` | Nothing to fly to: it stays with its page (navigation), or fades out (`set_fallback`: `RiseAndFade`, `Fade`). |

When it is asked: following a navigation view, ahead of the way back. When the view has
come to rest on a page (and again when the page goes on to another item), a key the
page has alone whose item is in a list on the page under it, with no row built, is
asked about right away, outside any frame. A list that the answer scrolls (`Reveal`,
`ScrollTo`, or your own scroll with `Wait`) is scrolled and laid out then, while its page
is hidden (your code sees it scrolled from then on), so a swipe back or a pop finds the
row built: the element flies into it from the first frame, the pop starts at once, and
no frame of the way back binds or lays out rows. When the way back begins (a pop, or
the start of a swipe) it is asked again, also outside any frame, since your answer may
have changed while the page rested (a setting on the page): the same answer, and what
was done ahead stands; another, and the new one is what happens. A list scrolled ahead
is then scrolled back where it was (unless you scrolled it since) and a scroll the new
answer asks for is done as below. `Wait` said ahead is asked again then too (what you
do for it, a scroll that takes the focus for one, is for the page that is shown). If the
way back comes before the page has rested (a pop in the same turn of the main loop as
the change), it is asked when the pop begins, before libadwaita starts its animation,
and the list is laid out right then: the pop starts a little later and none of its
frames is late (as on Android, where the return transition waits for the list's
layout). A swipe back in that case, and your own transitions, ask in the transition's
second frame, and the layer scrolls between two frames, after one with time to spare.

An item removed from the list doesn't fly. A row widget given another item mid-flight
draws that item at once and the flight goes on to the key's new place. In a column view
an element is a cell's content (a `GtkColumnViewRow` has no child), cut off below the
header and by the columns.

A child of an `AnimatedContainer` that the container is moving when a transition starts
(a reorder, a resize, a child flying in from another container, the gap of one hidden
or shown) leaves from where it is drawn with its speed, also deeper inside a moving
child or in a container inside one. The same for a row a `ListAnimator` moves (gliding
apart, closing a gap, flying in from elsewhere, where it is drawn in flight). Still shown, it is followed on the way; gone with
the change, it goes on from where its speed puts it. At reduced motion the two ends
crossfade in place, with no speed.

## On a canvas

An item a widget draws itself is an end through `register_bounds`: its box in the
widget's coordinates and a render node of it (top left at 0, 0; without one the box is
a place the other end's content flies into). Keep the handle while the item exists:

```rust
use gtk_smth::{Rect, SharedMode};

let shape = layer.register_bounds("shape-7", &canvas, Rect::new(40.0, 60.0, 64.0, 64.0), Some(&drawing));
shape.element().set_mode(SharedMode::Bounds);       // it opens into a page
shape.element().set_radius(12.0);
let c = canvas.clone();
layer.connect_element_hidden(move |_, _key, _hidden| c.queue_draw());
// In the canvas's draw: skip the item while shape.is_hidden().
// When it moves or changes: shape.update(new_rect, Some(&new_drawing)).
// Dropping the handle takes the box away.
```

`element-hidden` comes while the layer draws, before the canvas does, so the canvas
leaves the item out of the very frame the flight starts in. The box is measured in every
frame: a flight follows an item that moves meanwhile.

**Accessibility**: each handle has an accessible object of its own
(`shape.accessible()`, a button by default, `set_accessible_role` for another), with the
box as its bounds; label it with GTK's accessible API. The box a page closes into
becomes the canvas's current one (`set_current`), so a screen reader is on it after the
return, as on a list row (announced with GTK ≥ 4.18).

## Into and out of dialogs

An element in an `AdwDialog` (or `AdwAlertDialog`, floating or as a bottom sheet) with the key of one on the page flies between them as the dialog opens and closes (its close button, Escape, a swipe down, `close()`), drawn above the dialog and its dimming. By default it flies in step with the dialog's own animation. It needs the window hook, because only the window's snapshot is drawn above a dialog:

- use `SmthApplicationWindow` or `SmthWindow` (libadwaita's windows with the hook; GTK's
  without libadwaita), or subclass them (they can be a composite template's parent;
  `prelude::SmthApplicationWindowExt` has `set_content` / `content`), or
- call `TransitionLayer::snapshot_window(window, snapshot)` after the parent's snapshot
  in your own window class.

Nothing else: the layer around the window's content does the rest.
`SharedTransition::follows_dialog()` tells these transitions apart.

### On a curve of the app's own

libadwaita opens a dialog on a spring made for a sheet that grows from 0.8 of its size in place. A box that travels across the window on that spring covers nearly all the way in the first two or three frames, and on closing it fades at nearly full size. For a flight that travels (a container transform out of a small block into the dialog), set a curve on the layer:

```rust
layer.set_dialog_curve(gtk_smth::motion::Preset::ExpressiveSpatialDefault);
```

Each opening and closing then flies on that curve from the frame the sheet starts to move, as a transition of the app's own does (`SharedTransition::follows_dialog()` is false for it). `clear_dialog_curve()` goes back to the sheet's progress, and `dialog_curve()` returns the curve. It applies to each opening or closing from its start, so set it before `present()` or `close()`. The sheet still opens and closes on its own spring, with its dimming:

- **The element covers the dialog's whole sheet** (the dialog's child is a `SharedElement` in `Bounds` mode): the layer hides the sheet while the box flies. The box flies to and from where the dialog rests, with the sheet's scale or slide taken out. On opening, the dialog shows where the box lands, once the sheet is still there. On closing, the dialog is hidden under the box from the first frame, and the box flies back into its source. The sheet draws the dialog's background, so give the flown content a background of its own and the sheet's corner radius (libadwaita's is 15 px), or the box lands without the card:

  ```rust
  toolbar_view.add_css_class("dialog-card"); // .dialog-card { background-color: var(--window-bg-color); }
  element.set_radius(15.0);
  element.set_child(Some(&toolbar_view));
  dialog.set_child(Some(&element));
  ```

- **Otherwise** (a photo in a dialog with a title and text): the sheet shows as libadwaita draws it, and the element flies to and from where the sheet draws its place.

Closing the dialog while it opens, or presenting it again while it closes, turns the flight around from where it is drawn, with its speed. A swipe down on a bottom sheet still follows the fingers and the sheet. With reduced motion and with animations off nothing flies, the same as without a curve.

## relm4

The widgets fit `view!` as they are: every setting is a property setter, `#[watch]`
included. With the `relm4` feature a widget nested in a `SharedElement`, a
`TransitionLayer`, `SmthWindow` or `SmthApplicationWindow` is its child (the windows'
content), as for `adw::Bin`; `#[wrap(Some)] set_child = …` works too. See the
[quick start](#quick-start) for a layer that follows a navigation view.

**Factory components** key their root from the model, so a changed id takes the new key
(a `FactoryVecDeque` destroys a removed component's widgets, which unregisters them):

```rust
view! {
    #[root]
    gtk_smth::SharedElement {
        #[watch]
        set_key: Some(format!("album-{}", self.id)),
        set_mode: SharedMode::Bounds,
        set_radius: 12.0,
        gtk::Button { set_label: &self.title },
    }
}
```

**Typed views** (`TypedListView`, `TypedGridView`) recycle rows: key each row in
`RelmListItem::setup` with `bind_list_item`. The key is relm4's own item in the view's
model, so the way back to a row without a widget goes over the list's edge like any list:

```rust
impl RelmGridItem for PhotoItem {
    type Root = SharedElement;
    type Widgets = gtk::Picture;

    fn setup(list_item: &gtk::ListItem) -> (SharedElement, gtk::Picture) {
        relm4::view! {
            root = gtk_smth::SharedElement {
                set_scale_fit: ScaleFit::Cover,
                #[name = "picture"]
                gtk::Picture { set_content_fit: gtk::ContentFit::Cover },
            }
        }
        root.bind_list_item(list_item);   // follows every rebind
        (root, picture)
    }
    // bind(): set the picture as usual.
}
// The page's element: set_key_item with self.photos.selection_model.item(position).
```

**Your own transition from messages**: begin it in `update_with_view` (the widgets are at
hand there) before the change, keep it in the model for the messages that seek and
finish it, and send its end back as a plain message:

```rust
fn update_with_view(&mut self, widgets: &mut Self::Widgets, msg: Msg, sender: ComponentSender<Self>, _: &Self::Root) {
    match msg {
        Msg::Zoom(on) => {
            let t = widgets.layer.begin_transition_for(widgets.hero.shared_key());
            let input = sender.input_sender().clone();
            t.connect_finished(move |_, committed| input.emit(Msg::ZoomFinished(committed)));
            self.zoom = Some(t);
            self.zoomed = on;               // the change, made by the update below
        }
        Msg::ZoomFinished(_) => self.zoom = None,
    }
    self.update_view(widgets, sender);
}
```

A `SharedTransition` doesn't go into a message itself: relm4 wants messages that can
cross threads (a factory's forwarded output, commands) and the transition lives on the
main thread.

## `.ui` files and Blueprint

Call `gtk_smth::init()` once before building a file (it registers the `Smth` types). The
layer names its navigation view by `id`; a list item template binds each row's
`key-item` to its item; the page's element is bound to whatever says which item is open:

```xml
<object class="SmthTransitionLayer">
  <property name="navigation-view">nav</property>
  <child>
    <object class="AdwNavigationView" id="nav">
      <!-- In the grid's GtkBuilderListItemFactory template:
           <object class="SmthSharedElement">
             <binding name="key-item"><lookup name="item">GtkListItem</lookup></binding> -->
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

A colour can't be unset in a `.ui` file, so `rgba(0,0,0,0)` means none (no scrim). The
`resolve` signal can be connected in the file through a `GtkBuilderRustScope`.
`<template class="MyWindow" parent="SmthApplicationWindow">` gives a template window the
dialog hook. Blueprint writes the same XML (`$SmthSharedElement`); no `.blp` file has
been compiled in this repository.

## Motion levels

The library follows GTK's settings (`gtk_smth::motion::level`, `connect_level_changed`):

| Level | Setting | Shared elements |
|---|---|---|
| `Full` | default | fly |
| `Reduced` | `gtk-interface-reduced-motion` = `reduce` (GTK ≥ 4.20) | crossfade in place: the source fades out where it is, the target in where it is; a swipe back still follows the fingers, as libadwaita's page does |
| `Off` | `gtk-enable-animations` = false | nothing is drawn; the change is instant |

Nothing to do in the app. An app that draws its own content and wants to know when the
level changes listens with `motion::connect_level_changed`; it returns a
`LevelChangedHandler`, which the page calls `disconnect()` on when it goes away (dropping
the handle leaves the listener connected, as a glib `SignalHandlerId` does). The demos
take `SMTH_REDUCED_MOTION=1` to try it without touching the desktop's settings.

## Text and pictures

Live text scaled in flight is drawn again at every size, which costs. The `picture`
property (`SharedPicture`) chooses:

- `Auto` (the default): live, and content with text from a picture of it when the layer
  has one that is up to date (taken after the element landed, or on the way a little per
  frame, never in a frame it would make late). A picture stays good while the content
  draws the same, so the way back costs nothing.
- `Always`: a picture from the start (cheapest for five labels at once).
- `Never`: always live (content that changes while it flies).

The first picture a renderer ever makes is slow (50–230 ms with GTK's GPU renderers), so
it is taken while nothing moves.

### Text that changes size

A label's box is rarely its text: a minimum width, the height of the row it sits in, its
alignment in a wider box. Two boxes' ratio is then not the ratio of the two font sizes,
so content scaled from one box into the other would land with glyphs of the wrong size.
An element in `Element` mode whose content is **text and nothing else** at both ends (a
label without a background, border or icon), the same glyphs in as many lines, flies by
its glyphs instead: where the glyphs are in each end's box goes from the source's to the
target's with the flight, and the content's glyphs are scaled into that by the element's
`scale-fit` and alignment. The first frame shows the source's glyphs where they are, the
last the target's, at their size and place, whatever the boxes (left to right and right
to left, at any scale, live or from a picture). The box itself moves as before (it is
what a `resolve` place, a clip and the hole go by).

Nothing to set: a row's number that flies to a page's large number does this by itself.
Content that draws anything besides text (a card with a background, a label with an
icon) is scaled by its box, as is text that isn't the same at both ends (see below).
An end that is a place without an element (a row not built when the page closes, a
`Resolve` box) takes the glyphs of the element it stands in for, as that element had
them when a flight of its key last landed (the row that opened the page), if the place
is as large as that element was; the number then flies back over the list's edge at the
row's size. A row that never flew (the page went on to another item, then back over the
list's edge) is built off the screen for it, once, as the way back begins: the list's
own factory makes and binds a row for the item in a hidden list view of the same kind,
classes, direction and width (nothing of it is drawn, under the pointer or seen by
screen readers, and the layer and a `ListAnimator` don't count it as a row), its text is
measured, and the row is dropped again. Your factory's `bind` and `unbind` run for it
as for any row the list builds and drops. What depends on where the list is (styles of
its ancestors) or on the row's position isn't there; if the element in that row isn't
as large as the place, or draws more than text, the number is scaled by the box, as is
a place the app gave (`Resolve::Bounds`, `Resolve::Widget`) or a column view's cell.
With
`ScaleFit::FillWidth` (the default) the widths of the glyphs meet exactly at the end; a
bolder weight at the other end is a little taller for its width (2–3 %).

### Text that wraps differently at its two ends

An element in `Element` mode flies *one* content, the larger end's, laid out once and
scaled. A title that is one ellipsized line in a row and two wrapped lines in a page is
then the page's two lines scaled into the row's box: with the default
(`SharedResize::Scale`, `ScaleFit::FillWidth`) at the row's width they start at a
fraction of their size (0.43 in `shared_split.rs`, dashes when the page is much wider);
`ScaleFit::FillHeight` or `Contain` don't help much (the two lines are twice the row's
height), and `SharedResize::Clip` keeps the size but cuts the text off.

Two looks of one text are what a container transform is for. Put the title element in
`Bounds` mode with a look that draws no box of its own: both looks are drawn, each scaled
by height into the moving box, the old one fading out over the first 35 % of the way
and the new one in over the rest (Material's fade through; Compose's `sharedBounds`
with a fade does the same):

```rust
use gtk_smth::{ContainerTransform, FadeMode, FitMode, ProgressRange, ProgressRanges, SharedMode};

title.set_mode(SharedMode::Bounds);
let ranges = ProgressRanges { fade: ProgressRange::FULL, ..ProgressRanges::default() };
title.set_container(
    ContainerTransform::default()
        .with_fade(FadeMode::Through)
        .with_fit(FitMode::Height)
        .with_scrim(None)
        .with_elevation(false)
        .with_ranges(ranges),
);
```

Each look is drawn at 0.75 of its size or more there while it shows (the row's single
line grows a little on its way out, the page's two lines start at three quarters).
For the same text laid out the same way at both ends (a title that only grows), keep
`Element` mode: one content scaled is smoother than a fade. Set it on both ends (the
look is the larger end's) or at least on the larger one.

## Software rendering

With GTK's Cairo renderer (`GSK_RENDERER=cairo`, or a machine without a GPU driver), a
container transform that opens into a whole page costs more than with a GPU: its scrim
and shadow change pixels all over the window, so the window is drawn again every frame.
`layer.set_software_effects(SharedEffects::Light)` keeps the shadow from frame to frame
instead of blurring it again (a few pixels differ by a few steps of 255). With a GPU
renderer it changes nothing, so an app can set it once without looking at the renderer.
`Full` (the default) is the look as designed. Other flights are drawn the cheaper way
with software rendering by themselves, with the same pixels.

## Performance

**Budget**, per frame of a transition, on top of the same navigation without shared
elements, CPU time on the GTK thread:

- at most 0.3 ms for one element (or one container transform) with a GPU renderer, at
  most 1 ms for five;
- no layout of the flying content in any frame;
- with software rendering on a weak machine, the same frame rate as without.

**On real hardware** (a ThinkPad with a Ryzen AI 7 PRO 350, GTK's Vulkan renderer,
2026-12-07, idle): with a GPU every case is within the budget and on screen at 60 frames a
second. With Cairo, whole-page container transforms (`mail`, `long-list`'s row as a
container, `springs`) cost about 1 ms a frame more, over the budget, while the frame rate
holds (60). With every core busy see [known limits](#known-limits).
`.ui` files and relm4 add nothing per frame. The table and the loaded runs are in
[demos/benchmarks.md](../demos/benchmarks.md#shared-element-results).

To measure on your machine: `demos/scripts/bench-all.py` runs the whole set in a headless
GNOME Shell and prints a table like that one with a verdict per case: within, over, or noisy when
the rounds spread by more than the budget and can't tell (see
[demos/benchmarks.md](../demos/benchmarks.md#the-shared-element-benchmark)). Run it on an idle
machine: it prints the load average and warns when the machine isn't idle
(`--wait-idle` waits for it).

## Known limits

- **Other windows**: nothing flies between top-level windows (Wayland gives a client no
  window positions). An element in a window of its own simply isn't a target.
- **Whole-page container transforms with Cairo** cost about 1 ms a frame more (the scrim
  and shadow make the renderer draw the whole window), over the budget though the frame
  rate holds. `SharedEffects::Light` helps a little; the fix (drawing what lies under the
  scrim from a picture while it doesn't change) is deferred.
- **GPU with every core busy**: `springs` goes over the budget (about +0.4–0.6 ms),
  `columns` now and then; the frame rate holds. **Cairo with every core busy**: `mail` drops to 44 frames a second.
  Same deferred fix.
- **`Resolve::Reveal`** is done while the page rests, ahead of the way back, so a swipe
  back or a pop costs nothing for it. A way back that comes before the page has rested
  (in the same turn of the main loop as the change) does it then: a pop starts later by
  the list's work (20–60 ms on a slow machine with a list view's two hundred rows, more
  in a grid); a swipe binds the rows between two frames and lays them out in the next
  one, which is a long frame in a grid. The work itself (binding and measuring about
  two hundred rows, or 384 grid cells) is GTK's; doing it ahead moves it into idle time
  while the page is shown, where it can delay a frame of an animation of the app's own
  on that page.
- **libadwaita's own floating dialog with Cairo** costs ~20–43 ms a frame by itself
  (scaling the sheet over the dimmed window); the flight adds nothing measurable.
- **libadwaita internals**: following the navigation view reads the page's slide (an
  allocation transform), not a public progress. A self-check falls back to the layer's
  own timing, and a test fails if libadwaita changes it.
- **A dialog on a curve of the app's own, with its sheet hidden**: the box draws the flown content with one corner radius and the container transform's own shadow. The sheet's outline and thin shadow (a few percent black) show as the box lands, and on a bottom sheet, which is rounded only at the top, the box's lower corners turn square there. Hiding the sheet goes through its opacity, which libadwaita's floating sheet sets in every frame of its animation, so the layer sets it again in each of its own frames, before the sheet is drawn.
