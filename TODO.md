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

- [x] GObject properties (layout kind, columns, size mode, spring) usable from `.ui` files
      and bindings; span and featured as properties of each child's `AnimatedLayoutItem`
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
- [ ] Decide: Grid with `homogeneous` off could size each row on its own, like
      `GtkFlowBox`'s lines; kept as before (all rows alike) so existing grids don't change.
      The custom-layout redesign below settles it: a Grid layout and a Flow layout
- [ ] Accessibility: GTK implements the AT-SPI `Selection` interface only for its own
      widget types (`gtkatspiselection.c`), so screen readers get per-item `selected`
      states but can't select through AT-SPI; needs a `GtkAccessible` hook upstream

## Architecture

- [ ] **Custom layouts.** `AnimatedLayout` keeps the shared machinery (springs and
      retargeting, size modes, removal fade, selection, accessibility, keyboard, drag,
      `bind_model`, filter and sort); the arrangement becomes a public, pluggable layout
      object (like `GtkLayoutManager` or `RecyclerView.LayoutManager`), switchable at run
      time with animation. Any layout must be possible, not only tiles:
  - [ ] Measure in both directions and place each child with a full transform (not only
        a rectangle), plus opacity and drawing order, all animated
  - [ ] Not tied to vertical flow and vertical scrolling: horizontal rows, fixed canvases
  - [ ] The layout answers keyboard navigation (the next child in a direction) and the
        accessible role (list, grid, group or none), with defaults
  - [ ] Tile features (selection, drag to reorder, spans, list semantics) are opt-in for
        layouts that want them
  - [ ] Built-in layouts on the same public interface: Grid (rows alike), Flow (each row
        sized on its own, like `GtkFlowBox`), List, Masonry, Featured, and a test layout
        far from tiles (e.g. side-by-side panes that turn into a horizontal snap-scrolling
        row when narrow) to prove the interface is general
  - [ ] Find out whether the animation can also wrap GTK's own layout managers
        (`GtkBoxLayout`, `GtkGridLayout`, custom ones), so plain containers glide too
- [ ] **A library crate.** Split the container, layouts, springs and `FastLabel` out of
      `gtk-smth-prototype` into a library crate (demos stay separate), with versions and
      docs, so apps can depend on it through git
- [ ] **A virtualized mode** for long lists (thousands of items): create widgets only for
      the visible part and recycle them, like `GtkListView` / `GtkGridView`, keeping the
      animations, selection and accessibility of the non-virtual container

## Animation features

- [x] Animate removal: a picture of the removed child fades and shrinks away, the
      others close the gap, adding it back mid-fade turns it around (also through relm4)
- [ ] Animate hiding a child (GTK unmaps it at once, so there is nothing to draw; would need
      a picture taken before it hides)
- [ ] Per-tile size mode, and a crossfade option for content that changes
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
