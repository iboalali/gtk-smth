# Shared element transitions: design

Drafted 2026-12-04, decided by the owner 2026-12-05 (see [Decisions](#decisions)); built
in phases 0–8, all done by 2026-12-06 (see the [plan](#phased-plan) and
[as built](#as-built)). How to use it: the [user guide](docs/shared-elements.md). The research
behind it is in [shared-elements-research.md](shared-elements-research.md) (Android Views, Jetpack Compose,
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
| `Departure` | Source capture: window bounds, speed, the layout's transform, a picture; `from_bounds` for canvas sources. A source in an `AnimatedContainer` gives its drawn place mid-animation and its speed (`SharedElement::motion_in`). |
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
- **Z-order**: flights above all content, in start order (the order the keys were
  named in `begin_transition_for`); a dialog flight above the dialog. A flight whose
  ends lie in a container transform's ends is that transform's part: drawn right after
  it, cut off by its box (Compose's `ParentClip`). Among container transforms, one that
  opens is drawn above one that closes. (Added after 0.5.4; see findings, "a list and
  a detail pane".) Bars that should stay above flights (a header bar) are a later option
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
Built: each demo with shared elements has such a run (`SMTH_BENCH`, `SMTH_OPEN_BENCH`,
`SMTH_DIALOG_BENCH`), and `demos/scripts/bench-all.py` (phase 8) runs all of them in
interleaved rounds, GPU and Cairo, idle or with every core busy, and prints one table
with the verdicts against this budget and the renderer that drew it.

**In short**: on real hardware (the ThinkPad, see [as built](#as-built)) every case is
within the budget with the GPU renderer idle; under full load `springs` and
`long-list`'s row go up to 0.15 ms over; with Cairo the whole-page container transforms
cost about 1 ms a frame more, over the budget while the frame rate holds. The history
below is from the development machine's session, which reads 3–4 times higher.

Measured (see [as built](#as-built) for each phase's numbers): one element and five
are within the budget with the default picture policy; a container transform is within
it with the GPU renderer by default (+0.0–0.3 ms; +0.2–0.5 with the `in` fade) and
was 2 ms over with Cairo because of its shadow (drawn the cheaper way since: +0.2–0.6
for a row opening into a page). The container transform is measured with
the `mail` demo's `SMTH_BENCH`, not the gallery's. List rows (phase 4, measured with
`long-list`'s `SMTH_OPEN_BENCH`, which also ran the gallery and `mail` again): an
element of a row is within the budget in most rounds (+0.1–0.4 ms; +0.1–0.5 over the
edge of the list to a row that isn't built), a row that opens as a container is over
it as `mail`'s is on the same day (+0.3–0.6), scrolling the list to the row
(`Resolve::Reveal`) is over (+0.2–0.7, and one long frame). With Cairo and every core
busy a row's element keeps the frame rate; the container transform does not (30–41
frames a second against 53–55; 42–48 since software rendering has its own way of
drawing a flight, see as built). A box of a canvas (phase 5) opening into a whole page
costs what any container transform does: within the budget with the GPU renderer in
six rounds of seven, over with Cairo (+0.7–1.6 ms idle, all of it the scrim and the
shadow; 33–40 frames a second against 45–52 with every core busy, as `mail`); keeping
the boxes' handles up to date as they move costs nothing measurable.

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
    navigation view) go into 0.2; the rest after. (In the event every phase was built
    before a release; what 0.2 holds is the owner's call, see phase 8.)

Settled later, while building (each was an open item in [TODO.md](TODO.md)):

15. **Blueprint isn't checked** (2026-12-06): the owner's apps build their UI in Rust. The
    XML is what Blueprint writes for extern types; compile one `.blp` file if an app ever
    uses Blueprint.
16. **No backdrop picture for now** (2026-12-06): drawing what lies under a container
    transform's scrim from a picture is the one fix behind the remaining budget misses
    (Cairo whole-page transforms, GPU under full load), but it cost more than it saved in
    the development machine's session. Deferred; measure on real hardware first.
17. **The gallery's late frames were a measuring error** (2026-12-07): the 37-39
    frames a second on screen with a photo flying came from the demos' frame stats
    counting the pause between animations as missed refreshes; the gallery presents
    60, as seen by eye on the ThinkPad.
18. **Real hardware is the reference for the budget** (2026-12-06): the development
    machine's headless session measures 3–4 times the CPU per frame, so its numbers are
    compared within one table only; the verdicts come from the real-hardware table,
    measured with `demos/scripts/bench-all.py`.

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
4. **Lists** (done, see [as built](#as-built)). Keys on list rows, the resolve hook
   (over the edge, scroll to, bounds, lost), recycled mid-flight → the key's new
   element or the fallback, rise and fade. Demo: `long-list` rows open into a detail
   page and back to a row scrolled away. Tests on a real list and grid view.
5. **Canvases** (done, see [as built](#as-built)). `register_bounds`, `element-hidden`,
   canvas as source and as target. Demo: the `springs` canvas, a box opening into a
   detail page.
6. **Dialogs** (done, see [as built](#as-built)). The window hook, `SmthApplicationWindow` / `SmthWindow`, flights into and
   out of `adw::Dialog` (floating and bottom sheet). Demo: a photo opening into a details
   dialog. Tests: drawn above the dialog, measured through the sheet's open animation.
7. **`.ui` and relm4** (done, see [as built](#as-built)). Builder tests for every property, a relm4 factory test, README
   section with the snippets above.
8. **Benchmark and docs** (done, see [as built](#as-built)). One command for every
   benchmark (`demos/scripts/bench-all.py`), the user guide
   ([docs/shared-elements.md](docs/shared-elements.md)), crate docs, CHANGELOG, then the
   release decision (the owner's).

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
- **Not yet**: `register_bounds`, `element-hidden` (built in phase 5), and the speed of a source
  that is mid-animation in an `AnimatedContainer` (its drawn place is used, its speed
  isn't; carried since 2026-12-09, see the findings).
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

**Phase 4, lists** (2026-12-05):

- **What was built.** A shared element in a row of a stock `GtkListView` or
  `GtkGridView` (with or without a `ListAnimator` around it), or a child of an
  `AnimatedContainer`, opens into a page and goes back, as one content (`Element`) or
  as a container transform (`Bounds`). On the way back the element flies to wherever
  the element with its key is *now*: the row may have been scrolled, be another widget,
  or be in another place after a sort. When no element has the key, the layer asks
  (`resolve`), and by itself sends the element over the edge of the list its row is
  beyond. Public API: `Resolve` (`Auto`, `Reveal`, `ScrollTo { list, position }`,
  `Wait`, `Widget`, `Bounds`, `Lost`; boxed, `SmthResolve`),
  `TransitionLayer::connect_resolve` (the `resolve` signal: the first handler that
  says anything but `Auto` has the say), `SharedFallback` (`RiseAndFade`, `Fade`) with
  `TransitionLayer::set_fallback` / `fallback` (a property), `SharedKey` as a boxed
  type (`SmthSharedKey`, what the signal carries), and four setters without an
  argument: `SharedElement::clear_scrim`, `clear_container_color`, `clear_shared_key`,
  `TransitionLayer::clear_navigation_view`.
- **Keys are the app's, set in the factory**, not the animator's. The plan said "keys
  on `ListAnimator` rows" (the animator registering rows as they are recycled). Built:
  the factory's `bind` sets `key-item` on the row's element and `unbind` clears it,
  which is two lines, works on a stock list view without an animator, and leaves the
  animator out of it. Pairing is by key in every frame, never by widget.
- **A row that isn't built: over the edge, not scrolled.** The draft had the app
  answer with `ScrollTo` or a box. Built: with no answer (`Resolve::Auto`) the layer
  looks for the key's item in the models of the list views on the page that is shown
  next, estimates where its row is from the rows that are built (the lattice
  `ListAnimator` uses: columns and a line pitch), and flies the element to a row-sized
  place just outside the list's visible area on that side, in its column, cut off by
  that area on the way (the clip goes from the source's to the target's over the
  flight). Nothing is scrolled and nothing but the drawing changes, which is the
  design's first principle, and it is what stock navigation does with the list on a
  pop: leave it where the user put it. `Resolve::Reveal` scrolls the list by the least
  it takes (`scroll_to` without flags) and flies into the row; `ScrollTo` is the same
  for a list and position the app knows; both are opt-in. What `Reveal` costs: the list
  view builds about two hundred rows for the new place in one frame, a long one (stock
  cost, the same as calling `scroll_to` without a layer), and the element catches up
  after it. (Since 2026-12-10 that work is done before a pop starts; see the next
  point.)
- **When it is asked, since 2026-12-10.** On a pop of a navigation view, in the leaving
  page's `hiding` (before libadwaita starts its animation and reads its start time;
  after it has shown the page that comes and given the focus back), and a list scrolled
  by the answer is laid out there: the pop starts later by the list's work instead of
  a frame of it missing the refresh (see the findings of 2026-12-10). On a swipe back
  and in an app's own transition as below, and a scroll the layer does waits for a
  frame that left half its refresh free and is done right after it, between frames.
  Since 2026-12-10 (later the same day), following a navigation view, the keys with an
  item that the page at rest has alone, whose item a list on the hidden page under it
  has with no row built, are asked about ahead of the way back, outside any frame, once
  the view has come to rest on the page or the page has gone on to another item; a list
  the answer scrolls is scrolled and laid out then, hidden, so the way back (a swipe
  too, which libadwaita begins with the event that starts it) finds the row built and
  pairs it like any other. The answer is kept for the first way back (`Wait` is asked
  again). The `hiding` and frame-wait paths stay for a way back that comes before the
  page has rested.
  Before that:
- **When it was asked.** In the frame clock's update phase, before layout, never from a
  snapshot (a handler scrolls a list), once per key and transition. Following a
  navigation view only on the way back, for keys that the page that leaves has alone
  (the first version asked about every row of the list on every push). The answer
  takes effect one frame after the navigation began: the element is on its page in the
  first frame, and its flight starts where the page drew it. An app's own transition
  asks about keys named in `begin_transition_for` that have no target. With reduced
  motion and with animations off nobody is asked and nothing is scrolled.
- **Removed, filtered out, or no list has it** (`Lost`, or `Auto` that finds nothing):
  following a navigation view, nothing flies, the element stays part of its page and
  the page leaves as it does without a layer. The draft had it rise and fade there;
  a page sliding away with the element on it is what stock libadwaita shows, and a
  second, fading copy over it is not better. In an app's own transition the element
  fades out where it is (after `postpone-timeout` if nobody said `Lost`: a named key
  may be on a page that is built late), and an element that loses its target on the
  way goes on to where it was going and fades out over 0.15 s. Fading is with a rise
  (6% larger when gone) by default, `SharedFallback::Fade` without.
- **Recycled mid-flight.** A row element whose key changes (the list view binds its
  widget to another item) leaves its flight in the same call: it draws its new item in
  place at once, and the flight never touches it again (ends are compared by key when
  the flight holds, releases or measures them). The flight then looks for an element
  with its key on the same page: found (the row is another widget now), it goes on to
  that one from where it is drawn, with its speed; not found, the layer asks as above
  (over the edge by default); no list has the item, it fades on the way. The draft had
  only "lost, falls back".
- **Under a list's edge.** An end inside a `GtkScrolledWindow` remembers what that
  window shows; a flight to or from an element that is cut off by it (a row half
  scrolled out) is clipped between the two ends' clips, so it goes in under the list's
  edge instead of landing on top of the header. Ends that aren't cut have no clip, as
  before.
- **A navigation's transition lasts as long as the navigation.** Until now one with
  nothing to fly was reported finished in its second frame. With `Reveal` the element
  joins late, so `transition-finished` came before it, committed, whatever the swipe
  did after (found by the swipe script). Now it comes when the view is on one page
  again, for every navigation, with or without elements.
- **Focus and accessibility.** The layer never moves the keyboard focus; flights are
  drawings. `focus_after_the_return` runs the same pages with and without a layer and
  compares where the focus is after the pop: the same in every case (on the row that
  was opened; where stock leaves it when the list was scrolled away). An app that
  wants the focus on the row the page went on to scrolls with
  `GTK_LIST_SCROLL_FOCUS` in its `resolve` handler and answers `Wait` (tested).
  libadwaita gives the focus back to the list only if the page had it (a page with
  nothing focusable loses it for good, with or without a layer).
- **`AnimatedContainer`.** A child is an element like any other; a target that the
  container is moving is measured where it is drawn in every frame, and the flight
  lands on it (tested with a `move_to` during the way back). Its speed still isn't
  used.
- **The two open points of phase 3.** *Double interruption* (open, back, open again
  before the first has settled): the flight goes on from where it is drawn at both
  turns without a jump, ends on the page, nothing is left hidden, and every transition
  that started is reported finished (`interrupted_once_and_twice`, as one content and
  as a container; the tour does it too). *Under the scrim after a turn*, for a
  transform that is the whole page: the layer draws the lower page whole in every
  frame before the turn, after it and after a second one, the view's shade isn't
  drawn, and nothing shows where the upper page's edge is
  (`under_the_scrim_after_a_turn`, on the pixels). In the one frame between two of the
  view's transitions the shade's opacity is the view's own again, but the view doesn't
  show it then. Nothing to fix in either.
- **What stock GTK does, found on the way** (4.22): in one model change a list view
  keeps a row's widget with its item when the item stays (a swap moves the widgets),
  so widgets are given other items by scrolling and by remove-then-insert, not by a
  sort; one `splice` that replaces the whole model with the same items leaves the list
  view with no row shown until it is scrolled; a far jump of the adjustment's value
  did the same in the test session (the tests scroll with `scroll_to`); `scroll_to` on
  a list whose page is hidden takes effect when it is shown; and the frame that ends a
  push unmaps the list page with its two hundred rows (about 2.4 ms per frame of the
  whole run in `long-list`, with or without shared elements), which is why the list
  benchmark counts only the frames in which the page is on its way.
- **Not built / limits.** `GtkColumnView` rows weren't looked for (only `GtkListView`
  and `GtkGridView`; built since, see below). The estimate of an unbuilt row's place assumes lines of one height, which
  only has to get the side and the column right. A swipe that is let go early after
  `Reveal` leaves the list scrolled to the row. A horizontal list is covered by the
  unit tests of the estimate only.
- **Tests.** `gtk-smth/tests/shared_lists.rs` (11: list and grid, with and without the
  animator, both modes; scrolled, not built above and below, every answer, removed,
  sorted, another item mid-flight in four ways, a widget that is scrolled away
  mid-flight, an `AnimatedContainer`, reduced motion and off);
  `demos/tests/shared_nav_lists.rs` (11, on an `AdwNavigationView`: the above
  following the page, the interruptions, the scrim, right to left, focus); six unit
  tests of the estimate. The `long-list` tour (`SMTH_LIST_TOUR`, 43 checks, each on
  every frame of its step) passes with the GPU renderer, Cairo, right to left, reduced
  motion, animations off, on the stock list view, starting in the grid, and with rows
  as containers (also Cairo and right to left). Real swipes
  (`demos/scripts/drive-long-list.py`: half way and back, then all the way) pass to a
  built row, over the edge, right to left, Cairo, as a container, in the grid, with
  `Reveal` and with reduced motion. With a busy loop on every core the tour passes
  with the GPU renderer and with Cairo (three runs each) and as containers with the
  GPU renderer, and the swipe over the edge passes with both; **as containers with
  Cairo it fails one check of 36 in three runs of four**: the first opening of a row
  into the whole page shows three or four frames where the check wants five. Nothing
  is drawn wrong; frames are dropped (see the budget).
- **Budget** (`long-list`, 5000 rows, a row opened and closed every 700 ms, CPU per
  frame of the frames in which the page is on its way; the gallery and `mail` as
  before; the machine shared with a VM, so compare within a round):
  - *GPU, idle, four interleaved rounds.* Without shared elements 1.80–1.90 ms. The
    row's number into its row +0.07–0.40 (**within** 0.3 in three rounds of four);
    over the edge to a row that isn't built +0.14–0.46 (one round of four **over**);
    with `Reveal` +0.24–0.68 (**over**: the rows the list builds); the row as a
    container +0.29–0.58, over the edge +0.31–0.57 (**over** by up to 0.3). In the
    grid (three rounds, 2.38–2.61 without) over the edge −0.10–+0.25; on the stock
    list view without the animator (1.78–2.05) +0.01–0.36. No layout of the flying
    content.
  - *The gallery again* (not run after phase 3): 2.50–2.68 ms without, one photo
    +0.12–0.26 (**within**), five elements +0.31–0.65 (**within** 1). The phase 3
    build, run in the same rounds, measures the same (+0.05–0.35, +0.43–0.57).
  - *`mail` again*: 2.16–2.28 without, the transform +0.43–0.65: **over** the 0.3 it
    was within after phase 3 (looked into below: +0.23–0.42 since pictures are kept
    by value). The phase 3 build in the same rounds is at +0.28–0.51,
    so most of the difference is the day, and about 0.1 ms may be phase 4's (each
    end's clip is measured in every frame); it is inside the spread of three rounds.
  - *GPU, a busy loop on every core, two rounds.* 1.18–1.45 without; the number
    +0.09–0.17, over the edge +0.16–0.24, `Reveal` +0.41–0.81, the row as a container
    +0.43–0.63; 60 frames a second on screen in all of them. Gallery: +0.12–0.18 and
    +0.50.
  - *Cairo, idle, three rounds.* 5.71–6.28 without; the number 5.86–5.99, over the
    edge 6.18–6.34 (+0.1–0.5), `Reveal` 5.65–5.76; the row as a container 8.28–8.64,
    over the edge 7.63–8.29: **+1.9–2.6 ms**, the blurred shadow again, as in `mail`
    (8.2–8.4 → 11.7–11.8 today, and the same with the phase 3 build). 60 frames a
    second in all. Gallery 18.8–19.6 without, 18.2–18.7 with one or five elements.
  - *Cairo, a busy loop on every core, two rounds.* Without 6.1–8.2 ms and 53–55
    frames a second on screen; the number 53–54, over the edge 52, `Reveal` 55–56:
    the frame rate is kept. The row as a container 14.6–16.8 ms and **30–41 frames a
    second: a miss** of "keeps the frame rate it has" (and the first opening, which
    also takes the two pictures, shows three or four frames in all); `elevation` off
    is still the switch for the shadow. Gallery: 9–10 frames a second with or without
    elements.
- **After phase 4: a whole row as the container with software rendering.** GTK's
  Cairo renderer is what made the row-as-container case expensive, in three ways
  (measured on GTK 4.22 with `SMTH_RENDER_PROFILE`, now also in `long-list`):
  - *The blurred shadow.* GSK caches its corner masks by the float radius, and the
    radius changes in every frame of the flight, so it blurs again in every frame
    (and its table grows). `software.rs` draws the same shadow from a small reference
    box with the same pixel fractions, cut into four corners and four one-pixel strips
    that are stretched: the same bytes as the renderer's (a unit test compares them at
    scales 1, 2 and 4 over many sizes, radii, offsets and alphas). Scales where pixman's
    16.16 steps aren't exact (3, fractional) keep GSK's shadow. 1–3 ms → 0.4 + 0.2.
  - *Pictures drawn smaller.* Cairo's `GOOD` filter below a scale of 0.75 is a
    convolution, 4–15 ms for a page. A picture taken with Cairo keeps smaller copies
    (each 0.75 of the one before, made when first asked for) and is drawn from the
    one that makes the scale 0.75–1, which is bilinear. Not the same filter as
    Cairo's: on fine stripes a few pixels differ by up to 48 of 255 (the test below).
  - *Content at its size.* The renderer copies a texture before it draws it, in every
    frame, and draws it with a group for its opacity. Content drawn within half a
    device pixel of its size is drawn live instead, on whole pixels (as the moving
    children's image cache is), unless the element asks for a picture (`always`) or
    the flight froze it. And an end that isn't seen yet (a fade that hasn't reached
    it) gets its picture a little before it shows, not in the first frame.
  All three only with the Cairo renderer, at whole-pixel positions and scales 1, 2
  and 4; `__private::set_software_flights(false)` turns them off.
  `gtk-smth/tests/raster_cache.rs` (`flights_same_as_plain`) compares a row opening
  into a page at eight points of the way, drawn both ways: the same bytes with the
  default picture policy, and with `always` every pixel within a pixel and 8 of 255,
  but for at most 0.25% (the smaller copies), none off by more than 48.
- **Found on the way: a flight that takes up a new target between two frames** (the
  list scrolled away under the way back, a place over the edge answered) went on
  from where the last frame had drawn it, with the speed it had then: in the frame
  that took the new target it stood still, then rushed on, and a closing box's
  height went below zero (−70 px) on its way to the row. It now goes on from where
  its way puts it at that moment, with its speed there, and what it carries is
  relative to its base, speed too (it was the absolute speed, counted twice). The
  layer reads the frame's time before it answers requests, so that moment is this
  frame's. With a busy loop on every core the tour's "without a jump" check failed in
  about one run of three (the phase 4 build too); it no longer does.
- **The frame-count checks** of the `long-list` tour want five frames of flight, or,
  where the navigation itself had fewer (a machine so busy that its first frame, the
  one that maps the page, takes 100–180 ms), every one of those and at least three.
  That a flight was drawn in every frame of the navigation is the seamless check's,
  as before. With a busy loop on every core the first opening of a row into the
  page has four or five frames in all.
- **`mail` with the GPU renderer, again.** After phase 4 it measured +0.43–0.65 ms
  (over the 0.3). Phase 4 added nothing measurable: the phase 3 build and today's,
  timed inside the layer, spend the same (the layer's frame 0.08 ms, its drawing
  0.06–0.08, 2.85–2.90 against 2.77–2.87 ms a frame in all). Over the same navigation
  without the transform: the update phase +0.08–0.13 (the layer's tick is 0.008 of
  it), the layer's frame +0.045 and drawing +0.06, rendering two pictures, the scrim
  and the shadow, and **two pictures taken in every opening** (the row 1–2.5 ms, the
  page 2.2–2.6 ms; about 0.11 ms a frame). Those were taken again because a picture
  was kept only while the content's recording was the same render node, and the row
  (styled again when the focus comes back) and the page (unrealized when popped) draw
  anew to new nodes with the same values. **Deviation from "kept for as long as the
  recording is the same render node":** nodes are compared by value (container,
  transform, clip, rounded clip, opacity, debug, shadow, mask, colour, border, outset
  and inset shadow, texture by its texture, text by font, colour, offset and glyphs;
  any other kind only as the same node, so the worst case is another picture), and a
  picture outlives its element being unrealized, for the renderer that made it (another
  or a gone renderer drops it). A page shown again is now drawn from its picture
  from the first frame. 9 pictures in a run → 3. After, four interleaved rounds:
  +0.23–0.42 ms, the phase 4 build +0.23–0.63 in the same rounds: **at the budget,
  over in two rounds of four by up to 0.12**. What is left is GTK's work for the
  transform's frames more than the layer's own code (0.1 ms).
- **`GtkColumnView`** (after phase 4). A cell made by a column's factory is an end like
  a list row, with its item for a key. The column view is the list (its model,
  `scroll_to` for `Reveal` and `ScrollTo`, which now take a column view); its rows are
  drawn in a list view of its own below the header, so a place over the edge is at the
  edge of that, not of the column view or the scrolled window, and an element in a
  cell is cut off by what shows of the rows (that inner list view, the column view and
  the scrolled window: below the header, and at the columns the view is scrolled past
  sideways). Before, the inner list view was found as a plain list: a cell flew to its
  place and over the edge, but drawn over the header, and `Reveal` / `ScrollTo` with
  the column view were `Lost`.
  - **Deviation: no whole rows.** The brief asked for whole rows through the row
    factory (GTK 4.12) if that applies; it doesn't: a `GtkColumnViewRow` has no child
    widget (the row factory sets a row's properties: selectable, activatable, its
    accessible label), so there is nothing for a `SharedElement` to wrap. A row is as
    wide as its cells; an app that wants one element per row uses a single column.
  - **Found on the way** (GTK 4.22, stock widgets only, in the test session): a column
    view sorted while it is scrolled to the very top (a click on a header) shows no
    rows until it is scrolled; the same as the list view's splice above. The layer has
    no rows to go by then, and the element stays with its page. Sorted further down,
    a stock column view stays with the rows it showed, at their new places.
  - **Tests**: `gtk-smth/tests/shared_columns.rs` (6: open and close into a cell in
    both modes; over the top and bottom edge below the header, right to left; sorted
    by the header (`sort_by_column`, what the header's click does) to where the row is
    now, both ways; removed; a cell given another item mid-flight, no jump and never a
    negative size; `Reveal` and `ScrollTo` with the column view; cut off by the header
    and by a column scrolled half away). Demo: `columns` (`SMTH_COLUMNS_TOUR`, 23
    checks: from and into the cell, the focus back in the view, sorted by the header,
    scrolled away, scrolled away mid-way, removed, `Reveal`); passes with GL and Cairo,
    right to left, as a container (`SMTH_COLUMNS_OPEN=bounds`), reduced motion,
    animations off, and with a busy loop on every core (GL, Cairo, Cairo as a container,
    two runs each).
  - **Budget** (`columns`' `SMTH_OPEN_BENCH`, three interleaved rounds, CPU per frame
    while the page is on its way). GPU: without shared elements 1.83–2.04 ms; a cell's
    name +0.19–0.37 (**within** 0.3 in two rounds of three, over by 0.07 in one); the
    cell opening into the page as a container −0.2–−0.06 (it takes the place of the
    slide). Cairo, idle: 6.04–6.26 without; the name −0.06–+0.51; as a container
    +0.66–1.01 (**over**). Cairo with a busy loop on every core (two rounds): 45–51
    frames a second without, the name 43–54 (kept), as a container 36–42 (**a miss**,
    as `long-list`'s row as a container).
- **Budget after the change** (Cairo, `long-list`, three interleaved rounds against
  the phase 4 build, CPU per frame while the page is on its way):
  - *Idle.* Without shared elements (the number) 5.76–6.19 ms before, 6.01–6.35
    after (the same); the row as a container 7.30–8.30 before (+1.2–2.4) and
    6.53–6.83 after: **+0.2–0.6**.
  - *A busy loop on every core.* The number 7.1–8.1 ms, 47–58 frames a second; the
    row as a container 13.9–16.0 ms and 33–39 frames a second before, 11.4–12.5 ms
    and **42–48** after: better, and still **a miss** of "keeps the frame rate it
    has". What is left is the page picture drawn scaled (the copy the renderer makes,
    1.9 ms at rest, which rises with the load), the scrim and the opacity group.
  - *GPU, idle* (three rounds, same day): number 1.60–1.92 before, 1.66–2.04 after;
    the row 1.92–2.02 before, 1.43–2.10 after: no change.
  - The `long-list` tour with rows as containers, Cairo, a busy loop on every core:
    36 of 36 in eight runs of eight (it failed in three of four with one check, and
    in about one of three with the jump).

**Phase 5, canvases** (2026-12-05):

- **What was built.** `TransitionLayer::register_bounds(key, widget, rect, drawing)`
  makes a box of a widget that draws itself (an item on a canvas, a bar of a chart) one
  end of a key, and gives a `SharedBounds` handle: `update(rect, drawing)` when the item
  moves or changes, `rect()`, `is_hidden()`, `key()`, and `element()` for its look
  (`mode`, `radius`, the container transform, `resize`); dropping it takes the box away
  (`#[must_use]`). `TransitionLayer::connect_element_hidden(key, hidden)` (the
  `element-hidden` signal) tells the widget to leave the item out while the layer draws
  it elsewhere and to draw it again when it has landed. A box is a source and a target
  like any element: in the app's own transitions and on a navigation view the layer
  follows, as a plain flight or a container transform, interrupted, turned around,
  swiped and scrubbed, cut off by a scrolled window it is in, and the target of a
  `Resolve`.
- **One element, not a second kind of end.** The handle holds a `SharedElement` that
  isn't in the widget tree and stands in for the box (`StandIn`: the widget, the rect,
  the drawing). Wherever the layer asks an end where it is (mapped, measured, under a
  page, in a scrolled window, its direction), a stand-in answers for its widget, with
  the rect carried through the widget's transform to the layer. So a box is measured
  in every frame like an element (its page's slide and its scrolled window included)
  and needs no path of its own. **Deviation:** the sketch had canvas sources go
  through `Departure::from_bounds` (measured once, at the start); a box that moves on
  the canvas mid-flight would then be left behind. Measured every frame, the flight
  follows it there and back (tested, and the `springs` tour sends the boxes away on the
  way back and opens one while they move).
- **The drawing is a render node** in the box's coordinates (its top left corner at
  0, 0), drawn by the layer scaled into the moving box: no picture is taken of it (the
  element's `picture` is `Never`), and GSK draws it again at the scale it is shown at,
  so a vector drawing (or a cairo node, as `springs` draws its boxes with the same
  cairo calls as the canvas) stays sharp as it grows. The sketch said "a picture".
  **Without a drawing the box is a place**: the other end's content flies into it
  (and out of it). **Deviation from "the content on the way is the larger end's"**:
  that holds when both ends have content; an end without any (a place) gives the
  other end's.
- **`element-hidden` is emitted while the layer draws**, before it draws its content
  (where the layer tells its elements that they start or stop flying, after layout).
  **Deviation from "signals never from inside a snapshot"**: emitted from the update
  phase, the canvas would draw the item once more in the first frame of the flight, or
  leave it out of the frame in which it lands. Told here, it queues its draw and is
  drawn without (or with) the item in the same frame; the tours check "never twice,
  never missing" on every painted frame. The docs say so: queue a draw in the handler
  and nothing else.
- **Coordinates and direction are the widget's.** The rect is where the widget draws
  the item; the layer doesn't mirror it for right to left (the canvas lays itself
  out). A container transform's look and `scale-xalign` follow the widget's direction.
- **Updates.** `update` stores the new rect and drawing; the layer draws again only
  when the box is in flight (a canvas that moves its items in every frame costs it
  nothing otherwise: measured, below).
- **Focus and accessibility.** As for list rows, the layer doesn't move the keyboard
  focus; `AdwNavigationView` gives it back to the canvas on the way back (the tour
  checks it after every return, turned around included). Canvas items aren't
  accessible objects of their own (that is the app's); the demo labels the canvas,
  describes what a click does, and opens a box with its number key. (Since
  2026-12-06 each box has one: see "accessible boxes", below.)
- **Tests.** `gtk-smth/tests/shared_canvas.rs` (6: the canvas as source and as target
  with `element-hidden` in order and a box moved mid-flight; a box as a container; a
  box without a drawing as a place; cut off by a scrolled window and dropped
  mid-flight; interrupted; reduced motion and animations off) and
  `demos/tests/shared_canvas_nav.rs` (6, on a real `AdwNavigationView`: push and pop in
  step with the page in every frame, plain and as a container, both directions; the
  canvas leaves the box out, checked on the pixels; moved while the page was open and
  on the way back; a push turned around ends at the box; taken away while the page is
  open; reduced motion and animations off). Demo: `springs` (a click on a box, or its
  number, opens it into its page; `SMTH_SPRINGS_TOUR`, 27 checks: from and into the box
  in every frame, the focus back on the canvas, sent elsewhere while open, moving on
  the way back, opened while moving, zoomed, turned around), passing with GL and Cairo,
  right to left (both renderers), reduced motion, animations off, and with a busy loop
  on every core (GL and Cairo, three runs each). `demos/scripts/drive-springs.py`
  swipes the page back half way and lets go, then all the way, with simulated fingers
  (12 frame checks: a container transform in every frame, as far open as the page is
  in, its box the transform's, no frame without the box or with it twice): passes left
  to right, right to left and with Cairo.
- **The tour's "no jump" check** compares each frame's box with the container
  transform's from the box (where it is in that frame) to the page at the flight's
  openness, and wants the openness to go one way or turn once without a jump. A check
  of pixel steps between frames (as in the other tours) failed in one or two GL runs
  of six on a navigation that skipped frames (the page's own steps were as large); the
  flight was where the transform puts it in every frame.
- **Budget** (`springs`, a box opened into its page and closed every 700 ms,
  `SMTH_OPEN_BENCH`, CPU per frame while the page is on its way, interleaved rounds):
  - *GPU, idle* (seven rounds, two sessions): without shared elements 5.00–5.47 ms;
    the box as a container −0.11–+0.28 in six rounds, +0.85 in one: **within 0.3**
    but for one round. `mail` the same day: +0.16–0.37.
  - *Cairo, idle* (six rounds): 6.39–6.80 ms without, +0.7–1.6 with (**over**). The
    whole of it is the scrim and the shadow: without them (a trial build) +0.0–0.1.
    The box's drawing costs nothing measurable (a cairo node, a plain rounded colour,
    or none: the same).
  - *A busy loop on every core.* GPU: 55.9–58.7 frames a second without, 58.4–59.6
    with (kept, +0.2–0.6 ms). Cairo: 45–52 without, 33–40 with (**a miss**, as `mail`
    the same day: 41–42 without, 29–30 with). Without the scrim and the shadow 40–44.
  - *A canvas whose boxes move* (`SMTH_CANVAS_BENCH`, the boxes sent somewhere every
    700 ms, their handles updated in every frame they move, three rounds): GPU
    −0.16–+0.14 ms, Cairo −0.13–−0.07, Cairo with a busy loop on every core 56.6–58.0
    frames a second against 56.6–58.4: nothing measurable.

**The gallery, `mail` and `long-list` again** (2026-12-05, after phase 5 and the
column view; GPU renderer unless said, idle, three interleaved rounds, CPU per frame
of the navigation):

| Case | Without shared elements | With | Against the budget |
|---|---|---|---|
| Gallery, one element | 2.34–2.65 ms | +0.05–0.33 | within 0.3 in two rounds of three (over by 0.03 in one) |
| Gallery, five elements | 2.34–2.65 | +0.32–0.76 | within 1 |
| `mail`, the message as a container | 2.31–2.52 | −0.03–+0.26 | within (was +0.23–0.42) |
| `long-list`, a row's number | 1.46–1.58 | −0.02–+0.76 | within in two rounds, over in one (its update phase alone 0.79) |
| `long-list`, the row as a container | 1.46–1.58 | +0.42–0.52 | **over** (as before: +0.3–0.6) |
| `long-list`, the row as a container, Cairo | 5.88–6.06 | +0.33–0.52 | as after the software change (+0.2–0.6) |

- **The gallery's frames reach the screen late**: 59.3–59.4 frames a second on screen
  without shared elements, **39.9–40.4 with one or five** (67 refreshes without a new
  frame in a 6 s run). `mail` and `long-list` show 58–60 in every case. The build this
  round started from (before part 1) shows the same 40, so it is older than this
  round's changes. GTK draws a frame at every refresh while the page moves (a trace of
  the frame counter); what comes late is the presentation, so it is the rendering of
  the frame (the scaled photo, in the headless shell's GL, which may be Mesa's
  software rasterizer there) or the compositor. Not looked into further; to check on
  real hardware first (the TODO has it).

**After phase 5: a lighter scrim and shadow with software rendering** (2026-12-05):

- **What was asked.** With Cairo a whole-page container transform was over the budget
  idle (`springs` +0.7–1.6 ms) and a miss with every core busy, and the cost was put on
  the scrim and the blurred shadow. The owner's decision: an option for a cheaper scrim
  and shadow with software rendering, the full look staying the default.
- **API.** `TransitionLayer:software-effects` (`SharedEffects`, `SmthSharedEffects`):
  `Full` (the default, the look as designed, pixel for pixel what the renderer draws)
  or `Light`. It only changes anything when the layer is drawn by GTK's Cairo renderer
  at a whole scale; with a GPU renderer the nodes are the same (tested), so an app can
  set it once without looking at the renderer, which is the "automatic when software
  rendered" the brief suggested: no third value is needed. On the layer, not on
  `ContainerTransform`: how much a machine can draw is the app's (or the user's)
  choice for all its transitions, not a part of one element's look.
- **`Light`, the shadow.** The full look's cheaper way (`software.rs`, after phase 4)
  draws the renderer's own bytes, which depend on where the box's edges fall between
  device pixels and on the exact corner radius and strength, all new in every frame,
  so its small reference box is blurred again in every frame: 0.42–0.69 ms a frame for
  the two shadows, about what GSK's own shadow costs (0.32–0.49). `Light` keeps the
  reference: the box's shadow is put on whole device pixels (up to half a pixel from
  the box), its corner radius on quarter pixels, its strength applied to the kept
  pixels (made fainter, not blurred again), so a flight blurs once per quarter pixel
  of radius the first time it is seen and never after (kept up to 16 MiB). Building a
  frame's shadow: 0.006 ms. Against the renderer's own shadow: within one step of 255
  on whole units, within 6 between units at scale 2, and in a whole flight a few
  pixels under the box's corners up to 16 (`raster_cache.rs`,
  `light_effects_close_to_full`; `software.rs` unit tests).
- **The scrim, both ways.** With software rendering the scrim isn't drawn under an
  opaque box (its colour opaque, the box not fading): four parts around the inside of
  the box's corners, on whole device pixels. The same pixels to the byte
  (`flights_same_as_plain` with a box colour), so this is in the full look too.
  Nothing else about the scrim is cheaper: it is one colour node.
- **Measured** (Cairo, idle, four interleaved rounds, CPU per frame; `before` is the
  build this started from):

  | | Without shared elements | Before | `Full` | `Light` |
  |---|---|---|---|---|
  | `springs`, a box into its page | 6.37–6.52 ms | 6.79–7.75 | 7.37–7.76 | 6.87–7.53 |
  | `mail`, a message | 7.21–8.28 | 10.85–11.09 | 10.59–11.01 | 10.32–10.66 |

  Inside one run (`springs`' `SMTH_OPEN_BENCH_AB`, the two ways in turn, three runs)
  the layer's snapshot is 0.66–0.79 ms a frame `Full` and 0.13–0.18 `Light`; rendering
  the shadow's pieces costs the same both ways (a real Cairo renderer, 60 frames of a
  box opening: 0.65 and 0.63 ms). With a busy loop on every core (two rounds) nothing
  changes: `springs` 52–54 frames a second without, 36 before, 34–35 `Full`, 32–37
  `Light`; `mail` 40–41 without, 27–30 before, 29–31 `Full`, 27–29 `Light`. **Both
  still miss** "keeps the frame rate it has", and both are over the idle budget.
- **Why the rest isn't the scrim's or the shadow's drawing.** `mail` without either
  (`SMTH_MAIL_PLAIN=1`) is 7.4–8.7 ms, with only one of them 8.1–10.1, with both
  8.6–11.0. With every frame drawn whole (`GSK_DEBUG=full-redraw`) the same runs are
  10.8–11.2 without them, 11.8–12.0 `Full`, 11.6–11.9 `Light`: drawing the scrim and
  the shadow costs 0.7–1.1 ms of a whole frame (0.3 less `Light`), and the other 1–2
  ms is that a scrim that darkens step by step, and a shadow that grows with the box,
  change pixels all over the window in every frame, so the renderer draws the whole
  window again in every frame instead of the part that moved. The render profile of
  `mail` (`SMTH_RENDER_PROFILE=1`, now in `mail` and `springs` too) shows what that
  is: the list the message opens from, its rows' own shadows first (2.1 → 3.9 ms of
  a whole frame), drawn whole under the scrim in every frame, where the slide without
  shared elements shows less of it each frame. The phase 5 trial without scrim and
  shadow (+0.0–0.1) measured the frames being drawn in part, not the two being cheap.
  Making that cheaper without changing the look means drawing what is under the
  scrim from a picture while it doesn't change (see the open question in TODO.md);
  not built here.

**After phase 5: `long-list` with the row as the container** (2026-12-05/06): the
one case over the 0.3 ms budget on GPU (+0.42–0.52 ms in the table above). Profiled
in-process (`perf` and `sysprof` can't run here: `perf_event_paranoid` is 4), by
timing the layer's phases and the renderer per flying frame (`FrameStats`' meter for
snapshot against render, timers around the layer's steps, kept out of the tree).

- **Where the time goes**, per frame while the row flies (the list page under the
  scrim, the row's page opening from the row):
  - the layer's `frame()`: 0.11–0.13 ms (following the navigation view 0.03, measuring
    both ends 0.04);
  - its snapshot: 0.15–0.19 ms (recording both ends 0.04–0.07; comparing pictures by
    value 0.05–0.11);
  - rendering: about +0.3 ms, and it is the backdrop. Rendering without the backdrop
    (the lower page left out from under the scrim, for the measurement only) is
    1.50–1.54 ms against 1.68–1.90 with it. The scrim and the shadow cost nothing
    measurable on GPU.
- **What was cut.** Pictures: a drawing found the same as the kept picture by value was
  compared by value again in every frame (54–106 node comparisons a frame). Now the
  kept picture takes the new drawing's nodes once they compare equal, so the next frame
  finds the same nodes at once: 15 comparisons a frame. Text kept as a picture works
  the same way. Four interleaved rounds: without shared elements 1.73–1.90 ms; before
  +0.53–0.69, after **+0.45–0.59**.
- **Tried and dropped:**
  - The backdrop from a picture (the list page drawn once into a texture, the texture
    drawn under the scrim): taking it costs 2.8–10 ms, and it has to be taken on every
    navigation, because the list page draws itself anew after it has been unmapped (its
    rows' nodes aren't the ones from before). The first frame misses its deadline by
    that much, and over a 250 ms transition there is no gain left.
  - The backdrop unclipped (no clip node around the lower page): no difference
    outside the noise.
- **Why it can't fit without dropping a feature.** In a stock slide the lower page is
  covered by the upper page more and more as it comes in, and the renderer culls what
  is covered; in a container transform the whole list page stays visible under the
  scrim for the whole transition (Material's look, and the design's: the page the row
  opens from stays behind it), so the renderer draws all of the list's text in every
  frame, behind the box. That is the 0.3 ms, on top of the layer's own 0.26–0.32 ms.
  Leaving the backdrop out would show the window's background under the scrim, which
  stock doesn't and the design rejects. **Result: a miss, +0.45–0.59 ms against 0.3**;
  the budget is unchanged. The other cases are within it (the table above, and the
  re-run at the end of this round below). An app that wants the cheaper look can use
  the row's content as the element (`long-list`'s default, a row's number: within) or
  a page that is the container without the list behind it.

**After phase 5: accessible boxes on a canvas** (2026-12-06): a box registered with
`register_bounds` isn't a widget, so a screen reader heard only the canvas, and on the
way back from a page it announced the canvas, not the box the page closed into (a row
is announced). Each `SharedBounds` now has an accessible object of its own.

- **API** (on `SharedBounds`): `accessible()` (a `gtk::Accessible`: the app gives it a
  label, a description or states with GTK's accessible API, as for a widget),
  `set_accessible_role` / `accessible_role` (`Button` by default: a box that opens
  into a page), `set_current` / `is_current` (the box that has the focus for
  assistive technology while the canvas has the keyboard focus; one per canvas). A box
  a flight starts from or goes to becomes current by itself; an app that opens a box
  without a flight (reduced motion, animations off) or moves the keyboard over its
  items says which with `set_current` (the `springs` demo does on every open).
- **How.** The object implements `GtkAccessible` (GTK 4.10's interface for accessible
  objects that aren't widgets, so within the crate's 4.14): its role, its box as its
  bounds (whole pixels around it, following `update`), `Focusable`, and `Focused`
  while it is current and the canvas has the focus. A widget's accessible children are
  its child widgets, and the canvas is the app's, so the canvas gets one child widget
  of the library's, a group (`SmthSharedBoundsGroup`, role `Group`) that is never
  shown, laid out or hit (its child-visible flag is off), whose accessible children are
  the boxes in the order they were registered. It is added with a canvas's first box
  and taken away with its last, or when the canvas is destroyed. The tree reads
  canvas → group → Box 1, Box 2, …
- **Deviations and what GTK forced:**
  - GTK marks an unmapped widget hidden for assistive technology (the `hidden` state
    set at `unmap` and at creation, cleared at `map`), and the group is never mapped:
    it follows the canvas's mapped state instead, set on the canvas's `map` and
    `unmap`.
  - A widget's role is set again on its context when it is rooted, which GTK refuses
    once the context is realized; naming an object's parent (`set_accessible_parent`)
    realizes the contexts up the chain. So a box names its parent and next sibling
    only once the group is in a window (until then the group and the boxes answer for
    their children and siblings through the interface). Without this, a canvas on a
    page that wasn't in a window yet gave a critical on rooting.
  - The focus is announced with `gtk_accessible_update_platform_state`, public only
    since GTK 4.18; the crate builds against 4.14, so it is looked up at run time
    (`dlsym`, after `gtk::check_version(4, 18, 0)`). On an older GTK the boxes are in
    the tree with their names, roles and bounds, and only the focus change isn't
    announced (the state is still answered when asked).
  - Changing a box's role makes its context again (GTK fixes a context's role once
    realized, as for `AnimatedContainer`'s items); what the app set on the old one
    (a label) has to be set again. Documented.
  - `GtkDrawingArea`'s role is `generic`, which may not have a name (GTK follows ARIA's
    "name prohibited"): the demo makes its canvas a `Group` to be named. Apps with a
    canvas should do the same (or use another named role); the docs say so.
- **Tests.** `gtk-smth/tests/shared_canvas.rs` `accessible_boxes`: one group under the
  canvas (never shown, focused or hit; its bounds all of the canvas), the boxes in
  order with their parent, role (default and set, changed once in the tree), label
  (`gtk_test_accessible_check_property`), bounds (whole pixels, following `update`),
  the current box after a flight and one at a time, taken away box by box, the group
  gone with the last and back with a new one. Over AT-SPI,
  `demos/scripts/check-springs-a11y.py` (in the headless session): the canvas, its
  group, six buttons "Box 1" to "Box 6" inside the canvas's extents, focusable, and,
  after going back with Alt+Left and with the page's back button pressed through
  AT-SPI's action interface, box 3 focused (and only it) with the canvas: 21 checks,
  passing with GL and Cairo, right to left, reduced motion (also right to left) and
  animations off. One thing the headless shell needs: it never activates a window by
  itself, and GTK reports no focus in an inactive window, so the script clicks on the
  page's text first.

**Phase 6, dialogs** (2026-12-06): shared elements into and out of libadwaita's
dialogs (`AdwDialog`, `AdwAlertDialog`; floating, and as a bottom sheet), drawn above
the dialog and its dimming.

- **API.** `SmthWindow` and `SmthApplicationWindow` (libadwaita's `AdwWindow` and
  `AdwApplicationWindow` with the window hook; `set_content`, `content`, `is_adwaita`;
  they *are* those windows: `dynamic_cast` to `adw::ApplicationWindow` for the rest of
  libadwaita's API; `.ui` names them after `gtk_smth::init()`), and
  `TransitionLayer::snapshot_window(window, snapshot)`, the hook itself, for an app whose
  window is a subclass of its own (called after the parent's snapshot).
  `SharedTransition::follows_dialog()` tells a dialog's transitions apart (their progress
  is the sheet's, so `seek`, `finish` and `skip` do nothing, as for a navigation). An
  element in a dialog needs nothing else: it has the same key as the one on the page.
- **How it draws.** As the spike found: a layer around the window's content is drawn
  under the dialogs, one inside a dialog is cut off by the sheet, and only the window's
  own snapshot draws above both. A flight with an end in a dialog is drawn by the hook,
  in the window's coordinates (the layer's transform to the window), and left out of the
  layer's snapshot; everything else about it (measuring, the content, pictures, the
  container transform) is the layer's as before. An element in a dialog has no layer
  above it: it registers with the window's outermost layer (the mapped layers are known
  by window).
- **How it follows the dialog.** libadwaita opens and closes a dialog's sheet on a
  spring of its own, and whatever closes it (the close button, Escape, `close()`, a
  click on the dimming, a swipe down on a bottom sheet) goes through that sheet. So, like
  the navigation view, the dialog is followed, not driven: the layer reads how far open
  the sheet is in every frame (a floating sheet: its scale, 0.8 to 1, or its opacity
  with reduced motion; a bottom sheet: `adw_swipeable_get_progress`, looked up at run
  time) and keys with an element in the dialog and one outside it fly between them on
  that progress. The sheet's own movement (the scale and its overshoot, the slide up)
  is the target's: it is measured where the sheet draws it in every frame. A dialog is
  watched once one of its elements is shown; its `closed` signal (emitted as it starts
  to close) and the hook (a sheet under a finger) make the layer look at it in the next
  frame.
- **Deviations from the design, and why:**
  - *Automatic, not explicit.* The design's decision 5 makes transitions automatic for
    the navigation view only. A dialog's dismissals (Escape, the close button, a
    swipe, the dimming) happen inside libadwaita with no hook for the app before they
    start, so an explicit transition could only follow `close()`. Dialogs are followed
    like the navigation view instead. An app's own `begin_transition` before
    `present` still works (its flight is drawn by the hook, on its own spring); keys of
    an app's own transition are left to it.
  - *The windows are made at run time.* The library doesn't link libadwaita, and a
    dialog only opens inside an `AdwWindow` or `AdwApplicationWindow` (in any other
    window it is a window of its own). So `SmthWindow` and `SmthApplicationWindow` are
    registered when first needed, as subclasses of libadwaita's windows found by their
    `get_type` functions in the process (their class and instance sizes copied, the
    snapshot chained). Without libadwaita they are GTK's windows with the hook.
  - *No scrim above a dialog.* A container transform into a dialog doesn't draw its
    scrim: the dialog dims the window itself, and a second scrim above the dialog
    would darken the dialog it opens into. Its shadow and rounded box are drawn.
  - *Reduced motion: nothing flies, a swipe included.* The brief: libadwaita's own
    animation (the dialog fades in and out; the elements fade with it). The design's
    decision 11 (a swipe at reduced motion follows the fingers) is for the navigation
    view; on a bottom sheet the elements ride the sheet under the finger as they are.
    Animations off: the dialog is there at once, nothing flies.
  - *Where a run ends.* At the moment the sheet is all the way open, not when its
    spring has settled: the floating sheet overshoots (its damping is 0.62) and that is
    the dialog's own movement, which its elements make with it, drawn in place by then.
    A new run starts when the sheet's `open` changes or it is pulled more than 3% from
    open (libadwaita's springs dip below open by under 1% as they settle; without the
    threshold each dip was a transition of its own). A run that starts with the sheet
    already pulled starts where the element is drawn.
  - *Other windows.* The design: no flight, "a fade at both ends". As built nothing is
    added: a dialog in a window without libadwaita, or a separate window, opens and
    closes as GTK and the window manager do, and its elements and theirs on the page
    stay where they are. Wayland gives no window positions to fly between, and a fade
    of our own on top of the window manager's would be a second animation.
  - *Without the hook* nothing flies into or out of a dialog (an explicit transition
    included: its target in a dialog isn't paired and the source falls back), as the
    design says.
- **What GTK and libadwaita forced** (found on the way):
  - GTK marks a window drawn at the end of its snapshot. A draw queued on the layer from
    inside the window's snapshot (the hook seeing a sheet under a finger) left the layer
    marked under a window that wasn't, and every later `queue_draw` stopped at the
    layer: the window never drew again (the reduced motion test froze). The hook asks
    for the layer's draw from a tick callback in the next frame.
  - GTK keeps a widget's opacity in 8 bits, so a floating sheet's progress is read from
    its scale where it has one (to 1/255 otherwise).
  - GSK's Cairo renderer can't draw a 3D matrix transform (it draws the node hot pink),
    and a transform made from a `graphene::Matrix` counts as one even for a plain
    translation. The hook's transform, and the layer's for containers' flying children,
    are made 2D (a translation, a scale, or a 2D matrix).
  - A modal dialog is a grab: events start their propagation at the dialog, so a
    window's own controllers don't see them (the demo's pointer report listens on the
    dialog too).
  - A bottom sheet takes swipes from a finger on a touchscreen only: libadwaita gives
    touchpad swipes no swipe area, and a dialog hides the sheet's drag handle, which
    also turns off mouse drags. The swipe check shows the handle (a public property)
    and drags with the mouse: the same swipe for libadwaita. A real touchscreen swipe is
    a hand check.
- **Focus and accessibility.** The layer doesn't move the focus: libadwaita gives it
  back to what had it before the dialog opened (the tile, the Details button), with the
  hook and without it alike (tested). Flights add nothing to the accessibility tree.
- **Tests.** `demos/tests/shared_dialog.rs` (10): a floating dialog, a bottom sheet, an
  alert dialog and a container transform, each opened and closed with every frame
  checked (drawn by the hook, in step with the sheet to 0.02, between the thumbnail and
  the dialog's element measured where the sheet draws it in that frame); drawn above
  the dialog, checked on the window's pixels (the photo's own blue, not dimmed); closed
  while it opens (turns around, in step every frame, ends at the thumbnail, not
  committed); a window without the hook (nothing flies, an explicit transition
  included); right to left; the focus after the dialog closes compared with a window
  without the hook; reduced motion and animations off. Five runs each with GL and Cairo,
  no failure. `gtk-smth/tests/shared.rs` `windows_with_the_hook`: the windows without
  libadwaita (GTK's, `.ui`, content, a flight in one drawn by the layer).
- **Demo.** `gallery`: a photo's page has a Details button, and a right click or a long
  press on a tile opens the details too: an `AdwDialog` (`SMTH_DIALOG=floating`,
  `sheet`, `alert`; libadwaita's choice by default) with the photo, keyed like the
  tile's and the page's, which flies into it. The window is a `SmthApplicationWindow`.
  Tour `SMTH_GALLERY_DIALOG` (25 checks: from a tile and back, the focus back on the
  tile, closed while it opens, from the page and back with the focus on the Details
  button, every frame drawn above the dialog, in step, never missing, never twice):
  passes floating, as a sheet and as an alert, right to left (floating and sheet), with
  Cairo (all three, and right to left), and at reduced motion (18 checks: nothing
  flies). `demos/scripts/drive-dialog.py` (`SMTH_GALLERY_DIALOG_PROBE`): Escape on the
  keyboard and a click on the close button through the headless shell's remote desktop,
  and on a bottom sheet a swipe half way and back (let go: open again, not committed)
  and all the way; every frame checked by the demo. Passes floating, as a sheet and as
  an alert, right to left and with Cairo (sheet and alert).
- **Budget** (`gallery`, `SMTH_DIALOG_BENCH`: photo 7's details opened from the grid and
  closed every 700 ms, CPU per frame while the dialog's sheet moves; without:
  `SMTH_GALLERY_ELEMENTS=0`, the same dialog with nothing shared; interleaved):
  - *GPU, idle*: six rounds of 12 s: without 3.94–4.56 ms, with **−0.26–+0.32**
    (median +0.09; within 0.3 in five rounds of six). An earlier session of four
    rounds of 8 s: without 3.74–4.02, with +0.25–1.05 (over in three of four). With a
    meter around the window's content: the layer's snapshot (following the dialog,
    measuring, drawing the flight) is 0.09–0.10 ms a frame; the rest is GPU rendering,
    whose spread between rounds is as large as the budget. **Within the budget, with
    one session that says otherwise**: worth a look on real hardware.
  - *GPU, every core busy* (three rounds): CPU 2.63–3.52 ms without, +0.35, −0.02,
    +0.63 with; 57–60 frames a second on screen without, 60 with.
  - *Cairo*: the dialog itself is the cost. Without shared elements 43.7–44.1 ms a frame
    (21.5–22.1 frames a second on screen: the floating sheet's scale and dimming over
    the whole window, with GTK's software renderer); with the flight 42.2–42.6 (22.4–23.3
    on screen; the dialog's photo isn't drawn in place meanwhile). With every core busy,
    6 frames a second either way. **A miss of libadwaita's dialog with software
    rendering, not of the flight**, which costs nothing there.

**Every demo again, after phase 6** (2026-12-06; CPU per frame of the navigation,
interleaved rounds, the difference with shared elements counted per round):

| Case | GPU idle (3 rounds): without | With | Cairo idle (3 rounds): without | With |
|---|---|---|---|---|
| Gallery, one element | 2.50–2.64 ms | +0.15–0.38 | 18.79–19.41 ms | −0.88–−0.23 |
| Gallery, five elements | 2.50–2.64 | +0.36–0.64 | 18.79–19.41 | −1.01–−0.17 |
| `mail`, the message as a container | 2.16–2.30 | **+0.50–0.66** | 8.06–8.37 | **+2.56–2.90** |
| `long-list`, a row's number | 1.84–1.89 | +0.16–0.22 | 5.96–6.50 | −0.59–+0.05 |
| `long-list`, the row as a container | 1.84–1.89 | **+0.40–0.55** | 5.96–6.50 | +0.33–0.62 |
| `columns`, a cell | 2.01–2.24 | +0.03–0.22 | 5.83–6.61 | +0.01–1.01 |
| `springs`, a box into its page | 4.67–4.82 | **+0.26–0.85** | 6.71–6.90 | **+0.94–1.34** |

- **Over the 0.3 ms budget on GPU: `mail`, `springs` and `long-list`'s row**, the
  three whole-page container transforms (`columns`' is a cell into a narrower pane).
  `long-list`'s row was over before (as profiled above). `mail` and `springs` measured
  within it on 2026-12-05; to see whether phase 6 made them dearer, the build before it
  (a3bf9e3) and this one ran interleaved in one session (four rounds): `mail` +0.12–0.48
  before, +0.28–0.53 after (2.46–2.83 ms against 2.61–2.72 with the message flying);
  `springs` +0.38–0.81 before, +0.45–0.97 after (5.02–5.68 against 5.09–5.64). The same
  within the spread: this session measures every container transform higher than
  yesterday's, and phase 6 adds nothing measurable to a navigation. **Still a miss**:
  container transforms on GPU sit at the budget's edge, over it in some sessions.
- **Cairo** is as after phase 5: `mail` and `springs` over (the scrim and the shadow
  making the renderer draw the whole window, see above), the rest within or near it.
- **Every core busy** (two rounds, frames a second on screen): GPU, every case 50–60
  either way (`springs` 51.8–52.4 without, 50.2–51.0 with; CPU +0.6–0.8 for `mail`,
  +2.1–2.3 for `springs`, five gallery elements +0.80–1.11). Cairo: `mail` 37–40
  without, 28–30 with; `springs` 50 without, 37–38 with; `long-list`'s row 54–55
  without, 41–45 with: **the same three misses as after phase 5**; a row's number,
  `columns` and the gallery keep their rate (the gallery 9–10 either way).
- **The gallery's late frames, again**: on screen 59–60 frames a second without shared
  elements, 37.5–37.8 with (GPU), and 47 against 28 with Cairo. As found after phase 5
  (40 then, older than that round's changes), not looked into further; on the to-do
  list for real hardware.

**On real hardware** (2026-12-06, c318d98; a ThinkPad with an AMD Radeon 860M,
performance profile, 16 cores; in the same headless wrapper, where GTK picked its
Vulkan renderer on the GPU (RADV) and the headless GNOME Shell rendered on the GPU
too; 3 interleaved rounds of 8 s):

| Case | GPU idle: without | With | Cairo idle: without | With |
|---|---|---|---|---|
| Gallery, one element | 0.68–0.75 ms | +0.00–0.05 | 7.61–7.76 ms | −0.20–+0.11 |
| Gallery, five elements | 0.68–0.75 | +0.08–0.13 | 7.61–7.76 | −0.16–+0.36 |
| `mail`, the message as a container | 0.65–0.66 | −0.03–+0.12 | 2.86–2.97 | **+1.06–1.12** |
| `long-list`, a row's number | 0.54–0.67 | −0.06–+0.08 | 1.78–1.91 | −0.01–+0.03 |
| `long-list`, the row as a container | 0.54–0.67 | −0.03–+0.06 | 1.78–1.91 | **+0.94–1.16** |
| `columns`, a cell | 0.48–0.54 | +0.06–0.21 | 1.85–1.98 | −0.26–+0.06 |
| `springs`, a box into its page | 1.18–1.28 | +0.16–0.25 | 2.13–2.24 | **+0.92–1.10** |
| Gallery dialog | 0.72–1.02 | −0.23–+0.23 | 19.63–19.76 | −0.58–+1.01 |

- **GPU idle: every case within the budget.** The misses measured above on GPU came
  from the other machine's test session, whose CPU time per frame is 3–4 times higher
  in every case. (Checked in phase 8: not a software rasterizer. That session renders
  on its Intel HD Graphics 630, GTK with Vulkan and the shell with GL; the machine is a
  2017 quad-core i7 on a power-saving governor, shared with a VM.)
- **GPU, every core busy**: `mail` +0.11–0.19; `springs` **+0.24–0.44** (over in two
  rounds of three); `long-list`'s row **+0.30–0.49** (at or over in all three). 58–60
  frames a second on screen in every case. Small misses under load only.
- **Cairo**: the whole-page container transforms cost about 1 ms a frame more, over
  the 0.3 ms budget, but the frame rate holds: 60 idle; with every core busy `mail` 54–56
  (59 without), `springs` 58.6 (60), `long-list`'s row 60 (58–59). The other machine's
  28–45 came mostly from its session.
- **The gallery presents 60 frames a second**, with and without shared elements, GPU
  and Cairo (re-measured 2026-12-07, `bench-all.py`, 3 rounds of 8 s, idle: 59.9-60.0
  in every gallery and `declarative` photo case). The 37-39 frames a second on screen
  reported for the gallery and for `declarative`'s photo in this log were a counting
  error in the demos' frame stats, not late frames: the frame clock's counter doesn't
  advance while it idles, so the stats took the pause between two benchmark switches
  for about 22 missed refreshes whenever only two counters lay between the animations.
  The gallery hit that because its stats count one more frame per switch (the flight
  ends one tick after the page). The stats now compare only frames of the same run of
  active frames.
- **libadwaita's dialog with Cairo**: 19.7 ms a frame without the flight, 47–48 frames a
  second (22 on the other machine); the flight adds nothing measurable.

**Phase 7, `.ui` and relm4** (2026-12-06): shared elements declared the way apps
declare stock widgets, from `GtkBuilder` (`.ui` files, composite templates, list item
templates; Blueprint writes the same XML) and from relm4 (`view!`, factory components,
typed views, components' messages).

- **What was there already.** Phases 1–6 had made every setting a GObject property,
  `SharedElement` and `TransitionLayer` `GtkBuildable` (`<child>`), the layer's
  `navigation-view` an object property (so a `.ui` file names the view by `id`, even
  before it is built), and `gtk_smth::init()` the one call that registers every type
  for a builder (the design's "`ensure_types()`-style init"; no second name was added).
  Phase 7 checked all of it and filled the gaps below.
- **API added.** Eight properties on `SharedElement`, the container transform's
  progress ranges (`fade-range-start`, `fade-range-end`, `scale-range-start`,
  `scale-range-end`, `scale-mask-range-start`, `scale-mask-range-end`,
  `shape-mask-range-start`, `shape-mask-range-end`), with their own notifications and
  `container`'s; `SharedElement::bind_list_item(list_item)`; `SmthWindow` and
  `SmthApplicationWindow` subclassable (class and instance structs of their own),
  `prelude::SmthWindowExt` and `SmthApplicationWindowExt` (`set_content`, `content`
  for subclasses), `Default` for `SmthApplicationWindow`; with the `relm4` feature,
  relm4's `ContainerChild` and `RelmSetChildExt` for `SharedElement`, `TransitionLayer`
  and the two windows.
- **Deviations from the design, and why:**
  - *The container transform's look as flat properties only, not a custom tag.* The
    sketch had a boxed property plus flat properties "for the common fields". Built:
    every field is a property (the ranges were the missing ones), and there is no
    buildable custom tag (`<container-transform>…`). GTK's convention for a widget's
    settings is properties, which `.ui` files, Blueprint, bindings and relm4's `view!`
    (a setter per property) all reach; a custom tag (like `GtkLabel`'s
    `<attributes>`) reaches only GtkBuilder XML: Blueprint has custom-tag syntax for a
    fixed set of GTK and libadwaita types and none for an extern type such as
    `$SmthSharedElement`. The boxed `container` stays for code.
  - *No colour is `rgba(0,0,0,0)`.* A `.ui` file can't unset a boxed property:
    GtkBuilder parses a colour with `gdk_rgba_parse`, which takes neither an empty value
    nor `transparent`. So a scrim or container colour with no alpha is stored as none
    (`set_container` normalizes it, from code too): it draws nothing either way, and
    `scrim()` then says `None`.
  - *The windows had to become real classes for templates.* They are registered at run
    time as subclasses of libadwaita's windows (phase 6); a composite template needs to
    subclass them, which needs the class and instance sizes on the Rust side. They are
    libadwaita's layouts (`AdwWindowClass` is `GtkWindowClass` plus four pointers; the
    instance adds nothing), and the registered size is never smaller than that, so a
    subclass fits with or without libadwaita. A subclass's snapshot goes through the
    hook (tested in `shared_builder.rs` without libadwaita, and by the `declarative`
    tour's dialog, drawn by the hook of a template window). Template callbacks get the
    template as `&self` when the signal is connected `swapped` in the file (GTK's rule;
    the demo's file shows it).
  - *relm4 needed two trait impls, not nothing.* The sketch said nothing relm4-specific
    was needed. Properties are (every setter is a `view!` line, `#[watch]` included),
    but nesting a widget in an element (`gtk_smth::SharedElement { gtk::Picture {…} }`)
    needs relm4's `RelmSetChildExt`, which relm4 implements for its own list of GTK and
    libadwaita bins; the library implements it for its bins and windows (the windows'
    child is their `content`, as for `adw::ApplicationWindow`). `#[wrap(Some)] set_child`
    works as well.
  - *Keys in relm4 factories follow the model.* The sketch had a factory component set
    its key in `init_widgets` from its item's id. Built (and tested): `#[watch] set_key`
    in the component's `view!`, so a component whose model changes takes the new key;
    a `FactoryVecDeque` doesn't recycle widgets (a removed component's root is
    destroyed, which unregisters it). relm4's typed views do recycle: a row keys itself
    in `RelmListItem::setup` with `bind_list_item`, whose key is relm4's own item (the
    `BoxedAnyObject` in the view's model), so `Resolve::Auto` finds it there and the way
    back to a row without a widget goes over the edge (tested).
  - *A `SharedTransition` isn't put in messages.* The brief asked for a transition
    "reachable from component messages". relm4 wants messages that can cross threads
    (a `FactoryVecDeque`'s forwarded output and commands require `Send`), and a
    `SharedTransition` is a main-thread object (`!Send`); the first demo did put one in
    a message and didn't compile once a factory was forwarded to the same component.
    Built: the transition is begun in `update_with_view` (the widgets are at hand
    there) before the change, kept in the model, sought and finished by the messages
    that follow, and its end is sent back by `connect_finished` as a plain message
    (`Msg::ZoomFinished(committed)`). No helper: it is three lines (tested in
    `relm4_shared.rs`, `a_transition_through_messages`).
  - *Lists from a `.ui` file bind `key-item` to the item.* As the sketch said:
    `<binding name="key-item"><lookup name="item">GtkListItem</lookup></binding>`; an
    unbound row's key is none, a recycled one's the new item's. A string key looked up
    from the item would work for pairing but not for `Resolve::Auto`, which looks for
    the key's item in the list's model. From code, `bind_list_item` does the same
    binding (the phase 4 way, setting the key in `bind` and clearing it in `unbind`,
    still works).
- **Not verified here: Blueprint.** No `blueprint-compiler` on this machine. The XML the
  tests and the demo use is what Blueprint writes for extern types (`$SmthSharedElement`
  with properties and `bind`), but no `.blp` file was compiled (in findings.md).
- **Tests.** `gtk-smth/tests/shared_builder.rs` (6): every writable property of both
  types from one `.ui` file (and a check that a new property can't be left out of it),
  `<child>` and `child`, the view by `id`, the ranges' notifications; no colour from a
  file; a composite template on `SmthWindow` that flies its elements and draws through
  the hook; a `.ui`-only list (a `GtkBuilderListItemFactory` template keyed by item, the
  page's element bound to the selection's item, the `resolve` signal connected in the
  file through a `GtkBuilderRustScope`) that opens and closes as one content and as a
  container, goes back over the edge with nothing scrolled after the rows were recycled
  (each recycled row keyed with its new item), and into the row when the file's handler
  says `Reveal`; `bind_list_item` in a signal factory. `demos/tests/relm4_shared.rs` (4):
  a component's `view!` with the window, the layer around a navigation view (named),
  nested children and properties, a push and a pop in step; factory components keyed by
  their model (a changed id, a removed card, an explicit transition from a card); a
  `TypedListView` keyed with `bind_list_item`, back over the edge after scrolling; a
  transition begun, sought, let go (not committed, the old page back) and committed
  through messages.
- **Demo.** `declarative`: one photo app (a grid of 60 photos, three album cards, a
  photo page with a zoom, a details dialog) built three ways, the same on screen:
  `SMTH_BUILD=ui` (a composite template on `SmthApplicationWindow`, everything about
  the elements in `window.ui`), `relm4` (a component; the grid a `TypedGridView`, the
  albums a factory, the zoom from messages) and `rust` (the reference). One tour
  (`SMTH_TOUR`, 44 checks, each transition checked on every painted frame: flown, landed
  where its end is, never missing, never twice; the look each build declared; over the
  grid's edge with the recycled tiles keyed; the dialog drawn by the hook; the app told
  of the zoom's end) passes for all three builds with GL, Cairo, right to left, and at
  reduced motion (33 checks: nothing flies on the view or into the dialog).
- **Budget: no cost per frame.** Nothing of a builder or of relm4 runs while a flight
  moves: a binding or a `#[watch]` sets a key when the app changes what is open, before
  the transition, and the layer's work per frame is the same whoever made the elements.
  Measured with `declarative`'s `SMTH_BENCH` (a photo opened and closed every 700 ms; an
  album, a container transform into the whole page; the details dialog), the three
  builds interleaved, four rounds of 8 s, CPU per frame of the frames that move, in the
  headless session on the development machine (which reads 3–4× higher than real
  hardware, see "On real hardware": compare within the table only). The difference to
  the Rust build is counted per round:

  | Case | Rust | `.ui` − Rust (median) | relm4 − Rust (median) |
  |---|---|---|---|
  | GL, a photo | 2.29–2.56 ms | −0.14…+0.17 (+0.08) | −0.28…+0.15 (−0.04) |
  | GL, an album (container transform) | 2.13–2.33 | −0.05…+0.03 (+0.02) | −0.15…+0.08 (−0.02) |
  | GL, the details dialog | 2.42–3.41 | −0.22…+0.27 (+0.10) | −0.23…+0.54 (−0.04) |
  | Cairo, a photo | 17.35–18.48 | −0.15…+0.95 (+0.08) | −0.41…−0.01 (−0.11) |
  | Cairo, an album | 20.02–20.93 | −0.18…+0.04 (−0.17) | −0.23…+0.43 (+0.10) |
  | Cairo, the dialog (eight rounds) | 9.81–13.21 | −2.91…+0.84 (−0.30) | −2.98…+1.34 (+0.13) |

  Every spread straddles zero; the frames presented are the same for the three (GL: a
  photo 39 a second on screen, the album and the dialog 59–60; Cairo: 28, 42–43 and
  59–61). With a photo's page open and nothing moving, no frame is drawn in 5 s and the
  process spends 0.09–0.16 ms of CPU a second in every build (relm4's runtime adds
  nothing measurable while idle). The photo's 39 frames a second on screen are the
  gallery's late frames (open since phase 5), the same in every build.

**Phase 8, benchmark and docs** (2026-12-06):

- **One command for every benchmark**: `demos/scripts/bench-all.py` (see
  [demos/benchmarks.md](demos/benchmarks.md#the-shared-element-benchmark)). It runs the 14 cases
  measured in phases 1–7 (23 runs: the gallery with none, one and five elements, its
  dialog, `mail`, `long-list`'s number and row, `columns`, `springs`, `declarative`'s
  photo, album and dialog in three builds), each with the GPU renderer and with Cairo,
  in interleaved rounds whose order flips every round, idle or with a busy loop on every
  hardware thread (`--busy`; killed by signal handlers and by the kernel, through
  `PR_SET_PDEATHSIG`, however the script ends). One table: without, the difference per
  round (min–max, median), the budget, the verdict, the frames a second on screen; above
  it the CPU and power profile, the GPU the headless shell renders on (from its log) and
  the renderer and device GTK picked (from `GSK_DEBUG=renderer`, `GDK_DEBUG=vulkan`),
  with software rendering flagged. Started outside the test session it builds the demos
  and runs itself through `headless.sh`. The idle set takes 23 minutes (3 rounds of 8 s;
  `--quick` is one round of 4 s). In Python, like the `drive-*.py` scripts, for the table.
- **What the development machine's session renders with** (the open question from "On
  real hardware"): not software. GNOME Shell composites with GL on `renderD128` (i915,
  the "boot VGA" GPU it picks of two), and GTK picks its Vulkan renderer on the Intel HD
  Graphics 630 (llvmpipe is listed third and not used). Its higher CPU per frame is the
  machine: a 2017 quad-core i7-7700HQ on the `powersave` governor and the balanced
  profile, with a VM and other work running. Choosing the NVIDIA GTX 1050 Ti for GTK
  (`MESA_VK_DEVICE_SELECT=10de:1c8c`; GTK has no device variable of its own) is far
  slower (37 ms a frame for `mail`: every frame crosses to the Intel GPU the shell
  composites on), so the wrapper is left as it is. The verdicts come from real hardware
  (decision 18).
- **One run here**, idle, at 63d26d5 (the machine shared with a VM and another
  project's benchmark, so the spread is wide):

  | Case | Renderer | Without | With (difference) | Budget | Verdict | On screen |
  |---|---|---|---|---|---|---|
  | Gallery, one element | GPU | 2.63–2.96 ms | −0.93–+0.54 (+0.14) | 0.3 | over in 1 of 3 | 59.9 → 37.8 (fewer) |
  | Gallery, one element | Cairo | 16.28–20.58 ms | −0.59–−0.22 (−0.58) | 0.3 | within | 50.9 → 30.5 (fewer) |
  | Gallery, five elements | GPU | 2.63–2.96 ms | −0.79–+0.88 (+0.57) | 1.0 | within | 59.9 → 37.6 (fewer) |
  | Gallery, five elements | Cairo | 16.28–20.58 ms | −1.21–−0.02 (−0.48) | 1.0 | within | 50.9 → 30.4 (fewer) |
  | Gallery dialog | GPU | 2.32–4.81 ms | +0.03–+0.34 (+0.07) | 0.3 | over in 1 of 3 | 60.0 → 60.0 |
  | Gallery dialog | Cairo | 34.82–42.97 ms | −0.87–+0.15 (−0.36) | 0.3 | within | 27.8 → 28.3 |
  | mail, the message as a container | GPU | 1.94–2.62 ms | +0.45–+0.86 (+0.75) | 0.3 | **over** | 59.9 → 58.8 |
  | mail, the message as a container | Cairo | 7.10–8.68 ms | +1.26–+3.07 (+1.83) | 0.3 | **over** | 61.6 → 59.7 |
  | long-list, a row's number | GPU | 1.20–2.28 ms | +0.00–+0.22 (+0.14) | 0.3 | within | 60.0 → 60.0 |
  | long-list, a row's number | Cairo | 6.30–6.54 ms | +0.04–+0.54 (+0.07) | 0.3 | over in 1 of 3 | 59.9 → 60.0 |
  | long-list, the row as a container | GPU | 1.20–2.28 ms | +0.11–+0.50 (+0.48) | 0.3 | over in 2 of 3 | 60.0 → 60.0 |
  | long-list, the row as a container | Cairo | 6.30–6.54 ms | −0.14–+0.16 (+0.15) | 0.3 | within | 59.9 → 59.7 |
  | columns, a cell | GPU | 1.29–2.54 ms | −0.27–+1.47 (+0.18) | 0.3 | over in 1 of 3 | 59.8 → 59.7 |
  | columns, a cell | Cairo | 5.51–6.10 ms | +0.39–+0.94 (+0.76) | 0.3 | **over** | 60.0 → 59.9 |
  | springs, a box into its page | GPU | 3.46–5.19 ms | +0.52–+1.04 (+0.75) | 0.3 | **over** | 59.9 → 59.9 |
  | springs, a box into its page | Cairo | 6.34–7.25 ms | −0.23–+0.55 (+0.44) | 0.3 | over in 2 of 3 | 60.0 → 59.7 |
  | declarative, a photo: .ui − Rust | GPU | 1.36–2.63 ms | +0.00–+0.17 (+0.06) | 0.3 | within | 39.1 → 38.9 |
  | declarative, a photo: .ui − Rust | Cairo | 16.77–18.00 ms | −0.47–+0.17 (−0.45) | 0.3 | within | 28.5 → 29.0 |
  | declarative, a photo: relm4 − Rust | GPU | 1.36–2.63 ms | −0.04–+0.71 (+0.01) | 0.3 | over in 1 of 3 | 39.1 → 39.1 |
  | declarative, a photo: relm4 − Rust | Cairo | 16.77–18.00 ms | −0.35–+1.42 (−0.05) | 0.3 | over in 1 of 3 | 28.5 → 28.8 |
  | declarative, an album: .ui − Rust | GPU | 2.41–2.75 ms | −0.18–+0.19 (+0.01) | 0.3 | within | 59.9 → 59.8 |
  | declarative, an album: .ui − Rust | Cairo | 17.91–21.54 ms | −0.28–+0.62 (+0.59) | 0.3 | over in 2 of 3 | 46.1 → 45.9 |
  | declarative, an album: relm4 − Rust | GPU | 2.41–2.75 ms | −1.39–−0.08 (−0.59) | 0.3 | within | 59.9 → 59.9 |
  | declarative, an album: relm4 − Rust | Cairo | 17.91–21.54 ms | −0.19–+3.18 (+0.80) | 0.3 | over in 2 of 3 | 46.1 → 45.3 |
  | declarative, the dialog: .ui − Rust | GPU | 2.13–3.59 ms | −0.37–−0.19 (−0.28) | 0.3 | within | 59.8 → 59.7 |
  | declarative, the dialog: .ui − Rust | Cairo | 8.48–12.82 ms | +0.25–+3.54 (+0.42) | 0.3 | over in 2 of 3 | 60.0 → 60.0 |
  | declarative, the dialog: relm4 − Rust | GPU | 2.13–3.59 ms | −0.65–−0.20 (−0.30) | 0.3 | within | 59.8 → 59.8 |
  | declarative, the dialog: relm4 − Rust | Cairo | 8.48–12.82 ms | −0.05–+2.44 (+1.76) | 0.3 | over in 2 of 3 | 60.0 → 59.5 |

  The same picture as after phase 6 on this machine: whole-page container transforms
  (`mail`, `springs`, `long-list`'s row) over on GPU here and within on the ThinkPad;
  Cairo over for `mail` (and `columns`, `springs` in some rounds); the gallery's late frames on screen (37.8 against 59.9);
  `declarative`'s builds within the spread of each other. The final table comes from
  the ThinkPad with this script (in TODO).
- **Docs**: the user guide [docs/shared-elements.md](docs/shared-elements.md) (concepts,
  a how-to per case with Rust and relm4 first and `.ui` briefly, motion levels,
  pictures, software rendering, the budget with the real-hardware table, known limits,
  requirements); the README's long section became a summary pointing to it; the crate
  docs have a compiled quick start for shared elements; every public item was already
  documented (`#![warn(missing_docs)]`, `cargo doc -D warnings` clean with and without
  `relm4`).
- **Release readiness** (no release made): CHANGELOG's Unreleased is one Added, one
  Changed and one Fixed section (it had two of the latter two), with a summary and the
  three breaking changes called out, so the next version is 0.2.0. MSRV holds: `cargo
  +1.92 check -p gtk-smth --all-targets`, `cargo +1.93 check` with `relm4` and the whole
  workspace pass, and 1.92 with `relm4` is refused by relm4 as documented. Clippy is clean
  on both feature sets. `cargo package -p gtk-smth --list` has the 38 sources, the 10
  test files, `README.md`, `Cargo.lock`, and the package builds from its tarball;
  `cargo publish --dry-run` is refused because the crate has `publish = false` (releases
  are git tags, on purpose). The package has no licence text (`COPYING` is at the
  workspace root); only matters if it is ever published. The crate description now
  names shared element transitions and list animations.

## Spike results

Two throwaway experiments, run in a headless GNOME Shell (1280 × 800,
`GSETTINGS_BACKEND=memory`), libadwaita 1.9, GTK 4.22. The one that followed the
navigation view is gone now that phase 2 is built: what it found is pinned by
`libadwaita_behaves_as_assumed` and the other tests in
[`demos/tests/shared_nav.rs`](demos/tests/shared_nav.rs) (the mapped pages, the offsets
of a push and a pop, the jump when a pop interrupts a push, the crossfade at reduced
motion), and its real swipe is
[`demos/scripts/drive-gallery.py`](demos/scripts/drive-gallery.py) on the `gallery`
demo (let go early, and all the way). The one for dialogs is gone too since phase 6:
what it found is how the window hook draws (above), pinned by
`demos/tests/shared_dialog.rs`.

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
