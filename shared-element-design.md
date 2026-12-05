# Shared element transitions: design

Drafted 2026-12-04, decided by the owner 2026-12-05 (see [Decisions](#decisions)); built
in phases, see the [plan](#phased-plan) for what is done. The research
behind it is in [shared-elements.md](shared-elements.md) (Android Views, Jetpack Compose,
GTK 4.22 / libadwaita 1.9); the to-do item is in [TODO.md](TODO.md#animation-features).
Two throwaway spikes checked the riskiest assumptions before anything was built; their
results are in [the last section](#spike-results) and quoted where they matter.

## In short

- **One scope, the existing `TransitionLayer`.** It already draws flying children above
  every clip. It gains a key registry and the transitions; no second overlay widget.
- **Elements are a wrapper widget, `SharedElement`** (a bin, like `AdwBin`) with a `key`.
  Being the element's parent is what lets it record the element's drawing in the same
  frame and hand it to the layer (the `AnimatedContainer` pattern), without
  `GtkWidgetPaintable`'s one-frame lag and without setting opacity 0 on anything. Sources
  that aren't widgets (a canvas item) register a rectangle and a picture instead.
- **Two modes**, from Compose: `Element` (one content, the incoming one, drawn moving and
  scaled) and `Bounds` (both contents crossfaded inside a moving rounded box: the container
  transform, with Material's fade and fit modes, scrim and shadow).
- **Scale to bounds by default**: the target is never laid out again during the flight
  (no text re-wrap), only drawn scaled with the existing `ScaleFit` fits (top-aligned).
- **`AdwNavigationView`: follow it, don't replace it.** The layer reads the moving page's
  offset in its own snapshot and derives the progress; the spike shows this follows push,
  pop and the swipe-back gesture (including a cancelled swipe) frame by frame, with the
  new page already allocated in the first frame. Owning the transitions instead would
  lose `AdwHeaderBar`'s back button and title, which libadwaita wires up through private
  API.
- **Start**: automatic for navigation-view pages (keys present on both pages fly), and
  explicit everywhere else (`layer.begin_transition()`, capture now, change the tree,
  resolved in the next frame), seekable for an app's own gesture.
- **Dialogs need a window-level hook**: the spike shows a layer around the window's
  content is drawn under an `AdwDialog`, a layer inside the dialog is clipped to the
  sheet, and only the window's own snapshot draws above both. **Other windows: not
  possible on Wayland** (no global coordinates); they fall back to a fade.
- **Phased**: shared modules first, then explicit transitions, then navigation, container
  transform, lists, canvases, dialogs, `.ui` and relm4, benchmark.

## Goals

- An element (a photo, a card, a title, a row) moves and morphs from where it is on one
  screen to where it is on the next, drawn above both, instead of the old view cutting
  or sliding to the new one. Back works the same way in reverse.
- Matches stock behaviour around it: `AdwNavigationView` keeps its stack, header bar
  integration, keyboard shortcuts, the swipe-back gesture and accessibility; the element
  rides on top of that. A swipe back is seekable (the element follows the fingers) and
  can be cancelled.
- Interruptible: a new transition starts from where the element is drawn now, with its
  speed (as `Departure` does between containers today).
- Works with any widget, with `AnimatedContainer` and with `ListAnimator` (a virtualized
  list), and with a custom-drawn canvas as source or target.
- Never re-wraps text in flight unless asked; re-measures the target every frame (it may
  itself be sliding in, revealing, or moving in a list).
- Follows `motion::level`: `Full` moves, `Reduced` crossfades in place, `Off` is instant.
- No accessibility side effects: the flight is drawing only.
- Usable from Rust, from `.ui` files (GObject properties) and from relm4.

## Non-goals

- Flights between top-level windows. On Wayland a client can't know where its windows
  are relative to each other; the element fades out in one and in in the other.
- Our own navigation view. (Considered and rejected below.)
- Morphing arbitrary shapes (paths). The container transform morphs a rounded rectangle:
  position, size and corner radii.
- Animating the inside of the element (Android's `ChangeImageTransform` for picture
  content fits) in the first version; `Bounds` mode's crossfade covers a thumbnail
  (cover) opening into a full picture (contain). See decision 12.
- Replacing `Departure` / `move_child_to` between `AnimatedContainer`s. Those keep working
  as they are; the shared modules underneath become common.

## Scenarios

Each one becomes a demo step and a test (see the [plan](#phased-plan)).

1. **Tile opens into a detail page and back** (a photo gallery). The grid is the root
   page of an `AdwNavigationView`; clicking a photo pushes its detail page. The photo
   leaves the grid tile and lands in the detail page's hero picture while the page slides
   in; back (the button, Escape, Alt+←, the swipe) brings it back into the tile. During a
   swipe the photo follows the fingers; a swipe let go early goes back to the detail
   page with the photo.
2. **Container transform** (a mail list). A row (or a "compose" button) grows into the
   message page: one rounded box grows from the row's box to the page's, the row's
   content fades out and the page's content fades in (fade mode `Through`), a scrim
   darkens what's behind, a shadow lifts the box. Corner radius from the row's to 0.
3. **Between two containers on screen** (a board): already done by `Departure`. A
   `SharedElement` key can mark a card on the board and its counterpart in an "edit"
   panel opened beside it; that is scenario 1 without a navigation view (an explicit
   transition).
4. **Into and out of an `adw::Dialog`** (a photo opening into a dialog with its details).
   The dialog's own open animation (a spring scale of the sheet) is part of the target's
   movement; the element is drawn above the dialog and its dimming.
5. **Targets in a virtualized list** (`GtkListView` / `GtkGridView` with `ListAnimator`):
   going back from a detail page to a photo whose row isn't built (scrolled away), or
   whose row is recycled for another item mid-flight. The layer asks the app (scroll to
   it, or give a fallback box); if the target is lost, the element rises a little and
   fades out where it was going.
6. **Source on a canvas** (a canvas editor, a chart): the element is a rectangle in a
   custom-drawn widget plus a picture of it. The canvas stops drawing that item while it
   is in flight and draws it again when it lands back.
7. **Re-measure without re-wrap**: a card with several lines of text opens into a wider
   detail layout; the text is laid out once at the target width and scaled on the way
   (`Scale`), never re-wrapped per frame.
8. **Other windows**: a card dragged or sent to another window fades out here and in
   there (no flight), documented as the limit.

## Concepts

- **Scope** (`TransitionLayer`): an ancestor of both ends, outside the clips (navigation
  view, toolbar views, scrolled windows). Holds the registry, runs the transitions, draws
  the flights in its snapshot after its content.
- **Key**: what pairs a source with a target. A string, or an object (a model item, the
  way the per-turn departure registry pairs today), or both (`("photo", item)`).
- **Element** (`SharedElement` widget, or a registered rectangle): one end of a pair. Many
  elements may share a key at the same time (the tile on the root page and the hero on the
  detail page); a transition decides which one is the source (on the outgoing side) and
  which the target (on the incoming side).
- **Transition** (`SharedTransition`): one change of screens. Captures the sources before
  the change, resolves the targets after it (in the layer's next snapshot, when they are
  laid out), drives a progress from 0 to 1 and the flights from it, ends committed or
  cancelled.
- **Driver**: where the progress comes from. Its own spring or timed curve (explicit
  transitions), the navigation view (followed), or the app (seeking, for its own gesture).
- **Flight**: one element in a transition: source box, target box (measured every frame),
  mode, resize, the drawn box this frame, and its fallback.

## Proposed public API

A sketch from the draft; where the built API differs, the phase notes in the
[plan](#phased-plan) say so.

### Rust

```rust
use gtk_smth::{SharedElement, SharedMode, SharedResize, ScaleFit, TransitionLayer};

// The scope: the layer that already exists, around the window's content.
let layer = TransitionLayer::new();
layer.set_child(Some(&nav_view));
layer.set_navigation_view(Some(&nav_view)); // follow its pages (automatic transitions)

// One end: a wrapper with a key (on the gallery page)…
let tile = SharedElement::new("photo-42");
tile.set_child(Some(&thumbnail));
// …and the other end (on the detail page). Same key: they fly.
let hero = SharedElement::new("photo-42");
hero.set_child(Some(&picture));
hero.set_resize(SharedResize::Scale { fit: ScaleFit::Cover, xalign: 0.5, yalign: 0.0 });

// Pushing the page is all it takes:
nav_view.push(&detail_page);
```

The element:

```rust
impl SharedElement {
    pub fn new(key: impl Into<SharedKey>) -> Self;
    pub fn set_key(&self, key: Option<impl Into<SharedKey>>);   // `key` / `key-item`
    pub fn set_mode(&self, mode: SharedMode);                   // Element (default) | Bounds
    pub fn set_resize(&self, resize: SharedResize);             // Scale{..} (default) | Reflow | Clip
    pub fn set_as_picture(&self, on: bool);                     // like `move-as-picture`
    pub fn set_container(&self, spec: Option<ContainerTransform>); // Bounds mode look
    pub fn set_postponed(&self, on: bool);                      // "not ready yet" (an image loading)
    pub fn set_keep_source_visible(&self, on: bool);            // default: the source leaves a hole
    pub fn is_in_flight(&self) -> bool;
}

pub enum SharedKey { Name(glib::GString), Item(glib::Object), Both(glib::GString, glib::Object) }

pub enum SharedMode { Element, Bounds }

pub enum SharedResize {
    /// Laid out once at the target's size, scaled into the moving box (`SizeMode::Scale`).
    Scale { fit: ScaleFit, xalign: f32, yalign: f32 },
    /// Allocated at every in-between size (text re-wraps; costs layout every frame).
    Reflow,
    /// Drawn at its size, clipped by the moving box (pictures, maps).
    Clip,
}

/// Material's container transform, with its defaults.
pub struct ContainerTransform {
    pub fade: FadeMode,        // In | Out | Cross | Through (threshold 0.35)
    pub fit: FitMode,          // Width | Height | Auto
    pub radius: (f32, f32),    // corner radius at the source, at the target
    pub scrim: Option<gdk::RGBA>,   // default #00000052, None for no scrim
    pub elevation: bool,       // a shadow under the moving box
    pub colour: Option<gdk::RGBA>,  // the container's own background, if any
    pub ranges: ProgressRanges,     // fade / scale / shape sub-ranges of the progress
}
```

Explicit transitions (anything that isn't a navigation-view page: a `GtkStack` page, a
revealer, a panel, a dialog):

```rust
// Capture the sources now (before the tree changes), like Android's
// beginDelayedTransition; targets are resolved in the layer's next frame.
let t = layer.begin_transition();          // every key currently shown, or:
let t = layer.begin_transition_for(&["photo-42"]);
stack.set_visible_child_name("detail");    // the app changes the tree
t.set_curve(Curve::Spring(Preset::Navigation.params())); // optional; `Navigation` would be a new preset (libadwaita's page spring)
t.connect_finished(|_, committed| { /* … */ });

// Seekable, for the app's own gesture (a pinch that closes a photo):
let t = layer.begin_transition_for(&["photo-42"]);
t.seek(0.3);                     // progress set by the app; nothing moves by itself
t.finish(true, velocity);        // or finish(false, v) to go back; springs from there
```

Lists, canvases and lost targets:

```rust
// Asked when a key has no target in this frame (a list row not built, or recycled).
layer.connect_resolve(|layer, key| match key.item() {
    Some(item) => Resolve::ScrollTo { list: list_view.clone().upcast(), position: index_of(item) },
    None => Resolve::Lost,               // or Resolve::Bounds(rect) / Resolve::Widget(w)
});
layer.set_fallback(Fallback::RiseAndFade); // what a lost element does (default)

// A canvas item as one end: a rectangle in the canvas and a picture of it.
let handle = layer.register_bounds("shape-7", &canvas, rect, Some(picture));
layer.connect_element_hidden(|_, key, hidden| canvas_skip_item(key, hidden));
handle.update(rect, picture); // when it moves on the canvas; drop(handle) unregisters
```

Signals on the layer: `transition-started`, `transition-finished(committed)`,
`element-hidden(key, hidden)` (for canvases), `resolve(key) -> Resolve` (Rust: the closure
form above). Postponing: a target `SharedElement` with `postponed` set holds its flight
for at most `postpone-timeout` (layer property, default 300 ms, decision 10); after
that the flight starts without it and falls back.

### GObject and `.ui`

Every setting is a GObject property, so a `.ui` file can declare it:

```xml
<object class="SmthTransitionLayer">
  <property name="navigation-view">nav</property>
  <child>
    <object class="AdwNavigationView" id="nav">
      <child>
        <object class="AdwNavigationPage">
          <property name="title">Photo</property>
          <property name="tag">detail</property>
          <property name="child">
            <object class="SmthSharedElement">
              <property name="key">hero</property>
              <property name="mode">bounds</property>
              <property name="child"><object class="GtkPicture" id="picture"/></property>
            </object>
          </property>
        </object>
      </child>
    </object>
  </child>
</object>
```

In a list item template (`GtkBuilderListItemFactory`) the key is bound to the item:
`<binding name="key-item"><lookup name="item">GtkListItem</lookup></binding>`. The
container transform's look is a boxed `SmthContainerTransform` property plus flat
properties for the common fields (`fade-mode`, `fit-mode`, `start-radius`, `end-radius`,
`scrim`), so a `.ui` file needn't build a boxed value.

### relm4

Nothing relm4-specific is needed in the library; the widget and its properties fit the
`view!` macro:

```rust
view! {
    gtk_smth::SharedElement {
        set_key: Some(format!("photo-{}", self.id)),
        #[wrap(Some)]
        set_child = &gtk::Picture { set_paintable: Some(&self.thumbnail) },
    }
}
```

A factory component sets its key in `init_widgets` from its item's id; a component whose
target content loads asynchronously sets `postponed` in `view!` from its model
(`#[watch] set_postponed: self.loading`). An explicit transition is started in
`update_with_view` before the change it animates (the widgets are at hand there), like
`finish_drop_with` today. A test like `demos/tests/relm4_moves.rs` covers a factory grid
opening into a detail page.

## Binding to `AdwNavigationView`

`AdwNavigationView` (1.9) has no public progress, no way to drive its transition from
outside and no postpone. Its transition is a private spring (damping 1, stiffness 1000);
the swipe is a private `AdwSwipeTracker`. The options from the research:

**A. Follow it: read the moving page's offset in our snapshot.** In `size_allocate`, the
view gives the moving page (the pushed page, or the popped one) the allocation transform
`translate(±round(progress · width), 0)` (`adw-navigation-view.c`, `size_allocate`). The
layer is an ancestor, so in its snapshot (after layout, same frame) `compute_point(page →
view)` is this frame's offset, and the progress is `offset / width` (mirrored in right to
left). The pages' `showing` / `hiding` signals mark the start (also of a swipe), `shown`
on the incoming page marks the end, and `shown` on the outgoing page with no `popped`
means a cancelled swipe.

**B. Own the transitions**: turn the view's animation off (`animate-transitions` false,
which still leaves gestures animated) and the gesture off (`can-pop` false on every
page), run our own `adw::SwipeTracker` (public) on the layer, and animate the pages
ourselves. The catch: during its own transition only the view keeps both pages mapped and
allocated. With its animation off, a push swaps pages at once, so the outgoing page could
only be a static picture, and a pop removes the page we'd be animating. `can-pop` false
also hides the header bar's back button and turns off Escape and Alt+← for that page.

**C. A navigation view of our own.** Full control (true postpone, seeking, any page
transition), but `AdwHeaderBar` finds its navigation page and view through libadwaita's
private API to show the back button and the page title; our view wouldn't get that, nor
`AdwNavigationSplitView`'s integration. Against the "match stock widgets" rule.

**Recommendation: A**, with a self-check and fallbacks:

| | A: follow | B: own transitions | C: own view |
|---|---|---|---|
| Stock header bar, shortcuts, swipe, split view | kept | back button and shortcuts lost on pages that opt in | lost |
| Seekable swipe, cancel | yes (spike) | yes, our own tracker | yes |
| Postpone the page until the target is ready | no: the element waits, then catches up | partly | yes |
| Container transform replacing the slide | no: the page still slides under the element | yes | yes |
| Depends on libadwaita internals | the slide is an allocation transform (not API) | the `animate-transitions` / gesture behaviour | no |
| Work | small | large | very large |

What A means in detail:

- **Matching.** On `showing` of a page (fires before the page is allocated) the transition
  captures the sources: the keyed elements under the outgoing page, measured now (their
  last allocation is still valid; an element in an `AnimatedContainer` gives its drawn
  place, mid-animation). In the layer's next snapshot the incoming page is allocated
  (spike: already in the first frame after `showing`), so the targets are resolved there:
  keys present on both pages fly; the others are left to the page slide.
- **Path.** By default the element takes the direct path from the source's resting box
  to the target's resting box (its box with its page's slide taken out), with the
  navigation's progress as the progress: it reads as the photo zooming into place while
  the pages slide under it. The other choice, riding the sliding page (live bounds), makes
  the element trail the page in from the edge (decision 4: direct, riding as an option).
- **Progress.** A pure function of the view's offset: a swipe seeks, a cancel runs it
  back to 0, an interruption (pushing while a pop runs) starts a new transition from the
  element's drawn box with its speed (measured over the last two frames). The view's
  spring is integer pixels; at 1280 px that is a 0.08 % step, invisible.
- **Self-check.** If the moving page has no translation while a transition runs (reduced
  motion: libadwaita crossfades with offset 0, confirmed in the spike; or a future
  libadwaita that animates differently), the transition runs on its own timed curve (200
  ms, ease, like libadwaita's crossfade length) instead. At `Reduced` it crossfades in place
  anyway, so nothing needs the offset there.
- **Postpone** can't hold the view. A target marked `postponed` keeps the element at its
  source box (drawn above the sliding pages) until it is ready or the timeout passes; then
  it flies to the target on its own spring from where it is, no longer tied to the
  progress.
- **`AdwNavigationSplitView`**: collapsed, it moves its pages into an inner navigation
  view of its own (not public). The layer finds a `NavigationView` below it by type when
  given a split view; checked in phase 2, otherwise documented as unsupported.
- **Upstream**: worth a note to libadwaita (by hand, like the Pango note) asking for a
  public transition progress and a postpone; not a merge request.

## How it reuses what exists

| Existing | Role in shared elements |
|---|---|
| `TransitionLayer` | Becomes the scope: draws the flights after its content, now with a key registry, the transitions, z-order (by start time; a flight's own `z-index` later) and per-flight clips. Its hand-over (`set_flight`, a render node per owner, drawn through `compute_transform(owner → layer)`) is how a `SharedElement` gives its drawing. |
| `Departure` | Source capture: window bounds, speed, the layout's transform, a picture; `from_bounds` for canvas sources. A source in an `AnimatedContainer` gives its drawn place mid-animation (`departure_of`). |
| The per-turn key registry | Stays for container-to-container moves. The shared-element registry lives longer (an element is registered while it is mapped), but uses the same keys: a widget, a model item, or a name. |
| `SizeMode::Scale`, `ScaleFit`, top alignment | `SharedResize::Scale`: the same fit math and alignment, moved into a shared module. |
| `take_picture` (this frame's drawing, only the visible part, sharp at the largest scale) | Pictures for sources that go away (a popped page's tile, a canvas item), `as-picture` elements, and the outgoing half of `Bounds` mode when the source isn't drawn any more. |
| Springs, timed curves, `Channel`, retargeting with speed | The box channels of a flight on its own driver (explicit transitions, the catch-up after a postpone, an interruption). |
| `AnimationClock` (frame-pacing guard) | Explicit transitions start their clock with the first frame that shows the change (a detail page that decodes a big picture in its first frame doesn't make the element jump). Followed navigation doesn't need it: the progress comes from the view. |
| `motion::level`, `connect_level_changed` | `Full`: flights. `Reduced`: crossfade in place (source fades out where it is, target fades in where it is). `Off`: nothing drawn, instant. |
| `ListAnimator` | Knows which row widget shows which item (`row_widget`, the factory's `bind` / `unbind`), so it can register and unregister keyed rows as they are recycled; its row transforms are part of what the layer measures. |
| `DragReturn` | Nothing directly; the same idea (a departure from a place that isn't a widget). |

New pieces:

- `SharedElement` (widget): registers with the nearest layer on map, unregisters on unmap;
  while in flight it draws nothing in place and records its child into a separate
  `GtkSnapshot` (in its own coordinates), handing the node to the layer, which applies the
  flight's transform every frame. GTK keeps each widget's last render node and runs a
  widget's `snapshot` again only after it queued a draw (`gtk_widget_do_snapshot`), so the
  element's snapshot runs when the flight starts and ends (it queues a draw then) and
  when its content changes (the child's redraw reaches it); a frame where only the flight
  moves costs the layer one transform node, not a new recording.
- The registry (per layer): key → mapped elements, each with its page (the `AdwNavigationPage`
  or stack page ancestor) to tell outgoing from incoming.
- `SharedTransition` (object): states `Capturing → Waiting (postponed) → Flying →
  Finished`; its driver; the flights.
- The navigation follower (option A).
- `Bounds` drawing: rounded-clip lerp, crossfade by fade mode, scrim, shadow (GSK outset
  shadow node), container colour.
- The resolve hook and fallbacks; `register_bounds` for canvases.
- The window-level hook for dialogs (phase 6).

Shared modules to move out of `AnimatedContainer` first (the TODO's step): the box and
transform channels with retargeting and the arrival from a `Departure` (`flight.rs`), the
fit math (`fit.rs`), the picture taking (`picture.rs`). No behaviour change; the
existing tests guard it.

## Measuring

- **Where**: in the layer's snapshot, after the content's snapshot. That is after layout
  in the same frame, so every `compute_bounds` / `compute_transform` there is this frame's.
  Never in a tick callback (runs before layout) or in `showing` (before the page is
  allocated). The spike measured the detail page's hero in the first snapshot after
  `showing`: allocated, at the page's starting offset (x = 1292 for a 1280 px view).
- **0×0 and stale bounds**: `compute_bounds` on a widget not yet allocated returns 0×0 or
  its old place with success. The layer treats an unmapped element, or one whose
  allocation is empty, as "not there yet" (postponed or resolved later), never as a
  target box. Sources are captured from their last allocation before the tree changes
  (or from `AnimatedContainer`'s drawn place).
- **`GtkWidgetPaintable`**: one frame late, and empty for an unmapped widget or at opacity
  0. Not used for live elements: `SharedElement` records its child itself in its snapshot.
  Pictures (for sources about to disappear) come from `take_picture`, this frame's drawing,
  taken before anything is hidden. Hiding is "the wrapper doesn't draw it in place", never
  opacity 0, so no widget's state changes.
- **Clips**: `AdwNavigationView`, `AdwToolbarView`, `AdwBreakpointBin` and
  `GtkScrolledWindow` clip their children; the layer must be above them (around the
  window's content). A flight is clipped to the layer by default; optionally to a widget
  (`clip-to`: the target list's scrolled window, so a row flying back slides under the
  header bar as today's container flights do with the union of the source and the visible
  area).
- **Parent transforms** are included: the page slide, `ListAnimator`'s row transforms, an
  `AnimatedContainer` item's transform, the dialog sheet's open scale (spike: the dialog
  content's bounds go from 320 × 240 to 400 × 300 with the spring's overshoot to 406.7,
  measured every frame). Rotations and 3D are reduced to their axis-aligned bounds.
- **Scrolling during the flight**: the target is measured every frame, so a list that
  scrolls (or a target still revealing) is followed; a source still on screen (the tile,
  on the way back) is re-measured every frame too.
- **Right to left**: the navigation offset is negative; the progress uses its size. The
  fits count `xalign` from the start edge, as `scale-xalign` does.
- **HiDPI**: everything in logical pixels; pictures render at the surface scale times the
  largest content scale on the way (as `take_picture` does); the view's integer offsets
  are logical pixels, fine at fractional scales.

## Drawing

- **Live by default**: the target (and in `Bounds` mode also the source, while it is still
  mapped) is drawn from its live render node; GTK reuses a widget's node when only the
  transform changes, so a still element costs one transform per frame. A picture
  (`picture`: text by default when one is at hand, or always) draws a texture instead:
  scaling live text redraws every glyph at each scale, see the `expensive` benchmark.
- **One frame of overlap**: the source stays drawn in place until the frame the flight is
  drawn (no gap frame), as Android keeps the source visible two frames after the
  destination starts.
- **Dialogs** (scenario 4): the layer around the window's content is drawn under the
  dialog host's dialogs and their dimming (spike: red bar under the sheet); a layer inside
  the dialog is clipped to the sheet (`sheet_bin` has overflow hidden; green bar). Only the
  window's own snapshot draws above both (blue bar). So a flight into or out of a dialog
  needs a window hook: the app's window subclass calls
  `TransitionLayer::snapshot_window(self, snapshot)` after its parent's snapshot, and the
  layers hand flights that touch a dialog to it. Convenience subclasses
  (`SmthApplicationWindow`, `SmthWindow`) do that for apps (relm4 included) that don't
  subclass their window. Without the hook, a dialog flight falls back to a fade. Other
  ways (adding a child to libadwaita's private dialog host, a full-window popover surface)
  were rejected as fragile or as costing a second surface.
- **Other windows**: no flight; a fade at both ends.
- **Z-order**: flights above all content, in start order; a dialog flight above the
  dialog. Bars that should stay above flights (a header bar) are a later option
  (Compose's `renderInSharedTransitionScopeOverlay`).

## Accessibility and reduced motion

- The flight is drawn in the layer's snapshot: no accessible node, nothing to announce.
  Elements stay where they are in the tree; `SharedElement` has the `generic` role and
  isn't focusable (like `AdwBin`). An element hidden in place for the flight is still in
  the accessibility tree; nothing about it changes.
- Focus is never moved by the transition. `AdwNavigationView` moves focus to the new page
  as usual; for explicit transitions the app does what it would do without one.
- Input goes to the real widgets at their real places. During a navigation transition the
  view's own shield blocks the page underneath, as it does now. Explicit transitions
  don't block input (as in Compose).
- `Reduced`: no movement. The source fades out in place while the target fades in in
  place, over the same duration (or, following a navigation, by its crossfade). A swipe
  is direct manipulation: libadwaita slides the page with the fingers even at reduced
  motion (spike), and the element follows the progress then too (decision 11).
- `Off`: no flight, no fade; the change is instant.

## Performance budget and benchmark

Budget, per frame of a transition, on top of the same navigation without shared elements:

- At most 0.3 ms of CPU on the GTK thread for one element with the GL renderer, and no
  more than 1 ms for five, on the reference laptop.
- **Zero** extra layouts of the element's content per frame in `Scale` and `Clip` modes
  (the `size_allocate` count, as in the `expensive` benchmark); `Reflow` is opt-in.
- A frame of a flight renders pictures for 1.5 ms at most (one at least), and the
  first picture a renderer ever makes is rendered while nothing moves; everything else
  is reused render nodes. (The draft allowed one picture per `as-picture` element in
  the first frame.)
- The low-end setup (Cairo, half a core) keeps the frame rate it has without the element.

How: a `gallery` demo with `SMTH_BENCH`-style scripted runs (push and pop every 700 ms
for 6 s, in a headless GNOME Shell, GL and Cairo, three interleaved rounds): CPU time per
frame, fps, element layouts per frame, for no shared element, `Element`/`Scale` live,
`Element`/`Scale` as picture, `Bounds` with the container transform, and five elements at
once. Like the existing benchmarks, the numbers go into this document and the README.

Measured (see [as built](#as-built) for each phase's numbers): one element and five
are within the budget with the default picture policy; a container transform is within
it with the GPU renderer by default (+0.0–0.3 ms; +0.2–0.5 with the `in` fade) and
2 ms over with Cairo because of its shadow. The container transform is measured with
the `mail` demo's `SMTH_BENCH`, not the gallery's.

## Risks

- **libadwaita internals**: following the view relies on the slide being an allocation
  transform with `showing` / `shown` / `hiding` around it. Guarded by the self-check (own
  timed progress) and by a test that fails when libadwaita changes it.
- **Snapshot culling**: the incoming page starts fully clipped away (offset = width). GTK
  4.22 doesn't cull: `gtk_widget_snapshot_child` reaches every mapped child whatever the
  clip (`gtkwidget.c`). A future GTK could skip children outside the clip; the element
  would then hand over nothing new and the layer keeps drawing the last node it got (or a
  picture taken before).
- **Dialogs** need the app's window to cooperate (the hook or our window subclass).
- **Lists**: `ListAnimator` already relies on allocating GTK's row widgets from outside;
  shared elements add reading which row shows which item. A recycled row mid-flight must
  never fly the wrong item (the key changes on `bind`, the flight is lost and falls back).
- **Live text scaled** costs rendering; documented, with `picture`.
- **Interaction of two systems**: an element inside an `AnimatedContainer` that is itself
  animating (the grid reflowing as the window changes) is measured where it is drawn; the
  container's own flight and the shared flight must not both move it (the shared flight
  wins while it runs, the container settles under it).

## Decisions

The owner accepted every recommendation of the draft's open questions as written
(2026-12-05). The numbers are the ones the rest of this document refers to.

1. **One scope widget.** `TransitionLayer` is extended into the scope; no separate
   `SharedScope`. Apps already put it around their content and one overlay keeps the
   drawing order simple.
2. **A wrapper widget.** `SharedElement` (same-frame live drawing, no opacity tricks, a
   natural `.ui` element), plus `register_bounds` for canvases. A tag on any widget would
   need `GtkWidgetPaintable` (one frame late) and hiding by opacity.
3. **Navigation: follow `AdwNavigationView`** (option A). A note to libadwaita asking for
   a public transition progress and a postpone comes later, written by hand, no merge
   request (in [TODO.md](TODO.md#deferred)).
4. **Path during a page slide: direct** to the resting place (the element zooms into
   place while the pages slide under it); riding the page is an option.
5. **Automatic on navigation**: keys present on both pages of a followed navigation view
   fly; everywhere else a transition is explicit. Opt-out per page (`SharedElement`'s key
   unset) or per layer.
6. **Key type**: strings and model items (and both), as `SharedKey`; strings for `.ui`,
   items for lists, like the departure registry.
7. **Default mode**: `Element` with `Scale` at `FillWidth`, top aligned (the defaults of
   `SizeMode::Scale`); `Bounds` when the two ends look different (row → page). A photo
   usually wants `Cover`, centred, which the gallery demo shows.
8. **Curves**: followed navigation uses the view's progress; explicit transitions default
   to libadwaita's navigation spring (damping 1, stiffness 1000), so both feel the same;
   the container transform preset uses Material's emphasized 300 ms when the app asks for
   Material motion.
9. **Dialogs**: the window hook and our window subclasses, in phase 6; until then a
   dialog transition fades.
10. **Postpone timeout**: 300 ms by default (a layer property), after which the element
    flies without waiting (from where it is) or falls back if the target never appears.
11. **A swipe at reduced motion** follows the fingers, as libadwaita does for the page.
12. **Picture content fit** (thumbnail cover → full picture contain): `Bounds` mode's
    crossfade first; a `GtkPicture`-aware morph later if the gallery demo shows the need.
13. **The source's place while it flies**: a hole by default, `keep-source-visible` to opt
    out.
14. **Release**: the shared modules and phases 0–2 (explicit transitions and the
    navigation view) go into 0.2; the rest after.

## Phased plan

Each phase ends with tests (`gtk-smth/tests/shared.rs`, display-needing like the widget
tests, failing on any GTK warning), a demo step with tour checks that wait for their
condition, clippy and docs clean, and a commit series.

0. **Shared modules** (done). Move the flight channels and arrival, the fit math and the picture
   taking out of `AnimatedContainer` (`flight.rs`, `fit.rs`, `picture.rs`). Tests: the
   whole suite unchanged; the `expensive` and `tiles-prototype` benchmarks show no
   regression.
1. **Explicit transitions in one window** (done, see [as built](#as-built)). `SharedElement`, the registry, `begin_transition`
   with its own spring, `Element` mode, `Scale` and `Clip`, interruption with speed,
   `Reduced` and `Off`, the frame-pacing guard, seeking. Demo: `gallery`, grid ↔ detail
   in a `GtkStack`. Tests: flies from the source box, lands, no relayout in `Scale`,
   retarget keeps speed, reduced crossfades, off is instant, unmapped / 0×0 targets are
   waited for, the source hole and one-frame overlap.
2. **Following `AdwNavigationView`** (done, see [as built](#as-built)). Push, pop, swipe (seek and cancel), interruption,
   right to left, reduced motion (crossfade, self-check), postpone with catch-up, split
   view check. Demo: the gallery on a navigation view; the tour drives push/pop, and the
   remote-desktop swipe script (grown out of the spike's) drives the swipe. Tests: progress from the
   offset, cancel ends at the source, a libadwaita-behaviour test.
3. **Container transform** (done, see [as built](#as-built)). `Bounds` mode, fade and fit modes, progress ranges, rounded
   mask, scrim, shadow, container colour. Demo: a mail list row → message page, a
   compose button → editor page. Tests: the pure functions (fade, fit, ranges) by value,
   the drawing by node inspection.
4. **Lists.** Keys on `ListAnimator` rows, the resolve hook (scroll to, bounds, lost),
   recycled mid-flight → fallback, rise and fade. Demo: `long-list` rows open into a
   detail page and back to a row scrolled away. Tests on a real list and grid view.
5. **Canvases.** `register_bounds`, `element-hidden`, canvas as source and as target.
   Demo: the `springs` canvas, a box opening into a detail page.
6. **Dialogs.** The window hook, `SmthApplicationWindow` / `SmthWindow`, flights into and
   out of `adw::Dialog` (floating and bottom sheet). Demo: a photo opening into a details
   dialog. Tests: drawn above the dialog, measured through the sheet's open animation.
7. **`.ui` and relm4.** Builder tests for every property, a relm4 factory test, README
   section with the snippets above.
8. **Benchmark and docs.** The `gallery` benchmark, numbers here and in the README,
   CHANGELOG, then the release decision.

### As built

Where what was built differs from the sketch above, and why.

**Phase 1** (2026-12-05):

- **The content on the way is the larger end's**, not the incoming one's. Scaling the
  small end's drawing up to the large box would blur it, and "incoming" changes at an
  interruption (open, then back mid-flight), which swapped the content at the turn. The
  larger end's content is the same in both directions, so a turn changes nothing but the
  direction. An end that is gone (its page unmapped) is drawn from the last recording
  of it.
- **`SharedResize` is a plain enum** (`Scale`, `Clip`) with the fit in properties of its
  own (`scale-fit`, `scale-xalign`, `scale-yalign`), like `AnimatedContainerItem`: an
  enum with data can't be a GObject property or be written in a `.ui` file. `Reflow`
  comes with the phase that needs it.
- **Keys**: the `key` property is the name (a string), `key-item` the item; the
  `SharedKey` of both is `shared_key()` / `set_shared_key()` (the sketch's `set_key`
  took a `SharedKey`, which would have left the property setter without a name).
  `SharedKey::item()` and `SharedKey::both()` build keys from objects; `From` is for
  names only (a blanket `From<&impl IsA<Object>>` collides with `From<&str>`).
- **Which end is which**, with both mapped (a `GtkStack` that crossfades keeps both
  pages mapped): the element under a stack page that isn't the visible child, or in a
  revealer that is closing, is the outgoing one. Otherwise an element that wasn't
  there when the transition began is the target; with neither, nothing flies (there
  is no telling the ends apart).
- **Waiting.** Keys named in `begin_transition_for` wait for a target up to
  `postpone-timeout`, held at the source by the layer (the source's page may be gone);
  a target that is there but has no size yet, or is `postponed`, is waited for the same
  way. The progress runs meanwhile; the element catches up from the source without a
  jump. With no target at the timeout it fades out where it is (rise and fade and the
  resolve hook are phase 4). `begin_transition()` only flies keys that have both ends
  in the next frame.
- **A progress sought before take-off** isn't jumped to: the element starts in the
  source's box and catches up in a few frames, like after waiting.
- **The spring's end**: the progress settles a thousandth from its end (libadwaita's
  epsilon), then the element is drawn in place.
- **`finished`** (and the layer's signals) are emitted from the frame clock's update
  phase or an idle, never from inside a snapshot; a handler that puts the old screen
  back after a cancelled gesture does it before that frame is laid out and drawn, so no
  frame is without the element (the gallery's tour checks this on every painted frame).
- **Not yet**: `resolve`, `set_fallback`
  (phase 4), `register_bounds`, `element-hidden` (phase 5), and the speed of a source
  that is mid-animation in an `AnimatedContainer` (its drawn place is used, its speed
  isn't).
- **Budget** (GL, three interleaved rounds, CPU per frame; baseline: the gallery's page
  switch without shared elements, 1.6–1.8 ms): one photo live 1.5–1.6 ms, clipped the
  same (within the 0.3 ms); five elements live 3.2–3.6 ms (**over** the 1 ms: three of
  the five are labels, and each scaled label costs 0.35–0.9 ms a frame, glyphs being
  rasterized at every size); five as pictures 2.4–2.6 ms (within). No layout of the
  content on the way in any mode. Cairo: 18–19 ms per frame with one or five elements
  against 26 ms without, over more frames (the flight outlasts the stack's crossfade),
  so 1.8 s against 1.9 s of CPU for eight switches. Phase 2 measures against the
  navigation view's own transition, which lasts as long as the flight.

**Pictures and text** (2026-12-05, after phase 2):

- **`as-picture` became `picture`**, an enum (`SharedPicture`): `Auto` (the default),
  `Always` (what `as-picture` was), `Never`.
- **A picture is kept on its element** for as long as the content's recording is the
  same render node (GTK makes a new one whenever anything in the widget is drawn
  again: content, size, state, scale, theme), checked in every frame it is used; a
  system setting change and unrealizing drop it outright. The way back from a flight
  renders nothing. A layer keeps 64 MiB of them at most. A page that is shown again is
  drawn again by GTK, so the picture doesn't last to the next opening.
- **Taking one costs 1–2.5 ms** with the GPU renderers (no download: a dmabuf texture),
  and 50–230 ms the first time a renderer does it. So the first one is taken while
  nothing moves (after the first flight landed; right away for an element that is
  `Always`), a frame of a flight takes pictures for 1.5 ms at most (the others fly live
  until their turn), and `Auto` takes them only of content with text that stayed the
  same for a frame: after it landed (for the way back), or on the way.
- **An end whose element is gone** (its page hidden at once) flies from the picture its
  element had, or from one rendered from its last recording.
- **Budget**, measured again (GPU renderer, four interleaved rounds, CPU per frame of a
  navigation; without elements 2.51–3.02 ms): one photo +0.00–0.20 ms (**within**
  0.3); five elements `Auto` +0.37–0.58 ms (**within** 1), `Never` +0.67–1.28 (one
  round of four over), `Always` +0.24–0.38 (**within**); one photo `Always`
  −0.09–+0.38. Zero layouts per frame. Cairo: 17.4–19.1 ms with elements, 19.7
  without. The budget's "first frame may render one picture per element" became "a
  frame renders pictures for 1.5 ms at most".

**Phase 2** (2026-12-05):

- **No libadwaita in the library**, and no optional feature for it: the layer's
  `navigation-view` property takes any widget; an `AdwNavigationView` (or one under an
  `AdwNavigationSplitView`) is recognized by its type name, its pages by theirs, and the
  only property read is `visible-page`. A test in the demos crate
  (`libadwaita_behaves_as_assumed`) pins what is relied on.
- **Polling, not signals.** The sketch started a transition on a page's `showing` and
  ended it on `shown` / `hidden`. Built: in its snapshot the layer looks at the view's
  mapped pages. Two mapped pages are a transition; the upper one is the later child;
  `1 − |offset| / width` of it is the progress of a push, one minus that of a pop or a
  swipe. One page left is the end, and which page it is says whether the transition got
  to its targets. No per-page signal handlers, nothing to capture before the push (both
  pages are mapped and laid out in the first frame), and swipes, `pop_to_page` and the
  split view fall out of the same rule.
- **The first frame is in step with the page**, about 10 % in for a push (libadwaita's
  animation is a frame old when it is first drawn), not at the source.
- **Interruption.** The design assumed the view carries on from where it is. It
  doesn't: libadwaita finishes the running animation at once and starts the new one from
  its end, so the page jumps. The element goes on from where it was drawn with its speed
  (the same carry as an explicit transition's interruption) and is back on the page's
  progress within the transition. The view going on to a third page mid-flight ends the
  transition and starts another that takes the element over the same way.
- **Reduced motion**: nothing flies. libadwaita crossfades the two pages without a
  slide, and the elements are part of their pages. A crossfade of our own on top would
  draw them twice. A swipe slides at any motion level and is followed.
- **Self-check**: at full motion, two pages and no slide for 120 ms put the elements on
  the transition's own curve (the `Navigation` spring, not a timed 200 ms ease); until
  then they stay at their sources.
- **`animate-transitions` off, or animations off**: the view switches in one frame and
  there is nothing to follow. A transition begun by hand before the push flies anyway;
  keys in a transition of the app's own are left to it.
- **API**: `TransitionLayer::set_navigation_view` / `navigation-view`,
  `SharedElement:ride-page` (decision 4's option), `SharedTransition::follows_navigation`
  (`seek`, `finish` and `skip` do nothing on such a transition: the view has the
  progress).
- **Split view**: collapsed, its pages are followed (tested); side by side nothing
  navigates.
- **Budget** (GL, CPU per frame of a navigation, three interleaved rounds, the machine
  shared with a VM; the navigation without shared elements: 2.49–2.52 ms, one round
  3.58): one element live 2.56–2.68 ms, clipped 2.64–2.77 (**within** 0.3 ms); five live
  3.46–4.09 ms (**over** 1 ms by up to 0.6; three of the five are labels, rasterized
  again at every size); one as a picture 3.68–3.78 ms, five 3.78–4.20 (**over**: with
  GTK's GPU renderers a texture of a widget is rendered and downloaded, about 20 ms for
  the photo, in the take-off frame; over the 17 frames of a navigation that is more than
  drawing it live). Zero layouts of the content per frame in every mode. Cairo: 18.5–20.2
  ms with elements, 19.4–19.7 without, 17.9–18.2 as pictures: the frame rate is kept.
  The gap for text is noted in the to-do list (reuse a picture for the way back, or
  take it a frame ahead).
**Phase 3** (2026-12-05):

- **Openness, not progress.** Every part of the look (the box, the corners, the two
  opacities, the scrim, the shadow) is a pure function of how far open the box is: 0
  at the smaller end, 1 at the larger. A push runs it forwards and a pop backwards, a
  swipe scrubs it, and the same `ProgressRanges` serve both ways. Material's own
  transform has a second set of thresholds for the return; not built (the mirror is
  what a swipe needs anyway: the fingers go back the way the box came).
- **A turn in the middle** carries the openness and its speed like the box's four
  values, so the fade doesn't start again and nothing jumps; then it joins the new
  progress.
- **Whose look**: the open end's `container` if that end is in `Bounds` mode,
  otherwise the closed end's. One end in `Bounds` mode is enough.
- **API as built.** `SharedElement:mode` (`SharedMode`), `:container` (the boxed
  `ContainerTransform`, `#[non_exhaustive]` with `with_*` builders) and its parts as
  properties of their own for `.ui` files (`fade-mode`, `fit-mode`, `scrim`,
  `elevation`, `container-color`); `FadeMode`, `FitMode`, `ProgressRange`,
  `ProgressRanges`. Different from the sketch: **one `radius` per element** instead of
  a start and an end radius on the transform (each end knows its own corners, and the
  same element can be either end); the shadow is **on or off** (`elevation`), a fixed
  pair of outset shadows that fades in and out near both ends, not a start and end
  elevation; the container colour is `color` / `container-color`. `set_scrim(None)`
  from Rust needs the type written out (`None::<gdk::RGBA>`): `clear_scrim()` does it
  without (and `clear_container_color()`, `clear_shared_key()`,
  `TransitionLayer::clear_navigation_view()` for the other setters that take an
  `Option` of something generic; `set_child(None::<&gtk::Widget>)` stays as it is in
  every gtk-rs widget). `ContainerTransform::with_scrim(None)` never needed it.
- **Motion.** The transition's curve is the transition's: following a navigation view
  it is the view's spring; for an app's own transition
  `ContainerTransform::material_curve()` gives Material's 300 ms on the emphasized
  curve to `SharedTransition::set_curve`. No arc motion.
- **A whole page as the open end, following a navigation view.** The comparison table
  above says the layer doesn't draw pages; here it does. A navigation page has no
  background of its own and the view clips the lower page at the upper one's edge, so
  the box opened over a blank page sliding in. While such a transform runs, the layer
  draws the lower page whole (`snapshot_child` of the view, under the scrim) and takes
  the view's shade and edge shadow out (children of the view with the CSS names
  `dimming` and `shadow`, their opacity set to 0 in every frame, because the view sets
  it in every frame too, and put back at the end). `libadwaita_behaves_as_assumed`
  pins both names. An element that is only part of a page leaves the slide alone.
- **An app's own transition** needs the old screen to stay mapped to be seen under the
  scrim: an overlay above it, not a stack page that replaces it. (A stack's hidden
  page is drawn from its last recording as an end, but not as the background.)
- **Reduced motion**: as before (nothing flies on a navigation view; an app's own
  transition crossfades the two ends in place), no box, scrim or shadow.
- **Pictures.** `Auto` in a container transform takes each end's picture the first
  time the flight draws it (an end that is still invisible gets it a frame before it
  shows), instead of after a frame of looking whether the content is steady; and the
  renderer's first picture, the slow one, is made at rest of a container that is on
  screen, so the first opening doesn't fly live either. Content that is drawn anew in
  every frame gets one picture too many, then flies live as before.
- **Budget** (`mail`, GPU renderer, four interleaved rounds, CPU per frame of a
  navigation, the machine shared with a VM; without shared elements 2.31–2.43 ms):
  the transform (`Through`, `Auto`) +0.01–0.33 ms (**within** 0.3, one round of four
  at 0.33); `In`, both contents drawn all the way, +0.17–0.51 (**over** by up to
  0.2); `Always` +0.14–0.34; `Never` +2.67–3.54 (**over**: two screens of text scaled
  live); without scrim and shadow +0.29–0.50 (no cheaper: the GPU doesn't mind
  them). Before pictures were taken at first sight `Auto` was +0.57–1.57. An app's
  own transition: 2.16–2.32 ms a frame. Zero layouts of either content. **Cairo**
  (three rounds): 9.45–10.12 ms against 7.19–7.87 without, +2.0–2.3 ms and **over**
  "keeps the frame rate it has" on a machine that has none to spare: it is the blurred
  shadow, drawn at a new size in every frame (without scrim and shadow 6.96–7.47, no
  more than the navigation alone). Not fixed here: a shadow that costs nothing in
  Cairo would be a picture of one stretched in nine pieces, which is what the to-do
  list's low-end item says belongs in GTK. `elevation` off is the switch for it.
- **For the upstream note** (facts, not a draft): there is no public progress of a
  navigation transition, no way to hold a push until the next page is ready, and a pop
  during a push restarts from the end of the push rather than from where the page is.

## Spike results

Two throwaway experiments, run in a headless GNOME Shell (1280 × 800,
`GSETTINGS_BACKEND=memory`), libadwaita 1.9, GTK 4.22. The one that followed the
navigation view is gone now that phase 2 is built: what it found is pinned by
`libadwaita_behaves_as_assumed` and the other tests in
[`demos/tests/shared_nav.rs`](demos/tests/shared_nav.rs) (the mapped pages, the offsets
of a push and a pop, the jump when a pop interrupts a push, the crossfade at reduced
motion), and its real swipe is
[`demos/scripts/drive-gallery.py`](demos/scripts/drive-gallery.py) on the `gallery`
demo (let go early, and all the way). The one for dialogs is still there until phase 6
replaces it:
[`demos/examples/spike_dialog_layer.rs`](demos/examples/spike_dialog_layer.rs).

**Following the navigation view** (a wrapper around an `AdwNavigationView` reads, in its
snapshot, the detail page's offset and the hero's and the tile's bounds, and draws an
outline lerped from the tile to the hero by the derived progress):

- Push: `showing` in frame 2; in the very next snapshot (frame 3) the detail page is
  allocated at offset 1280 (= the view's width) with the hero at x = 1292, i.e. already
  measurable; the offset then falls 1150, 921, 680, …, 15, 0; `shown` in frame 12, 214 ms
  after `showing`. The root page's tile is unmapped at `shown` (measure the source before
  that, or keep its last box).
- Pop: `hiding` and `popped` together; the root page is mapped again in the same frame,
  so the tile (the target on the way back) is measurable from the first frame; the offset
  rises to 1279 and `hidden` comes 297 ms after `hiding`.
- Swipe back (touchpad scroll with a finger source through the remote desktop, the only
  way to make a real gesture in the headless shell): `hiding` on the detail page at the
  first scroll event, then the offset follows the fingers in 32 px steps (64, 192, 320,
  448, 672, …); let go past half: `popped`, `hidden`. Swiped half way and back, then let
  go: the offset runs back to 0 and `shown` fires on the detail page again, with no
  `popped`: a cancel is distinguishable.
- The outline lerped by the derived progress sits where the measurements say in captures
  mid-push and mid-swipe.
- Reduced motion (`gtk-interface-reduced-motion` asked for in the process): push and pop
  crossfade with offset 0 throughout (about 225 ms from `showing` to `shown`), so the
  progress can't be read; the swipe still slides with the fingers and stays readable.

**Drawing near a dialog** (three bars across where the dialog opens):

- A wrapper around the window's content (today's `TransitionLayer` position): drawn under
  the dialog's sheet (visible beside it, hidden behind it).
- A wrapper inside the dialog's content, drawing outside its allocation: clipped to the
  sheet's rounded box.
- An `AdwApplicationWindow` subclass drawing after its parent's snapshot: above the
  dialog and its dimming. The only place above both.
- The dialog's content has the window as its `GtkNative` (departures work as in one
  window), and its open animation is an allocation transform on the sheet: measured every
  frame from 320 × 240 (scale 0.8) to 400 × 300, overshooting to 406.7 × 305.0 (a spring),
  over about 20 frames.
