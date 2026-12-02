# gtk-smth — to do

What's left before `AnimatedLayout` can be the base of real apps. The rule: it has to
match stock GTK widgets in functionality, so no shortcuts that drop features.

## Text reflow cost (in progress)

Details and numbers: [shaping-cache.md](shaping-cache.md).

- [x] Measure where Pango's re-layout at a new width goes
      ([pango_breakdown.rs](prototype/examples/pango_breakdown.rs))
- [x] Check upstream: Pango main (unreleased 1.59) already halves plain wrapping
- [x] Ellipsized labels (what the tiles use) got none of that speed-up: allow glyph reuse
      when ellipsizing (local patch)
- [x] Keep the itemized and shaped paragraph across width changes (local patch,
      [pango-patches/](pango-patches/)): ellipsized re-layout 87 → 22 µs, demo frame
      ~7 → ~4.5 ms
- [x] Correctness check against fresh layouts
      ([pango_cache_check.rs](prototype/examples/pango_cache_check.rs)) and Pango's tests
- [x] Extend the check: vertical text, `pango_layout_copy`, context and font map changes,
      each layout setter on its own, with negative controls
- [x] Re-measure the low-end setup: the machine was busy, so the bench now counts CPU time
      per frame; the patch saves ~3 ms (20.5 → 17.8 ms), and text is no longer the limit
      there (`FastLabel` doesn't do better)
- [ ] Remaining cost: line breaking itself (17–22 µs vs a few µs in `FastLabel`)
- [ ] Check GtkLabel's own work per new width (measure + allocate is still ~11 µs with the
      patch); see whether GTK needs a matching change

## Match stock widgets

- [x] GObject properties (layout, size mode, spring; columns and the rest on the layout
      object) usable from `.ui` files and bindings; span and featured as properties of each
      child's `AnimatedLayoutItem`
- [x] Accessibility: list / list-item roles, item positions, keyboard reorder
      (Alt+Shift+arrows), announced; checked over AT-SPI
- [x] Scroll the focused tile into view (its final place, also while it moves)
- [x] Proper `measure` (min/natural for any width), so it works outside a scrolled window
- [x] Test right-to-left and hidden children: drag in right-to-left used the demo's own
      unmirrored rectangles and counted hidden tiles, now it asks the container
- [x] Selection like `GtkFlowBox` (modes, Ctrl/Shift click, keyboard, single-click
      activation, `:selected`, accessible states), and a rubber band (by area, like
      `GtkGridView`; previews its outcome, autoscrolls); checked over AT-SPI
- [x] A list-model API (`bind_model`, like `GtkFlowBox`) for apps that don't use relm4:
      removals fade, insertions grow in, an item removed and re-added in one change (or one
      main loop turn) moves with its selection and focus; `tiles-model` demo
- [x] The rest of `GtkFlowBox`: filter and sort functions (animated; ignored with a
      warning when a model is bound, as in `GtkFlowBox`), `homogeneous`,
      `min/max-children-per-line` (with `columns` 0), `row-spacing` / `column-spacing`
      (animated); padding is CSS. Filtered children checked over AT-SPI
- [x] Drag to reorder in the container (`reorderable`, opt-in, through `reorder`):
      autoscroll, right to left, Escape, touch via long press; the demos use it
- [ ] Drags between containers (`GtkDragSource` / `GtkDropTarget`, a content provider for
      the item), e.g. moving a tile from one `AnimatedLayout` to another
- [x] Decide: Grid with `homogeneous` off could size each row on its own, like
      `GtkFlowBox`'s lines. Settled by the layout objects: `GridLayout` keeps all rows
      alike (existing grids don't change), `FlowLayout` is `GtkFlowBox`'s allocation
      ported line for line from GTK 4.22 `gtkflowbox.c` (each line sized on its own,
      aligned columns, both orientations, `homogeneous`, children per line, spacing,
      `halign`/`valign` as item and line alignment); a widget test checks it gives every
      child the same box as a real `GtkFlowBox`
- [ ] Accessibility: GTK implements the AT-SPI `Selection` interface only for its own
      widget types (`gtkatspiselection.c`), so screen readers get per-item `selected`
      states but can't select through AT-SPI; needs a `GtkAccessible` hook upstream

## Architecture

- [x] **Custom layouts.** `AnimatedLayout` keeps the shared machinery (springs and
      retargeting, size modes, removal fade, selection, accessibility, keyboard, drag,
      `bind_model`, filter and sort); the arrangement is a public, pluggable layout object,
      `AnimatedLayoutManager` (an abstract GObject class apps subclass, like
      `GtkLayoutManager`), set with the container's `layout` property and switchable at run
      time with animation. See the prototype README for the interface and migration
  - [x] Measure in both directions (minimum and natural, height-for-width and
        width-for-height) and place each child with a box, a full transform (translate,
        rotate, scale, skew, 3D tilt with perspective, around a pivot), opacity and
        drawing order, all animated with the springs; picking (clicks, drop targets,
        rubber band) follows the drawn shape
  - [x] Not tied to vertical flow: the layout names its main direction (keyboard paging,
        scroll-to-focus margins, autoscroll in both directions), can size by what the
        scrolling view shows (`LayoutChildren::scroll_extent`), and can ask the view to
        snap to the nearest child edge when scrolling stops
  - [x] The layout answers keyboard navigation (direction, Home/End, page) and the
        accessible roles of the container and its children, with defaults (spatial
        navigation; list and list item). Roles can change while shown (see findings)
  - [x] Tile features (selection, rubber band, drag to reorder, spans, list semantics
        such as positions in the set) are opt-in through `features()`
  - [x] Built-in layouts on the same public interface: `GridLayout` (rows alike),
        `FlowLayout` (`GtkFlowBox`'s lines), `ListLayout`, `MasonryLayout`,
        `FeaturedLayout`, and `PaneLayout`: 2–4 panes side by side that become a
        horizontal snap-scrolling row, one view wide, when narrow; open, close, reorder
        and the switch animate (`panes` demo). An app's own layout, `RadialLayout` (a
        ring with 3D tilt, the selected child in front), lives in the `tiles-prototype`
        demo, outside the library
  - [x] Find out whether the animation can also wrap GTK's own layout managers
        (`GtkBoxLayout`, `GtkGridLayout`, custom ones), so plain containers glide too.
        **Not directly; only through stand-ins.** Read in GTK 4.22:
        - A widget with a layout manager never runs its own code: `gtk_widget_allocate`
          calls `gtk_layout_manager_allocate` *instead of* the class `size_allocate`
          (`gtkwidget.c`), and measuring and the request mode go to the manager too
          (`gtksizerequest.c`). So the container can't set a GTK manager on itself and
          still step in.
        - A manager places children by calling `gtk_widget_size_allocate` /
          `gtk_widget_allocate` on the real children of the widget it serves (it walks
          `_gtk_widget_get_first_child`); there is no call that only computes the boxes.
        - It only works on that widget: `gtk_layout_manager_set_widget` is private and
          refuses a second widget, and `gtk_layout_manager_get_layout_child` (the
          per-child properties of `GtkGridLayout`, `GtkConstraintLayout`, ...) is a
          critical for any other parent; `get_request_mode` fails without a widget.
        - All GTK managers are final types (`G_DECLARE_FINAL_TYPE`), so they can't be
          subclassed to catch the allocation either.
        - What would work: an `AnimatedLayoutManager` adapter that keeps a hidden host
          widget with the GTK manager and one stand-in widget per child; a stand-in
          forwards measure, request mode, baselines, expand and visibility to its child,
          the manager allocates the stand-ins, and the adapter reads their boxes and
          transforms (`gtk_widget_compute_transform`) as the targets. Costs: per-child
          layout properties go on the stand-ins (so `<layout>` in a `.ui` file needs a
          forwarding step), one extra widget per child, and the host has to be a child of
          the container that is never drawn or reachable. Not built here; worth it if an
          app wants a `GtkConstraintLayout` or `GtkGridLayout` to glide
- [ ] **A library crate.** Split the container, layouts, springs and `FastLabel` out of
      `gtk-smth-prototype` into a library crate (demos stay separate), with versions and
      docs, so apps can depend on it through git
- [ ] **A virtualized mode** for long lists (thousands of items): create widgets only for
      the visible part and recycle them, like `GtkListView` / `GtkGridView`, keeping the
      animations, selection and accessibility of the non-virtual container: live
      arrivals grow in, deletes fade, filter changes and moves animate, rows keep being
      recycled
- [ ] **Springs on their own.** The closed-form springs with retargeting as a small API
      that needs no container, for apps that draw their own content (a cairo canvas:
      zoom, items settling after a drop, page changes) and for one-off values
- [ ] **Motion presets and reduced motion.** Named spring and easing presets (including
      Material 3's standard/emphasized springs and 150/300/450 ms emphasized easing, so
      Linux apps can match their Android versions), and one switch that follows
      `gtk-enable-animations` and `gtk-interface-reduced-motion` (crossfade or instant)
- [ ] **Frame-pacing guard.** An animation started in a slow frame (one that builds many
      widgets or decodes pictures) must not jump: start timing from the first presented
      frame
- [ ] **A test layout like a tab strip:** variable-width items in groups, a live drag
      where the others glide into their slots, open/close/pin animated, scrolling when
      too many

## Findings from the layout interface

- GTK 4.22 fixes a widget's accessible role once its `GtkATContext` is realized
  (`gtk_widget_set_accessible_role` is then a critical, and there is no public way to
  unrealize or copy a context). Swapping to a layout with other roles gives the widget a new
  context through the `GtkAccessible` `get_at_context` virtual method (`a11y.rs`). Checked
  over AT-SPI: the old objects leave, the new ones arrive with the new roles, no stale
  objects. Two limits: accessible properties an app set on the container or an item itself
  (a label, say) can't be carried over (no getter), so set them again on
  `notify::accessible-role`; and `gtk_accessible_get_accessible_role` reports GTK's stored
  role until an assistive technology realizes the new context. GTK unrealizes its own
  context only after the `unroot` virtual method, so the role goes back on it from
  `notify::root`
- GTK skips `size_allocate` when a widget's size doesn't change, and keeps measurements until
  a resize is queued. A layout that sizes by the scrolling view (`PaneLayout`) needs a new
  measure when the view changes: the container watches the view's page size, and compares
  what the first measure since the last resize saw with what the view shows at allocation
- `GtkFlowBox` fits columns by the children's natural widths, not their minimums: one child
  wider than the view puts every line down to one child. `FlowLayout` does the same
- Snapping: GTK has no "scrolling ended" signal (kinetic scrolling keeps changing the value
  after the finger lifts, and a scrollbar held still changes nothing). The view snaps
  150 ms after the last change of the scroll value, with a critically damped spring on the
  adjustment, and not while a button or finger is down on the scrolled window (a
  non-claiming `GtkEventControllerLegacy` in the capture phase counts presses, scrollbars
  included); the release starts the wait
- No cost from the layout objects: `PROTO_SEED=7 PROTO_BENCH=6`, before (3e89921) and after
  interleaved, 8 rounds each, headless gnome-shell, no compiler running in any round (other
  load on the machine, so the spread is wide). CPU per frame, median (min–max): system
  Pango 7.68 (6.62–10.79) ms before, 7.45 (6.39–12.20) after; Pango fork 5.55
  (4.63–8.23) before, 5.37 (4.68–8.02) after
- The Ring demo layout (3D tilt and perspective on every card) draws at ~8–11 fps in the
  headless software renderer while it turns, against 26–60 for flat layouts: transformed
  nodes in 3D are costly for GSK's software path; check on a GPU renderer

## Animation features

- [x] Animate removal: a picture of the removed child fades and shrinks away, the
      others close the gap, adding it back mid-fade turns it around (also through relm4)
- [ ] Animate hiding a child (GTK unmaps it at once, so there is nothing to draw; would need
      a picture taken before it hides)
- [ ] Per-tile size mode, and a crossfade option for content that changes
- [ ] **Move expensive children as a picture.** A mode where a child with costly layout
      (long markdown, rich text, many labels) is laid out once at its final size and only
      moved, scaled, clipped or faded while it animates, never re-laid out per frame
- [ ] **Animate a widget that moves to another container:** it starts from its old
      on-screen place instead of jumping (the receiving side measures where it was)
- [ ] **Shared element transitions**, like Android: an element (a card, an image, a
      title) moves and morphs from one screen or container into another, e.g. a tile
      opening into a detail page and back, instead of the old view cutting to the new one
  - [x] Research the Android View system: the transition framework (`ChangeBounds`,
        `ChangeTransform`, `ChangeImageTransform`, `ChangeClipBounds`), shared element
        transitions between activities and fragments (`transitionName`,
        `postponeEnterTransition`), and how views are drawn in the overlay during the
        transition
  - [x] Research Jetpack Compose: `SharedTransitionLayout`, `Modifier.sharedElement` and
        `sharedBounds`, `rememberSharedContentState`, `boundsTransform`, the resize modes
        (scale to bounds vs re-measure to bounds), overlay rendering, and how it builds on
        lookahead layout and `AnimatedVisibility` / `AnimatedContent`
  - Notes for both, plus what GTK 4.22 / libadwaita 1.9 offer, are in
    [shared-elements.md](shared-elements.md). The design step is deferred for now
  - [ ] Take the best ideas from both and design it for GTK4 / libadwaita: matching
        elements by key across widget trees, drawing the element above both views while it
        moves, interruption and retargeting with springs like the rest of the prototype,
        and how it fits `AnimatedLayout`, `AdwNavigationView` and relm4
  - Plan (before the research): `AnimatedLayout` is not the container for this. It
    animates children inside one container, while a shared element moves between
    containers, often on different screens, and either end may be a stock widget. The
    transition needs its own component: a layer drawn above both views, elements paired
    by key, bounds in window coordinates, and hooks into page navigation (including
    holding the transition until the new page is ready, like `postponeEnterTransition`)
  - [ ] First move the pieces both need out of `AnimatedLayout` into shared modules:
        the closed-form springs with retargeting, the lookahead for the end position,
        positioning through the allocation transform, the snapshot used by removal (a
        picture of the outgoing element), and the size modes (Exact, ReflowWidth and Clip
        match Compose's resize modes)
  - [ ] Build the transition on those shared modules so it works with any widget, and
        with `AnimatedLayout` too: a tile moving within the grid and a tile flying to a
        detail page should feel the same
  - [ ] Requirements found in real apps:
    - [ ] The target can be a row in a virtualized list that isn't built or mapped yet,
          or gets recycled mid-flight; fall back (rise and fade) when the target is lost
    - [ ] The source can be a rectangle plus a picture from a custom-drawn widget (a
          cairo canvas), not only a widget
    - [ ] Into and out of dialogs (`adw::Dialog`) and, if possible, other windows; drawn
          on a layer above both
    - [ ] Re-measure the target every frame (it may still be moving or revealing), and
          never re-wrap the flying text
    - [ ] Container transform: an element (thumbnail, button, row) grows into a card,
          dialog or detail page and shrinks back
  - [ ] Build it into the demo (a tile opening into a detail view and back)

## Performance

- [ ] **Next for low end.** ~13 of ~18 ms of CPU per frame is now outside text: layout
      plus rendering, most likely Cairo rendering. Measure the split, then cache a moving
      tile as a texture while it animates and keep the damaged area small
- [ ] Count presented frames, not drawn frames (the display is 60 Hz)
- [ ] Retest on a real low-end device (Raspberry Pi or an old laptop)

## Housekeeping

- [x] `tiles-relm4` printed "Trying to measure … for width of 1" warnings at startup (the
      container briefly allocated below its minimum asked children for heights at tiny
      widths); children are never measured below their minimum width now
- [x] Recording: odd window sizes (the headless shell gave 985×768) broke x264; frames are
      cropped to even sizes. PNG captures wait for the next painted frame (a pending
      allocation drew nothing)

- [ ] Re-record the showcase videos on an idle machine (the current ones still show the
      settle jump and the shadow pop)

## Done

- [x] Prototype tile demo, stock libadwaita vs `AnimatedLayout`, drag to reorder
      (400 ms, bounce 0.05), text reflow, Grid/List/Masonry/Featured, relm4 version
- [x] Exact size mode as default: no settle jump
- [x] No clip on moving tiles unless needed: card and drag shadows no longer pop in
- [x] Pango shaping cache, local patch (see above)

## Deferred

- [ ] Benchmark the patched Pango on an idle machine (fps on the low-end setup; the
      2026-12-01 runs had other builds and an emulator competing, so only CPU time per
      frame is usable from them). Publish the results in the "Numbers" section of the
      fork's README ([iboalali/pango](https://github.com/iboalali/pango), branch
      `shape-cache`) as well as in [shaping-cache.md](shaping-cache.md)
- [ ] Let upstream know: once the open items are done, post a short note on GNOME/pango
      (an issue or a comment) that the fork exists, what it changes and the numbers,
      disclosing AI assistance. No merge request (decided 2026-12-01): GTK's rules expect
      the author to explain every line and answer review personally. The user writes the
      note by hand (GTK's rules reject comments that read as AI-written); I can collect
      the facts. The change lives in the public fork
      [iboalali/pango](https://github.com/iboalali/pango) (branch `shape-cache`, working
      copy `~/Documents/projects/pango`) and [pango-patches/](pango-patches/)

## Then

- [ ] Decide what goes into libadwaita (an animated layout container, a multi-value spring)
      and whether anything needs GTK itself
