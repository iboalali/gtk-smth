# gtk-smth — findings and finished work

The log behind [TODO.md](TODO.md): finished to-do items, and what each round of work
found, in the order it was done. Items marked open here are tracked in TODO.md.

## Done: text reflow cost

Details and numbers: [shaping-cache.md](shaping-cache.md).

- [x] Measure where Pango's re-layout at a new width goes
      ([pango_breakdown.rs](demos/examples/pango_breakdown.rs))
- [x] Check upstream: Pango main (unreleased 1.59) already halves plain wrapping
- [x] Ellipsized labels (what the tiles use) got none of that speed-up: allow glyph reuse
      when ellipsizing (local patch)
- [x] Keep the itemized and shaped paragraph across width changes (local patch,
      [pango-patches/](pango-patches/)): ellipsized re-layout 87 → 22 µs, demo frame
      ~7 → ~4.5 ms
- [x] Correctness check against fresh layouts
      ([pango_cache_check.rs](demos/examples/pango_cache_check.rs)) and Pango's tests
- [x] Extend the check: vertical text, `pango_layout_copy`, context and font map changes,
      each layout setter on its own, with negative controls
- [x] Re-measure the low-end setup: the machine was busy, so the bench now counts CPU time
      per frame; the patch saves ~3 ms (20.5 → 17.8 ms), and text is no longer the limit
      there (`FastLabel` doesn't do better)
- [x] Profile the remaining line breaking cost and keep more of it across widths (fork
      branch `break-cache`, merged as tag `shape-cache-2`): 16.8 → 11.2 µs wrapped, 21.8 → 11.1 ellipsized on the 2017
      machine
- [x] Check `GtkLabel`'s work per new width: it measures a new width on a
      `pango_layout_copy`, which started without the cache; the copy now keeps it
      (104 → 25 µs), no GTK change needed
- [x] The run extents at the end of a re-layout (one font call per glyph): the fork keeps
      the glyph extents per font once a layout is laid out again (2026-12-11, after
      `shape-cache-2`), with exactly the same results: 11.7 → 10.3 µs wrapped, `GtkLabel` at
      a new width 25.7 → 23.1 µs; no change in the demo beyond noise

## Done: match stock widgets

- [x] GObject properties (layout, size mode, spring; columns and the rest on the layout
      object) usable from `.ui` files and bindings; span and featured as properties of each
      child's `AnimatedContainerItem`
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
- [x] Drags between containers (`GtkDragSource` / `GtkDropTarget`, a content provider for
      the item), e.g. moving a tile from one `AnimatedContainer` to another: every layout
      can drag a child out (`can-drag-out` on the layout base class, the `drag-out`
      signal), any container makes room for one dragged in (`begin_drop`, live), with a
      model through `finish_drop_with`; the `board` demo drags cards between columns and
      windows (see "Findings from drag out, drop in and the tours")
- [x] Decide: Grid with `homogeneous` off could size each row on its own, like
      `GtkFlowBox`'s lines. Settled by the layout objects: `GridLayout` keeps all rows
      alike (existing grids don't change), `FlowLayout` is `GtkFlowBox`'s allocation
      ported line for line from GTK 4.22 `gtkflowbox.c` (each line sized on its own,
      aligned columns, both orientations, `homogeneous`, children per line, spacing,
      `halign`/`valign` as item and line alignment); a widget test checks it gives every
      child the same box as a real `GtkFlowBox`

## Done: architecture

- [x] **Custom layouts.** `AnimatedContainer` keeps the shared machinery (springs and
      retargeting, size modes, removal fade, selection, accessibility, keyboard, drag,
      `bind_model`, filter and sort); the arrangement is a public, pluggable layout object,
      `AnimatedLayoutManager` (an abstract GObject class apps subclass, like
      `GtkLayoutManager`), set with the container's `layout` property and switchable at run
      time with animation. See
      [docs/animated-container.md](docs/animated-container.md#an-apps-own-layout) for the
      interface and [docs/migrating-from-the-prototype.md](docs/migrating-from-the-prototype.md)
      for the migration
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
- [x] **A library crate.** `gtk-smth` (`gtk-smth/`), 0.1.0, tag `v0.1.0`: the
      container, the layout objects, the springs, `FastLabel`, relm4 support behind the
      `relm4` feature; the demos, Pango examples and scripted runs are `gtk-smth-demos`
      (`demos/`). Public API reviewed (root re-exports, preludes, `Smth` GTypes, the
      container renamed `AnimatedContainer`), rustdoc for every public item, CHANGELOG,
      versioning policy and "Using it in an app" in the README. A separate app crate on
      gtk4-rs `gnome_50`, libadwaita `v1_9` and relm4 builds and runs against it (see
      findings below)
- *(Open, in [TODO.md](TODO.md).)* **A virtualized mode** for long lists (thousands of items): create widgets only for
      the visible part and recycle them, like `GtkListView` / `GtkGridView`, keeping the
      animations, selection and accessibility of the non-virtual container: live
      arrivals grow in, deletes fade, filter changes and moves animate, rows keep being
      recycled
    - [x] Try first: animate a stock `GtkListView` / `GtkGridView` from outside, the way
          Android's `ItemAnimator` animates a `RecyclerView`: **`ListAnimator`** (with the
          pass-through `ListAnimatorModel`), `long-list` demo, tests in
          `gtk-smth/tests/list_animator.rs` and `demos/tests/relm4_list.rs`. Findings below
    - [x] Decided 2026-12-03: no virtualized `AnimatedContainer` of our own for now.
          Long lists and grids use a stock `GtkListView` / `GtkGridView` with
          `ListAnimator`; relying on allocating GTK's row widgets from outside is
          accepted. Revisit only if an app needs a virtualized custom layout, drag to
          reorder in a long list, or builder-factory rows
    - [x] No release for this yet (decided 2026-12-03): more implementation first, then
          `v0.2.0`

- [x] **Springs on their own.** `gtk_smth::spring`: `Spring` (one number),
      `SpringValue<T>` stepped by time for canvases that drive many values from one
      tick, `SpringAnimation<T>` on a widget's frame clock with value-changed and settled
      callbacks; any `Animatable` value (numbers, points, sizes, rects, colours,
      `ChildTransform`, an app's own). Retargeting keeps position and velocity; settling
      by a precision per value. Demo: `springs` (boxes on a `DrawingArea`, zoom with
      Ctrl+scroll or a pinch)
- [x] **Motion presets and reduced motion.** Named spring and easing presets (including
      Material 3's standard/emphasized springs and 150/300/450 ms emphasized easing, so
      Linux apps can match their Android versions), and one switch that follows
      `gtk-enable-animations` and `gtk-interface-reduced-motion` (crossfade or instant)
  - [x] Spring presets, `gtk_smth::motion::Preset`: the container's two springs, a smooth
        one, and Material 3's motion scheme springs (standard and expressive; spatial
        fast/default/slow, effects fast/default/slow)
  - [x] One switch, `motion::level()` (`Full`, `Reduced`, `Off`) from
        `gtk-enable-animations` and, on GTK ≥ 4.20, `gtk-interface-reduced-motion` (read by
        name, so it works at the library's `v4_14` feature level), with
        `connect_level_changed`. The container and `SpringAnimation` move only at `Full`
        and otherwise jump; an app's own drawing can crossfade at `Reduced`
  - [x] Easing presets and a timed animation type, `gtk_smth::timed`: `Easing` (cubic
        Béziers and multi-piece paths, solved exactly; Material 3's standard, emphasized as
        Android's path, accelerate/decelerate; legacy and CSS), `TimedValue<T>`,
        `TimedAnimation<T>`; `motion::EasingPreset`, `motion::DurationToken` (50–1000 ms).
        Retargeting is additive (see findings). The container and `ListAnimator` take a
        timed curve instead of their springs (`set_timed`, `timed-duration`,
        `timed-easing`)
  - [x] Crossfade instead of jumping in the container at `Reduced`: moved children
        crossfade from a picture of the old place to the child at the new one, insertions
        fade in, removals and filter changes fade out; `ListAnimator` crossfades moved rows
        the same way. `MotionKind::Effect` lets an app's own fades run at `Reduced`
- [x] **Frame-pacing guard.** An animation started in a slow frame (one that builds many
      widgets or decodes pictures) must not jump: time starts with the first frame that
      shows the change. `motion::AnimationClock` (used by `SpringAnimation`,
      `TimedAnimation`, `AnimatedContainer` and `ListAnimator`, public for apps that step
      values by hand) counts the two frame intervals after a start as at most one refresh
      interval each. Tests simulate a 300 ms first frame (and check that the test would see
      the jump with the guard off); the `springs` demo has a "Slow start" and a "Guard"
      switch, the tile demos and `long-list` take `SMTH_SLOW_FIRST_FRAME`
- [x] **A test layout like a tab strip:** variable-width items in groups, a live drag
      where the others glide into their slots, open/close/pin animated, scrolling when
      too many. `TabStripLayout` and `TabGroup`, `tabs` demo, `gtk-smth/tests/tab_strip.rs`;
      the interface changes it needed are in the findings below
  - [x] Pinned tabs that stay in view while the others scroll: sticky placement in the
        layout interface (`Sticky`, like CSS `position: sticky`), see "Findings from the
        tab strip, round two"
  - [x] Edge fades and "needs attention" marks at the strip's scrolled edges
        (`children_mask`, overlays, `AnimatedContainerItem:needs-attention`)
  - [x] Dragging a tab into another strip with a live placeholder that grows and follows
        the pointer (`begin_drop` / `drop_motion` / `finish_drop` / `cancel_drop`; the
        demo does it between windows)
  - [x] Timing like libadwaita: 200 ms (250 ms for reorders) of `ease`, through the
        layout's own motion (`LayoutMotion`); an app's spring or curve still wins
  - *(Open, in [TODO.md](TODO.md).)* Dragging a group header moves the whole group; dragging a tab into or out of a
        group (today a grouped tab drags inside its group, and joins or leaves through the
        API). Not wanted for now (owner, 2026-12-03); left open
  - [x] The source side of a drag out: the strip scrolls back by half the tab and holds
        the widths when the app takes the tab away, a tab put back opens in view
        (`AdwTabBox`'s `begin_drag` and `page_attached_cb`); see "Findings from the tab
        strip, round three"
  - [x] Dropping into a strip bound to a model (or a relm4 factory): `finish_drop_with`
  - [x] The attention mark sized from the tab's content (`set_tab_content`)

## Findings from the library split

- **No performance change from the split.** `SMTH_SEED=7 SMTH_BENCH=6`, the
  pre-split `tiles-prototype` against the 0.1.0 one, interleaved, headless shell, no
  build running, CPU ms per frame (medians; the machine shared the CPU with a VM, so the
  level moved between batches and only pairs within a batch compare):

  | Batch | System Pango before → after | Pango fork before → after |
  |---|---|---|
  | 1 (6 rounds) | 5.26 → 5.24 | 3.83 → 3.90 |
  | 2 (5 rounds, fork only) | | 5.25 → 5.68 |
  | 3 (5–6 rounds) | 6.74 → 6.64 | 5.69 → 5.54 |

  Batch 2 leaned one way, batch 3 the other; one failed run (no frames counted) was
  thrown out. The only code on the frame path that changed is the motion check, once
  per allocation instead of reading `gtk-enable-animations` directly.
- `glib::wrapper!` documents every wrapper type as "GLib type: GObject with reference
  counted clone semantics", so `missing_docs` never fires for an undocumented GObject
  type; `glib::flags` drops the enum's own docs. Check the rendered pages, not only the
  lint (the flags type is documented on its re-export).
- The generated property setter of an object-typed property takes
  `impl Borrow<AnimatedLayoutManager>`, so `set_layout(&masonry)` doesn't compile; it needs
  `masonry.upcast_ref()`. A second `set_layout` taking `&impl IsA<…>` would clash with the
  generated one; left as is.
- relm4's factory position is a separate `Position<ChildLayout, DynamicIndex>` impl, not a
  `FactoryComponent` method (an early crate-docs example had it wrong; the consumer check
  caught it).
- Toolchain floor: gtk4-rs 0.11.5 declares Rust 1.92 and relm4 0.11 declares 1.93; the
  library uses let-chains (1.88), so its MSRV is gtk4-rs's: 1.92, 1.93 with `relm4`
  (checked with both toolchains).
- Changing a `GtkSettings` property (reduced motion in the tests) reloads the theme; in the
  headless shell the Yaru theme's resources aren't there and GTK warns about it. The
  reduced-motion widget test ignores only that warning.
- The in-app recorder writes an idle stretch's frames in one go when drawing resumes;
  ffmpeg backs up and the frame clock stalls for a moment. Animations that start after an
  idle period look delayed in recordings (the springs demo shows it); its PNGs come from
  a run without the recorder.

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
- No cost from the layout objects: `SMTH_SEED=7 SMTH_BENCH=6`, before (3e89921) and after
  interleaved, 8 rounds each, headless gnome-shell, no compiler running in any round (other
  load on the machine, so the spread is wide). CPU per frame, median (min–max): system
  Pango 7.68 (6.62–10.79) ms before, 7.45 (6.39–12.20) after; Pango fork 5.55
  (4.63–8.23) before, 5.37 (4.68–8.02) after
- The Ring demo layout (3D tilt and perspective on every card) draws at ~8–11 fps in the
  headless software renderer while it turns, against 26–60 for flat layouts: transformed
  nodes in 3D are costly for GSK's software path; check on a GPU renderer

## Findings from animating a stock list view (`ListAnimator`)

How it works: the animator is an ancestor of the list view (usually around its scrolled
window) and puts a pass-through model (`ListAnimatorModel`: list, selection and section
model) between the list view and the app's selection model. Before the list view hears
of a change, the animator notes where each row is drawn, keyed by *item* (from the
`GtkSignalListItemFactory`'s `bind`/`unbind`), and takes pictures of the rows. Its own
allocation runs right after the list view's, so it then compares, and moves each row
widget (`GtkListItemWidget`, GTK's own) with `gtk_widget_allocate` and a translation:
selection background, focus ring and click area move with the row. The list view resets
that transform whenever it lays out its rows (every scroll step); the animator puts it
back in the same frame (it queues its own allocation every frame while anything moves,
and on every scroll step).

What works, checked by tests and the demo's scripted tour:

- Inserts fade in, removals fade out as pictures (above the list, clipped to it), moves
  glide: in one `items-changed` (a `splice`, a sort) and as remove + insert in one main
  loop turn (`GListStore` has no move). `GtkFilterListModel` / `GtkSortListModel`
  changes, relm4's `TypedListView` (insert, remove, filters, which swap the selection
  model's model: the wrapper stays), sections and their headers (keyed by their first
  item), `GtkGridView` including rows that wrap to the line above, and a grid that changes
  its column count on resize.
- Scrolling while rows move: the offsets are kept (the list view lays rows out again,
  the animator re-applies them in the same frame).
- Rows from out of view slide in from the edge they come from; rows going out of view
  slide out as pictures. Rows the list view creates mid-flight (scrolling, a gap left by
  a removal) start mid-flight, from where the change would have put them. Where the row
  was or goes is guessed from the visible rows (a grid of equal cells; the mean row height
  in a list), and kept within one view's length, so a row from 3000 items away comes in
  from the edge instead of racing across.
- Selection, keyboard navigation, rubber band, sections, activation: GTK's, untouched.
  Keyboard focus stays on a moved row (GTK keeps the row widget when an item moves in one
  change). Accessibility over AT-SPI is the stock list's (list / list item roles, names,
  `posinset`/`setsize`, `selected`, `multiselectable`), plus one generic node for the
  animator; the pictures are not in the tree.
- `motion::level`: at reduced motion rows only fade (no movement), with animations off
  nothing animates.

Where it breaks, or can't be fixed from outside:

- **Needs a `GtkSignalListItemFactory`** (also for headers). A `GtkBuilderListItemFactory`
  has no signals, and GTK has no public way to ask which item a row widget shows. The
  animator warns once and animates nothing.
- **It allocates GTK's private row widgets from outside.** `gtk_widget_allocate` is meant
  for the parent; it works on GTK 4.22 because the list view allocates rows with a plain
  translation and keeps no other state about it, but it is not a documented contract.
- **The list view's `model` property returns the wrapper** from `set_list` on (the
  original is `ListAnimatorModel::model`). GTK sets `multiselectable` only for a model that
  is a `GtkMultiSelection`; the animator sets it from the wrapped model.
- **Rows out of view are hidden by GTK** (`child-visible` off, not allocated, beyond a
  small overdraw margin), so a row moving into or out of view can't be drawn by GTK at its
  in-between place. Leaving rows are static pictures (their content doesn't update during
  the ~0.4 s slide); arriving rows start at the edge.
- **Guessed places off screen**: rows of different heights, or section headers, make the
  guess for rows arriving from out of view a little off (they are moving anyway).
- **GTK's anchor**: GTK keeps the row it scrolls by (the top one, or the focused one) where
  it is on screen. Inserting above it puts the new rows above the view (nothing visibly
  moves); moving the focused row scrolls the view by the distance it moved, so the focused
  row stays and the others glide. Stock behaviour, kept.
- **Pictures fade above the list**: a removed row's fading picture covers what moves in
  beneath it for a moment (`AnimatedContainer` draws its pictures below). Drawing below
  rows isn't possible from outside: the list view draws its rows itself.
- The rubber band and GTK's scroll-to-item use the final places (mid-animation a rubber
  band selects by where rows will be); clicks hit rows where they are drawn.
- Setting a header factory or another item factory rebuilds the rows (no animation for
  that change); so does `set_list` (it has the list view bind its rows again).
- `GtkColumnView` isn't covered (its rows hold cells per column; it could be added the
  same way).
- **A stock GTK 4.22 bug** found on the way: after a `splice` of thousands of items where
  the row GTK scrolls by moves far away (a reversal or shuffle of a 5000-item store), a
  stock `GtkListView` shows no rows until it is scrolled (1 px is enough). Happens without
  the animator, with or without sort and filter models; 200 items don't trigger it.
  Reproduction: `captures/` (not committed); worth reporting upstream.

Cost, `long-list` benchmark (`SMTH_BENCH=8 SMTH_SEED=7`: scrolling 600 px/s the whole
time while inserting, removing, filtering, sorting or shuffling every 150 ms, so rows are
nearly always moving; 5000 items; headless GNOME Shell; CPU time of the GTK thread per
frame, median of 5 interleaved rounds, min–max; the machine shares its CPU with a VM):

| | Stock | Animated (first version) | Animated |
|---|---|---|---|
| `GtkListView` | 3.11 (2.94–3.19) ms | 7.23 (6.94–7.45) ms | 4.10 (4.02–4.27) ms |
| `GtkGridView` | 6.79 (6.07–6.82) ms | 11.80 (10.27–13.59) ms | 8.22 (7.39–8.26) ms |

Between changes the animator costs nothing per frame. The first version scaled rows
while they faded (GSK then rasterizes their text again every frame: ~1.6 ms) and drew
removed rows as fading render-node pictures (each replayed every frame: ~1.2 ms). Rows
now only fade, like Android's `DefaultItemAnimator`, and a picture is rendered to a
texture once. What is left is the animator's own work (~0.8 ms per frame: allocating
moving rows, matching items after a change, pictures of the visible rows at each change)
and drawing translated, fading rows.

**Recommendation.** For list and grid views a virtualized `AnimatedContainer` of our own
is not needed: the stock widgets keep every feature (virtualization, selection, keyboard,
sections, accessibility) and `ListAnimator` adds the motion for about 1 ms per frame
while rows move. Build our own only if an app needs what a stock list view can't do:
virtualized custom layouts (masonry, spans, featured), drag to reorder with the rows
gliding out of the way in a long list, rows with live content while they move in and out
of view, or `GtkBuilderListItemFactory` templates. Open questions for the owner: whether
any app needs one of those; whether relying on allocating GTK's row widgets from outside
is acceptable (an upstream GTK API for item animations would make it safe)

## Findings from timed curves, reduced motion and frame pacing

- **Material 3's values, checked against official sources** (2026-12-03): AndroidX
  `compose/material3/.../tokens/MotionTokens.kt` (durations, easing Béziers),
  `StandardMotionTokens.kt` / `ExpressiveMotionTokens.kt` and `MotionScheme.kt` (springs),
  the Android framework's `core/res/res/interpolator/*.xml` (standard, emphasized
  accelerate/decelerate as control points; `emphasized.xml` and
  `fast_out_extra_slow_in.xml` as the path), material-web's `v0_192/_md-sys-motion.scss`.
  The spring presets added earlier were right; only the note about expressive effects was
  wrong (the expressive scheme has its own effects tokens, with the standard values).
  material-components-android's generated `tokens.xml` (token version 34.0.0) differs on
  two curves, emphasized accelerate `(0.3, 0, 0.8, 0.2)` and emphasized decelerate
  `(0.1, 0.7, 0.1, 1)`; AndroidX (token version 41.1.19), the framework and material-web
  agree on `(0.3, 0, 0.8, 0.15)` and `(0.05, 0.7, 0.1, 1)`, which the library uses.
- **Emphasized is a path, not a Bézier.** Android defines it as two cubic pieces
  (`M 0,0 C 0.05, 0, 0.133333, 0.06, 0.166666, 0.4 C 0.208333, 0.82, 0.25, 1, 1, 1`);
  Compose's `EasingEmphasizedCubicBezier` is `(0.2, 0, 0, 1)`, the same as standard, a
  single-Bézier stand-in. `Easing::EMPHASIZED` is the path. Android's `PathInterpolator`
  samples a path into a table and interpolates; the library solves each piece for the
  time (Newton, bisection as fallback), within 0.002 of a dense sampling.
- **Retargeting a timed curve: additive**, like UIKit. Restarting from the current value
  with a fresh curve (CSS transitions, Compose's `tween`, which ignores the initial
  velocity) jolts: the speed drops to the new curve's start. Switching to a spring keeps
  the speed but drops the duration and easing the design asked for. Additive keeps both:
  the running curve finishes, a new one over the full duration adds the difference of
  the targets. Position is always continuous; speed is continuous for every curve that
  starts at rest (all of Material's but the decelerating ones), and a decelerating curve
  adds its own starting speed, as it would from rest. Two retargets in one frame are
  exactly one curve; it arrives one duration after the last retarget. More than eight
  running curves on one number (a drag) fold into one from the current value, carrying the
  speed on in a term that fades out over the duration (`v·d·τ(1−τ)²`: the speed at the
  start, nothing at the end). The same term carries the speed when a value switches from a
  spring to a timed curve; the other way a spring simply starts with the speed.
- **Reduced motion crossfades.** At `Reduced` the container leaves a picture where a
  child was (fading, not shrinking) and lays the child out at its new place, fading in; a
  child that moves again mid-fade leaves a picture at its current opacity and starts its
  fade-in again from nothing (nothing was shown at the new place). Insertions fade in,
  removals and filter changes fade out. A dragged child still follows the pointer (direct
  manipulation, not motion) and crossfades into its slot when dropped. A re-layout caused
  only by a resize switches at once (owner's decision, 2026-12-03; it used to crossfade
  when the arrangement key changed, such as `PaneLayout` becoming a row): crossfading every
  visible child for a window drag is more motion, not less. Changes of the content
  (insert, remove, move, filter, sort, spans, the layout's settings, a layout swap) still
  crossfade. (The tile layouts keep no arrangement key, so a grid's new column count on
  resize already changed at once in the container, at full motion too, as in stock
  containers.) `ListAnimator` does the same: a grid view's column change on resize moves
  its cells at full motion and switches at once at reduced motion (it already did; now
  tested). `ListAnimator` crossfades moved rows
  from the pictures it already takes before each change. Pictures are textures rendered
  once, and only for children in view (`visible_rect`), so a layout swap of a long
  container costs one texture per visible child in the frame of the change.
- **Effects at reduced motion.** `SpringAnimation` used to jump at `Reduced` unless
  `follow_motion` was off, which also made it run with animations off. `MotionKind::Effect`
  runs at `Reduced` and jumps when animations are off: what an app's own crossfade needs.
- **Frame pacing.** After something starts, `AnimationClock` counts each of the next two
  frame intervals as at most one refresh interval (`gdk_frame_clock_get_refresh_info`,
  60 Hz if unknown): one covers the frame the change was made in, one the frame it was
  first drawn in (an event handler starts before a frame, a layout pass during one). Like
  Android's `ValueAnimator`, which moves its start time past a slow first frame. Other
  animations on the same clock (in the same container) hold still during the stall instead
  of jumping. A slow frame later in an animation still counts: that is real time passing.
  The container and `ListAnimator` started their clock on the tick after the change, so
  their first two frames both showed the start; they now take the base from the layout
  frame.
- **Cost.** The container and `ListAnimator` evaluate each number through a spring or timed
  enum now. Before (b0763f0) and after, interleaved, 6 rounds, headless GNOME Shell, CPU ms
  per frame, median (min–max): `tiles-prototype` (`SMTH_SEED=7 SMTH_BENCH=6`, system
  Pango) 5.86 (5.75–6.03) before, 5.99 (5.90–6.27) after; `long-list` list
  (`SMTH_BENCH=8`) 4.97 (4.81–5.16) → 4.90 (4.77–5.03); grid 8.51 (7.81–8.96) → 8.47
  (7.84–8.82). The lists show no change; the tiles may be ~0.1 ms (2 %) slower (after was
  higher in 4 of 6 pairs, the ranges overlap; the machine shares its CPU with a VM).
  Re-checked on an idle machine on 2026-12-10: noise (see "Findings from re-checking two
  small costs").
- **Decided by the owner (2026-12-03)** on this round's open questions:
  - Drag to reorder keeps the reorder spring when a timed curve is set (the children
    making room and the drop follow the pointer). Kept; documented on `set_timed`, the
    `timed-duration` property and in the README. A layout's own motion (the tab strip,
    like libadwaita) times its drags; see "Findings from the tab strip, round two".
  - At reduced motion a re-layout caused only by a resize switches at once; model
    changes still crossfade (see "Reduced motion crossfades" above). Done, tested in the
    container and `ListAnimator`.
  - The possible ~2 % tiles cost: not chased now; re-checked on an idle machine together
    with the deferred Pango benchmark (see Deferred).
  - `timed-easing` keeps its read-only `custom` value for a curve set from code.
    Documented on `EasingPreset::Custom`, the property and in the README.
  - The demos' environment variables are `SMTH_*` (were `PROTO_*`).
- **Tests and theme reloads.** Setting `gtk-interface-reduced-motion` reloads the theme,
  which may resize rows and labels; at reduced motion that resize is itself a crossfade,
  so the tests wait for it to pass before changing anything.

## Findings from the tab strip

`TabStripLayout` was written as a test of the public layout interface: a layout that
behaves like libadwaita 1.9's `AdwTabBar` / `AdwTabBox` (behaviour read from its source:
widths, closing with the pointer, drag rules, shortcuts, scrolling; no code taken, the
licences don't matter for that) plus browser-style groups. What it needed that the
interface didn't have, and what changed:

- **The layout couldn't hear anything.** It answered questions during layout passes, but a
  tab strip has to track the pointer (hold widths after a close until it leaves; hide the
  separators next to the hovered tab), add its own shortcuts (window-wide Ctrl+Page Up and
  friends, Shift+arrows in the strip), take a middle click, turn a vertical mouse wheel
  into sideways scrolling, make a click on a half-hidden tab only scroll, and follow the
  selection. **New: `attached(container)` / `detached(container)`**, called when the
  layout is set and taken off (and on dispose), so it can install controllers and
  handlers and remove them again. A test checks they come and go with a layout swap.
- **Hiding children (a collapsed group).** A zero-width placement would have left the tabs
  focusable, in keyboard navigation and in the accessibility tree; the filter function is
  the app's (and ignored with a bound model). **New: `hides_child(item)`**, asked on
  `layout_changed` / `features_changed` and for new children; a hidden child goes the
  filter's way (its picture leaves, focus moves on, `hidden` for AT-SPI, no space, no
  keyboard stop) through a second flag on the item (`is_hidden_by_layout`), so the app's
  filter and the layout's hiding don't overwrite each other.
- **One role for every child.** A group header among tabs is a button with an `expanded`
  state. **New: `child_accessible_role_for(item)`** (default the old
  `child_accessible_role`). Two limits: positions in the set (`LIST_SEMANTICS`) counted
  every shown child, headers included ("tab 4 of 13" when one of them is a header; fixed
  in round two: `accessible_positions`); and a
  role change gives the item a new accessible object, so properties the app set before
  are gone (the demo sets the header's label after `set_group_header`).
- **Children appeared and left one way.** A new child grew down from no height, a removed
  one's picture shrank around its centre. Tabs open and close sideways. **New:
  `enter_rect(rect)`** (where a new child starts; default no height) and
  **`exit_rect(rect)`** (a box the removed child's picture is clipped to as it animates
  there, without fading; default `None`, the old shrink and fade), in layout coordinates
  before mirroring. libadwaita lays a tab's content out at its final width and reveals it
  from the middle; here it is revealed from its start edge.
- **The drag rule was fixed.** A drag took the place of the child under the pointer, with
  a hysteresis (not the one just swapped with) that stops it flipping between children of
  different sizes. A tab strip needs libadwaita's rule (take a neighbour's place once the
  dragged tab, widened by the spacing, covers that neighbour's middle; no hysteresis
  needed), sections (pinned tabs among themselves), groups passed as a whole (also a
  collapsed one: indices into *all* children, so a tab can move past hidden ones), and the
  dragged tab kept on the row and inside the visible strip. **New: `reorder_target(cx)`**
  (the target index; `ReorderContext` with every child's item and final box, a drag's
  drawn box, pointer and last swap, or a keyboard step with `navigate`'s answer;
  `default_reorder_target` is the old rule) and **`drag_position(cx)`** (where the
  dragged child is drawn, or `Refuse` for one that can't be dragged, or `Out`). Keyboard
  reordering asks the same `reorder_target`, so sections and groups hold there too.
- **Dragging out.** Only the container owns the gesture, so only it can end a reorder
  drag cleanly. **New: `DragPosition::Out` and the container's `drag-out` signal**: the
  drag ends (the child settles back, no rubber band from that press) and the app takes
  over. The demo starts a real drag and drop (`GdkDrag`, the tab's picture as the icon):
  dropped on another window's strip it opens there, dropped nowhere in a new window,
  cancelled (Escape) back where it was. libadwaita's live placeholder in the receiving
  strip came in round two (`begin_drop`).
- **Decorations.** Separators (hidden next to the selected, hovered or dragged tab) and a
  group's colour line follow the tabs as they move, so they need the drawn places, not
  the final ones. **New: `snapshot_below(cx, snapshot)`** with `DecorationContext`
  (every child's drawn placement, lazily: nothing is collected for layouts without
  decorations), like `RecyclerView.ItemDecoration`.
- **Smooth scrolling.** `AdwTabBox` scrolls to the selected tab over 200 ms; the
  container's scroll to a child was instant (`clamp_page`) and gave up when the viewport's
  `scroll-to-focus` was off. **New: `scroll_animated()`**: the container then animates the
  adjustment on its own curve without overshoot (at full motion), retargets a running
  scroll, stops when someone else scrolls, and scrolls even with `scroll-to-focus` off
  (which such a layout asks for, so GTK doesn't jump first).
- Outside the layout interface: **`AnimatedContainerItem:selectable`** (like
  `GtkListBoxRow`; headers are focused and activated, never selected) and
  **`AnimatedContainer::reorder_step`** (window-wide Ctrl+Shift+Page Up moves the selected
  tab, not the focused child).
- Needed nothing new: widths and scrolling (the minimum width is every tab at its minimum;
  a scrolled window gives the container at least that and the view's width), holding the
  widths after a close (layout state, and `measure` keeps the strip's width so the view
  doesn't scroll under the pointer), pinning and grouping moves (`request_reorder`, so a
  bound model follows), the selection passing on, right to left (the container mirrors;
  the drag rule is geometric).
- **Still missing for full `AdwTabBar` parity** (after round two): a context menu (the
  app's), and touch-only details (libadwaita drags out only with a mouse; the layout
  doesn't know the device). Pinned tabs, edge fades, attention marks, the live placeholder
  and the timing are done (round two, below).
- Checked: unit tests of the widths and the drag rule; nine widget tests
  (`tests/tab_strip.rs`: widths and scrolling, open and close sideways, closing with the
  pointer, pinned sections, a drag on the row with drag out, groups and collapse, the
  selection passing on and smooth scrolling, right to left, a layout swap and
  `selectable`); the scripted tour (`SMTH_TABS`); over AT-SPI (a `page tab list` of
  `page tab`s with `selected` and `controller-for` the page, the header a `button` with
  `expandable`/`expanded`, collapsed tabs gone from the tree).
- **Cost** of the interface hooks on a layout that doesn't use them: `tiles-prototype`
  (`SMTH_SEED=7 SMTH_BENCH=6`, system Pango), before (aec4c82) and after, interleaved, 7
  rounds per batch, headless GNOME Shell, nothing compiling, CPU ms per frame, median
  (min–max): batch 1 (before first in each pair) 6.35 (6.17–6.59) → 6.47 (6.20–6.64),
  after higher in 6 of 7; batch 2 (after first) 6.46 (6.29–6.54) → 6.51 (6.13–6.67), after
  higher in 4 of 7. Snapshot time per frame unchanged (4.16 → 4.11, 4.13 → 4.15) once the
  decorations context became lazy (a first version that collected every child's drawn
  place each frame showed ~0.1 ms more there). Nothing on the frame path does more than a
  virtual call and a borrow; the remaining ~1 % (0.05–0.12 ms, inside the spread; the
  binary also grew by 160 kB) went with the deferred idle-machine re-check: noise (see
  "Findings from re-checking two small costs", 2026-12-10).

## Findings from the tab strip, round two

Pinned tabs that stay, screen-reader positions, edge fades and attention marks, the live
placeholder and libadwaita's timing. Each went through the layout interface as a general
hook with a default that keeps the old behaviour; libadwaita 1.9's `AdwTabBox` / `AdwTab`
read again for the values.

- **Positions in the set.** **New: `accessible_positions(items)`** answers
  `(position, size)` or `None` per child (default `default_accessible_positions`: every
  shown child, the old numbering). The tab strip counts tabs only, so a header is
  outside the set and the tabs read "tab 3 of 12" around it. Checked over AT-SPI in a
  headless shell during the scripted tour: the `Work group` button has no
  `posinset`/`setsize`, the tabs number 1–12 around it, collapsed tabs leave the count,
  and a tab dragged into another window joins that window's set.
- **Sticky placement.** libadwaita puts pinned tabs in a box of their own. Here a layout
  can now give a child **`ChildPlacement::sticky`** (`Sticky::start` / `end` with an
  inset, optionally `.within(from, to)` and `.covering(margin)`), the CSS
  `position: sticky` rule measured from the visible part of the view (inside the
  container's padding). The container adds the offset at draw time and moves it into the
  animation when a child's place or stickiness changes, so scrolling never animates but
  pinning, unpinning and reordering stay continuous. A covering sticky child hides what
  scrolls under it: those children are clipped to the uncovered part, made
  untargetable while covered (GTK picks in sibling order, not drawing order, so without
  that a click on a pinned tab could land on a tab scrolled underneath), and
  `scroll_to_item` scrolls a child out from under the covered part. The pinned tabs use
  `Sticky::start(..).covering(spacing)`, so they stay while the rest scrolls, in both
  text directions; section headers in a list (`within`) are the other use, tested in
  `tests/widget.rs`. **`ReorderContext::scroll_area`** (the visible area minus the
  covered part) keeps a dragged scrolling tab out from under the pinned ones.
  **`Arrangement::follows_scroll`** asks for a redraw on scrolling (edge fades depend on
  it); sticky children and overlays are placed again on each scroll step.
- **Edge fades.** **New: `children_mask(cx)`**: a mask over the non-sticky children (the
  decorations and sticky children aren't masked). `DecorationContext` gained `visible()`,
  `scroll_area()` and `scrolled_out(orientation)`. The tab strip draws `AdwTabBox`'s
  fades: 36 px wide, starting 6 px in, opacity ramping over the first 6 px scrolled.
- **Needs attention.** **New: `AnimatedContainerItem:needs-attention`** (adds the style
  class `needs-attention`). The tab strip draws libadwaita's mark under the tab (60 % of
  the tab's width, 20–180 px, 14 px pinned; grows and shrinks over 250 ms of
  `ease-in-out`) and an indicator at the left or right edge while an attention tab's
  middle is scrolled out there (a 250 ms crossfade, accent at 50 %, full accent with
  `prefers-contrast: more` on GTK 4.20+). **New: `AnimatedContainer::add_overlay` /
  `remove_overlay`**: widgets the container draws above its children and places over the
  uncovered visible area, like `GtkOverlay`. libadwaita sizes the mark from the tab's
  centre box; this strip doesn't know a tab's content, so it uses the tab's width minus
  its padding (close for the demo's tabs). (Round three: `set_tab_content`.)
- **The live placeholder.** **New: `AnimatedContainer::begin_drop(widget, x, y, hotspot)`,
  `drop_motion`, `finish_drop`, `cancel_drop`, `drop_child`**: a child joins invisibly
  where it would land, its place opens (the others glide apart) and it follows the
  pointer by the layout's reorder rules; dropped it shows and settles, cancelled it
  closes again. `TabStripLayout::begin_drop` also scrolls a scrolling strip by half the
  new tab (and back on leave), as libadwaita does. A container bound to a model refuses
  (a critical): the child would have to come from the model. (Round three:
  `finish_drop_with`.) The demo drags between
  windows with a tab-shaped drag icon whose width eases to the width the tab will have
  under it.
- **Timing.** Verified from `adw-tab-box.c`: opening, closing, focus scrolling, scrolling
  and resizing take 200 ms, reordering 250 ms, all with `ADW_EASE` =
  `cubic-bezier(0.25, 0.1, 0.25, 1)` (`Easing::EASE`); the attention mark 250 ms of
  `ease-in-out` (`adw-tab.c`); the edge indicators a 250 ms revealer crossfade. **New:
  `motion()`** returns a `LayoutMotion` (curves for changes, reorders and scrolling) and
  the container's **`layout-motion`** property (default on) uses it; setting a spring,
  reorder spring or timed curve on the container turns it off, so the app's choice wins.
  While a layout's motion is in use, a drag in the tab strip uses its 250 ms `ease`
  rather than the reorder spring: libadwaita over the "drag keeps the reorder spring" rule
  (decided 2026-12-03 for the container's own timed curve), which still holds when the
  app sets a timed curve. `motion::level` applies as before (reduced: crossfades;
  off: jumps). The container's smooth scroll now runs on the frame-paced clock
  (`AnimationClock`), so a slow first frame doesn't jump it.
- **Pinning while scrolled to the end** moves the view: the strip gets shorter (a pinned
  tab is narrow), so the adjustment is clamped. libadwaita does the same.
- **Tests that fail if a fix is undone:** `pinned_tabs_stay_while_the_others_scroll`
  (no sticky offset: the pinned tab scrolls away; no shift into the animation: it
  jumps), `attention_and_edge_fades` (no mask: the right edge isn't faded; the edge
  indicator and the mark), `timing_like_libadwaita` (opening takes 0.19–0.24 s, a drag
  250 ms, a set spring turns the layout's motion off), `drop_from_outside`, header
  positions in `groups`, the RTL pinned check, `sticky_section_headers`, unit tests of
  the sticky offsets and of moving a running animation. The scripted tour (`SMTH_TABS`)
  checks the pinned tab, an attention mark at the edge, a tab dragged in from another
  window and one that only passes by.
- **A test environment quirk (old):** in a headless GNOME Shell under `dbus-run-session`,
  `groups` fails at "the header is a button" (the widget reports `tab`) at this round's
  base too; over AT-SPI in the same setup the header is a `button`, and on a desktop
  session the test passes. (Round three: a library bug, fixed.)
- **Cost**, on a layout that uses none of it: `tiles-prototype` (`SMTH_SEED=7
  SMTH_BENCH=6`, system Pango), before (ceb6c1d) and after, interleaved, 5 pairs,
  headless GNOME Shell, CPU ms per frame, median (min–max): 6.40 (6.06–6.41) → 6.36
  (6.30–6.50), after higher in 2 of 5; snapshot 4.12 → 4.07. No change within the spread
  (the machine shares its CPU with a VM).

## Findings from the tab strip, round three

Dropping into a model, the attention mark's width, the source side of a drag out, and the
`groups` test that failed headless. libadwaita 1.9 (`adw-tab-box.c`, `adw-tab.c`) read
again for the behaviour.

- **The header read as a tab without a screen reader (a library bug).** GTK 4.22's
  `gtk_accessible_get_accessible_role` takes the role from the accessible object only
  once it is realized, and from the widget's `accessible-role` property before. Objects
  are realized when something may read them: the window's when shown, the others when an
  AT-SPI client asks or their parent's is realized (and focus realizes the focused
  widget's). On the desktop a listener realized them; in a headless session nothing did,
  so the replacement object made for a role change (`a11y.rs`) stayed unrealized and the
  getter answered the property, still `tab`. AT-SPI was right all along (asking realizes
  the object, with the new role). Fix: while GTK's own object is unrealized, set the
  property too (GTK allows it then) and make no replacement; when GTK had realized its own
  object before its parent's, realize the replacement the same way (by naming the window
  its parent for a moment, the public route that works from GTK 4.14). Whether an object
  is realized is the `realized` property, new in GTK 4.22.4; before that the replacement
  is always made and realized, the safe side. The tab strip test runs a role check again
  in a child process on GTK's `test` accessibility backend (nothing realizes anything
  there, whatever the session), so it fails without either half on a desktop and in a
  headless shell. 10 of 10 runs pass in each.
- **Dropping into a model.** `begin_drop` now works on a bound container: the widget is a
  stand-in (made by the same function, so it has the right size). The model doesn't count
  it: while `items-changed` is followed it steps out of the children and comes back
  between the same neighbours, and its moves (`reorder` for a child without a model item)
  only move it. **New: `finish_drop_with(insert)`** (container and tab strip): `insert`
  gets the position the drop made (children before the stand-in, which is the model
  position) and adds the item, to the model or through a relm4 `FactoryVecDeque` (relm4
  inserts relative to its own widgets, so the stand-in is no trouble). The first child
  that joins while `insert` runs takes over the stand-in's slot (its animation channels,
  its drawn place and the drag), so it settles from where the pointer let it go; the
  stand-in leaves without a picture. If nothing joins, the place closes as on a cancel.
  `finish_drop` on a bound container is refused with a critical. `drop_child` now reads
  the slot, so a layout asked from inside `begin_drop` (its first size) already knows the
  stand-in. Tested on a `GListStore` (with the model changing during the drop) and on a
  relm4 factory (`demos/tests/relm4_tabs.rs`); the demo drags between model-bound windows
  (`SMTH_TABS_MODEL=1`).
- **Attention mark width.** `adw_tab_size_allocate`: the mark is
  `0.6 × centre_width`, clamped to 20–180 px (14 px pinned), centred on the whole tab,
  where `centre_width = min(width − start − end, icon_nat + title_nat)` (natural widths;
  the indicator button takes the start, the close button only overlaps the title).
  **New: `TabStripLayout::set_tab_content(tab, content)`**: the app names the widget that
  holds the icon and title; the strip takes `min(natural, allocated)` of it (less what the
  tab is drawn narrower than allocated mid-animation). Without one, the old estimate
  (the tab's width less twice its height). The demo's tabs are a content box (icon,
  title) and a close button.
- **The source side of a drag out.** `begin_drag` in `adw-tab-box.c`: the tab goes
  transparent and its page is detached (the tab closes over 200 ms, with `hovering`
  forced on so the widths are held as for a close under the pointer), and the box scrolls
  by minus half the tab's natural width over 200 ms (`animate_scroll_relative`, clamped by
  the adjustment). The widths are held until the pointer next leaves (`hovering` is reset
  only by a leave or an unmap). Cancelled (`drag_end` with no success), the page is
  attached again at its old index; `page_attached_cb` then opens it over 200 ms and
  scrolls to it (`scroll_to_tab_full`; its `keep_selected_visible` argument is unused in
  1.9), which is the "restore": there is no explicit scroll back. Dropped on the same bar,
  the bar's own drop target opens a placeholder (and scrolls by plus half a tab), so the
  two halves cancel out. Here: the tab strip listens to the container's `drag-out` (it
  connects in `attached`, so it runs before the app's handler), scrolls back by half the
  tab's natural width and marks the pointer as inside, so the app's removal holds the
  widths; and, as in `page_attached_cb`, a tab that opens is scrolled into view (except
  the drop placeholder and a tab that came from `finish_drop_with`, which open where the
  pointer is, as libadwaita blocks that handler on a drop). The half is the item's natural
  width: `AdwTab`'s natural width is a fixed 118 px (26 pinned), the demo's tab measures
  about 100.
- **Decided by the owner (2026-12-03):** hover on tabs covered by the pinned ones stays as
  it is, matching libadwaita; pinning while scrolled to the end shifting the view stays as
  it is, matching libadwaita.
- **Tests that fail if a fix is undone:** `roles_without_a_screen_reader` (either half of
  the role fix), `drop_into_a_model` (no hand-over: the new tab doesn't start at the
  drop; no stepping out: the model's positions land on the wrong side of the stand-in),
  `attention_mark_from_content` (content ignored: the mark is the 96 px estimate),
  `drag_out_source_side` (no scroll back; no scroll to a tab that opens), and
  `demos/tests/relm4_tabs.rs`. The scripted tour (`SMTH_TABS`, also with
  `SMTH_TABS_MODEL=1`, reduced motion and `SMTH_TIMED`) drags a tab out, checks the scroll
  back and the held widths, cancels and checks the tab is back in view; with a model the
  tab dragged into the second window goes through `finish_drop_with`.
- **Cost:** nothing on the frame path changed (a `RefCell` check per inserted child, a
  scan for the stand-in per `items-changed`, the tab strip's look for an opened tab only
  when one opened), so no benchmark this round.
- **The window-wide shortcuts take Ctrl+Home/End from text (checked 2026-12-07, as
  stock).** `adw-tab-view.c` (1.9.1) puts its shortcuts on a controller with
  `GTK_SHORTCUT_SCOPE_GLOBAL` in `GTK_PHASE_CAPTURE`, Ctrl+(Shift+)Home/End among them,
  all on by default; `select_page_cb` and `reorder_page_cb` let the key through only
  with one page or none. So with two tabs a focused `GtkEntry` or `GtkTextView` loses
  Ctrl+Home/End in a stock tab view too, and the strip does the same. libadwaita's way
  out is `adw_tab_view_remove_shortcuts` with `ADW_TAB_VIEW_SHORTCUT_CONTROL_HOME |
  …_END`; the strip had only the one `shortcuts` switch.
  - [x] Per-shortcut flags like `AdwTabViewShortcuts` (`add_shortcuts`,
        `remove_shortcuts`), so an editor can give Ctrl+Home/End back to its text and
        keep the rest. Done 2026-12-07: `TabStripShortcuts` (the same twelve flags and
        grouping, `ALL_SHORTCUTS` = `0xFFF`), the `enabled-shortcuts` property and
        `TabStripLayout::add_shortcuts` / `remove_shortcuts`; a shortcut that is off lets
        its key through, as `select_page_cb` does on a cleared bit. `shortcuts` stays, as
        the switch over the flags (false: none; true: all, if none was on). Checked with
        real keys from the headless shell's remote desktop (`shortcuts_one_by_one` in
        `gtk-smth/tests/tab_strip.rs`): Ctrl+Home/End reach a focused entry with their
        flags off and select tabs with them on; Ctrl+Page Down and Alt+1 reach the window
        when off; one tab lets Ctrl+Home through either way.

## Findings from moving children

Two features, groundwork for shared element transitions: children with expensive layout
move without being laid out again, and a child that moves to another container flies there
from where it was.

**Scale to bounds** (`SizeMode::Scale`). Compose's `sharedBounds` has two resize modes:
`RemeasureToBounds` (our `ReflowAll`) and `ScaleToBounds(contentScale, alignment)`, which
measures the content once with the lookahead (final) constraints and scales it graphically
into the animated bounds. Here the child is allocated at its target size (once; GTK skips
`size_allocate` when only the allocation transform changes) and the scale and offset from
the fit go into its allocation transform: `translate(box) · layout transform · translate(
offset) · scale(sx, sy)`. The `hit` transform (for the container's own hit testing) stays the
box's, so clicks in the box reach the child and the clip is the box. Fits as in Compose's
`ContentScale`: `FillWidth` (the default, as in Compose), `FillHeight`, `Contain` (`Fit`),
`Cover` (`Crop`), `Fill` (`FillBounds`); `Inside` and `None` were left out (a moving box that
is bigger than the content would leave it small; not wanted for layout motion).
What sticks out of the box is clipped (a rounded clip, like the `Clip` mode), only then, so a
card's shadow isn't cut otherwise. **Alignment defaults to the top**, not Compose's centre:
in the `board` demo a wide, short card moving into a narrow column is laid out taller there,
`FillWidth` scales it up into the old wide box, and a centred one had its title cut off at
the top for the first half of the flight. Text reads from the top, and the enter animation
also grows downwards. `scale-xalign` counts from the start edge (mirrored in right to
left).

**Live or texture.** Live is the default: the child is drawn through its normal
`gtk_widget_snapshot_child` under the transform, so input, focus, accessibility and its own
animations keep working, and GTK reuses its render node (only the transform changed).
`move-as-picture` (container or item) draws a texture instead, taken in the container's
snapshot in the first frame of the move: the child is snapshotted into a separate
`GtkSnapshot` under the inverse of its allocation transform (so it is this frame's drawing,
at its final size; `GtkWidgetPaintable` would be a frame late, and empty at opacity 0) and
rendered with the window's renderer, scaled by the surface scale and the largest content
scale on the way (it only shrinks towards 1, so it stays sharp). Only the part that can be
seen is rendered: the container's visible area mapped into the child where it is now and
where it lands, plus 32 px. The first version rendered a whole 150-label document, 654 ×
10493 px: 15–45 ms with the GL renderer and **2–3 s** with Cairo per picture. Applies to the
`Scale` and `Clip` modes (in the reflow modes the allocation changes every frame).

**Benchmark** (`expensive`, four documents × 150 labels + a small card, columns 2 ↔ 3 every
700 ms, 6 s per run, three interleaved rounds of all five modes per renderer, in a headless
GNOME Shell on this 8-thread laptop with a VM running beside it; CPU time of the GTK thread
per animated frame, and document layouts per frame):

| Mode | GL: CPU ms/frame | GL: fps | Cairo: CPU ms/frame | Cairo: fps | Document layouts/frame |
|---|---|---|---|---|---|
| Exact (`ReflowAll`) | 35–43 | 24–25 | 42–45 | 22–23 | 2.8–3.1 |
| Reflow width | 15–17 | 37–40 | 18–20 | 38–39 | 0.9–1.0 |
| Clip | 3.1–5.2 | 58–59 | 6.1–7.6 | 60 | 0.01 |
| Scale (live) | 15–18 | 35–38 | 21–23 | 37–40 | 0.14–0.16 |
| Scale as picture | 2.3–3.3 | 52–56 | 19–20 | 34–35 | 0.11–0.18 |

Ranges over two sessions (the picture numbers from the second only, after limiting the
picture to the visible part); a few runs' lines were lost in the session's log noise. The
spread within a mode is the machine, not the code: the VM beside it. Layouts per frame
count `size_allocate` calls on the documents (each lays out 150 labels); in Exact nearly
every document is laid out in every frame. The picture runs drop more frames at the start
of each change than live Scale (the first frame renders four textures).

What it says: `Scale` takes the layout out of the frame (0.12–0.15 document layouts per
frame, which is the one layout at the final size per change), but **scaling text live costs
rendering**: every frame draws the glyphs at a new scale (the GL renderer's glyph cache is
keyed by scale; Cairo rasterises the scaled paths), so live `Scale` is about as expensive as
`ReflowWidth` here and much dearer than `Clip` (which reuses the cached drawing at scale 1).
`Scale` as a picture is as cheap as `Clip` with GL (one textured quad per document) and
needs no layout, and with Cairo it is between (scaling big textures in software).
Recommendation in the docs: `Scale` for correctness (no re-wrap, no relayout), and
`move-as-picture` with it for children with much text.

**Moving to another container.** `Departure` is captured before the widget leaves: from an
`AnimatedContainer`, the box it is drawn in now (`slot.current`, mid-animation too), mapped
into its `GtkNative`'s coordinates with `compute_transform`, the four box channels'
velocities, the layout's transform and opacity channels (value and velocity) and the
fade-in state; from any other parent, `compute_bounds(native)` (transforms included) and,
at reduced motion, a texture for the crossfade. The receiver keeps it on the new slot and
resolves it in its first layout pass **while mapped**: a parent allocates its children top
down, so in our `size_allocate` our own transform to the window is current (unlike
`compute_bounds` before the first allocation, which is silently 0 × 0 or stale). The slot's
channels start at the departure box with its velocity (`Channel::moving`) and head for the
layout's target; the transform channels likewise (a tilted card from a ring layout
straightens out on the way). Velocities and the transform's shift are carried in the
window's units, through both places' transforms (since 2026-12-09, see below).

How a departure reaches the receiver: every `remove_index` in a mapped container (a
visible, placed child; animations on) registers one in a thread-local list keyed by the
widget, or by the model item with a bound model, cleared at the end of the main loop turn
(an idle at `HIGH_IDLE`, like the container's own "moved within the model" bookkeeping); an
insert in another container with the same key in that turn takes it. That makes
`a.remove(&w); b.append(&w)`, `move_child_to` and an item moved from one `GListStore` to
another fly without any extra call. A departure from the same container is ignored (the
existing ghost adoption or model put-back handles it). For a widget the app or a relm4
factory makes anew, `arrive_with(departure, || …)` gives it to the first child that joins
during the closure (the pattern of `finish_drop_with`). When the receiver can fly it (full
motion, same native, mapped), the old container's fading picture of the widget is taken
away at once; otherwise it stays as the outgoing half of a crossfade.

Fallbacks: reduced motion fades the child in at its new place (the source's picture fades
out; from a plain container, a picture taken at capture fades out in the receiver);
animations off place it at once; another window, a receiver that maps more than 1 s after
the capture (a page shown later), or a source scrolled out of sight: a fade-in or the usual
grow-in.

**Drawing above both** (`TransitionLayer`). GTK only lets a widget snapshot its own
children, so the layer can't draw the flying child itself. The receiving container draws
its flying children into a separate `GtkSnapshot` in its own snapshot and hands the render
node to the nearest `TransitionLayer` above it; the layer's snapshot draws its content
first (which runs the container's snapshot in the same frame) and then each handed-over
node through `compute_transform(container → layer)`, so scrolling during the flight is
followed. When the flight lands the container queues a draw and hands over nothing. The
node is clipped to the union of where the child left from and the container's visible area,
so a card flying to a place below the fold disappears under the column's edge instead of
over the window. Without a layer, the container draws flying children last, on top of its
own, clipped by its ancestors. As in `AdwTabOverview` and Compose's overlay, the element is
drawn above everything, ignoring the opacity of the pages it is in.

**Gotcha in the tests:** a widget subclass with a layout manager never gets its
`size_allocate` / `measure` vfuncs called (`gtk_widget_allocate` goes to the layout
manager), so a counting test widget must lay out its child itself.

**Tests that fail if a fix is undone** (`gtk-smth/tests/moves.rs`, checked by mutating the
code): no departure velocity (`retarget_mid_flight_keeps_speed`: the departure's speed, and
the card keeps moving its old way after the turn), the receiver ignoring the velocity
(same), no arrival (`is_flying`), no layer hand-over (`n_flights`), the old container's
picture kept (`n_fading`), `Scale` laid out like `ReflowAll` (`scale_lays_out_once`), no
picture (`move_as_picture_draws_a_texture`), no fade-in fallback
(`without_a_layer_and_in_another_window`). Also covered: per-item modes, `Contain`, focus
following `move_child_to`, plain-container and bound-model sources, `arrive_with`, scrolled
sources and right to left, reduced motion and animations off. `demos/tests/relm4_moves.rs`
moves a card between two relm4 factories. The `board` tour (`SMTH_BOARD`) checks the same
in the demo, also with `SMTH_BOARD_MODEL`, `SMTH_RTL`, `SMTH_REDUCED_MOTION` and
`SMTH_TIMED`.

**Open:** moved to [TODO.md](TODO.md#open-work).

**Decided by the owner (2026-12-03):**
- `Scale` keeps the top alignment by default (`scale-yalign` 0), not Compose's centre.
- `Scale` does not imply `move-as-picture`. The picture is for text-heavy children (live
  scaling redraws every glyph at each new scale, see the benchmark) and for children
  whose content may be frozen while they move (what changes inside shows when they
  settle); otherwise a live `Scale` keeps input, focus, accessibility and the child's own
  animations working mid-move. The docs of `SizeMode::Scale` and `move-as-picture` say
  so. (Since 2026-12-10 a scaled child is drawn from a texture of its
  drawing that is rendered again when it changes, so the text costs no more there; see
  "Findings from drawing scaled children from textures".)
- The breaking change (`SizeMode` has a new variant, `Scale`) is accepted for the next
  minor release (0.2).

## Findings from drag out, drop in and the tours

The owner's decisions after "moving children": flying between containers stays the
default with a switch to turn it off; the tab strip's drag out and live drop in for every
layout; the board's drag through the container's own; and the board tour's flaky check.

**Opt-out: the receiver decides** (`AnimatedContainer:accept-arrivals`, on by default).
Off, a child that comes from another container in the same main loop turn grows in like a
new child, and the old container's picture of it fades out there (the departure is taken
and dropped, so it can't fly into a third container later in the turn). Why the receiver:
the arrival is drawn there (in its `TransitionLayer`, from its first layout pass), only
the receiver can tell whether the old place is visible from where it is (another window,
a page not shown yet), and "new things grow in here" is a property of the place things go
to (an archive, a trash list, a collapsed sidebar). A sending-side switch would have to
reach into the receiver's arrival anyway. Per move: an explicit departure
(`insert_from`, `arrive_with`) still flies with the switch off (the app asked for this
move), and `Departure::forget(key)` between the removal and the insertion opts one move
out while it is on. Test: `accept_arrivals_opt_out` (fails if the receiver uses the
departure anyway: "off: it doesn't fly").

**Drag out for every layout.** The tab strip's `can-drag-out` became a property of the
layout base class (same name and default, off): the base class's default `drag_position`
answers `Out` once the pointer is more than four drag thresholds past the visible part
(`ReorderContext::is_dragged_out`, the tab strip's old rule, now public for an app's own
layout). Grid, Flow, List, Masonry, Featured and Panes all use the default, so all can
drag out; the tab strip keeps its own `drag_position` (on the row, pinned tabs never
out) and reads the same switch. On the layout rather than the container because where
"out" is belongs to the layout (a strip's row, pinned tabs), like the rest of the drag
rules; the price is that an app that swaps layouts sets it on each layout object. The
Rust accessors moved from `TabStripLayout`'s inherent methods to
`AnimatedLayoutManagerExt` (breaking only for code without the prelude; the GObject
property is unchanged). *Superseded on 2026-12-04: the owner moved the switch to the
container (see the next section); the layout keeps where "out" is.*

**No picture for a dragged-out child.** A child the `drag-out` handler takes away
(removed from the container or its model while the signal runs) leaves no fading picture:
the drag icon under the pointer is the child now. That is what `AdwTabBox` does (the
dragged tab goes transparent and its page is detached), and before this the tab strip
showed the tab narrowing away under the drag icon. A child removed later fades as usual.

**Drop in was already general.** `begin_drop` / `drop_motion` / `finish_drop(_with)` /
`cancel_drop` only ask the layout's `reorder_target` and `drag_position`, so every layout
gets the live placeholder (the others glide apart, the gap follows the pointer, autoscroll
at the edges); a drop settles from where the pointer let it go because the dropped child
is the placeholder (or, with a model, takes over its slot), so no `Departure` is needed
there. Where a departure would fit: a cancelled drag and drop could fly back from the
pointer instead of growing in at its old place (left open below).

**The board** drags with the container's own drag (`reorderable`, `can-drag-out`,
`drag-out` → `gdk::Drag::begin` with a `GtkDragIcon`, the card leaves its column; a
`GtkDropTarget` on each column's scrolled window → `begin_drop` with a stand-in card made
by the receiving board); within a column it reorders like any other drag, between
columns and into a second window (**New window**) it is a drag and drop, Escape or a
drop elsewhere puts it back at its index. Buttons and Ctrl+←/→ still move (and fly) cards.

**Accessibility and right to left.** A card dropped into a column gets its position in
the set at once (`accessible_position`, checked in the tour and in
`drop_in_settles_from_the_pointer`); drag out leaves through the usual removal (the
column's set shrinks, focus moves to the neighbour). The drag is pointer-only, like
every drag and drop in GTK; the keyboard paths (Ctrl+←/→, the buttons, Alt+Shift+↑/↓)
stay. Drag out is tested in both directions for every layout; the board tour passes with
`SMTH_RTL=1`.

**Tours.** The board check that failed while recording (README: "a check that waits a
fixed time can fail while recording") looked at its condition once, a fixed time after
the step: a recording or a busy machine makes frames slow, the frame-pacing guard
stretches the first frames, and the card hadn't landed yet. `gtk_smth_demos::tour` runs
the steps in order with their written spacing, and a check waits for its condition (up
to 15 s); the steps after it wait too. The board, tabs and tiles-model tours use it
(tiles-model also waits for its scripted drags and rubber band to end before the next
step), and `long-list` looks at a change two frames after it, not 60 ms. Tours print
`checks: N ok, M failed` and the board and tabs exit with 1 on a failure.

**Stability** (headless GNOME Shell, `GSETTINGS_BACKEND=memory`; "loaded" = recording the
video while a busy loop runs on each of the 8 hardware threads, with the VM running too):

| Run | Board (27 checks) | Tabs (12 checks) |
|---|---|---|
| Idle, ×10 each | 10 of 10 pass (the checks waited 1.9–2.0 s in all) | 10 of 10 (0 s) |
| Loaded, first round, ×10 each | 9 of 10: one real bug, see below | 10 of 10 (0–2.6 s) |
| Loaded, after the fix: plain ×15, model, RTL, reduced, timed ×3 each | 27 of 27 runs pass (waited 6.6–15.5 s) | plain ×5, model ×2, reduced ×2: 9 of 9 (0–2.5 s) |
| The old board (92b7025, fixed delays), loaded, ×10 | 0 of 10: `scaled: laid out at its final width` failed 9 times, `sent on mid-flight without a jump` 3, the drop check 1 | – |

The checks waited up to 15.5 s in all per run under load, which shows how far fixed
delays were from what a loaded machine needs.

**A bug the load found:** a card sent on to a third column before the second column had
laid it out once (no frame came between the two moves) had no drawn place there, so no
departure, and jumped to the third column instead of flying. The old tour's "sent on
mid-flight without a jump" failures were the same thing. Now a child whose arrival is
still waiting hands that departure on (it is still where it left from); the test
`moves_between_containers` moves a card twice with no frame between and fails without the
fix.

**AT-SPI** (pyatspi on the headless session's accessibility bus, during the board tour):
after the drop into To do the dropped card reads "Water the plants 3/11" there, matching
the tour's own check, and the list renumbers 1–11; after the drop into the second window
the card is 1/1 in that window's Doing and the first window's To do counts 1–10.

**Open:**
- [x] A cancelled drag and drop could fly back from where the pointer let go (a
      `Departure` from the last drop target position) instead of growing in at its old
      place, as libadwaita's tabs do (they open again). Done: `DragReturn` (next
      section).
- [x] The board's real drag and drop (a `gdk::Drag` with a real pointer) was tried only
      through the tour's stand-in for the drop target (headless sessions have no
      pointer); worth a try by hand. Tried with the headless shell's remote desktop
      pointer (next section): it found a real bug. What still needs a hand check is listed
      there.

## Findings from drag cancel, the container's drag-out and the stand-in

The owner's decisions after "drag out, drop in": `can-drag-out` belongs to the container;
a cancelled drag flies back instead of growing in; the drop's stand-in is hidden from
screen readers; the board's drag and drop tried with real input.

**`can-drag-out` on the container** (`AnimatedContainer:can-drag-out`, off by default).
Like `reorderable`, it is about what the container allows, so it survives a layout swap
(tested: `can_drag_out_survives_a_layout_swap`, through Grid, Flow and the tab strip, and
off again). The layout keeps where "out" is: `ReorderContext` carries the switch
(`can_drag_out`), `is_dragged_out` is false while it is off, the default `drag_position`
answers `Out` on `is_dragged_out`, and the tab strip's own still refuses pinned tabs. The
container also ignores an `Out` while the switch is off, so a layout that answers `Out` on
its own rule can't drag a child out of a container that doesn't allow it. The layout base
class's property from the last round was never released, so it is gone rather than kept
as a deprecated fallback (two switches that have to agree would be the worse API); the
CHANGELOG lists the move from `TabStripLayout`'s own property straight to the container.

**A cancelled drag flies back** (`DragReturn`). What GTK 4.22 does on a cancel:
`gdk_drag_drop_done(drag, FALSE)` from the backend's `cancel` handler (`GdkDrag::cancel` is
`G_SIGNAL_RUN_LAST`, so the app's handlers run first, and only the first `drop_done`
counts). On X11 that animates: `gdk_x11_drag_drop_done` slides the drag surface from the
pointer back to where the drag began, fading it out, over 500 ms (ease-out cubic). On
Wayland GTK only unsets the drag; but GNOME Shell animates a failed drag itself: mutter's
`meta_dnd_actor_drag_finish(…, FALSE)` freezes the icon surface's last frame
(`meta_surface_actor_set_frozen`) and slides it back to the drag's start, fading to 0
over 500 ms (ease-out cubic). The client can't take that copy away (it is frozen, and the
compositor decides before the client hears `cancelled`). On Wayland every cancel arrives
as `GDK_DRAG_CANCEL_ERROR` (`data_source_cancelled`), so an app can't tell Escape from
"dropped nowhere" there. A drop that was performed and then refused leaves no copy (mutter
destroys the icon on a performed drop). libadwaita 1.9's `AdwTabBox` passes `FALSE` on a
cancel (GTK's animation runs) and attaches the page again at its old index, so the tab
opens again (grows in) while the icon slides back: two animations; for
`GDK_DRAG_CANCEL_NO_TARGET` (X11 only) it opens a window and passes `TRUE`.

The choice: the child flies from where the pointer let it go, and GTK's own animation is
turned off. `DragReturn::track` ends a cancelled drag as done (`drop_done(true)` from a
handler that runs before GDK's), so on X11 the icon goes at once and only the real child
moves. On GNOME Wayland the compositor's copy starts from the same box as the flying
child and fades out heading the same way (to where the drag began, which is next to the
child's place, at most a few drag thresholds off), so the copy reads as the card's own
trail rather than a second card. The other way round (let the icon slide back, then show
the child in place with no animation) looks worse on both: on GNOME the copy fades out
next to the slot while the card is already sitting in it (two objects), and on X11 the
child would pop in at the end of a slide that ends beside its slot. The tab strip demo
does the same, so the board and the tabs are consistent; libadwaita's tabs differ (see
above). Reduced motion: the child fades in at its place while a picture of the drag icon
(taken on the cancel) fades out where it was let go; animations off: it is back at once.

Several children in one drag (joined or selected tabs, side by side in the icon) each
come back from their part of it (`departure_part`). At reduced motion each part's
picture is cut from the same picture of the whole icon, drawn into the run's box as the
single child's is, so a part fades out exactly where it was drawn and looks as it did
under the pointer (the drag icon's style, not the tab's). A picture of each tab taken
when the drag began was the other way; it would show the tab as it sat in the strip,
not what was under the pointer, and a single child crossfades from the icon too.

How it knows where the pointer let go: a `GtkDropControllerMotion` in the capture phase on
the window the drag started in, while the drag is on, records the pointer over the whole
window (a drop target below may or may not take the drag); a drop target or a scripted
drag can report it too (`moved`). Over another window or the desktop the last place in the
source window is kept, so the child comes in at the edge where the drag left (a child
can't fly outside its window). The departure is made when the cancel comes (a departure is
only good for a second). Tests: `cancelled_drag_flies_back` (flies from the box under the
pointer, not faded or grown in, lands at its old index; reduced: fades in, not flying;
off: back at once); the board and tabs tours check "cancelled: it flies back from where it
was let go" on the first frame after the cancel.

`AnimatedContainer::drag_out_hotspot` (new, read in the `drag-out` handler): where the
pointer held the child when the drag started. The demos used the pointer minus the
child's drawn box, which is wrong for a layout that keeps the drawn box on a row: in the
tab strip a tab dragged down is held on the row, so at drag-out the pointer is ~80 px
below it and the drag icon would hang ~45 px above the pointer (and a cancelled tab would
fly from there). Tested in `drag_on_the_row`.

**The stand-in is hidden from screen readers.** The stand-in (`begin_drop`) is marked
before it joins, so screen readers never hear of it: its accessible state is `hidden`, it
isn't counted in the positions in the set (the others keep "n of 3"), and it is **never
mapped**: GTK sets `GTK_ACCESSIBLE_STATE_HIDDEN` to false in `gtk_widget_map`, after the
`map` signal (a `map` override can't undo it), so a mapped stand-in was in the tree
whatever its state said (the first version of the test failed exactly that way). It still
takes its place in the layout (`is_laid_out` counts it), it was never drawn anyway. When
the drop keeps it (`finish_drop`), it is mapped and announced with its position in the
same layout pass; with a model (`finish_drop_with`) the new child takes over. Test:
`drop_stand_in_is_hidden_from_screen_readers` (GTK's own `gtk_test_accessible_check_state`
for `hidden`, and the positions), which fails without the "never mapped" part and without
leaving the stand-in out of the positions (checked by undoing each).

**AT-SPI** (Atspi from GObject introspection on the headless session's accessibility bus,
the board driven with a real drag, each snapshot taken after holding still for 2 s):
before, To do reads "Plan the garden 1/5 … Call the plumber 5/5"; hovering over it with a
card (the stand-in holds the gap) it still has 5 children numbered n/5, Doing's remaining
card reads 1/1; after the drop To do has 6 children, the dropped "Write the newsletter"
2/6 and the rest renumbered.

**Real input in the headless shell.** `gnome-shell --headless` has a remote desktop D-Bus
interface (`org.gnome.Mutter.RemoteDesktop`): relative pointer motion, buttons and keysyms
go through mutter like real input, so GTK runs a real `gdk::Drag` (mutter's grab, its
drag icon, Escape). `demos/scripts/drive-board.py` drives the board that way, with the
board's `SMTH_BOARD_PROBE` lines (card places, pointer, drag events); the window is
maximized and the script finds its offset on screen (the shell's top bar) from the
pointer's reported place. Results, plain and with `SMTH_BOARD_MODEL`:
- **A bug: a drop into another column was refused.** The source's `drop-performed` came
  before the drop target's `drop` (both in the same process), and the demo cleared its
  drag state on `drop-performed`, so the target saw no drag and refused; the source got
  `cancel`, found no state and did nothing: the card was gone, and the stand-in stayed in
  the column as an invisible gap. The tabs demo had the same handler (a tab dragged to
  another window would have been refused the same way). Both now clear the state on
  `dnd-finished` (a drop taken clears it itself, a refused one ends in `cancel`), and a
  drop the board can't take cancels its stand-in. The README's drag-out snippet says so.
- Escape over the header bar, a drop on the header bar (no drop target there) and a drop
  outside the window: each a `cancel` (`Error`, as Wayland reports every cancel), the card
  put back flying from where the pointer let it go (frames in the captures).

**Stability** (headless GNOME Shell, `GSETTINGS_BACKEND=memory`; "loaded" = a busy loop
on each of the 8 hardware threads, killed by a trap): idle, board ×3, tabs ×3, board with
model, RTL, reduced motion, timed and tabs with model, reduced ×2 each: 18 of 18 pass;
loaded, board ×5 and tabs ×5, the same variants ×2 each, and board ×3 recording the
video: 25 of 25 pass (board 28 checks, tabs 13; the checks waited up to 5.1 s in all).
No benchmark: the hot paths only gained a flag check (`is_laid_out`, the positions list).

**Touch, the held child, Escape on X11, failed drops, the drag picture** (the commits
after the round above; each is in the CHANGELOG):
- **A touch drag lost the item.** The demos began the `gdk::Drag` with the seat's
  pointer; on Wayland the compositor ignores a drag that doesn't start from the press
  that holds it, so a touch drag had no icon, no drop and no `cancel`, and the card or
  tab was gone. `AnimatedContainer::drag_out_device` (read in `drag-out`) is the drag
  gesture's device, as `GtkDragSource` uses; the demos start the drag with it.
- **The held child was cut off.** A child held under the pointer was drawn with the
  container's other children, inside its scrolled window: under the next column and cut
  at its own column's edge until the drag icon took over. It is drawn through the
  `TransitionLayer` from the moment it is picked up until it settled back (on top of its
  own container without a layer). Test: `dragged_child_is_drawn_above`.
- **Escape did nothing on X11.** GTK's X11 drag (4.22) grabs only the pointer and
  handles no keys, so nothing ended the drag until the button was let go.
  `DragReturn::track` cancels on Escape (the drag's `cancel` with `UserCancelled`, as
  GDK's backends emit it). On Wayland the compositor holds the keyboard during a drag
  and cancels it itself.
- **A drop another app failed was gone for good** (X11: `XdndFinished` without success
  ends in `dnd-finished`, no `cancel`, and GDK slides its icon back). `track` ends that
  as done too (no slide back), and the demos treat a `dnd-finished` none of their drop
  targets took as a cancel. Each drag has an id, and its `cancel` and `dnd-finished` act
  only while it is the current one: on Wayland GDK reports a `cancel` after
  `dnd-finished` (seen again in this round's touch run: `dnd-finished`, then
  `cancel Error`), which had put a dropped tab back a second time.
- **The drag picture** was a new card sized to its natural width (its text on one line)
  with its shadow cut off below; it is a picture of the card as it was on screen, with
  a 24 px margin for the whole shadow. The tabs' picture no longer widens for a long title.
- Verified with real input in the headless GNOME Shell (the remote desktop pointer,
  keyboard and touch; touch needs a screencast stream for its coordinates): on Wayland a
  touch drag into another column is taken and one let go on the header bar flies back
  (rerun on this round's build); Escape on X11 (Xwayland, `GDK_BACKEND=x11`) cancels and
  the tab flies back; the drag picture checked in frames captured from the window.
- **Not verified:** a real touchscreen (only the remote desktop's touch events); the drag
  icon under the finger (the window captures don't show the compositor's drag icon); the
  tabs' "another app takes the drop and fails it" path on X11. This round tried it with
  a small GTK test app, but its window opens below the focused, maximized tabs window
  (GNOME's focus-stealing prevention; Alt+Tab from the remote desktop keyboard didn't
  raise it), so every drop "on it" landed on the tabs window's own page (the fly-back
  point matched the pointer over that page). Those runs don't count. Note that a GTK test
  app can't fail such a drop anyway with the drag offering the drop-on-nothing type: its
  window's own drop target for that type takes the drop first (see below).

**Dropped on nothing on Wayland.** The question: can an app on Wayland tell "let go over
no window" from Escape and from a refused drop? What the protocol and GNOME do (GTK 4.22,
mutter 50, read from the sources):
- `wl_data_source` has `target`, `send`, `cancelled`, `dnd_drop_performed`,
  `dnd_finished` and `action`. GDK maps `cancelled` to `cancel` with `Error`,
  `dnd_drop_performed` to `drop-performed`, `dnd_finished` to `dnd-finished`; nothing
  else.
- mutter ends a drag in two places. On a release (`drag_grab_release`): over a window
  whose client accepted a type and an action, it sends the drop (`dnd_drop_performed`,
  then `dnd_finished` or `cancelled` when the target finishes or refuses); otherwise it
  unsets the drag source, and the source gets `cancelled`. On Escape (`drag_grab_key`) it
  does exactly the same unset. So Escape, a release over nothing and a release over a
  window that doesn't take the type all arrive as one `cancelled`, with no
  `dnd_drop_performed` before it. A refused drop does have `dnd_drop_performed` first,
  but that tells "refused" apart, not "nothing" from Escape.
- No side channel either: during the drag the app gets no pointer events (the
  compositor's grab) and no key events (the grab handler eats them all), and Wayland
  sends no button state after it. The last `target` event says whether the window under
  the pointer accepted, which separates Escape over an accepting window from a release
  there (a release would have dropped), but over nothing both look the same. The last
  place the app saw the pointer (leaving its windows) is no better: Escape outside the
  windows and a release outside them leave the same trail.
- **The one signal:** `application/x-rootwindow-drop`. When a drag offers that type and
  the pointer is over no client surface (the desktop, the shell's top bar or overview),
  mutter accepts it on the source's behalf (`meta_wayland_drag_source_fake_acceptance`),
  and on the release reads it from the source through a pipe
  (`meta_wayland_data_source_fake_read`): the source gets `send` for that type, then
  `dnd_finished` once the pipe closes, and mutter's drag icon goes without sliding back
  (a successful drag). `GtkNotebook` uses exactly this to detach a tab
  (`GtkNotebookRootContent`: the `send` sets `rootwindow_drop`, `dnd-finished` emits
  `create-window`). libadwaita 1.9's `AdwTabBox` doesn't, so it can only detach on X11.
  The catch is on the drop side: every `GtkWindow` has a drop target for that type
  (`gtk-window-rootwindow-drop`, it finishes the drop with `MOVE` and reads nothing), so
  a drag offering it, let go over any GTK 4 window where no other target takes it, ends
  in `drop-performed` and `dnd-finished` instead of `cancel`. Adwaita's style doesn't
  highlight a window as a drop target (`:not(window):drop(active)`), so nothing shows.
- In the library: `DragReturn::with_drop_on_nothing(&content)` unions the app's content
  with a provider for that type whose write notes the request, and
  `DragReturn::dropped_on_nothing()` reads it in `dnd-finished`. The tabs demo: `cancel`
  with `NoTarget` (X11) or `dnd-finished` with `dropped_on_nothing` opens a window of its
  own; any other `cancel`, and a `dnd-finished` none of its strips took (a GTK window
  took the type and did nothing, or another app took the drop and failed it), puts the
  tab back flying. `track` now also keeps the reduced-motion picture on `dnd-finished`.
- Verified with real input (the remote desktop pointer) in the headless shell. Wayland:
  Escape below the strip, `cancel Error`, put back; let go on the shell's top bar,
  `dnd-finished not taken on nothing`, a new window; let go on the window's page (no
  strip), `dnd-finished not taken`, put back; over the second window of the app, the
  same (below). X11 (Xwayland): the top bar, `cancel NoTarget`, a new window (mutter
  never asks an X11 source for the type); the page, `dnd-finished not taken`, put back;
  Escape, `cancel UserCancelled`, put back. A drop on another app's window: not verified
  (the test app's window stayed below the tabs window, see above); from the GTK source,
  over a GTK 4 window it ends in `dnd-finished` and the tab comes back, over any other
  window in `cancel`, and it comes back too.
- So the item is done for GNOME: other Wayland compositors don't implement
  `application/x-rootwindow-drop` as far as this goes (only mutter's source was read),
  and there a drop on nothing stays a `cancel` that puts the child back.

**A cancel over another window of the app.** `DragReturn` followed the pointer over the
window the drag started in only, so a drag cancelled over a second window of the app came
back from where the pointer had left the first. Now `track` puts its pointer watch and its
Escape key controller on every `GtkWindow` of the app (on the drag's display). A child can
only fly inside its own window, and windows don't know where they are on screen (Wayland
tells them nothing; GTK 4 has no window position on X11 either), so a place over another
window has to be mapped into the first: when the pointer crosses from one window into
another within a quarter of a second, the point where it left (carried on at its speed
for the time between the two events) is taken as the point where it came in, which gives
the second window's offset from the first. Crossing between overlapping or touching
windows (the usual case) is a few ms, so that is close; over a gap of the desktop (longer
than a quarter of a second) the offset stays unknown, and the last place known (where the
pointer left the first window) is kept, as before. `bounds()` is now always in the
coordinates of the widget the drag started over (it may lie outside its window), and the
`Departure` is made from that widget. The child then flies in from outside its window
toward its place, which reads as coming back from where it was let go; over the part of
the first window the second covers, the flight is hidden under the second window until
it comes out from under it. Other choices, not taken: fading in at its place (loses the
"it came back from there" that the board and tabs give everywhere else), or the nearest
edge toward the other window (the crossing gives a real point, so no need to guess a
direction). Test: `cancelled_over_another_window` (a crossing at 1000 px/s 20 ms apart
puts the release point 200 px into the other window outside the first's edge and the
child flies from there; over a half-second gap the edge is kept). Real input (the tabs
demo with `SMTH_TABS_PROBE=2`, a second window over the first): Escape over the second
window, the tab flies back from (502, 437) against (501, 437) expected from the measured
hotspot on Wayland, (505, 437) against (504, 437) on X11; a drop on the second window's
page puts it back the same way.

**Found on the way** (both on X11 through Xwayland, both the same with the build before
this round, so not caused by it):
- After a drag ended with Escape, the next drag doesn't start: the press and release
  reach the window, but the container's drag gesture never begins a drag (no
  `drag-out`); the drag after that one works. Wayland doesn't do this.
- A tab let go over a window the app opened just before (the torn-off window) is a
  `cancel` with `NoTarget`, as if no window were there, so the demo opens yet another
  window. The window is XdndAware from its creation (GDK sets it on every surface), so
  GDK's lookup of the window under the pointer misses it; not looked into further.
- The first keysym the remote desktop sends to an Xwayland client is lost (a harness
  matter: the driver presses Shift once first).

**The two X11 issues, looked into** (GTK 4.22, mutter 50.1, Xwayland 24.1; real
`gdk::Drag`s in the headless shell's Xwayland, the remote desktop pointer and keyboard):
- **The drag after an Escape: a key release mutter loses, not the library.** The driver
  sent Escape's press and release back to back (about 2 ms apart). The press reaches the
  app, `DragReturn` cancels, GDK ungrabs and gives up `XdndSelection`, and mutter ends
  its own grab for the X11 drag (`meta_xwayland_end_dnd_grab`). mutter's log
  (`MUTTER_DEBUG=input,wayland`) shows the release emitted and passed through its key
  bindings but never handed to the Wayland keyboard ("Handling key release" is missing),
  so Xwayland never sees it and repeats Escape on its own (`GDK_DEBUG=events`: 270
  Escape presses from the server's autorepeat, no release). Each repeated Escape that
  comes while the next drag is past the threshold hits the container's own Escape
  handler, which cancels a drag to reorder (as `GtkFlowBox`'s rubber band does), so that
  drag never gets out; the next key event from the driver ends the repeat, and the drag
  after works. It doesn't depend on Escape or on the library: an `a` pressed just
  before a plain release that ends a drag (no Escape, nothing of `DragReturn` involved)
  lost its release the same way in 2 of 3 runs. With 5 ms or more between press and
  release, Escape and the next drag worked every time (8 of 8 runs at 5, 20, 50 and
  100 ms, 3 of 3 at 150 ms); a key on a real keyboard is held far longer. So nothing to
  change in the library; the drivers hold keys for 60 ms.
- **A drop on the torn-off window: GDK looks for the target only on motion.** The
  window is fine (XdndAware, registered, in GDK's window cache in the right stacking
  order; an Xlib mirror of `gdk_surface_cache_filter` agreed with the server's order).
  What happens: the press on the first window raises and focuses it over the torn-off
  window, and with GSK's GL renderer the app then sits about a second in a buffer swap
  for the first window (strace: a blocking wait on the X connection until a Present
  event, extension opcode 145; Xwayland completes a flip without a frame callback from
  the compositor only on its 1 s fallback timer, `TIMER_LEN_FLIP`,
  `hw/xwayland/xwayland-present.c`). The cairo and Vulkan renderers don't stall, and the
  drop then works. Meanwhile the driver's whole glide and its release queue up; the app
  sees the pointer leave the strip on the last motion, the drag begins there, and the
  release is next. GDK's X11 drag looks for the window under the pointer only from its
  motion handler (`gdk_dnd_handle_motion_event` → `gdk_drag_update` →
  `gdk_x11_drag_find_surface`, `gdk/x11/gdkdrag-x11.c`), and a release is a drop only
  with a target that has answered (`gdk_dnd_handle_button_event`: a selected action and
  a `proxy_xid`), otherwise `gdk_drag_cancel (drag, GDK_DRAG_CANCEL_NO_TARGET)`. The
  same thing made `drive-board.py`'s drop into another column flaky on X11 (the drag
  begins as the pointer crosses into the other column, on the glide's last motion).
  Nothing public in GDK starts that lookup without a motion (`gdk_drag_set_hotspot` only
  moves the icon). The library's part: `DragReturn::track` checks on `NoTarget` whether
  the pointer is over one of the app's windows (`gdk_device_get_surface_at_position`,
  after the drag icon is gone), and `dropped_on_nothing` is true only when it isn't; the
  tabs demo opens a window only then, and otherwise puts the tab back flying. The drop
  into the strip under the pointer can't be completed (GDK never asked that window);
  flying back is the honest fallback. `drive-board.py` keeps the pointer moving a little
  before it lets go, as a hand does. Test: `no_target_over_a_window`. Verified: the
  sequence that failed (a tab torn off onto the top bar, then one let go over the
  first window where the torn-off window sat) is now `cancel NoTarget` then `put-back`
  (2 of 2 runs), the top bar is still `cancel NoTarget on nothing` and a tear-off;
  `drive-board.py` passes 4 of 4 checks on X11 (3 runs) and Wayland (2 runs).
- Not looked into further: why the frame callback for the first window's buffer doesn't
  come within that second after the raise (only with the torn-off window open), and why
  mutter loses that key release. Both are outside the library.

**For the owner to check by hand** (a real session, a real mouse; the unchecked ones are in
[TODO.md](TODO.md#needs-the-owner)):
- [x] GNOME Wayland: drag a card out of a column and press Escape, and drop one on the
      desktop: the compositor's fading copy and the card flying back should read as one
      motion (the window captures can't show the compositor's copy). Checked by hand on a
      laptop (2026-12-04, at 992d966): the card flies back, stays above the other
      columns from the start, keeps its size and line breaks, and its shadow is whole
- [x] Tabs: drag a tab to a second window's strip (the same-app drop that was broken),
      and cancel one; pinned tabs don't drag out. Checked by hand on a laptop
      (2026-12-04, GNOME Wayland, at 992d966)
- [x] A drop into another app that takes text (the board offered a string): the card
      left. Settled (2026-12-04): the board and tabs drag a private boxed type
      (`CardDrag`, `TabDrag`), which no other app can accept; the README and the
      `drag-out` docs recommend it (text only as an extra format, as a copy). Checked
      with real drags in the headless shell on Wayland and on X11 (Xwayland): the
      offer's mime types for other apps are empty (`drag-offer` probe line), drops into
      another column still take the card

**Open:**
- [x] On Wayland GTK reports every cancel as `Error`, so the tabs demo couldn't open
      "dropped nowhere" in a new window there. Done for GNOME (2026-12-04): the
      compositor's `application/x-rootwindow-drop`, `DragReturn::with_drop_on_nothing`;
      a platform limit on other Wayland compositors (see above)
- [x] `DragReturn` followed the pointer over the window the drag started in only. Done
      (2026-12-04): every window of the app, the other window's place worked out from the
      crossing (see above)
- [x] X11: the drag after an Escape cancel doesn't start. Done (2026-12-04): mutter lost
      a key release sent within 2 ms of the press, a harness matter; the drivers hold
      keys (see "The two X11 issues, looked into")
- [x] X11: a drop on a window opened just before is `NoTarget`. Done (2026-12-04): GDK's
      X11 drag only looks for a target on motion; `dropped_on_nothing` tells a `NoTarget`
      over the app's own window apart, and the tabs demo puts the tab back there (see
      "The two X11 issues, looked into")

**The owner's hand checks, 2026-12-10** (the ThinkPad, built at `eeeaeb7`; the list is
in [TODO.md](TODO.md)). Passed: X11 board (a card dragged out and Escape, a drop on the
desktop: only the card flies back, no icon slides back); a touchscreen on the board and
the tabs (the icon under the finger, a drop into another column or strip, lifting
elsewhere flies back); GNOME Wayland tabs (the top bar opens a window; another app's
window, Escape and a cancel over a second window of the app fly back); tabs with
`SMTH_RTL=1`, joined and selected tabs out and Escape, full and reduced motion. Found:
- Escape during a drag inside a card's own column did nothing (on X11 and Wayland): the
  container's Escape was a key controller on the container, which gets keys only with
  the focus inside it, and a click on a card with nothing selected doesn't move the focus
  there. The tab strip's own drag and the rubber band had the same gap. Fixed: while a
  drag to reorder or a rubber band is on, a capture-phase key controller on the window
  takes Escape, wherever the focus is (`escape_with_the_focus_outside` in
  `gtk-smth/tests/tab_strip.rs`, real keys, the focus on an entry).
- A tab dropped on the desktop flies back on Ubuntu: Desktop Icons NG
  (`ding@rastersoft.com`) draws the desktop as a GTK window, which takes
  `application/x-rootwindow-drop` and does nothing, and Wayland doesn't say which client
  took the drop. `GtkNotebook`'s detach does the same. A known limit (documented);
  without such an extension the desktop is "nothing" and the drop opens a window.

## Done: animation features

- [x] Animate removal: a picture of the removed child fades and shrinks away, the
      others close the gap, adding it back mid-fade turns it around (also through relm4)
- [x] **Move expensive children as a picture.** A mode where a child with costly layout
      (long markdown, rich text, many labels) is laid out once at its final size and only
      moved, scaled, clipped or faded while it animates, never re-laid out per frame
      (`SizeMode::Scale` with `ScaleFit`, `move-as-picture`; see
      [the findings](#findings-from-moving-children))
- [x] **Animate a widget that moves to another container:** it starts from its old
      on-screen place instead of jumping (the receiving side measures where it was)
      (`Departure`, `move_child_to`, `TransitionLayer`; see
      [the findings](#findings-from-moving-children))
- *(Open, in [TODO.md](TODO.md#open-work).)* **Shared element transitions**, like Android: an element (a card, an image, a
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
    [shared-elements-research.md](shared-elements-research.md); the design in
    [shared-element-design.md](shared-element-design.md)
  - [x] Take the best ideas from both and design it for GTK4 / libadwaita: matching
        elements by key across widget trees, drawing the element above both views while it
        moves, interruption and retargeting with springs like the rest of the prototype,
        and how it fits `AnimatedContainer`, `AdwNavigationView` and relm4. Draft for
        review (2026-12-04): [shared-element-design.md](shared-element-design.md), with
        spikes (following the navigation view's push, pop and swipe from its page offset;
        where a flight can be drawn near an `adw::Dialog`), 14 open questions and a
        phased plan
  - [x] The owner answers the design's open questions: all 14 recommendations accepted
        as written (2026-12-05), recorded as
        [Decisions](shared-element-design.md#decisions). Phases 0–2 go into 0.2
  - Plan (before the research): `AnimatedContainer` is not the container for this. It
    animates children inside one container, while a shared element moves between
    containers, often on different screens, and either end may be a stock widget. The
    transition needs its own component: a layer drawn above both views, elements paired
    by key, bounds in window coordinates, and hooks into page navigation (including
    holding the transition until the new page is ready, like `postponeEnterTransition`)
  - What moving children between containers already built for this (see
    [the findings](#findings-from-moving-children)): `Departure` (window-space bounds,
    speed and transform captured before the source changes, resolved by the receiver in
    its first mapped layout pass, with a staleness limit and a fade-in fallback),
    `TransitionLayer` (the overlay outside the clips: the owner records the element's
    drawing in its own snapshot and hands the node over, so the element stays live in its
    tree), the per-turn registry that matches by widget or model item (the "key"), the
    `Scale` size mode with Compose's fits (sharedBounds' `ScaleToBounds`) and the
    texture taken from this frame's drawing (`move-as-picture`)
  - [x] First move the pieces both need out of `AnimatedContainer` into shared modules
        (phase 0 of the design, 2026-12-05): `flight.rs` (a box on four channels and a
        layout's transform and opacity on eleven, retargeted without losing place or
        speed, started from where a `Departure` left), `fit.rs` (`ScaleFit` and its
        math) and `picture.rs` (a texture of a widget from this frame's drawing, only
        the visible part). No behaviour change: the suite passes as before, and the
        `expensive` (Clip, Scale, Scale as picture) and `tiles-prototype` benchmarks,
        three interleaved rounds of the build before and after with GL and Cairo, are
        within ±3 % of each other in both directions (the machine's spread), with the
        same document layouts per frame
  - [x] Explicit transitions in one window (phase 1 of the design, 2026-12-05):
        `SharedElement`, the registry in `TransitionLayer`, `begin_transition` /
        `begin_transition_for`, `SharedTransition` (curve, `seek`, `finish`, `skip`),
        `Scale` and `Clip`, live or as a picture, interruption with speed, waiting for
        targets (`postponed`, `postpone-timeout`), reduced motion and off, the
        frame-pacing guard; tests in `gtk-smth/tests/shared.rs`, the `gallery` demo with
        a tour. Findings:
    - What the design assumed about GTK holds: the layer measures in its own snapshot
      (after layout, in the same frame), and an element told there to stop drawing in
      place draws nothing in that same frame (`queue_draw` from inside an ancestor's
      snapshot, before the child is snapshotted, is honoured). The tests check it on
      pixels: the first frame has the element in the source's box and nothing at the
      target; the tour checks on every painted frame that the photo is drawn exactly
      once.
    - The content drawn on the way is the **larger** end's, not always the incoming
      one: nothing is ever scaled up, and it stays the same content through a turn
      (open, back mid-flight) instead of swapping at the turn.
    - One model covers interruption, late targets and a progress set before take-off:
      the box is `lerp(source, target, progress)` plus a carry that springs to zero from
      (where it was drawn − where the new path starts) with the old speed.
    - The progress spring stops a thousandth from its end, like libadwaita's (half a
      pixel on a 500 px flight); at a ten-thousandth every transition drew five more
      frames nobody can see.
    - Cost (GL, `gallery` `SMTH_BENCH`, three interleaved rounds, CPU per frame, the
      machine shared with a VM): the same page switch without shared elements
      1.6–1.8 ms; the photo alone, live, 1.5–1.6 ms (scaled or clipped): free. Text is
      what costs: each scaled label adds 0.35–0.9 ms per frame (GTK's GL renderer
      rasterizes glyphs again at every size), so all five live are 3.2–3.6 ms, over the
      design's 1 ms budget for five; as pictures 2.4–2.6 ms. Zero layouts of the
      content per frame in every mode. The numbers that count against the budget come
      with phase 2, where the navigation view's own transition is the baseline (here the
      stack's 200 ms crossfade ends before the flight does, so the frames differ).
    - Still open from this item: a source inside an `AnimatedContainer` that is itself
      mid-animation gives its drawn place but not its speed.
  - [x] Following `AdwNavigationView` (phase 2 of the design, 2026-12-05):
        `TransitionLayer:navigation-view`, `SharedElement:ride-page`,
        `SharedTransition::follows_navigation`; the gallery on a navigation view with
        its tour, `demos/scripts/drive-gallery.py` for a real swipe, tests in
        `demos/tests/shared_nav.rs`. Findings:
    - No libadwaita in the library: the view and its pages are found by type name, the
      one property read is `visible-page`. No signals are needed either: while two
      pages of the view are mapped it is in a transition, the upper page is the later
      child, and `1 − |its offset| / width`, read in the layer's snapshot, is this
      frame's progress. That covers push, pop, swipe and a collapsed
      `AdwNavigationSplitView` (its inner navigation view is found under it) with one
      rule. Both pages are mapped from the first frame, so nothing has to be captured
      before the push.
    - libadwaita's first drawn frame of a push is already about 10 % in. The element
      starts there too (in step with the page), not at its source with a catch-up.
    - A pop in the middle of a push: libadwaita finishes the push at once and pops
      from the end, so its page jumps (48 % → 91 % in one frame in the test). The
      element doesn't: it goes on from where it was drawn with its speed and meets the
      page's progress again. A swipe that is let go changes the visible page the same
      way but without a jump, and is told apart by where the element was heading.
    - With reduced motion libadwaita crossfades its pages with no slide, and the
      elements, drawn in place, fade with them: nothing to do, so nothing flies (the
      design had a crossfade of our own). A swipe still slides, and is followed. The
      self-check (two pages, nothing slides for 120 ms at full motion) puts the
      elements on their own curve; it is tested with the follower made blind.
    - A real swipe in the headless shell (touchpad scroll with a finger source through
      the remote desktop): let go early, the photo and the page run back and the
      transition ends with `committed` false; all the way, it lands in the tile; in
      every frame the photo's progress is the page's and the photo is drawn exactly
      once. Ten runs (idle, under load on every core, right to left, reduced motion,
      Cairo), all passed.
    - Cost against the design's budget (GL, CPU per frame of the navigation, three
      interleaved rounds; the navigation without shared elements 2.5 ms): one photo
      live 2.6–2.7 ms (**within** the 0.3 ms), clipped 2.6–2.8 ms; five elements live
      3.5–4.1 ms (**over** the 1 ms by up to 0.6: the three labels); as pictures 3.7 ms
      for one and 3.8–4.2 ms for five (**over**: a picture is a texture download with
      GTK's GPU renderers, about 20 ms at take-off, spread over the 17 frames of a
      navigation). No layout of the content per frame in any mode. Cairo: 18–20 ms
      with or without the elements.
    - Not built: a view with `animate-transitions` off (or animations off) has no
      transition to follow; begin one by hand before the push (tested).
  - [x] The container transform (phase 3 of the design, 2026-12-05):
        `SharedElement:mode` (`bounds`), `:container` (`ContainerTransform`: `FadeMode`,
        `FitMode`, scrim, shadow, colour, `ProgressRanges`), `:radius`,
        `ContainerTransform::material_curve()`; the `mail` demo with its tour,
        `demos/scripts/drive-mail.py` for a real swipe; tests in
        `gtk-smth/src/container_transform.rs` (by value), `gtk-smth/tests/shared.rs`
        (the render nodes the layer draws) and `demos/tests/shared_nav.rs`. Findings:
    - Everything is a function of how far **open** the box is (0: the smaller end's
      box, 1: the larger end's), not of the transition's progress: closing is opening
      backwards without a second set of rules (Material has thresholds of its own for
      the return), a swipe scrubs it, and the fade doesn't start again at a turn.
    - A turn in the middle: the look goes on from the openness it had with its speed
      (one more carried value next to the box's four), then joins the new progress.
    - A navigation page has no background of its own (the view draws under it) and the
      view clips the lower page at the upper page's edge. So a transform that is the
      whole page, on a page that slides, showed a blank page moving behind the box.
      Built: while such a transform runs the layer draws the lower page itself, whole,
      under the scrim, and the view's shade and edge shadow (found by their CSS names,
      `dimming`, `shadow`; pinned by `libadwaita_behaves_as_assumed`) are not drawn.
      The view sets the shade's opacity again in every frame, so it is taken out in
      every frame.
    - GTK leaves a rounded clip out when its radius is 0 and it covers everything: at
      the open end there is no clip node to find in a test.
    - Corners: one `radius` per element (what its CSS draws at rest), going from the
      one to the other over the `shape_mask` range. The shadow is fixed (two outset
      shadows) and fades in and out near both ends.
    - Text: two whole screens of it scaled live cost 2.7–3.5 ms a frame. So in a
      container transform `auto` takes each end's picture when the flight first draws
      it (an end that isn't seen yet a frame ahead), and a container on screen is what
      the renderer makes its first picture of, at rest: the first opening is from
      pictures too.
    - An app's own transition over a `GtkStack` has no old screen to show under the
      scrim (the stack unmaps it): show the new screen above the old one (an overlay),
      as `mail` does with `SMTH_MAIL_EXPLICIT=1`.
    - Reduced motion: on a navigation view nothing flies (the pages crossfade); an
      app's own transition crossfades the two ends in place, no box.
    - Tours: all of `mail`'s (navigation view and the app's own transitions, right to
      left, reduced motion, Cairo, `picture` `always` and `never`, every fade mode
      between them) and four real swipes (plain, right to left, reduced motion,
      Cairo) pass idle and with a busy loop on every core; Cairo under that load 24
      of 24.
    - Cost against the budget (`mail`, GPU renderer, four interleaved rounds, CPU per
      frame; the navigation without shared elements 2.3–2.4 ms): the transform
      0.0–0.3 ms more (**within** the 0.3 for one element; before the pictures were
      taken at first sight: 0.6–1.6), with both contents drawn all the way (`in`)
      0.2–0.5 (**over** by up to 0.2), `always` 0.1–0.3, `never` 2.7–3.5 (**over**).
      The app's own transition: 2.2–2.3 ms a frame (nothing to compare with: without
      the element that switch has no frames). Cairo (three rounds): 9.5–10.1 ms
      against 7.2–7.9 without, **2 ms over**: the blurred shadow, drawn at a new size
      in every frame; without scrim and shadow 7.0–7.5. Still above 60 a second on
      the reference laptop; on a slow machine turn `elevation` off.
    - Not built: Material's arc motion, different thresholds for the way back, a
      start and end elevation (the shadow is on or off).
  - [x] The "double interruption" (open, back, open again before the first has
        settled), and what is under the scrim after a turn in the middle (2026-12-05,
        with phase 4): both hold. The flight goes on from where it is drawn at both
        turns and ends on the page; the layer draws the lower page whole before the
        turn, after it and after a second one, and the view's shade isn't drawn
        (`interrupted_once_and_twice`, `under_the_scrim_after_a_turn` in
        `demos/tests/shared_nav_lists.rs`, the second on the pixels). Nothing to fix
  - [x] Lists (phase 4 of the design, 2026-12-05): an element in a row of a stock
        `GtkListView` / `GtkGridView` (with or without `ListAnimator`) or in an
        `AnimatedContainer` opens into a page and flies back to where its row is now.
        Findings (the full account is in the design's "as built"):
    - Keys are set by the app's factory (`key-item` in `bind`, `clear_shared_key` in
      `unbind`); the animator isn't involved. Pairing is by key in every frame.
    - A row that has no widget: by default the element leaves over the edge of the
      list its row is beyond (found in the list's model, placed by the rows that are
      built), cut off by the list; nothing is scrolled. `Resolve::Reveal` from the
      new `resolve` signal scrolls to the row instead (one long frame: the list view
      builds two hundred rows). The other answers: `ScrollTo`, `Wait`, `Widget`,
      `Bounds`, `Lost`.
    - An item that is gone: following a navigation view nothing flies (the page
      leaves with it); an app's own transition fades it out (`SharedFallback`).
    - A row widget that gets another item leaves its flight at once; the flight
      looks for the key's new element, else asks, else fades on the way.
    - A stock list view keeps a widget with its item through one model change, so
      widgets change items by scrolling, not by sorting; one `splice` of the whole
      model with the same items leaves it without rows shown until it is scrolled.
    - The focus after the return is libadwaita's, the same with and without the
      layer (compared in a test).
    - A navigation's transition was reported finished in its second frame when
      nothing flew yet; with `Reveal` that was before the element joined. It lasts
      as long as the navigation now.
    - Cost: within the budget for a row's element in most rounds, over it for a row
      as a container (as `mail` is on the same day) and for `Reveal`; with Cairo and
      every core busy the container transform drops to 30–41 frames a second
      (**a miss**), an element doesn't.
  - [x] `GtkColumnView` rows that aren't built aren't found (only list and grid views)
        (2026-12-05: cells of a column view, the `columns` demo; a whole row can't be an
        element, a `GtkColumnViewRow` has no child. See the design's as built)
  - [x] A whole-page container transform with Cairo on a machine with no core to
        spare: 30–41 frames a second in `long-list` against 53–55 without, and the
        first opening shows three or four frames (2026-12-05: drawn the cheaper way
        with software rendering, `software.rs`; see the design's as built). Findings:
    - GSK's Cairo shadow blurs again in every frame (its corner cache is keyed by
      the float radius); a scaled picture below 0.75 is a 4–15 ms convolution; a
      texture is copied before every draw. Now: the same shadow bytes from a small
      reference box, smaller copies of a picture, content at its size drawn live.
    - Idle +1.2–2.4 ms → +0.2–0.6; with every core busy 33–39 → 42–48 frames a
      second (still under the 47–58 without: **a miss**, smaller).
    - The tour's check for five frames now takes the navigation's own frame count
      when that is lower (the first frame, which maps the page, is 100–180 ms
      under that load); the tour passes eight runs of eight.
    - A flight that took up a new target between frames stood still for a frame and
      overshot (a box's height below zero): fixed.
  - *(Open, in [TODO.md](TODO.md).)* With Cairo and every core busy the row as a container is still below the
        frame rate without it (42–48 against 47–58): the scaled page picture (the
        renderer's copy of it in every frame), the scrim and the opacity group
  - [x] Canvases (phase 5 of the design, 2026-12-05): `register_bounds` gives a
        `SharedBounds` for a box a widget draws itself (and a render node of it),
        `element-hidden` tells the widget to leave it out while it flies; a source and
        a target, followed every frame as it moves. `springs`: a box opens into its
        page (`SMTH_SPRINGS_TOUR`, 27 checks; `drive-springs.py` swipes it back).
        Tests: `shared_canvas.rs` (6), `demos/tests/shared_canvas_nav.rs` (6). See the
        design's as built for the deviations and the numbers
  - *(Open, in [TODO.md](TODO.md).)* The gallery's frames reach the screen late with shared elements in the headless
        shell: 40 frames a second on screen against 59 without, with one element or
        five (the CPU per frame is within the budget, GTK draws every refresh; the
        build before 2026-12-05's round shows the same). `mail` and `long-list` are at
        58–60. Check on real hardware first, then the rendering of the scaled photo
  - [x] Canvas boxes are accessible objects of their own (2026-12-06):
        `SharedBounds::accessible` (role, label, bounds; `set_accessible_role`), and
        the box a page closes into has the focus for a screen reader on the way back
        (`set_current`, by itself for a flight). Tests: `shared_canvas.rs`
        `accessible_boxes`; over AT-SPI `demos/scripts/check-springs-a11y.py`. The focus
        is announced only with GTK 4.18 or later (looked up at run time)
  - *(Open, in [TODO.md](TODO.md).)* `long-list` with the whole row as the container is over the GPU budget:
        +0.45–0.59 ms against 0.3 (2026-12-06, after comparing a kept picture's nodes
        instead of its values in every frame: was +0.53–0.69). About 0.3 ms of it is
        the renderer drawing the whole list page under the scrim for the whole
        transition (a slide hides more of it every frame); the layer's own work is
        0.26–0.32. A backdrop picture costs more than it saves (2.8–10 ms to take, on
        every navigation). Not done: leaving the backdrop out. See the design's "after
        phase 5" for the profile. Next idea, if any: ask GTK to render the backdrop
        once into an offscreen it keeps (a `GskRenderNode` cache upstream), measured
        against today's
  - *(Open, in [TODO.md](TODO.md).)* With Cairo, a whole-page container transform (a canvas box's, as `mail`'s) is
        over the budget idle (+0.7–1.6 ms) and a miss with every core busy (33–40
        frames a second against 45–52). 2026-12-05: `TransitionLayer:software-effects`
        (`SharedEffects::Light`) keeps the shadow from frame to frame (the layer's
        snapshot 0.7 → 0.15 ms), and the scrim isn't drawn under an opaque box; still
        over and still a miss. Findings:
    - Most of what is left isn't drawing the scrim and the shadow (0.7–1.1 ms of a
      whole frame) but that they change pixels all over the window in every frame, so
      the renderer draws the whole window again each frame instead of what moved
      (`mail`: 7.4–8.7 ms without them, 8.6–11.0 with; 10.8–11.2 and 11.8–12.0 with
      every frame drawn whole).
    - *(Open, in [TODO.md](TODO.md).)* Next step if wanted: draw what is under the scrim (the page it opens from,
          which doesn't change during the flight) from a picture taken at the start,
          kept while its render node is the same, with software rendering; the view
          still draws its own part of it, so this needs the layer to draw the view's
          area itself during such a transform
  - [x] `mail` with the GPU renderer over the 0.3 ms budget after phase 4 (+0.43–0.65)
        (2026-12-05). Findings:
    - Phase 4 added nothing measurable: the phase 3 build and today's, each timed
      inside the layer (three rounds), spend the same in the layer's frame (0.08 ms),
      its drawing (0.06–0.08) and in all (2.85–2.90 against 2.77–2.87 ms a frame).
    - What the transform costs over the same navigation without it: the update phase
      +0.08–0.13 ms (the layer's tick is 0.008 of it; the rest is GTK's and
      libadwaita's and could not be told apart without a profiler: `perf` is closed to
      users here, sysprof and bpftrace need root), the layer's frame +0.045 and drawing
      +0.06, the rendering of two pictures, the scrim and the shadow, and **pictures
      taken in every opening**: the row (1–2.5 ms) and the page (2.2–2.6 ms), about
      0.11 ms a frame. Without scrim and shadow it costs no less.
    - The pictures were taken again because a picture was kept only while its
      content's recording was the same render node, and the row (styled again when the
      focus comes back) and the page (unrealized when it is popped) draw anew to new
      nodes with the same values. Render nodes are now compared by value (the kinds
      widgets are made of; any other kind only as the same node), and a picture
      outlives its element being unrealized, for the renderer that made it: 9 pictures
      in a run → 3.
    - After (four interleaved rounds against the phase 4 build): +0.23–0.42 ms, the
      phase 4 build +0.23–0.63 in the same rounds. **At the budget, over it in two
      rounds of four by up to 0.12**; what is left is not the layer's own code (0.1 ms)
      but GTK's work for the frames of the transform. Not done: anything that draws
      less than the design asks (scrim, shadow, both contents).
  - [x] Text in flight costs 0.2–0.5 ms a frame per label, and a picture costs a
        rendering: keep a taken picture for the way back while the content hasn't
        changed, and don't take it where it makes a frame late (2026-12-05:
        `SharedElement:picture`, `auto` / `always` / `never`). Findings:
    - What a picture costs was measured again: 1–2.5 ms each with GTK's GPU renderers
      (a dmabuf texture, no download; the "20 ms" was five of them and a busy frame),
      but 50–230 ms for the first one a renderer ever makes (Vulkan and GL: it builds
      what it needs to render off screen). So the first is taken while nothing moves.
    - "The content hasn't changed" is "the same render node": GTK keeps a widget's
      node until something in it is drawn again, which covers content, size, state,
      scale and theme. A recording of a widget isn't always that node itself (a
      snapshot takes a container node apart, and wraps an offset widget in a new
      transform node), so recordings are compared one level down.
    - A page shown again is drawn again (GTK redraws on map), so a picture lasts
      from take-off to the way back, not until the next time the page opens.
    - The default (`auto`): live, and content with text from a picture when one is
      there. It is taken after the element has landed (one per frame, 30 ms apart)
      or on the way, 1.5 ms per frame at most and only of content that stayed the
      same for a frame; an end whose page is gone already is rendered from its
      recording. A change in flight shows live in the next frame.
    - Cost against the budget (GPU renderer, four interleaved rounds, the navigation
      without elements 2.5–3.0 ms): one photo 0–0.2 ms more (**within** 0.3); five
      elements `auto` 0.4–0.6 ms more (**within** 1), `never` 0.7–1.3 (one round
      over), `always` 0.2–0.4 (**within**; was 1.3–1.7); one photo `always` −0.1–0.4.
      Cairo: 17.4–19.1 ms a frame with elements, 19.7 without.
  - Requirements found in real apps:
    - *(Open, in [TODO.md](TODO.md).)* The target can be a row in a virtualized list that isn't built or mapped yet,
          or gets recycled mid-flight; fall back (rise and fade) when the target is lost
    - [x] The source can be a rectangle plus a picture from a custom-drawn widget (a
          cairo canvas), not only a widget (phase 5, below)
    - [x] Into and out of dialogs (`adw::Dialog`, `adw::AlertDialog`, floating and as
          a bottom sheet), drawn above the dialog by the window's hook (phase 6,
          2026-12-06: `SmthWindow`, `SmthApplicationWindow`,
          `TransitionLayer::snapshot_window`; followed like the navigation view, Escape,
          the close button and a swipe down included). Other windows: nothing flies
          (Wayland gives no positions). See the design's as built
    - [x] A bottom sheet swiped down with a real finger on a touchscreen (the check
          drags it with the mouse, the drag handle shown: the same swipe for
          libadwaita), and a dialog opened with a long press on a tile; checked
          by the owner on the ThinkPad on 2026-12-06 (`gallery-sheet`): half way
          springs back, all the way flies the photo into its tile, long press opens
          the details: all fine. `springs` the same day: a box opened and swiped back
          half way and all the way, after a pinch too: all fine
    - *(Open, in [TODO.md](TODO.md).)* With Cairo, libadwaita's floating dialog alone costs ~43 ms a frame at
          900 × 700 (22 frames a second on screen; 6 with every core busy). The flight
          adds nothing there. Where the frame goes, measured on 2026-12-10: GSK's Cairo
          drawing of the sheet's blurred shadows under libadwaita's scale, and the page
          under the dimming ([below](#findings-from-a-floating-libadwaita-dialogs-frames-with-cairo))
    - [x] Container transform: an element (thumbnail, button, row) grows into a card
          or detail page and shrinks back (below), into a dialog too (phase 6)
  - [x] Build it into the demo (a tile opening into a detail view and back): `gallery`
  - [x] From `.ui` files and relm4 (phase 7, 2026-12-06): every property from XML (the
        container transform's progress ranges too; `rgba(0,0,0,0)` for no colour),
        list item templates binding `key-item`, `bind_list_item` for factories in code
        and relm4's typed views, the windows as composite template parents, relm4's
        `view!` nesting children in the elements, the layer and the windows. Demo:
        `declarative` (`SMTH_BUILD=ui|relm4|rust`). See the design's as built
    - [x] Blueprint: the XML is what Blueprint writes for extern types
          (`$SmthSharedElement`), but no Blueprint file was compiled here. Not
          checked on purpose (2026-12-06): the owner's apps build their UI in Rust;
          check a `.blp` once if an app ever uses Blueprint
  - [x] Benchmark and docs (phase 8, 2026-12-06): `demos/scripts/bench-all.py` runs
        every shared-element benchmark (GPU and Cairo, interleaved rounds, `--busy`) in
        the headless shell and prints one table with the verdicts and the renderer in
        use; the user guide [docs/shared-elements.md](docs/shared-elements.md); a quick
        start in the crate docs; CHANGELOG's Unreleased in one piece. The development
        machine's headless session renders on its GPU (Intel HD 630, Vulkan), not in
        software; it reads 3–4× higher because of the machine. See the design's as built

## Done: performance

- [x] **Low end: where the frame goes.** Measured 2026-12-04 (see "Findings from the
      software rendering split"): rendering is ~80% of the CPU per frame, and blurred
      shadows are ~75% of that. Moving children are now drawn from cached images with
      the Cairo renderer: 15.3 → 13.8 ms CPU per frame in Exact mode, 8.8 → 7.5 in Clip
- [x] Count presented frames, not drawn frames (the display is 60 Hz): the benches print
      the frames presented, the rate on screen and the refreshes without a new frame

## Findings from the software rendering split

Low-end setup as in [shaping-cache.md](shaping-cache.md) (`tiles-prototype`
`SMTH_SEED=7 SMTH_BENCH=6`, Cairo renderer, 50% of one core, patched Pango, headless GNOME
Shell at 60 Hz). The bench now splits the GTK thread's CPU time by frame clock phase
(update, layout, paint) and the paint phase into building the render nodes (a meter
around the window content) and rendering them; CPU time comes from
`CLOCK_THREAD_CPUTIME_ID` now (the `/proc` reading before only advanced at scheduler
ticks). `SMTH_RENDER_PROFILE=1` keeps a few frames' render nodes and draws them again with
Cairo, leaving out one node type at a time; `GSK_DEBUG=diff` shows the damage.

Five interleaved rounds each, median (range), CPU ms per frame:

| Exact mode | before (cache off) | after (cache on) |
|---|---|---|
| Whole frame | 15.3 (14.8-16.3) | **13.8** (13.1-14.3) |
| Layout (measure + allocate) | 0.81 | 0.79 |
| Snapshot (render nodes) | 2.10 | 2.49 |
| Rendering (GSK, Cairo) | 12.3 (12.0-13.2) | **10.4** (9.8-10.9) |
| Update (tick callbacks) | 0.03 | 0.03 |
| On screen | 32.1 fps, 164 refreshes without a new frame | 35.2 fps, 143 |

| Clip mode | before | after |
|---|---|---|
| Whole frame | 8.8 (8.5-9.3) | **7.5** (7.0-7.8) |
| Snapshot | 0.37 | 1.97 |
| Rendering | 8.0 (7.8-8.5) | **4.9** (4.7-5.2) |
| On screen | 51.9 fps, 48 refreshes without a new frame | 55.1 fps, 29 |

- **Rendering is the frame, layout isn't.** In Exact mode 12.3 of 15.3 ms is GSK's
  rendering; snapshot (with Pango's text work) is 2.1 and layout 0.8.
- **Within rendering, Cairo drawing.** Drawing the visible content whole with Cairo costs
  10.6-11.5 ms (two profile runs, 7 frames each); the renderer's 12.3 ms is that drawing,
  clipped to the damage, plus diffing, clearing and committing the buffer (~1-2 ms). By
  node type (cost when left out, ms per frame, one run): outset shadows 8.8 (102 per
  frame: three per Adwaita `.card`), colors 2.6, text 2.1, every other type under 2.
- **Damage.** `GSK_DEBUG=diff`: one rectangle, on average 575k of the 638k pixels of
  visible content. GSK's container diff gives up once the damage has 30 rectangles and
  takes the container's bounds. `GSK_DEBUG=full-redraw` costs 15.0 against 12.0 ms of
  rendering, so damage saves ~3 ms; with most tiles moving there is little more to win.
- **The fix: moving children from cached images** (`AnimatedContainer`, Cairo renderer
  only). A child that only moves (its size has stopped animating, a plain translation) and
  drew the same render node twice is rendered once into an image at the device scale and
  drawn from it, on whole device pixels, while its node stays the same; GTK makes a new
  node whenever the widget draws again, so content changes show at once. Only children in
  view get an image (out of view they cost nothing to draw), and none bigger than the
  visible area. GTK has no such cache for Cairo: it keeps each widget's render node, and
  only the corner masks of blurred shadows.
- **Texture nodes didn't pay.** The first version used `render_texture` and a texture
  node; GSK's Cairo renderer copies a texture into a new surface on every draw (a 200 KB
  allocation and copy per tile per frame), which ate the gain (Clip mode got slower). A
  Cairo node holding the image surface is painted as it is.
- **What it can't help.** In Exact mode most moving children also resize, and each new
  size is new content: those still draw their shadows every frame (~6 ms with the cache
  on); see the open item in [TODO.md](TODO.md#fix-upstream).
- With GL (`GSK_RENDERER=gl`) the cache stays off (no images in a GL run).

## Done: housekeeping

- [x] `tiles-relm4` printed "Trying to measure … for width of 1" warnings at startup (the
      container briefly allocated below its minimum asked children for heights at tiny
      widths); children are never measured below their minimum width now
- [x] Recording: odd window sizes (the headless shell gave 985×768) broke x264; frames are
      cropped to even sizes. PNG captures wait for the next painted frame (a pending
      allocation drew nothing)

- [x] `raster_cache::same_as_live` failed once in a full run and passed alone
      (2026-12-05). The cause was the test, not the cache: it allowed 3 % of the pixels
      to differ between the cached picture and the live one, and how many differ
      depends on where the frame it samples catches the cards. A cached card is drawn
      at whole pixels and a live one where it is; when the cards are near half a pixel
      off, every stripe edge in them differs (5.0–5.4 % of the pixels). Alone it failed
      19 times out of 40, idle or under load; the full run had just been lucky. The
      test now asks what it means: every pixel of the cached picture is within the
      range of the live picture's 3×3 pixels around it (what a shift of less than a
      pixel can do, wherever the cards are), the other way round but for a seam one
      pixel wide (live Cairo drawing leaves one between two cards that pass less than
      a pixel apart), and a picture shifted by 3 px is told apart. 150 runs idle and
      100 with a busy loop on every core: no failure; the whole suite five times over:
      no failure

## Done: earlier items

- [x] Prototype tile demo, stock libadwaita vs `AnimatedContainer`, drag to reorder
      (400 ms, bounce 0.05), text reflow, Grid/List/Masonry/Featured, relm4 version
- [x] Exact size mode as default: no settle jump
- [x] No clip on moving tiles unless needed: card and drag shadows no longer pop in
- [x] Pango shaping cache, local patch (see above)

- [x] The gallery's frames reach the screen late with shared elements in flight: 37-39
      frames a second instead of 60 (ThinkPad, 2026-12-06). A measuring error in
      `demos/src/stats.rs`, not late frames (2026-12-07): the frame clock's counter
      doesn't advance while it idles, so a pause between two benchmark switches with
      only two counters in between counted as about 22 missed refreshes; the gallery's
      stats count one more frame per switch than the other demos, which put it there.
      The stats now compare only frames of the same run of active frames. On the
      ThinkPad: 60.0 frames a second on screen with one or five elements, GPU and Cairo,
      0 refreshes without a new frame (37.5-37.8 with the old stats, same session);
      `bench-all.py` 59.9-60.0 for every gallery and `declarative` photo case

- [x] Final ThinkPad run of `bench-all.py` (a54cbe4, 2026-12-06; in the guide's
      Performance section): with every core busy `springs` on GPU measured +0.58–0.73 ms,
      about twice c318d98's +0.24–0.44. Checked the same day: no regression. c318d98 and
      a54cbe4 side by side in one session, every core busy, interleaved: +0.39–0.57 and
      +0.44–0.47 medians, the same; the earlier figure came from a different harness.
      Under load `springs` is steadily about +0.4–0.6 ms (over the budget; part of the
      deferred backdrop fix), single rounds swinging from −0.2 to +1.2
- [x] `bench-all.py` fixes found on the ThinkPad (2026-12-06): "n/a" on screen when a
      run presents no two frames in a row (`presented_fps` returns `None`), "few frames"
      when a run draws fewer than 30 frames that move; the verdict is within, over or
      noisy (mixed, and the rounds spread by more than the budget), else the median
      decides; the load average at the start and the end, a warning when the start isn't
      idle, `--wait-idle`; the estimate from 2.2 s a run plus the measured time left.
      Unit tests in `stats.rs` and `demos/scripts/test_bench_all.py`

## Done: release

- [x] Run `demos/scripts/bench-all.py` (and `--busy`) on the ThinkPad for the final
      real-hardware table; put it in the design's as built and the guide. The 2026-12-07
      table is in [demos/benchmarks.md](demos/benchmarks.md#shared-element-results), the
      guide has its summary
- [x] The release decision (the owner's): 0.2.0 with everything since 0.1.0, see the
      design's phase 8 for what was checked. Released as 0.2.0 (2026-12-06), then 0.3.0
      (2026-12-07), 0.4.0 (2026-12-08), 0.5.0 and 0.5.1
      (2026-12-09), 0.5.2, 0.5.3, 0.5.4, 0.5.5 and 0.5.6 (2026-12-10), 0.5.7 (2026-12-11), 0.5.8 and 0.5.9 (2026-12-14), 0.5.10 (2026-12-16), 0.5.11 (2026-12-17), 0.5.12 (2026-12-18), 0.5.13 (2026-12-19); see [CHANGELOG.md](CHANGELOG.md)

## Done: closed from the to-do list on 2026-12-07

- Hand a container's flight over to the shared-element code: done in phase 0 of the
  shared-element design (the flight channels, arrival, fit math and pictures moved into
  shared modules; `TransitionLayer` draws both).
- Per-child size mode: done (`AnimatedContainerItem`'s `size-mode`, `scale-fit` and
  `move-as-picture`, each with a `*-set` flag).
- A shared-element target in a virtualized list that isn't built, or recycled mid-flight,
  with a fallback when it is lost: done (`Resolve`, `SharedFallback`, the list phases).
- Re-measuring the target every frame without re-wrapping the flying text: done (the
  target box is measured every frame; text flies laid out once and scaled).

## Done: closed from the to-do list on 2026-12-08

- A flight into a `GtkListView` / `GtkGridView` run by `ListAnimator`, and out of one:
  done. The departure comes from the animator (`ListAnimator::departure`, and one left
  for every item the list loses whose row is drawn); into a list the item's own row is
  drawn in flight by the animator, or flown to over the list's edge when it isn't laid
  out; `arrive_with` and `accept-arrivals` as on the container
  ([findings](#findings-from-flights-into-and-out-of-a-list-view)).

- The gallery's frames reaching the screen late with shared elements in the headless
  shell (40 frames a second against 59 without): the same measuring error in the stats
  as on the ThinkPad, fixed on 2026-12-07. `bench-all.py --cases gallery` at v0.4.0 on
  the i7-7700HQ (headless shell on the HD 630, three rounds) shows 59.8 frames a second
  on screen with and without shared elements, one or five, on the GPU renderer; with
  Cairo 51.3 → 51.1 (one element) and 50.5 (five), the same as without.
- Tab strip, joined tabs: a reorder that split a unit was repaired after the layout pass,
  so one frame could show it apart. Now the layout settles the order before anything is
  laid out (`AnimatedLayoutManagerImpl::settle_order`): the container asks for it in a
  tick before the frame's layout pass and gets there through `reorder`, so a bound model
  is put right before the frame is drawn and the tabs glide to their places in one
  movement. A change made during a layout pass (or an app that moves its tabs later) is
  shown repaired at once and the model asked in the next tick; the model's own order is
  put back before its next change, so its positions stay its own. A refused move (a sort
  decides the order) takes the tabs out of the unit instead. Checked on every painted
  frame in `gtk-smth/tests/tab_strip.rs` (`joined_tabs_never_shown_apart`, with and
  without a model).

- Animate hiding a child: done (`AnimatedContainer:animate-hiding`, on by default). GTK
  unmaps a hidden child at once (`gtk_widget_hide` runs the class handler, which unmaps,
  before anyone hears of it, and `gtk_widget_unmap` drops its drawing), so the picture
  has to come from before. The container keeps each child's last drawing: the item counts
  how often GTK draws it anew (its `snapshot`), and only then does the container ask for
  it again (`gtk_widget_snapshot_child` into a snapshot of its own, which then only wraps
  the drawing GTK just made). The layout pass that first sees a child no longer laid out
  makes the removal's ghost from it, where the slot was drawn and with its motion; a
  child shown again while its ghost fades adopts the ghost (`adopt_ghost`, as an Undo
  does), and one hidden and removed before a layout pass gets its ghost on removal. A
  child hidden while it is dragged to a new place ends the drag, as removal does (it
  went on with a child that wasn't there). The
  filter and `hides_child` keep their own pictures (taken while still shown), and the
  layout pass doesn't add a second one. The cost, `tiles-prototype SMTH_BENCH=8` in the
  headless session, five interleaved rounds with and without (`SMTH_ANIMATE_HIDING=0`):
  snapshot 4.33 against 4.25 ms a frame (median), every card reflowing every frame (so
  every card is drawn anew every frame); nothing at rest.
  Focus: GTK's window moves the focus on with Tab from a widget that hides; it went to
  the container's first child, because the default focus handler doesn't find a hidden
  focus child among the children to go on from. `GtkFlowBox` goes on to the next cell
  after it, so the container does that now (`hidden_focus_like_flowbox`). `GtkFlowBox`
  keeps an empty, focusable cell when only the content hides (the item here hides with
  its child, as before), so the comparison is with its cell hidden.
  At reduced motion a child still fading in when it hides carries that speed for a
  moment, so its picture gets a little more visible before it fades (a removed one does
  the same). `ListAnimator`: not done, on purpose. A stock list view keeps a row whose
  widget the app hides (laid out with no height with GTK 4.22; the item stays in the
  model, the selection and the positions); hiding an item there is a filter, which is
  animated as a removal already. Checked in `gtk-smth/tests/widget.rs`
  (`hiding_fades_out_and_turns_around`, `hiding_at_reduced_motion_and_off`, the filter's
  and the collapsed group's single picture) and on every painted frame by
  `tiles-prototype`'s `SMTH_HIDE_TOUR` (also at reduced motion, right to left, on a
  timed curve and with Cairo).

- A crossfade option for content that changes while a child moves: done
  (`AnimatedContainer:content-fade` and the item's, `ContentFade`,
  `crossfade_content`); the static picture of `move-as-picture` narrowed (new content as
  a picture crossfades in with the option on). Like Compose's `sharedBounds` with its
  enter and exit fades, the old look fades into the new one over the move, and the modes
  are the container transform's fade modes (`In`, `Out`, `Cross`, `Through`, with
  `None`, the default, for today's behaviour), so a change of look reads the same
  wherever it happens. The old look is a texture of the child's last drawing (the one
  `animate-hiding` keeps; kept also when only `content-fade` is on), fitted into the
  moving box with the child's own fit (`scale-fit` and alignment in `scale` and the
  reflowing modes, unscaled in `clip`), so both looks line up; the new look is the child
  as its size mode draws it now (live, or its picture). What starts one: a move that
  changes the child's size (all size modes; `clip` with the option lays a shrinking child
  out at its final size from the start, so it no longer jumps on settling); new content
  while it moves as a picture (seen by asking GTK for the child's drawing each frame,
  which costs nothing while it is unchanged, and comparing the item's draw count: the
  picture fades into a new picture, and if the content changes again during that
  crossfade into the live child for the rest of the move, so a child that animates by
  itself costs one live drawing a frame, not a texture a frame); and
  `crossfade_content`, which an app calls when it knows (a card that switches looks at a
  width in the reflowing modes, where every frame is a new drawing and nothing tells a
  new look from a new width). It works from the child's own `size_allocate`: the
  request is a flag on the item (the container's children are borrowed during its
  layout), picked up right after the item is allocated, so the frame that first draws
  the new look already crossfades. A change in the middle of a crossfade renders the two
  looks as they were mixed into the next old look (every mode starts at the old look
  whole), so nothing jumps; checked on the pixels (a live child that changes colour jumps
  by 40+ per channel; the crossfade's first frame by under a quarter of that). The
  crossfade runs on the curve for fading (the change curve without overshoot) and keeps
  the child unsettled until it ends. At reduced motion moves are place crossfades
  already (the old look goes with the old place), and `crossfade_content` crossfades, as
  fades do everywhere else at reduced motion; animations off: at once.
  Cost, `tiles-prototype SMTH_BENCH=8` (every card resizing, reflowing or changing
  columns all the time, so crossfades start in most frames), headless session on the
  i7-7700HQ, five interleaved rounds: CPU 6.83 against 6.57 ms a frame (median) with
  `SMTH_CONTENT_FADE=cross` against none (layout +0.3 ms, where the old looks' textures
  are rendered; rendering +0.25 ms for the second look); off against the commit before
  (acfbcd0): 6.58 against 6.54 ms, noise. Checked in `gtk-smth/tests/content_fade.rs`
  and on every painted frame by `tiles-prototype`'s `SMTH_FADE_TOUR` (also at reduced
  motion, right to left, on timed curves and with Cairo). Left open: the cost of live
  scaled text once content keeps changing, and the pictures a child leaves when it hides
  or flies mid-crossfade (its new look only).

- Flaky frame checks (2026-12-08): three checks failed once each in full runs and passed
  alone. Reproduced with each test run 30–100 times in the headless session, idle and
  with a busy loop on every core, and with frames made late on purpose.
  - `shared_nav_lists::under_the_scrim_after_a_turn`, "no jump": **a library bug**. At a
    pop in the middle of a push libadwaita finishes the push and pops from the end, so
    its page jumps (0.48 → 0.91 in one frame; a bare `AdwNavigationView` without
    gtk-smth does the same). The element is meant to go on from where it was drawn at
    its speed instead. Its speed was measured on the layer's paced clock, which counts a
    slow frame right after a start as one refresh interval (`AnimationClock`), while the
    page moves on plain frame time: after a late frame the element's step looked twice
    as fast, the page's jump looked like it going on, and it jumped with the page (250 →
    442 px high in one frame). A followed transition's speed is now measured on the
    clock's unpaced time (`AnimationClock::unpaced_now`). New test
    `a_late_frame_before_the_turn` holds the main loop so the frame before the turn
    comes one refresh late: without the fix it fails every time (steps 2× the pace
    before the turn), with it never (30 idle, 80 under load).
  - The same test, "the view's shade is left out" (5–8 in 100 under load, before and
    after the first fix): **a library bug**. In a frame where the re-pushed page was
    still all out at the edge, the upper page's box in the view was empty, `backdrop`
    gave up taking the place of the slide, and the view's shade was put back at the
    opacity it had when it was left out: a flash of the shade over the list for a
    frame. The empty box now still counts.
  - The same test's step check, and the steps in `shared_lists` ("to another row", "over
    the edge", "scrolled away"), `shared_columns`, `shared_nav`'s two turn checks and
    `shared_nav_lists`' interruptions: **the tests**. They compared steps between frames
    as if every frame came one refresh after the one before. After a late frame an
    animation on frame time is as much further on as the time that went by (held 66 ms,
    a flight moved 157 px in a frame at its pace of 33 px a refresh, over the limit of
    105). They now judge each step per refresh interval of the frame's time, which they
    take in the frame (the clock's `after-paint`): `frame_time()` read after the frame,
    late on a busy machine, is an updated time, and the timings' frame time is when the
    frame began, not the smoothed time the animations ran on. A step in a frame that came
    on time counts in full; a jump put in on purpose (150 px at a retarget, the turn
    guard switched off) still fails. Left as it is: a jump that falls exactly into a
    late frame is judged per refresh too (the 150 px one in a 66 ms frame passes), and
    `interrupted_once_and_twice` doesn't see the turn guard switched off (its jump stays
    under its limit), as before.
  - Before the first turn the element is in step with the page, whatever the page does:
    under load libadwaita's page itself can come in a third of the way in one frame at
    the start of a push (0.01 → 0.34, the element's progress the page's in both). That
    part is checked as "in step with the page" now, the no-jump check runs from the turn.
  - `tab_strip::pinned_tabs_stay_while_the_others_scroll`: **the test**. After a scroll
    it waited a fixed 30 ms and then read the layout; with no frame in that time (a busy
    machine) the scroll wasn't laid out yet (with the wait made 0 it fails the same way:
    the visible area still at 0). It now waits for two frames; `Strip::settle` waits for
    two frames as well as its 40 ms. The tests' `frames` helper asks for a draw only
    while it waits: one left pending empties the widget's drawing until the next frame,
    which `alpha_at` reads.
  - Rates, each test alone, before → after: `under_the_scrim_after_a_turn` 5 failures in
    37 runs idle on the old code, and 13 in 100 under load with the library as before
    (already with the new step check) → 0 in 50 idle and 0 in 100 under load; `a_row_given_another_item_mid_flight`, the tab strip test: 0 in 60 and 0
    in 100 before and after (too rare to measure; the causes shown with frames held
    late or left out on purpose). The whole suite: four runs, two of them with every
    core busy, no failure.
  - `shared_nav::libadwaita_behaves_as_assumed` failed once in a full run under load:
    **the test**. It pops once the pushed page is less than 60 % out and needs it more
    than 30 % out then, so that libadwaita's jump in is seen; a late frame took the page
    past both in one step. It pushes again then (up to five times); the checks of the
    jump are the same.
  - `list_animator::timed_curve` failed once in a full run under load: **the test**. It
    took a sample in every turn of its wait, the last one after the animation's end,
    and a late last frame put that one past 0.42 s ("still moving at 0.50"), with the
    row at rest. A sample past 0.42 s now fails only if the row isn't at rest; with a
    frame held 200 ms near the end the old check fails, the new one doesn't.
  - `tab_strip::attention_mark_from_content` failed once in a full run under load
    (2026-12-09, "60 % of the content"): **the test**. It waited for the mark under a
    tab to grow to its full estimated width at a point 46 px from the middle, for a
    220 px tab; the tab is 289 px, its estimate 137 px, so the wait ended at two thirds
    of the way, and two frames after the content was set the mark was still growing
    (48 px against 60). It now waits for the estimate's own width, from the tab's box.
    Under load, alone: at least 7 runs in 40 failed before, none in 40 after.
  - `shared_nav::turned_around_it_ends_at_the_source` failed once in a full run
    (2026-12-10, "the page jumped": 0.23 against 0.25): **the test**. It checked that
    libadwaita's page jumps in at the turn by its step in the frame of the turn, as if
    that frame came one refresh after the pop. The pop starts from all the way in at
    the frame before, so a frame of the turn that comes two refreshes late shows the
    page already 0.3 on its way out again: a step of 0.2–0.24. The check now compares
    the page with where a pop from all the way in has it after the same time, measured
    once in a scene of its own (`pop_course`; within 0.01), and pushes again when the
    two can't be told apart (a pop that late has the page back where it was).
    `a_container_transform_turned_around` and `libadwaita_behaves_as_assumed` had the
    same check and use the same one now. A step per refresh interval alone can't see
    the element follow the page then either (the page's jump and the way back out fall
    into one late frame), so the turn's frame is also checked against where going on at
    its speed from the frame before puts it, on the frames' own times (the library
    gives exactly that). New `a_late_frame_at_the_turn` holds the frame before the turn
    and the frame of the turn two refreshes late, for an element and a container
    transform: the old check fails the late turn every time; with the turn's carry
    switched off every case fails, and with the speed measured on the paced clock the
    late frame before the turn fails. The first frames of a push or pop (less than
    40 % of the way) and the steps in `on_to_another_page_mid_flight` and in
    `shared_nav_lists::a_row_opens_and_closes`' first frame are judged per refresh
    interval of their own times now too. Under load, alone: no failure in 20 runs of
    each turn test and `libadwaita_behaves_as_assumed`.
  - Left: the other tests' fixed waits (`iterate(ms)` in `widget.rs`,
    `list_animator.rs`, `tab_strip.rs` and `relm4_tabs.rs`) weren't all changed;
    `demos/testing.md` now says how new frame checks and waits are written.

## Done: closed from the to-do list on 2026-12-09

- `interrupted_once_and_twice` (`demos/tests/shared_nav_lists.rs`) didn't see the turn
  guard switched off: its limit was a quarter of the view's height a step (121 px),
  and the jump at a turn is 50–80 px. It now compares the steps at each turn (the two
  frames after it) with the three steps just before, per refresh interval at the
  frame's own time (`Scene::steps_at_turn`): no more than 1.2 times as large. With
  the guard on the step after a turn is the step before it (the element goes on at
  its speed: 0.73–1.00 of it in 60 runs, half with every core busy); with it off,
  1.45–2.3 times: it fails 10 in 10 idle and 10 in 10 under load. It also checks the
  element is no faster from the turn on than before it.
- That check found **a library bug** in the guard: with it on the test failed 3–5 in
  15 runs (Bounds mode, first of two turns, 1.3–1.4 times the step before). The guard
  told a turn from a swipe let go by how far the page moved in that frame (more than
  6 px and half a step past where its speed would take it). libadwaita's page goes
  about 1.7 steps on at a turn, and the same value at every run (a pop at 0.75 of a
  push: the page at 0.898 in the next frame): 20–25 px past the element's speed
  against a limit of 19–20, caught by a hair, missed now and then. The other way
  round, after a swipe let go the page stands still for a frame (one step behind the
  speed: 9 px against a limit of 10.5) or speeds up as the spring takes over (1.5
  steps on), and let go at 0.53 the guard took it for a turn: the photo went its own
  way, off the straight path by up to 5 px (the gallery's own check, 1 in 3 runs). No
  limit on the distance separates the two. Which page is visible does: the view shows
  the page a run heads for from its start for a push or pop, and a swipe shows it only
  when let go past its point. The first time it becomes visible in a swipe is a let go
  (the elements stay with the page); any other change of the visible page is a turn,
  and every flying element goes on from where it was drawn with its speed
  (`NavRun::reached`). `interrupted_once_and_twice` now 30 in 30 idle and 30 in 30
  under load; `demos/scripts/drive-gallery.py` lets go a swipe a little past half way
  in a second gallery (the page goes on and pops), all ok in 8 runs and right to left
  (with the old guard it failed 1 in 3 at that point). The other navigation tests,
  the tours with turns (gallery, mail, springs, long-list, columns, the dialog,
  declarative) and every `drive-*.py` script pass.
- The other tests' fixed waits (left on 2026-12-08): every `iterate(ms)` in
  `widget.rs`, `list_animator.rs`, `tab_strip.rs` and `relm4_tabs.rs` now waits for
  frames of the widget's own clock, for the condition (a drag settled: every tab
  still for three frames; the attention mark grown), or for the main loop to have
  nothing ready. The remote-desktop key and button presses in `tab_strip.rs` wait until
  the window has seen the event (a capture-phase counter) instead of a time; only the
  warm-up resends a key not seen in 50 ms (a give-up time, not a wait). `alpha_at`
  waited for nothing and read an empty drawing as transparent, which let a "not drawn"
  check pass on no drawing at all and made "60 % of the content" fail 4 in 5 under
  load; it now waits for a drawing. Fixed times kept, because time is what they test:
  `shared.rs`' 80 ms sleeps (past the layer's 30 ms warm-up pause) and its 300 ms slow
  first frame, `moves.rs`' 1.1 s (a departure expires after a second), the slow
  painters' sleeps, `list_animator.rs`' 10 s watchdog against a hang, the 60 ms late
  frame in `shared_nav_lists.rs` and its self-check in `shared_nav.rs`. The whole
  suite ran in 326.6 s before and 331 s after, idle, with the new
  crossfade test (two runs; 400 and 410 s with every core busy, all passing).
- `content-fade`: a child hidden, removed or sent to another container in the middle of
  a crossfade left a picture of its new look only; the old look's part of the mix went
  at once (a red card crossfading in over blue at 0.59 red went to 0.90 in the first
  frame). Material and Compose go on with a leaving item's content animation (a
  `LazyColumn` item fading out with `animateItem` keeps its composition and its running
  `Crossfade`; Android's disappearing views in a `ViewOverlay` keep drawing live), so the
  crossfade goes on rather than freezing. The picture a hidden or removed child leaves
  carries both looks (the old look's picture and one of the new, each in the box the
  child was drawn in) and the crossfade's progress and speed, and draws the mix as it
  fades and shrinks; shown again mid-fade the child takes the crossfade back. A
  `Departure` carries the old look and the progress (`CarriedLook`), and the receiving
  container, or list view (over the row drawn in flight), goes on with it from where it
  was. `going_mid_crossfade_carries_the_mix` (`content_fade.rs`) reads the red share in
  the card's box every frame, hidden, removed, shown again, moved to another container
  and into a list view: mixed when it goes, no step over 0.12 nor back, and the new look
  at the end; before the change the first frame jumped from 0.59 to 0.90 in all four
  going cases. 5 in 5 idle and 5 in 5 with every core busy.

- **Drag and drop with a live gap over a list view** (`ListAnimator::begin_drop`,
  `drop_motion`, `cancel_drop`, `finish_drop_with`, `begin_drop_many`,
  `finish_drop_many_with`, `drop_position`, `drop_stand_ins`, `set_drop_icon`). A list
  view can't hold a widget that isn't one of its rows, and the app's model must not see
  a placeholder, so the stand-in is an **item put into the animator's pass-through
  model** (`ListAnimatorModel`) only. The list view then lays its row out itself: grid
  columns, sections, the end of the list and scrolling are GTK's own, and the rows
  around glide apart through the animator's ordinary insert animation (and close
  through its removal). The app gives the stand-in (an object its factory binds; relm4's
  typed views take a `glib::BoxedAnyObject`); one already in the model is refused.
  - **Kept empty.** The row's list item is set not focusable, selectable or activatable
    at bind (restored at unbind). Its widget can't be touched there: at bind GTK's row
    widget is still floating, and a Rust reference to it (`child().parent()`) sinks and
    then frees it, so the row was never parented (`GTK_IS_WIDGET` criticals). The widget
    is made transparent, untargetable and `hidden` for screen readers after each layout,
    once the list has parented it. Over AT-SPI (`drive-board.py a11y`) the backlog's
    rows while the gap is open are the 14 real ones, the stand-in isn't there.
  - **Positions.** The model maps everything around the gap: `items-changed` of the
    wrapped model before, after or across it (a change spanning it puts the stand-ins
    back after the added items), the selection (a `Bitset` splice), `set_selection`,
    sections (the gap joins the section before it, the next at position 0, or with a
    section sorter the one it sorts into, or one of its own). The app's selection model
    never hears of the gap.
  - **Where.** The middle of the box the pointer holds (the row's size, or the drag
    icon's with `set_drop_icon`) against the rows' laid-out boxes: before a row means an
    earlier line, or the near half of the row within its line (the main axis for a list
    or a one-column grid, the cross axis within a grid's line; mirrored for right to
    left). A `GtkSortListModel` with a sorter (or a section sorter) under the list: the
    gap opens where the sorter puts the item and stays there; a `GtkFilterListModel`
    whose filter refuses the stand-in: no gap.
  - **Autoscroll.** GTK's list base already scrolls during a drag and drop near its
    edges (`SCROLL_EDGE_SIZE`, 30 px, `gtklistbase.c`); after each layout the gap is
    looked for again from the last pointer position (an idle), so it follows the
    scrolled rows.
  - **The drop.** The departures are made while the stand-in rows are still laid out:
    the lead box is the pointer minus the hotspot, at the row's (or icon's) size; the
    picture is the row drawn with `snapshot_child` with its opacity briefly 1
    (`GtkWidgetPaintable` uses the cached render node, which is empty for a transparent
    widget; and a row without an allocation yet can't be drawn, so only laid-out rows
    give pictures). Then the stand-ins go and the app inserts the item in the same
    turn: the item's row takes the gap's place, so the other rows don't move again, and
    it flies in, drawn once. With `set_drop_icon` the flight starts at the icon's box
    with its picture and crossfades into the row (a `CarriedLook`) as the box takes the
    row's size.
  - **Tests.** `gtk-smth/tests/list_drop.rs` (new; fails without the change: the API
    doesn't exist): the gap opens, follows and closes, judged every 1/60 s of animation
    time (no step over half the move, the stand-in row empty in every frame; with the
    glide switched off the check fails, tried); the drop starts at the pointer and lands
    in the gap, drawn once by the layer, the next row still; the drop icon; a grid view;
    sorted and filtered models; sections; the model changing and the list scrolling
    during the hover; several items; reduced motion and off. `demos/tests/relm4_list.rs`
    `drop_into_typed_views`: a `TypedListView` and a `TypedGridView`. The `board` tour
    drags a card from Doing over the backlog and checks every frame of the gap opening,
    following, closing on leave and on cancel, and the drop flying from the card's box
    into the gap with the rows still (51 checks: plain, `SMTH_REDUCED_MOTION`,
    `SMTH_BOARD_MODEL`, `SMTH_RTL`); `drive-board.py` does it with the headless shell's
    real pointer (Wayland): gap opens, follows, closes over the header bar, opens again,
    and the drop is taken.
  - **Left open** (in [TODO.md](TODO.md#open-work)): a sorted
    gap doesn't follow the pointer; no section of its own at the start of a sectioned
    list without a section sorter; the stand-in shares the list's factory; AT-SPI
    positions of the rows after a dropped row looked stale (`3/60` next to the new
    `3/61`), not yet compared with a stock list view; the real pointer only on Wayland.
  - **X11** (2026-12-10): `headless.sh -x` runs Xwayland in the headless shell and starts
    the command with its display and `GDK_BACKEND=x11`. `drive-board.py` there: 6 of 6
    in 3 runs, the drop into the backlog's list view included (the gap opens, follows,
    closes over the header bar, opens again, the drop is taken); with `a11y` the
    backlog's AT-SPI rows as on Wayland. `drive-dialog.py` (both dialogs) and
    `check-springs-a11y.py` pass too. The swipe scripts can't run on X11: their finger
    scroll reaches GTK as the core pointer's wheel scrolling (source mouse, wheel units;
    on Wayland "Wayland Finger Scrolling", a touchpad), and libadwaita swipes on a
    touchpad only. No library change. Mutter leaves its X sockets, lock files and
    authority file behind when it is stopped; `headless.sh` removes the ones its shell
    made.
- Tab strip, multiple selection: a dragged selection now mixes pinned and other tabs
  and joins or leaves groups, as in Chrome. Read in Chromium's source (main, December
  2026): `TabStrip`'s drag context `MaybeStartDrag` (`tab_strip.cc`) drags every
  selected tab, and the header of every group whose tabs are all selected (the group
  goes whole); `DraggingTabsSession::MoveAttachedImpl` calls
  `TabStripModel::MoveSelectedTabsTo(to_index, CalculateGroupForDraggedTabs(to_index))`
  on every move. `MoveSelectedTabsTo` keeps pinned tabs first: the selected pinned ones
  go to the index clamped to the pinned tabs, the others to the index plus their count,
  clamped to start after the pinned tabs (its header's own examples are now unit tests,
  `a_selection_lands_as_chrome_moves_selected_tabs`). `CalculateGroupForDraggedTabs`:
  no group when a group header is dragged; pinned tabs never get one; the group on both
  sides of where the unpinned tabs land (`GetAdjacentTabsAfterSelectedMove`), else the
  one they lean towards by a quarter of the first one's width, with a buffer that keeps
  them in their current group, never a collapsed group, and out of the left group at
  the end of the strip. `TabStripCollection::GetTabsAndCollectionsForMove` keeps fully
  selected groups and splits (joined tabs) whole; `RevertDrag` puts each tab back with
  its group. The strip does the same: the selection gathers as one run (the container's
  run, a `reorder` per child), passes single tabs (into groups; collapsed groups whole,
  every group whole when whole groups go with it), is drawn in the group it would join,
  goes past a header into the group it joins (out of a group: before the header) while
  dragged, and lands through a new hook at the end of the container's drag (pinned tabs
  back at the end of the pinned tabs). `tab-group-changed` (new) tells the app; bound
  models follow through `reorder`. `selection_across_sections_and_groups`
  (`tab_strip.rs`) checks every frame (the run drawn side by side while held, each tab
  gliding from where it was let go with no step back and none over a third of the way),
  the final order, pins and groups, Escape, a group taken whole, joining by leaning in
  (and right to left, which failed before the coordinates were mirrored), joined tabs
  never apart (`UnitWatch`), a drag out with a pinned tab, and a bound model; the
  `tabs` tour drags a pinned, a grouped and a plain tab together. Left: the keyboard
  (Chrome's `MoveTabRelative` moves only the active tab, so there is nothing to copy
  for a selection; the strip keeps moving the selected tabs of the active tab's section
  and group), the gaps while a mixed selection is held, and single tabs joining groups
  by a drag (not wanted for now): see TODO.

- **No blank frame when a hidden child is shown again** (checked, no change to the
  library). The earlier measurement read nothing in a shown child's box because it took
  the container's snapshot straight after `set_visible(true)`, outside a frame: showing a
  child queues a resize, so the container has no current allocation until the next layout
  pass, and `gtk_widget_snapshot` then draws nothing (GTK warns "Trying to snapshot
  SmthAnimatedContainer … without a current allocation"). That read was never on screen.
  In a frame the clock runs the layout phase before paint (and runs it again when a show
  during layout asks for it), and the item's visibility handler takes the fading picture
  back at once, so the frame that first draws the child draws it or its picture.
  `shown_again_every_frame` and `shown_again_reduced_and_off` (`content_fade.rs`) read
  the card's box in every painted frame (an after-paint handler on the frame clock),
  with `animate-hiding` on and off, while its picture fades and after it has gone, the
  show coming between frames, from a tick callback and from the layout phase, in full
  and reduced motion, and with animations off: the box never reads empty once it had
  something in it, and after the fade it shows the card within two frames (a fade in
  starts close to nothing). The check was proven by drawing the child at opacity 0 for
  two frames after the show: it then fails on both frames.

- **Size modes for a row flying into a list view** (`ListAnimator`'s `size-mode`,
  `scale-fit`, `scale-xalign`, `scale-yalign`, `move-as-picture`, `content-fade`; the
  to-do item "a row flying into a list view is drawn at its own size and cut to the box
  growing from where it left"). A card that is wide in a board column and narrow in the
  list now flies the ways a child moving between containers can:
  - **Re-flowing works**, though the list view allocates its rows: a row flying in is
    already put aside (allocated 65536 px to the left) and drawn by the animator, and
    the animator's own allocation runs right after the list view's, so it lays the row
    out again there at the box's size (`reflow-all`; `reflow-width`: the box's width in
    12 px steps and the row's height), never below the row's minimum size (cut to the
    box then). The list view never sees it: the place the row takes in the list (the
    gap the others make room for) is the list view's own. When the list view lays its
    rows out again (scrolling), it gives the row its own size back and the animator
    lays it out at the box's again in the same frame; a row recycled or scrolled away
    mid-flight, a landing, `finish` and a change of motion settings put it back at its
    own size (`reflow_all` checks every row's width after a recycle).
  - `scale`: laid out once by the list view, drawn scaled into the box with the fit and
    alignment (mirrored right to left), cut to the box where it sticks out.
    `move-as-picture` (in `scale` and `clip`): a texture of the row taken the first
    time it is drawn in flight, sharp at the largest scale it is drawn at. New content
    is seen by the row's own render node changing (GTK keeps it while nothing in the
    row changes; there is no `redraws` count on a list view's row as on a container's
    item): frozen until it lands, or with `content-fade` a crossfade into a new
    texture, and changed again in the middle of a crossfade, from the mix as drawn into
    the live row, as in a container.
  - `content-fade`: the picture of where it left (a container's fading picture, the
    other list's row, a drop's own picture) is the old look, fitted into the box as the
    row is (unscaled in `clip`, by the fit otherwise), fading into the row on the fade
    curve; the flight lands only when the crossfade is done. A row sent on in the
    middle of it carries the crossfade on (`Departure`'s look, the old look as drawn in
    the box), and a drop's icon fades with this mode. Without `content-fade` a look
    carried from elsewhere is stretched to the box as before. Out of a list, an
    `AnimatedContainer` with `content-fade` now crossfades from the row's look (the
    picture the list gives it, which it threw away before) into its child, in its own
    size mode.
  - **A bug found on the way:** a row in flight was drawn from its border box at the
    corner of the box in flight, which is its outer box (the list view's allocation,
    margins included): with the theme's 2 px row margins it landed 2 px off and jumped.
    It is now drawn as its whole allocation from where it is put aside.
  - Cost (`board`'s `SMTH_BACKLOG_BENCH=12`, CPU per frame of the frames in which a
    card flies into the backlog, 3 interleaved rounds, this machine's headless session
    on the Intel GPU): `clip` 2.57 ms (2.40, 2.64, 2.68), `clip` with `content-fade`
    cross 2.60 (+1 %), `reflow-all` 2.80 (+9 %, the row laid out every frame),
    `scale` 4.62 (+80 %: live text scaled is drawn again at every scale, the cost the
    open to-do item on scaled text describes), `scale` with `move-as-picture` 2.65
    (+3 %).
  - Tests: `gtk-smth/tests/list_sizes.rs` checks every frame of each mode from what the
    animator drew (`ListAnimator::arrival_drawn`), the row's allocation and the layer's
    render nodes (`TransitionLayer::flight_nodes`), right to left, a texture and new
    content in it with and without `content-fade`, the crossfade modes, carried on both
    ways, a row not built, recycled mid-flight, a container's size mode, a drop, a grid
    view's cells, reduced motion and off. Mutating the code (no re-flow; no crossfade from the card's look)
    fails it. `board`'s tour flies a card into the backlog in each mode with the
    crossfade and out of it, every frame checked, with a model, right to left, reduced
    motion, timed curves and Cairo.
- **The patched Pango, benchmarked with the frame rate** (details and method in [shaping-cache.md](shaping-cache.md#idle-machine-benchmark-2026-12-09), also in the "Numbers" section of the fork's README): the fork (`shape-cache-1`), upstream `main` (9902da6) and Ubuntu's 1.57 side by side on the reference laptop, five interleaved rounds each in the headless shell, load 0.58-1.98 on 16 threads (another session's emulator kept running, about half a core). Re-layout at a new width: 5.9 µs with the fork against 18.0 (`main`) and 35.2 (1.57) wrapped, 6.8 against 27.5 and 29.3 ellipsized. `tiles-prototype` (Exact, `GtkLabel`), CPU per frame, medians: GPU 1.82 ms against 2.12 and 2.19, all at 60 fps; Cairo on half a core 5.75 against 6.02 and 6.07, all at 59 fps (the frame fits the quota there now, so fps can't tell the builds apart); Cairo on a quarter core 40.5 fps against 37.2 and 37.6. `pango_cache_check`: 6840 of 6840 layouts match. The 2026-12-01 numbers are about three times slower in every column with the same ratios, most likely from the 2017 development machine.
- **Rows' set size after a change in a list view run by `ListAnimator`** (the to-do
  item on stale AT-SPI positions after a drop into the board's backlog). Measured over
  AT-SPI in the headless session (`posinset`/`setsize` of the list's children):
  - A stock 4.22 `GtkListView` over a `GtkStringList` of 20, no animator, `New`
    inserted at 2: every row says `/21`, the new row `3/21`, the rows after it keep
    their old position (`Row 2 3/21`, `Row 3 4/21`, ...); after removing it all are
    right again. In `gtklistitemmanager.c` `POS_IN_SET` is set only when a row is bound
    (a new widget or one taken over from the change); `notify::n-items` of the model
    sets `SET_SIZE` on every row, nothing else. A GTK fact (in the "Let GTK know" note
    in [TODO.md](TODO.md)).
  - With the animator the set size went stale too: after the board's drop `Water the
    plants 3/61` next to `Visit the coast (3) 3/60`, `Learn to sail (1) 1/60`; the same
    after a plain insert without a drop (`row 000 1/200` next to `new 3/201`).
    `ListAnimatorModel` had no `n-items` property, so the list view's
    `notify::n-items` handler never ran.
  - **Fix**: `ListAnimatorModel` has a read-only `n-items` (the wrapped model's count)
    and notifies it when that changes, as GTK's list models do. A drop's stand-ins
    don't change it, so while a drop hovers the rows keep the set size of the app's
    model (60, not 61); a change of the wrapped model while they are in is told again
    once they leave (the list view reads the count with them). After the fix the
    board's drop gives every row `/61`, the positions as stock (`Visit the coast (3)
    3/61`).
  - Test: `accessible_positions_as_stock` (`gtk-smth/tests/list_drop.rs`): a stock list
    view and an animated one get the same insert, removal and drop (and a cancelled
    one); every row's `posinset`/`setsize` (read with GTK's test API) must be the stock
    list's, every set size the model's count, and while a drop hovers the app's count.
    Fails before the fix at the insert (`/200` next to `new 3/201`).
- **A factory of the animator's own for a drop's stand-in rows** (the to-do item "the
  stand-in shares the list's factory"). `ListAnimator::set_stand_in_factory` and
  `set_stand_in_header_factory` (properties `stand-in-factory`,
  `stand-in-header-factory`). Before, the list's own factory bound the stand-in, so it
  had to be an item that factory could show: relm4's typed views needed a
  `glib::BoxedAnyObject` of their type (their `bind` takes every item for one), and a
  `bind` with side effects (loading a picture, counting rows) ran for the gap.
  - **What GTK offers.** A list view has one item factory (and a list view one header
    factory, called per section header, not per item); no factory per item, and
    `GtkListItemFactory`'s `setup` / `update` / `teardown` are private, so it can't be
    subclassed outside GTK. `GtkSignalListItemFactory` is only its four signals;
    `GtkBuilderListItemFactory` builds a `.ui` template onto the list item at setup and
    binds nothing (its expressions follow `item`). GTK's own way to give rows another
    factory is a factory that hands them on: `GtkColumnView` wraps its columns'
    factories in one of its own.
  - **Ways looked at.** Blocking the app's `bind` handlers for a stand-in from a GLib
    emission hook: an emission can't be stopped from a hook (GLib refuses with a
    critical), so every other handler on the factory would have to be blocked and
    unblocked around each emission, process-wide. Setting the list view's factory to
    another one for the length of a drop: it builds every row again on each enter and
    leave. Wrapping the app's factory (chosen): only public API, GTK's own pattern, and
    the animator already requires signal factories (to learn which row shows which item)
    and already puts a model of its own between the list view and the app's.
  - **How.** Opt-in: without a stand-in factory nothing changes. With one, the list
    view's `factory` (and `header-factory`, with a header stand-in factory) is a
    `GtkSignalListItemFactory` of the animator's whose handlers emit the app's factory's
    own `setup`, `bind`, `unbind` and `teardown` for every row, except a row bound to a
    stand-in: its list item's child (the app's widget, from the app's `setup`) is put
    aside with the list item's own settings (focusable, selectable, activatable, the
    accessible label and description), and the stand-in factory sets up and binds it; on
    unbind the stand-in factory unbinds and tears it down, and the app's widget and
    settings are put back before the app's next `bind`. A `GtkBuilderListItemFactory` as
    the stand-in factory is built as GTK does it (a `GtkBuilder` with the list item as
    current object, the factory's scope, `extend_with_template`); its scope comes from
    the `.ui` file's builder. A factory the app sets on the list view later is wrapped in
    turn (on idle, never from inside the list view's setter); `None`, `set_list(None)`
    and disposing the animator give the list view the app's factory back. The gap's row
    is kept empty as before (the list item not focusable, selectable or activatable even
    if a template sets it; the row transparent, untargeted, hidden), and over AT-SPI
    (`drive-board.py a11y`) the backlog shows its 14 real rows while hovering, as before.
  - **Recycling.** In a 3000-row list the list view gives a row widget that held the gap
    to another item while the list scrolls under a hovering drop: the app gets its own
    widget back as its `unbind` left it, and its `bind` and `unbind` come in pairs for
    its own items only. (A 200-row list in the test window had a widget for every row, so
    nothing was recycled there: the test uses 3000.)
  - **Headers.** A header whose section starts with the stand-in keeps the stand-in as
    its `item` after the stand-in leaves: the header isn't bound again while its section
    still exists. With a header stand-in factory it would keep that factory's look.
    Since 2026-12-09 the animator's model emits `sections-changed` when the stand-ins go
    in or out (see the last point below); before, the animator set the header factory
    again on idle after a drop when a header still showed a stand-in.
    - **Stock GTK does it too** (checked 2026-12-09 with 4.22.4, no gtk-smth: a
      `GListStore` in a `GtkSortListModel` with a section sorter by first letter, a
      `GtkListView` with a header factory, in the headless shell). Removing the first item
      of a section that stays (apple from apple, avocado) leaves the "a" header's `item`
      on apple. Inserting aardvark (the header is bound again to it) and removing it,
      in a later main loop turn or the same one, leaves it on aardvark. A splice that
      removes apple and adds azure in one `items-changed` is right (the section's header
      is bound again because something was added in it). Headers of later sections also
      keep their old `start` / `end` after a change before them (the "b" header says 2–4
      for a section at 1–3). `GtkGridView` has no headers in 4.22.
    - **Why** (`gtklistitemmanager.c`, 4.22.4). `remove_items` drops a header only when
      its whole section goes; otherwise the header tile stays matched. `ensure_items`
      then calls `gtk_list_header_base_update` with the header's *old* item and only
      shifts `start` / `end`, and only for the first header of each shown range: a
      matched `GTK_LIST_TILE_HEADER` met later in the range is skipped. A header is
      bound to a new item only when it becomes unmatched: an add inside its section
      (`add_items`), a whole section removed, or `sections-changed` over it (checked:
      `sections_changed(0, 1)` after removing apple binds the header to avocado; the
      docs say `items-changed` implies `sections-changed` for the items it covers, and a
      removal covers none that stay).
    - So the animator's model is not at fault. In the "Let GTK know" to-do item as a
      fact.
    - **The lighter way (2026-12-09).** The model emits `sections-changed` from the
      section of the stand-ins (the one before them included) to the end of the list
      when they go in and when they leave. GTK binds those headers again, and nothing
      else: the header of a section a stand-in started gets its new first item at once
      (not one idle later), with the app's factory, also without a header stand-in
      factory, where the app's header kept the stand-in as its `item` before. It also
      covers the second quirk, which the gap triggers both ways: hovering in the middle
      of the "b" section left its header at 2–4 for a section at 2–5, and the headers
      after a stand-in that left kept their old `start` / `end`. The idle reset of the
      header factory is gone. Found on the way: the model's `section()` overflowed for
      a wrapped model without sections (GTK gives its one section the end `G_MAXUINT`)
      when asked with the gap open; nothing asked before.
    - **Test.** `stand_in_header_factory` and `sections` check every header the app's
      factory has bound against the list's model (the section's first item, `start`,
      `end`) while hovering, at once when the stand-in leaves (cancel, and a drop where
      the app puts its item in another section) and after. Without the new
      `sections-changed` both fail, and with the old idle reset alone too (the header of
      a section the stand-in started still shows it when it leaves; "b" at 2–4 while
      hovering).
  - **Not needed.** A row kept for the stand-in when the app puts the stand-in itself in
    on the drop: the stand-ins leave the model in one `items-changed` and the app's
    insert is another, so GTK never hands the stand-in's row to the new item (checked).
  - **Limits.** The list's sorters and filters still judge the stand-in (they place it):
    relm4's typed views with filters or sorting still need a `BoxedAnyObject` stand-in.
    Without `set_drop_icon` the stand-in row's picture is what the item flies from on the
    drop (and fades out with reduced motion), so a stand-in factory that draws nothing
    wants an icon. Setting it builds the list view's rows again once. The list view's
    `factory` is the animator's while it is set, as its `model` is. The app's factory
    must still be a `GtkSignalListItemFactory`.
  - **Tests** (`gtk-smth/tests/list_drop.rs`; the API is new, so they don't build
    without it): `stand_in_factory` (an app factory that notes any stand-in, foreign
    widget or unpaired bind; a plain object as the stand-in; the gap moving and the list
    scrolling 30000 px under it, a row widget recycled from the gap to an item; the drop;
    a string stand-in the app puts in itself; cancel; `None`), mutating the code to leave
    the app's widget out fails it; `stand_in_factory_grid_and_later` (a grid view, a
    factory the app sets after, `set_list(None)`), `stand_in_header_factory` (sections:
    a section of its own and the start of the first; without the header release it
    fails; since 2026-12-09 every header's item, start and end, see Headers),
    `stand_in_factory_from_ui` (a `GtkBuilderListItemFactory` template with a closure
    from the builder's scope, setting the list item's settings).
    `demos/tests/relm4_list.rs` `stand_in_factory_on_typed_views`: a plain object over a
    `TypedListView` and a `TypedGridView`. The `board` backlog uses one (its rows' →
    button never points at a stand-in); its tour checks that the backlog's factory never
    binds a stand-in and the gap is a row's height (63 checks: plain,
    `SMTH_REDUCED_MOTION`, `SMTH_BOARD_MODEL`, `SMTH_RTL`); `drive-board.py`: 6 of 6.

- **Each item flying into a list its own options** (`ArrivalOptions`; the to-do item
  "a list's size mode, fit, `move-as-picture` and `content-fade` for rows flying in are
  the animator's, one for all its rows"). A container's item has its own `size-mode`,
  `scale-fit` and the rest, each with a `*-set` flag, and the container's are the
  default. A list has no such item: its rows are the list view's widgets, recycled, and
  the items are the app's own objects, so there is nowhere to put a property.
  - **The choice.** A plain value, `ArrivalOptions` (six `Option`s, `None` meaning the
    animator's, as the `*-set` flags do), given two ways: a function on the animator,
    `set_arrival_options_func(|animator, item| …)`, asked once per item when its flight
    in starts, and the departure, `Departure::with_arrival_options`. The function covers
    every way an item comes in with one piece of code, including the ones where the
    app never holds a departure: an item the list claims by itself (a bound model's item
    moved, a list's item moved to another list), a drop (`finish_drop_with`, several
    with `begin_drop_many`, where the departures are the animator's own). It is
    `GtkFlowBox`'s pattern (`set_filter_func`, `set_sort_func`; the container has the
    same), and it sees the item, which is what an app decides by (a photo scales, text
    re-flows). The departure is for one move, where the app holds it (`arrive_with`,
    `expect`). The function's options come first, then the departure's, then the
    animator's: the function is the list's own rule and the departure may carry options
    from another list. A per-item map on the animator (keyed by item) was the other
    option: it must be filled before the item comes and cleaned after, and says nothing
    for items the app doesn't know will come. A signal can't return a Rust struct
    without a boxed type and gains nothing over the function for one answer. The
    animator's properties stay the default; nothing changes for apps that set none.
  - **Kept until it lands.** The options are resolved once, when the flight starts, and
    stored with it; each frame takes them over the animator's current properties (so a
    property the item doesn't set still changes flights under way, as before). Every
    place that read the animator's options for a flight reads the flight's: the drawing
    (fit, alignment mirrored right to left, the texture), the re-flow in the layout pass
    (`flight_size` takes the item's size mode), and the old look a departure carries
    from mid-crossfade (fitted as the row was). A departure taken from a row still
    flying in carries its options, so a row sent on (out and back in, or on to another
    list) keeps its choice even if the function no longer says it; a receiver's own
    function still comes first. A drop's icon used to fade in the animator's
    `content-fade`, read when the drop ended, before the item was known; it now fades
    in the dropped item's own (`Cross` when that is `None`), resolved when the item
    starts flying. An `AnimatedContainer` ignores a departure's list options: its item
    has its own.
  - **Tests** (`gtk-smth/tests/list_sizes.rs`): `per_item_from_a_container` (three cards
    at once into an animator left at its defaults: one scaled with contain, aligned to
    the end and the middle, from a texture, crossfading; one re-flowed; one the
    animator's; every frame of each; then the departure's options under the function's
    with `arrive_with`), `per_item_sent_on` (mid-crossfade into a second list at its
    defaults: still scaled, the crossfade going on from where it was; mid-flight out
    and back into the same list), `per_item_drop` (`begin_drop_many` with an icon: the
    lead scaled, its icon fading in its own `In`; the other clip). Each fails with its
    piece undone (checked by mutating the code: the function not asked, the departure's
    options ignored, not carried on, the drop icon in `Cross`, the re-flow at the
    animator's size mode). The `board` backlog has a **Per card** mode (a card with a
    long description re-flows, a short one is scaled from a picture); its tour flies one
    of each at once and checks every frame (plain, reduced motion, a model right to
    left).
- `DragReturn::departure_part` had no picture: at reduced motion each of several tabs
  of a cancelled drag only faded in at its place, while one tab crossfaded from the
  drag icon. Now each part of the icon's picture (kept on the cancel, as for one child)
  is cut out at the part's offset and size (a texture at the window's scale, the whole
  picture drawn into the run's box first) and fades out where it was drawn while its
  tab fades in. Offsets are from the run's left edge whatever the direction: in a
  right-to-left strip the first tab is the part on the right. Pinned and grouped tabs
  in the selection change nothing here (each part is its own width). A drop into
  another strip takes no departure (the receiving strip settles its stand-ins), so it
  is unchanged at reduced motion and with animations off. `DragReturn::icon_ended`
  (hidden) keeps the picture as `track` does, for tests and scripted drags.
  - **Test** (`gtk-smth/tests/tab_strip.rs`): `drag_return_parts_crossfade` drags a
    pinned tab, two joined tabs and a selected one out together, with a stand-in drag
    icon in four colours, and cancels it where no tab is. Reduced motion, left to right
    and right to left: every frame, one picture a tab in its part's box, fading out
    while the tab fades in at its place (both one way only); in the first frame each
    part in its own colour. Full motion: no picture kept, they fly. Animations off:
    back at once. It fails without the cut (no picture at the parts). The tabs tour's
    drags are scripted (no `gdk::Drag`, no icon), so it can't show this; it runs as
    before, plain and at reduced motion.
- The `tabs` demo right to left (`SMTH_RTL=1`, new). A multi-tab drag measured each
  tab from the first one, so right to left the offsets went negative, and its drag
  picture placed them as if they grew to the right. Now offsets are from the run's left
  edge (the smallest x) and the picture is built left to right by offset, its panes left
  to right too (a right-to-left pane's `margin-start` is its right margin), the tabs
  inside them right to left. Two library bugs showed up:
  - `TabStripLayout` scrolled by half a tab the wrong way right to left: back towards
    the end for a tab dragged out, towards the start for tabs dragged in (and back).
    The deltas are along the strip now.
  - `AnimatedContainer`'s smooth scroll stopped right to left when the content's width
    changed: a right-to-left `GtkViewport` keeps the distance from the right edge then
    (moving the adjustment), which the scroll took for the user scrolling. For that
    viewport's horizontal adjustment it now counts from the end (`upper - page -
    value`), so it goes on.
  - **Test** (`gtk-smth/tests/tab_strip.rs`): `right_to_left_scrolling` (a tab dragged
    in, its room opening around the pointer, then leaving; a tab dragged out), in the
    scroll position from the strip's start. It fails with either fix undone.
  - **Tour**: the tabs tour runs right to left, with the drags, the drops and the
    scrolls mirrored; new checks (any direction): the tabs of a drag out are measured
    from the run's left edge, in the strip's order, and the drag's picture shows each
    at its offset; on a cancel each joined tab flies back from its part, inside the
    run's box. They fail with the old offsets. Plain, reduced motion, right to left and
    both: 25 checks ok. A real drag icon right to left is left for a check by hand.
- **A shared element source that an `AnimatedContainer` is moving** (a reorder, a
  resize, a child flying in from another container, the gap of a child hidden or
  shown) gave its drawn place but not its speed. Two cases, both with a kink:
  - A source that goes away with the change (a stack page swapped without a
    transition) was frozen at the box captured in `begin_transition`, a frame old: the
    flight stood still in its first frame (step 0 after steps of 12–40 px), then left
    on its own.
  - A source still shown (a stack's crossfade, the list under an overlay) is measured
    in every frame and its base follows it, but take-off adopted the captured box at
    rest, a frame behind: the same stall in the first frame, then a pull back to the
    base. And when it went away mid-flight while it still moved, the base stopped
    following it at once (on linear curves the step changed by 2.3 px in that frame
    against under 0.1 before).

  The fix: `SharedElement::motion_in` walks up from the element to the layer and, for
  each `AnimatedContainer` that animates the item it is in (`AnimatedContainer`'s
  `motion_of`, from the slot's channels: its box, the layout's transform, the grow of
  a fade, the `Scale` size mode's fit), swaps the container's part of that step for
  where it puts the item a millisecond later on its own clock; the box's change over
  that time is the speed, nested levels and the items' own offsets included, mirrored
  and scrolled as drawn. In the reflowing size modes the item is laid out at its box's
  size, which no transform shows: what is in it is taken to grow with it (exact for the
  child that fills it, as a `SharedElement` child does). A first version missed that,
  and a too loose check (the largest side's share for every side) let a resize's width
  go at 0 against 20 px a frame; each side is now judged against its own pace. The capture keeps it with the frame time it is as of. At
  take-off a source that is gone leaves from where that speed puts it in this frame
  (no more than a refresh interval on, as for every first frame) with that speed; one
  still shown is measured again and leaves from where it is now, carrying the part of
  its speed the base doesn't (progress × speed, nothing at the start); a source that
  goes away mid-flight hands its remaining share of the speed to the flight there.
  These go through the same carry as an interrupted flight. A crossfade (reduced
  motion) carries nothing; with animations off nothing flies. A child that is dragged
  (pinned, or following a dragged child) gives no speed: the pointer moves it, not a
  curve. Rows a `ListAnimator` moves: since 2026-12-09, see below.
  - **Test** (`gtk-smth/tests/shared_moving.rs`, new): the flight's first step against
    the tile's step just before it, side by side (x, y, width, height), per refresh
    interval at the frame's own time: a reorder and a resize, on the reorder spring and
    a timed curve, from a page that goes and one that stays for the stack's crossfade;
    nested in a card in the `Scale` size mode, a container in a moving child, next to
    a child hidden and shown again, a child moved into another container, right to
    left, a scrolled container; a source that goes away mid-flight on linear curves (no
    step changes by more than 1.5 px). Every one of the 16 cases and the mid-flight
    test fail without the fix (step 0, and 2.3 px at the frame the source went), the
    resizes' width also without the reflow part alone (57 px a frame, then 0); at
    reduced motion the box stays on the base path, off nothing flies. The flight's
    first frame is judged as one refresh interval even when it came late (the first
    frame of every animation here counts no longer than that).
  - **Flaky, the test** (2026-12-09): "the flight goes on at the tile's pace" failed once
    in a full run on pascal (a 35 ms frame, a step of 121 px against 58). It judged the
    flight's first frame as one refresh interval always. That holds for a source that
    went away, which leaves with its speed on the flight's clock, but a source still
    shown (the stack's crossfade keeps its page) is followed where its container draws
    it, on frame time: after a late frame it is as much further on as the time that went
    by, as the tile itself would be. That frame is now judged per refresh interval of its
    own time. New `a_late_first_frame` holds the main loop so the flight's first frame
    comes two refreshes late, for a source that goes and one that stays: with the old
    judging it fails every time (77 px against 40), with the new one never (8 of 8);
    with the speeds switched off (`motion_in` giving none) every case still fails.
- **Speeds across a scale between two places.** A child sent on with its speed from an
  `AnimatedContainer` or a `ListAnimator`'s list to another one drawn at another scale
  (under a scale transform, in a `Scale` size-mode card, a zoomed view) carried the
  speed in the old place's units while its box was converted through the window: on
  screen it went on at the receiver's scale over the sender's times its pace (twice as
  fast into a container drawn at 2, half as fast out of one). `Departure` said its
  speed was the window's; it wasn't. The layout's transform channels (a ring's tilt and
  shift) had the same fault for the shift and the perspective distance, which are
  pixels.

  The fix: a departure's speed is the window's now. The place it leaves takes it
  through its transform to the window (`departure::velocity_through`: the bounds of the
  box now and a millisecond on, in f64, so a mirror, a rotation or a tilt between them
  is right too; for a box the width's speed moves a mirrored left edge), the receiver
  through the window's transform to it (`Departure::velocity_in`), for both kinds of
  place and both ways. The transform's shift goes through as a vector and the
  perspective by the scale (`tf_through`); angles, scales and the opacity have no unit.
  Right to left needs nothing of its own (the containers mirror in their layout, so
  their boxes are drawn coordinates), scrolling neither (a scrolled window is a move).
  A drop and a cancelled drag start from the pointer at rest: no speed to carry; their
  boxes were already converted.

  Found on the way: a child still flying into a container gave no departure when its
  box was outside the container's view (the check for a child scrolled out of sight),
  though the layer draws it there; sent on mid-flight from outside the receiver, it
  then started at rest from its bounds. A child flying in is in sight now.
  - **Test** (`gtk-smth/tests/scaled_moves.rs`, new): places side by side, each in a
    zoom of its own (a bin that lays its child out at its size over the scale and draws
    it scaled). The sender moves the child on a 0.3 s linear curve (rows closing a gap,
    a column span growing); its pace on screen, from three frames on the place's own
    animation clock, must be the departure's speed (10 %), and after the send the
    receiver, on a 3 s linear curve, must move it at the curve's pace (distance over
    duration) plus that speed over its scale. Container to container at 1→2, 2→0.5 and
    0.6→1, container to list, list to container and list to list, right to left, every
    place scrolled, sent on mid-flight from a container and from a list, a resize (the
    width's speed) left to right and right to left. Every test fails without the fix
    (−386 px/s against −168 expected into a container at 2; a resize's width at 310
    against 465; the mid-flight departure at rest), passes with it three runs in three.

- **A shared element source in a row a `ListAnimator` moves.** A row gliding (making
  room for one put in, closing a gap) gave its drawn place but no speed: the flight's
  first step was 0 after steps of 5.6 px. A row flying in was worse: the animator lays
  it out 65536 px to the left (out of every clip) and draws it in flight, and the
  element measured where it was laid out, so the flight left from far off screen.

  The fix: `ListAnimator`'s `motion_of` (as `AnimatedContainer`'s) gives where it draws
  a row now and a millisecond later, as transforms from the row to the list view: a
  gliding row at its place plus its offset, one flying in at its box in flight with the
  size mode's fit (unscaled in `clip` and the `reflow` modes, by the fit in `scale`;
  in the `reflow` modes its size follows the box). `SharedElement::motion_in` takes
  these levels as well as containers', nested in either; for a row the transform is
  the whole step (a container's item keeps its own offsets). An element in a row
  flying in is measured where it is drawn (`bounds_in`), so it leaves from there.
  - **Test** (`gtk-smth/tests/shared_moving.rs`): rows gliding apart and closing a gap
    in a list view and a grid view, on the animator's spring and a timed curve; a row
    flying in from a container in `clip` and `reflow-all`, on both. Both tests fail
    without the fix (step 0; a first step of −65329 px). Not tested: `scale`.

- **The two findings of the review at `ce7f733`** that a test couldn't show
  (2026-12-07), looked at again with a flight whose ends change on the way and an
  AT-SPI check.

  A container transform turned around before its open end's content was drawn. With
  the default fade range (0–0.25) it can't be seen: the open end is recorded at take
  off and, with fade through, looked at from the first frame (it shows from 0.0875
  open and is fetched 0.12 ahead), so the way back carries its live content. Two cases
  did show a wrong frame, both on a way back held near its start (a gesture holding
  it, `seek(0.0)`), where the box opens all the way: turned while the open end was
  still postponed (the flight never took off, `Interrupted` fell back to the closed
  end's content: the row's content scaled into the page's box), and with a fade that
  starts late (0.4–0.9) and the page's content changed after take off (the content
  of take off, never drawn, carried instead of the page as it is). A way back that
  runs by itself never shows it (it closes from where it was, the open end at
  nothing).

  The fix: a container transform's flight remembers only what it drew of its target
  in its last frame; if nothing was drawn of it (or it was still held at its source),
  the flight that takes over gets that end's content as the transition captured it
  when it began (its element is still shown then), else as last recorded, else the
  source's. A flight of one content moved and scaled goes on with what it drew, as
  before.
  - **Test** (`container_transform_turned_before_its_open_end_showed`,
    `gtk-smth/tests/shared.rs`): fade through, opened a little, the page's content
    changed, then back and held at the start, for the default fade range, a late one
    and a postponed page; every frame's contents checked by their scale (the row's
    for the closed end, the page's for the open end), and the open box's pixels (the
    page's new colour, neither the row's nor the page's old one). Then a way back that
    runs by itself, every frame. Without the fix the late fade case draws the page's
    old content and the postponed one the row's content in the page's end; both pass
    with it. The tours with container transforms (`mail` and its explicit
    transitions, `springs`, `long-list` with rows and as containers, `columns` in
    bounds mode, `declarative`, `gallery`) pass.

  A canvas's boxes registered before the canvas is rooted aren't named on their
  contexts until focus or another box comes. A screen reader sees them right anyway:
  `demos/scripts/check-springs-a11y.py` now first starts `springs` untouched (its boxes
  are registered before the canvas is in a window) and reads the tree as soon as the
  canvas is shown: the group, six buttons "Box 1" to "Box 6" with their names, inside
  the canvas, focusable, shown, each a child of the group at its index. All pass, left
  to right and right to left, with no box attached yet (checked with a print in
  `attach`): GTK realizes a box's context when the group is asked for its children,
  and the boxes answer for their parent and siblings. No change to the library; the
  check stays as a guard.

## Done: closed from the to-do list on 2026-12-10

- **A drop's gap that follows the pointer over a list the app sorts**
  (`ListAnimator::set_drop_order`, `DropOrder`, `drop_section`, `DropSection`; the to-do
  item "a list view's drop gap over a sorted model opens where the sorter puts the item
  and doesn't follow the pointer").
  - **Elsewhere.** No toolkit lets a drop change the order a sorter makes; where a list
    is both sorted and reordered by hand, the view hands the app the target position
    and the app changes its own data. GTK has no reordering in `GtkListView` and
    `GtkListBox` at all; `GtkSortListModel` places every item by its sorter. Android's
    `ItemTouchHelper` calls `onMove(from, to)` and the adapter moves its data;
    `SortedList` can't move an item (its place comes from `compare`), so an app that
    keeps a manual order stores a position for each item, writes it when the drag ends
    and lets the list sort by it (`recalculatePositionOfItemAt`). Compose's
    `LazyColumn` has no reordering of its own; the usual libraries give an
    `onMove(from, to)` and the app reorders its state, or writes an order column into
    the database that sorts it. UIKit's `moveRowAt:to:` is the same, with an order
    field under a sorted fetched results controller.
  - **Choice.** A switch, not a key exchange: `DropOrder::Pointer` makes the gap
    follow the pointer over a sorted model exactly as over one that doesn't sort, and
    `finish_drop_with` gives the position in the sorted model; the app gives the item the
    key that puts it there (between the items at `position - 1` and `position`) and
    puts it in. Asking the app for the stand-in's key at every motion (the animator
    then letting the sorter place it) was the other way: it needs a stand-in of the app's
    type whose key the sorter reads, a key space with room between any two keys, and a
    call per pointer move, where the app only needs to act once, on the drop, as with
    `onMove`. The stand-in isn't judged by the sorter in this mode, so it can be any
    object (with a stand-in factory). An item given another key still flies into
    whatever row it gets. Default `DropOrder::Sorter`: as before, for stock sorters
    (by name, by date), where the item lands where the sorter puts it.
  - **Sections.** With a section sorter the gap joins the section it is in under the
    pointer (the one before, the first at the start), as without one, since the app
    decides the section too; `drop_section` says which (`Previous`, `Next`, `Own`), and
    `drop_section` and `drop_position` still answer inside `finish_drop_with`'s
    closure, where the gap is already gone (they read what it was). Switching the mode
    mid-drop moves the gap at once.
  - **Test.** `drop_order_pointer` (`gtk-smth/tests/list_drop.rs`): over a
    `GtkSortListModel` by name, the gap opens under the pointer (the sorter would put
    the stand-in last), follows it with the rows gliding, and the item the app names to
    sort between its neighbours lands in the gap; back to `Sorter` mid-drop the gap goes
    where the sorter puts the stand-in; with a section sorter by first letter, a gap at
    the start of the b section joins the a section (`Previous`) and the item the app
    puts there lands in it. The API is new, so it doesn't build without the change;
    with `drop-order` ignored it fails (`Some(100)`, the sorter's place), and with the
    section sorter judging the join it fails (`Own`).

- **A drop's gap that passes section headers and opens a section of its own**
  (`ListAnimator::set_drop_sections`, `DropSections`; the to-do item "a list view's drop
  gap at the very start of a sectioned list without a section sorter joins the first
  section; there's no way to open a section of its own").
  - **Elsewhere.** No stock toolkit makes a new section from a drop. GTK has no drag
    to reorder in a list view, and its headers aren't items. In a `RecyclerView` the
    headers are items, so with `ItemTouchHelper` a dragged row passes a header like any
    row: on one side it is the last row of the section above, on the other the first of
    the header's section. UIKit's table and collection views take a drop into an
    existing section at an index path; a new section is made by the app, not by the
    drop. Apps that let the user make a section by dragging (a list of to-dos with
    user sections) give it a target of its own.
  - **Before.** Where the pointer places the gap (no sorter, a section model of the
    app's own such as a `GtkFlattenListModel`), a gap at a section's start always joined
    the section above (the first one at the start of the list): the start of any later
    section couldn't be reached, nor a section of its own.
  - **Choice.** Keep `Join` as the default, and add two modes. `Headers`: a header is
    passed like a row, by the middle of the box the pointer holds against the header's
    middle (as against a row's), so both the end of the section above and the start of
    the header's section can be reached, as with header items. `Open`: as `Headers`,
    and the gap opens a section of its own (the model's `Join::Own`, already used when a
    section sorter puts the stand-in in a section of its own, so its header comes from
    the header factory or the stand-in header factory) before the first header's
    middle, and between two sections once the box's middle is past the last row of the
    section above (over that row's far half it still ends that section). A new section
    at the very start is the one place with nothing to join but the first section;
    between sections it is the space between the section above and the next header,
    which only exists once the gap is there. The end of the list stays the end of the
    last section (no zone after the last row that wouldn't take the end of that section
    away). `drop_section` tells the app where to put the item; for `Own` it makes the
    section (a new list in its flatten model, a new section key).
  - **No flip-flop.** All of it is judged against the rows and headers as laid out
    now, with the gap in, as the rows are: the header moves away from the pointer when
    the gap passes it, and a section of its own pushes the next header down, so a still
    pointer keeps its place. The test checks every place again once the rows settle.
  - **Found on the way.** The header was first looked for by its `start`, which GTK
    4.22 leaves as it was after an insert before it (the quirk under "Let GTK know";
    also after a plain insert into a `GtkFlattenListModel`, no drop needed): it is found
    by its item now (the first stand-in when the gap starts the section), its start as a
    fallback.
  - **Test.** `drop_sections` (`gtk-smth/tests/list_drop.rs`): a `GtkFlattenListModel`
    of three lists with headers. `Join` as before (over the first header the first
    section, over the next header the end of the section above); `Headers`: before and
    past a header's middle, back, settled each time, and a drop at a section's start
    that the app puts first in that list; `Open`: a section of its own before the first
    header (a header bound to the stand-in), the first section past it, a drop that the
    app makes a new list for (its header takes the gap's place), and between two
    sections a section of its own, the end of the section above over its last row's far
    half, the next section's start past its header. Every check reads the gap's
    position, `drop_section`, the list model's sections and the bound headers. The API
    is new, so it doesn't build without the change; with the header rule left out it
    fails ("past b's header's middle: the section").
- A list view's drop under a real pointer on X11: `headless.sh -x` runs Xwayland in the
  headless shell, and `drive-board.py` passes there, the drop into the backlog
  included ([the findings](#findings-from-moving-children)). The swipe scripts can't
  run on X11 (no touchpad scrolling through Xwayland).

- **`Resolve::Reveal` no longer makes a frame of the pop late** (the to-do item
  "`Resolve::Reveal` makes one long frame (the list view builds its rows)").
  - **Measured first** (`long-list`, 5000 rows, the page gone on 1000 rows, back with
    `Reveal`; pascal's headless session, GPU; `SMTH_FRAME_LOG=1` with
    `SMTH_OPEN_BENCH`, new: every frame of each navigation by phase, with the rows the
    factory bound). The scroll was done in the update phase of the pop's second frame
    (the layer asks there). That frame: 22–26 ms against 7.5–13.6 without shared
    elements, so the next frame came 29–31 ms later, a missed refresh in the middle
    of the slide, in most pops. In it: `scroll_to` itself binds the 205 rows of the new
    place (3.5 ms), the layout measures and places them (10.5 ms), rendering them
    ~1 ms. In the grid 384 cells: 45–62 ms (layout alone 32 ms). The pop's first two
    frames are libadwaita's heaviest anyway (mapping the page, drawing its text
    again); from the third on a frame is about 1 ms.
  - **Elsewhere.** Android postpones the return transition
    (`postponeEnterTransition`) until the `RecyclerView` has laid out the row to go
    back to, then starts it: the work delays the start, it doesn't drop frames. iOS
    lays the destination out (`layoutIfNeeded`, a `scrollToItem` in `viewWillAppear`)
    in the same run loop turn, before the animation's clock starts.
  - **Built.** libadwaita (1.9, `switch_page`) shows the page that comes (child-visible,
    mapped), gives it the focus back and emits the leaving page's `hiding` before it
    starts its animation, whose start time is read then. The layer watches `hiding` of
    the view's pages; on the way back it asks `resolve` there about the keys the page
    that leaves has alone, and for `Reveal`, `ScrollTo` and `Wait` (the app's own
    scroll) it lays the page out at once (measure and allocate at the view's size,
    where the view puts the lower page in a pop; the view's layout in the first frame
    finds it laid out and leaves it). The rows are bound and placed before the first
    frame, the element pairs with its row in that frame like a row that was built, and
    the answer is kept for the requests of the first frames, so nobody is asked twice.
    Not for a swipe (the page that comes isn't shown yet when it begins), a turn, an
    app's own transition, or a row lost mid-flight: there the scroll waits for a frame
    that left half its refresh free (at most four frames) and is done right after it,
    between frames: the rows are bound in the idle rest of that refresh and laid out in
    the next frame, which has nothing else to do. The focus is libadwaita's as before
    (it gives it back before `hiding`), and an app that scrolls with
    `GTK_LIST_SCROLL_FOCUS` in its handler still has the last word.
  - **After** (two interleaved rounds of five pops each: the longest frame of a pop,
    and the frames of the ten pops that came more than 1.5 refreshes after the one
    before):

    | `long-list`, back with `Reveal` | before | after | late frames | `pop()` takes |
    |---|---|---|---|---|
    | list | 22–24 ms | 8.3–10.5 | 4 → 0 | 1.4 → 23–27 ms |
    | list, right to left | 22–27 | 8.3–10.9 | 7 → 0 | 1.4 → 23–26 |
    | the row as a container | 23–31 | 10–14 | 12 → 2 | 1.4 → 22–25 |
    | list, Cairo | 15–19 | 8.8–11.6 | 0 → 0 | 1.4 → 17–18 |
    | grid | 58–62 | 16–20 | 20 → 7 | 2.7 → 60–62 |

    (A few `pop()`s take 50–60 ms: the first of a run, two with Cairo.) The pop starts
    that much later instead; the frames of the slide keep the refresh. The grid's
    remaining late frames are its first two, 16–20 ms each: libadwaita drawing the
    page's text again (GSK rasterizes the glyphs anew: FreeType through Cairo, sampled
    with gdb), the same without shared elements (`SMTH_OPEN=off`: 25–27 and 15–16 ms);
    the row as a container's two follow a first frame of 13.6–13.8 ms (6.4–6.6 of it
    rendering). The scroll after a
    quiet frame alone (the first step) brought the list to 12–15 ms but left the grid at
    37–42: its layout is longer than a refresh, so only doing it before the pop works.
  - **Tests.** `demos/tests/shared_nav_lists.rs` `reveal_lays_out_before_the_pop`
    (list and grid: asked outside any frame, before the pop's first; the row bound and
    laid out at the start of that frame; flying in every frame, into the row; asked
    once): fails without the change ("asked before the pop's first frame") and with
    the frame wait alone. `gtk-smth/tests/shared_lists.rs`
    `reveal_scrolls_between_frames` (an app's own transition, list and grid: no frame
    binds the rows, they are bound between two frames after the frame that asked):
    fails without the change ("no frame binds the rows"). The `long-list` tour passes
    in the list, the grid, right to left, with reduced motion, with animations off,
    `SMTH_OPEN=row`, Cairo and the stock list view; `drive-long-list.py` with
    `SMTH_OPEN_FAR=1 SMTH_RETURN=reveal` passes in the list, right to left, the grid and
    as a container (the swipe takes the frame wait).
- **`Resolve::Reveal` ahead of the way back: no frame of a swipe lays out rows, and a
  pop starts at once** (the to-do item "A swipe back with `Resolve::Reveal` still lays
  out the rows in a frame of the swipe"; pascal's headless session, GPU, 1280×800).
  - **Method.** `drive-long-list.py` got `SMTH_SWIPES=n` (n full swipes with real
    simulated fingers, the demo opening a row again after each, 3 and 1003 in turn) and
    the probe `SMTH_FRAME_LOG=1` (every frame of each swipe by phase, with the rows the
    factory bound); `SMTH_OPEN=off` gives the same swipes without shared elements. The
    open bench now goes back 350 ms after the page went on (`SMTH_STEP_GAP`, `0` for
    the old same-turn case), so a person's pause is in it for both builds. A scratch
    program timed the pieces by hand (a grid of the demo's cells, 5000 items, scrolled
    1000 rows on, `scroll_to` and the page's measure and allocate called directly).
    `perf` is closed to users here (`perf_event_paranoid` 4) and gdb can only attach
    to its own children, so nothing finer than that.
  - **Where the grid's frame went** (the frame after a quiet one in which the swipe
    scrolled the list; 384–385 cells; one core busy so the clock stays up): 52.5–62.4
    ms (median 56.6), of it layout 42.7–51.7 (GtkGridView measuring and placing the
    cells), update 5.0–6.0 (the cells' elements registering as they map, the layer
    pairing the row) and paint ~5. The binding itself (`scroll_to`: 384 cells bound to
    new items) was between frames: 4–14 ms in the scratch program (205 rows of the
    list: 2 ms). Measured apart at idle (clock low, so ×1.5–2): the grid page's layout
    76–81 ms cold, of which measuring the cells' widths alone 68 ms and their heights at
    the column's width 20 ms (each cell is a header box and a two-line wrapping label:
    a wrapping label's width is the expensive part); the list's layout 18–22 ms (rows'
    widths 16, heights 4). All GTK's work for widgets that show new items: what a
    `scroll_to` of that distance costs with no layer at all. A frame can't hold it, and
    it can't be split into frames (the list shows the new place once it is laid out).
  - **Why a swipe couldn't do it before.** libadwaita 1.9.1 (`adw-swipe-tracker.c`,
    `adw-navigation-view.c`, read for this): a touchpad swipe's `prepare` and
    `begin-swipe` come from the same scroll event, and `begin_swipe_cb` emits the
    leaving page's `hiding` *before* it makes the page that comes child-visible; the
    first frame follows. So there is no moment between "a swipe is coming" and its first
    frame, and the page isn't shown at `hiding`.
  - **Built.** The page that comes can be made ready *before* any way back begins:
    while the view rests on a page (once it has come to rest, and again when the
    registry changes: the page went on to another item), the layer looks, in an idle of
    low priority, for keys with an item that the page has alone whose item a list view
    on the page under it (the previous page of `navigation-stack`, hidden: not mapped,
    not child-visible) has in its model with no row built (the hidden page's elements
    aren't registered, so its widgets are walked). It asks `resolve` about them; for
    `Reveal`, `ScrollTo` or `Wait` it scrolls that list and lays the hidden page out at
    the view's size (measure and allocate: GTK allocates a child-invisible widget, and
    the view's own layout later finds it laid out at that size and leaves it). When a
    swipe or pop then shows the page, the row is built and its element registers on
    map: the key is on both pages and pairs like a row that was there all along; no row
    is bound or measured on the way back. The answer is kept for the first way back from
    the page (so it is still asked once per way back), except `Wait`, which is asked
    again then (what the app does for it, such as a scroll that takes the focus, is for
    the page that is shown: `focus_after_the_return` failed until that). A page shown
    again is asked again. The `hiding` path and the frame wait stay for a way back that
    comes before the page has rested (a pop in the same turn of the main loop as the
    change: `reveal_lays_out_before_the_pop` now tests exactly that). What changes for
    an app: `resolve` is called earlier, at rest, and its list is scrolled while hidden
    (it sees the new scroll position from then on); nothing changes on screen except
    that a swipe shows the list at the row from its first frame instead of jumping
    there a few frames in.
  - **After**, swipes (three interleaved rounds of four full swipes per build, one core
    busy; a late frame is one that came more than 25 ms after the one before):

    | `long-list`, swipe back with `Reveal` | before | after |
    |---|---|---|
    | grid, the frame that lays out the rows | 52.5–62.4 ms (median 56.6), layout 42.7–51.7 | none: no row bound in any frame of the swipe |
    | grid, longest frame after the first two | 52.5–62.4 | 21.8–25.6 (the frame it is let go in, libadwaita's) |
    | grid, late frames per swipe | 4–5 | 2–3 |
    | list, the frame that lays out the rows | 16.1–17.6, layout 14.2–15.5 | none |
    | list, longest frame after the first two | 16.1–17.6 | 10.4–12.2 |
    | list, late frames per swipe | 1–3 | 0–1 |

    (The first swipe of a before-run found the list already scrolled by the swipe that
    was let go early, and is left out.) The idle machine shows the same: grid 43.8–61.4
    → nothing, list 14.4–24.0 → nothing. The grid's remaining late frames are
    libadwaita's own, the same with `SMTH_OPEN=off`: its first two frames (21–26 and
    ~20 ms with a core busy, 19 and 15–16 ms on the idle machine, mostly the update
    phase) and the frame the swipe is let go in (22–26 ms with a core busy; 41–45 ms on
    the idle machine, update phase). Accessibility isn't it (`GTK_A11Y=none` the same);
    what it is needs a profiler.
  - **After**, pops (the open bench, back 350 ms after the page went on 1000 rows;
    three interleaved rounds of six pops per build, one core busy):

    | `long-list`, pop with `Reveal` | `pop()` before | `pop()` after | longest frame before | after | late frames |
    |---|---|---|---|---|---|
    | grid | 51.3–71.3 ms (median 57.4) | 1.1–1.3 | 5.2–8.5 | 6.1–9.0 | 0–1 → 0 |
    | list | 19.6–22.2 (20.6) | 0.6–0.9 | 2.9–4.8 | 3.4–6.0 | 0 → 0 |

    So the pop start delay of the `hiding` approach (17–62 ms in its findings) is gone
    for grids and lists when the page has rested before the pop; a same-turn pop keeps
    it. On the idle machine `pop()` went 44.5–84.1 → 1.2–3.1 ms (grid) and 19.7–88.1 →
    0.6–1.9 (list), but the pop's first frame in the grid is then 17–22 ms instead of
    5–6: the CPU's clock is low after an idle moment, where before `pop()` had just run
    50 ms of work that raised it (every phase of the frame is ~3× slower, and so is the
    next frame). That is the stock pop's cost on a low clock: the same bench without
    shared elements (`SMTH_OPEN=off`, idle) has first frames up to 15.9–16.9 ms and one
    late frame in six pops, after the change 9.1–21.4 and 0–1. Worth re-checking on the
    ThinkPad.
  - **The cost moved, not removed.** The binding and layout now run in idle time while
    the page rests: 40–80 ms of the grid's, right after the page goes on to another item
    (or after a push ends with the row gone). It waits for flights to land and for the
    view to rest, and runs at a priority below GTK's frames, but an animation of the
    app's own on the shown page at that moment could lose a frame or two.
  - **Tests.** `demos/tests/shared_nav_lists.rs` `reveal_ahead_of_the_way_back` (list
    and grid, there and back again: asked once, outside any frame, while the page rests;
    the hidden page's list scrolled and laid out at the view's size before any way
    back; no row bound anew in any frame of the pop; flying into the row in every
    frame; not asked again; a page shown again asked anew): fails without the change
    ("timed out waiting for the row built on the page under"). The probe's check for
    `Reveal` now wants the row as the target in every frame of the swipe, not only the
    last. `drive-long-list.py` with `SMTH_OPEN_FAR=1 SMTH_RETURN=reveal` passes in the
    list and the grid (every run above: 24 full swipes and 6 let go early each). In one
    of seven runs of the whole file `interrupted_once_and_twice` missed by one late
    frame at its turn (66 ms); it passed in the other six and four times alone.
- **The two small costs re-checked on an idle machine** (the to-do item "re-check the
  possible ~2 % `tiles-prototype` cost of the curve enum and the possible ~1 % of the
  tab-strip interface hooks"): both noise, +0.03 ms on GPU in 5 of 9 rounds each; see
  "Findings from re-checking two small costs".

## Findings from flights into and out of a list view

Items moving between a stock list view run by `ListAnimator` and an `AnimatedContainer`
(both ways), and between two such lists, fly as between two containers. What it took:

**Out of a list.** The row widget is the list view's and is recycled, so nothing in it
says which item it showed a moment later, and `Departure::capture` of a widget in it
knows nothing of the list's own glide or the picture the list leaves. The animator
already notes, before the list view hears of a change, where every drawn row is (and
takes its picture); for every item a change takes out whose row is drawn, it leaves a
departure keyed by the item (its box in the window, the glide's speed, how far it had
faded in). Only rows that are drawn: a filter change can take out thousands of items.
`ListAnimator::departure(&item)` gives one for an item that appears elsewhere as a new
object or widget (relm4's `TypedListView` wraps every value anew, so a move between two
typed views always goes this way). `Departure`'s source became the container *or* the
list (`Source`): a receiver that flies the item takes the source's fading picture away
(`take_source_picture`); for a list that marks the item so that, when the list lays out
the change in the next frame, it makes no picture of the gone row, and it gives the
picture of the row to the receiver.

**Into a list.** The animator takes the departure waiting for an item its model gains
(`claim_any`, one pass over the waiting departures for a whole change), or the one
`arrive_with` gives. GTK only lets a widget draw its own children, so the animator can't
draw the list view's row above the scrolled window while the list view draws it as well.
What works: put the row aside, out of every clip (its allocation translated 65536 px to
the left, a power of two so that moving it back is exact in floats; nothing of it shows
inside the list's clip), and draw it ourselves with
`gtk_widget_snapshot_child(list, row, …)`, which any code may call for a child of a
widget: it appends the row's render node (cached by GTK while the row doesn't change)
under our own transform. So the row in flight is the real row,
selection background, focus ring and all, drawn once. Its opacity can't be used to hide
it at its place: `gtk_widget_snapshot` draws nothing for a widget at opacity 0, our
call included. Each frame's drawing is kept as a paintable (`GtkSnapshot::to_paintable`,
no rendering), the picture to fly on with if the row goes. The flight's box is in
content coordinates (list coordinates plus the scroll position), so scrolling moves it
with the rows, like a container's flight in a scrolled container; it is drawn at the
row's own size, cut to the box growing from where it left (a card into a narrower row;
other size modes since 2026-12-09, see "Done: closed from the to-do list on 2026-12-09").
The list view rebuilds rows on scrolling and resets their allocation; the animator puts
the row aside again in the same frame (as it puts its glide offsets back).

**Targets that aren't there.** A row that isn't laid out (far down the list) has no
widget; the item's position after the change and the rows that are there say where it
is (`Lattice`, as for shared elements), and the item flies to just outside the edge on
that side (`resolve::edge_place`, the same as a shared element's `Resolve::Auto`), drawn
from the picture the source gave, cut off by the list's visible part, and is gone; when
the row appears on the way (the list view built it), the flight heads for it. A row
scrolled away or recycled mid-flight: the same, from its last drawing. Without the edge
the flight would head for the row's real place thousands of pixels away (the test
catches that). Without a position or a picture there is nothing to draw: it fades out.

**Sent on mid-flight.** A departure from a list takes the flight's box and speed when the
item is still flying in, and one from a container its slot as before; a flight drawn
outside the list counts as seen.

**Frames.** The arrival is started in the layout pass after the change (the animator's
allocation runs right after the list view's), before the frame is drawn: the row is
never drawn at its place first, and the first frame already has the flight. It lands
when its springs settle (on a timed curve, one frame's step before the row; the row in
place is the next step). The tests check every frame (one flight in the layer, the row
put aside, no picture left where it was); `board`'s tour does the same on every painted
frame, with a model, right to left, at reduced motion and on timed curves.

**Limits.** A row put aside has its allocation 65536 px to the left while it flies (a
few hundred milliseconds), so its accessible bounds should be there too (not checked
over AT-SPI); a container's flying child reports its moving box. The order matters as between containers: remove first, then
insert, in one main loop turn. A drop with a live gap over a list came later
(`ListAnimator::begin_drop`, in "Done: closed from the to-do list on 2026-12-09"); before
it, a drop flew from where it was let go with `Departure::from_bounds` + `expect`, which
still works.

**Tests that fail if a piece is undone** (`gtk-smth/tests/list_moves.rs`, checked by
mutating the code): no putting aside (the row is drawn at its place too, frame 1), no
departures left by the list (the column doesn't fly the item), the list's picture kept
(a picture left in the list), no edge target after the row went (it ends thousands of
pixels beyond the edge).

## Findings from re-checking two small costs

On 2026-12-10, the two possible costs left in Deferred: ~2 % (~0.1 ms) for the curve
enum in `tiles-prototype` and ~1 % for the tab strip's interface hooks. The commits the
earlier findings name were rewritten when the repo moved; the same trees are 756410a
(b0763f0, before the timed curves) and 6e12869 (aec4c82, before the tab strip). After:
58e9b8c (the end of the timed-curves round) and 39385c8 (the tab strip's hooks with the
lazy decorations context). Each built in its own worktree, same toolchain (Rust 1.99.1),
release profile and `Cargo.lock` dependencies; `tiles-prototype` with `SMTH_SEED=7
SMTH_BENCH=6` (`PROTO_*` for the two older ones), system Pango, each run in its own
`headless.sh` shell, rounds interleaved with the order reversed every other round, and
before each run a wait until the 1-minute load average is below 2 (8 threads). No VM and
nothing compiling; the load before the runs was 0.9–2.0, the benchmark's own shells. CPU
ms per frame, median (min–max), 9 rounds:

| | GPU | Cairo |
|---|---|---|
| 756410a, before the curves | 5.79 (5.40–5.92) | 18.42 (16.60–22.54) |
| 58e9b8c, after | 5.85 (5.24–5.90) | 18.63 (16.56–21.57) |
| after − before, per round | +0.03 (−0.16…+0.13), higher in 5 of 9 | −0.54 (−2.14…+1.89), 4 of 9 |
| 6e12869, before the hooks | 5.75 (5.40–5.86) | 18.76 (16.75–19.94) |
| 39385c8, after | 5.74 (5.59–5.96) | 18.75 (16.64–20.25) |
| after − before, per round | +0.03 (−0.16…+0.24), higher in 5 of 9 | −0.01 (−1.17…+2.73), 4 of 9 |

- **Both are noise.** On GPU each difference is +0.03 ms with after higher in 5 of 9
  rounds, well inside the spread; the snapshot time per frame doesn't move either
  (+0.01 and 0.00). Cairo spreads by ±2 ms between rounds, too much to see 0.1 ms; it
  shows no sign of a cost either. Nothing to fix.
- **Today's HEAD (db81756) is not comparable as built.** Its bench reads 6.26–6.33 on GPU,
  0.5 ms above both after commits in every round. Bisected: the library is not it (the
  39385c8 demo built against today's library: +0.08, −0.10…+0.27, higher in 4 of 7); the
  step comes with the demo commit 770e81b, which moved the CPU time from
  `/proc/thread-self/schedstat` to `CLOCK_THREAD_CPUTIME_ID`. Not the snapshot meter nor
  the per-phase handlers (taking each out changed nothing). The new clock reads ~0.35 ms
  a frame more on the same work: CPU figures for this bench before 770e81b (2026-12-04)
  and after it can't be compared directly.
- **HEAD against the after commits, with the old clock** (HEAD built with the `/proc`
  reading put back; 9 rounds):

| | GPU | Cairo |
|---|---|---|
| 58e9b8c | 5.88 (5.74–6.27) | 18.40 (17.64–20.10) |
| 39385c8 | 5.84 (5.73–6.11) | 19.28 (17.14–20.08) |
| db81756, old clock | 5.98 (5.80–6.41) | 16.46 (15.76–18.17) |
| db81756, as built | 6.33 (6.14–6.78) | 17.43 (16.02–18.93) |

  On GPU HEAD is +0.18 (−0.17…+0.53, higher in 8 of 9) over 58e9b8c and +0.19
  (0.00…+0.40, 7 of 9) over 39385c8, with the same clock. Part of that may be the demo's
  own newer measuring (with the old clock, five more `/proc` reads a frame for the phases
  and the meter; not measured apart); the library alone, under the old demo, was +0.08
  and not resolved. A week of library work for at most ~0.1–0.2 ms a frame here. On Cairo HEAD is 2–3 ms
  faster (0 of 9 rounds slower), from the software rendering work since.

## Findings from drawing scaled children from textures

On 2026-12-10, the open item "a live child scaled with much text costs rendering". A
child moving in `scale` (an `AnimatedContainer`'s, or a row flying into a list) is now
drawn from a texture of its own drawing while it is scaled, rendered again when the
drawing changes, and live once it settles.

**Where the cost was.** Sampled with gdb in the headless shell (`perf` is blocked; the
process let itself be traced with `prctl(PR_SET_PTRACER)` from an `LD_PRELOAD`, nothing
changed on the system; GTK 4.22.4 has no debug symbols on Ubuntu's debuginfod, so the
samples are split by library and by the functions that have symbols). `expensive` in
`scale`, 150 samples each:
- GPU (Vulkan): 78 of 150 samples busy, 77 of them in `gsk_renderer_render`, 35 of those
  in glyph work: FreeType loading and hinting glyphs (`FT_Load_Glyph`, the autohinter)
  under Cairo's and Pango's glyph extents. GSK's glyph cache is keyed by the exact scale
  (`gsk_gpu_cached_glyph_lookup`: font, glyph, subpixel position, `scale`; the scale is
  the largest of the two axes of the transform), and a new scale reloads the font at it
  (`gsk_reload_font`), so every glyph misses in every frame of a scale animation, is
  rasterized again and uploaded. The rest of the render samples are GTK and the Vulkan
  driver drawing them. In `clip`, 5 of 150 busy.
- Cairo: 122 of 150 busy, 55 in `cairo_show_glyphs` (21 of them in FreeType loading
  glyphs: a new scaled font for each new matrix), 24 in pixman compositing.
- Transform nodes of any kind don't help on the GPU: a 3D or unknown transform still
  takes the scale out of the transform for the glyphs. GSK caches nothing across frames
  but textures (by `GdkTexture`) and glyphs; no render node cache.

**The fix** (`scaled_cache.rs`). GTK keeps a widget's render node until it draws again,
so that node is the key. The child's drawing is rendered into a texture at a zoom from a
few fixed steps (powers of 4/3, at least as large as the scale it is drawn at, with 2 %
of room both ways so a spring settling near a step doesn't render it again), so it is
always drawn at between three quarters of its size and its size: sharp, and on Cairo
with the cheap bilinear filter, not the convolution below three quarters. Its glyphs
are drawn at the same zoom every time, so they come from the cache from the second
flight on. A new node is rendered in the frame it shows (GPU), so content changes show
at once; with the Cairo renderer a texture costs about as much as drawing the child once,
so a new drawing is drawn live in its frame and rendered once it holds still (as the
moving children's images there), and only what is seen (no margin). With a GPU renderer
a margin of a quarter around what is seen, so a long document moving in view isn't
rendered again every few frames. Once the scale is within 0.1 % of 1 and when it settles,
the child is drawn live: as sharp as at rest, the same pixels as before (checked). With
Cairo the texture is an image surface in a Cairo node, as for the moving children's
images (a texture node would be copied on every draw).

Tried and dropped, `expensive` with a bar drawn anew in every frame (`SMTH_TICK=1`), one
run each: on the GPU, drawing live when the drawing changed in two frames in a row
(11.2 ms a frame) against a texture for every new drawing (9.1; live 15.5): the texture
wins even then, as its glyphs are cached. On Cairo a texture for every new drawing cost
42 ms against 22 live, and rendering on the first sight of a drawing with a margin made
the first frames of a move long (four documents rendered in one frame); held-still only
and no margin is as fast as live then and faster otherwise.

**The look.** On the way the text is the texture scaled, not hinted again at each scale:
a little softer. Against drawing the same frame live, the mean difference over a card of
text is 2–9 of 255 a channel (no offset: no shift of a pixel brings it closer; it is the
glyphs' hinting at the texture's zoom). That is what a layer scaled on other platforms
does: Android's hardware layers (`View.setLayerType`, `ViewPropertyAnimator.withLayer`,
recommended for scale animations) and Core Animation's layers draw their contents as a
bitmap under the transform and draw anew when the animation ends. So it is the
documented behaviour, not an option; `move-as-picture` stays for content that may be
frozen while it moves. At rest it is drawn live, so it is as sharp as before.

**Numbers.** This machine's headless session (Intel GPU, Vulkan), 3 interleaved rounds
(the order reversed every other round, a wait for a load average below 2 before each
run; one run of the first round's GPU `expensive` had another process beside it, 26 ms:
the medians leave it out). Before is the commit before (2be2b09), built the same way. CPU
ms per frame, median (the three rounds):

| | GPU before | GPU after | Cairo before | Cairo after |
|---|---|---|---|---|
| `board` backlog, `scale` (`SMTH_BACKLOG_BENCH=12`) | 4.16 (3.40, 4.16, 4.34) | 2.71 (1.95, 2.82, 2.71) | 5.40 (5.40, 5.45, 5.31) | 5.23 (5.00, 5.23, 5.32) |
| the same, `clip` / `scale` as picture | | 2.38 / 2.29 | | 4.94 / 5.60 |
| `expensive`, `scale` (`SMTH_BENCH=6`) | 16.03 (26.1, 16.03, 15.06) | 6.05 (7.55, 6.05, 5.92) | 21.32 (21.24, 21.67, 21.32) | 14.98 (14.98, 14.93, 15.04) |
| `expensive`, `scale`, a bar drawn anew every frame (`SMTH_TICK=1`; before: `SMTH_SCALED_CACHE=0`) | 15.96 | 9.50 (16.34, 9.50, 8.97) | 21.86 | 22.01 (22.01, 21.89, 22.12) |
| `tiles-prototype`, `scale` (`SMTH_SEED=7 SMTH_BENCH=6`) | 9.32 (8.32, 9.48, 9.32) | 4.73 (4.71, 4.73, 4.92) | 17.95 (17.95, 17.59, 18.23) | 16.34 (16.92, 16.34, 15.81) |

- On the GPU `scale` in the board's backlog is now +14 % over `clip` (was +75 %), and
  `expensive` and `tiles-prototype` take less than half the CPU a frame; frames
  dropped in `expensive` 39–45 against 71–74 a run.
- On Cairo it helps where children hold still on the way (`expensive` −30 %); the board's
  rows are small (−3 %). In `tiles-prototype` the CPU a frame is lower but a few more
  frames were dropped (99–112 against 94–101 a run): a texture rendered with Cairo makes
  that frame longer. Content that changes in every frame is drawn live as before.
- The benches print how many frames were drawn from a texture kept, how many textures
  were rendered and how many drawn live (`expensive` on the GPU: about 480 kept, 44
  rendered in 270 frames for four documents and a card; most of the live ones are
  documents out of view, which cost nothing to draw).

**Tests** (`gtk-smth/tests/scaled_text.rs`, run with the GPU renderer and again with
Cairo): drawn from one texture per card on the way (no text node), within 12 of 255 a
channel of the same frame drawn live, few textures (not one a frame), new content shown
in the frame it comes (a new texture, or live with Cairo) and from textures again after,
settled the same pixels and nodes as drawn live, the switch for measuring
(`__private::set_scaled_cache`). Mutating the key (a new drawing not seen) fails the
new-content check. `list_sizes.rs`'s `scale` checks that a row flying in is drawn from a
texture while scaled, a new one in the frame its label changes, live at a scale of 1.
The `board` tour (also with a model, right to left, reduced motion, timed, Cairo) and
`tiles-prototype`'s fade and hide tours pass.

## Findings from rendering scaled children between frames with Cairo

On 2026-12-10, the open item left by the scaled-children textures (above): with the Cairo
renderer, rendering a texture made its frame longer, and `tiles-prototype` in `scale`
dropped more frames with the cache than without it.

**Measuring the tail.** The demos' frame stats now print the tail of the frame times
(median, 95th and 99th percentile, longest, frames longer than a refresh; wall clock from
the update phase to the end of painting, and the CPU at the same points). Three cases in
`scale` (`tiles-prototype` `SMTH_SEED=7 SMTH_BENCH=6`, the board's backlog
`SMTH_BACKLOG_BENCH=12`, `expensive` `SMTH_BENCH=6`, and `expensive` with `SMTH_TICK=1`),
the GPU (Vulkan, Intel) and Cairo, with the cache (the build before, 9231f64), without it
(`SMTH_SCALED_CACHE=0`), and this change, in 3 interleaved rounds (the order reversed
every other round, a wait for a load average below 2 before each run). Before, with Cairo
the cache's renders were spikes: in `tiles-prototype` 34 cards start moving at once, and
in the next frame each one that held still rendered its texture inside the frame (up to
345 ms); in `expensive` a document's texture took 50–100 ms.

**Where the time goes.** Timed one by one, a Cairo render costs 7–110 ns a pixel, and
one band of a card costs 3–15 ms whatever its height: GSK's Cairo drawing of an outset
shadow blurs the whole shadow for any clip, and a card has three. Text is drawn whole
per text node, clipped or not, so a band is drawn from the node culled to it (the
nodes outside left out). The frame clock's frame time is not when the next frame starts:
the next frame's drawing starts 14–16 ms before the drawn frame's predicted presentation
time, with light frames and heavy ones (the next frame starts about a refresh after
the frame time with light frames, and right at it with heavy ones). In
`tiles-prototype` with Cairo the frames are full: the moment after a frame comes 1–2 ms
before the next one starts.

**The fix** (`scaled_cache.rs`). With Cairo a texture is never rendered inside a frame.
The child is drawn live, as without the cache, and its texture is rendered in an idle
after the frame, in bands of rows, only while the predicted cost fits before the next
frame (its predicted start, less 2 ms). The cost is predicted on the high side from what
earlier bands cost: per pixel of the band, and per child per pixel of the whole texture
(the part drawn whole, like the shadows), as high marks that come down slowly. A texture
not done goes on after the next frame. It is rendered at the zoom for the scale it will
be at when done (the frames it takes, from the costs and the time between frames seen).
One not done after 8 frames is dropped and that child is drawn live for 32 frames
before another is started, so a large child in full frames wastes little; the next zoom
is rendered ahead while one is drawn, so crossing a step needs no live frame. A drawing that changed before
its texture was drawn twice in a row is only rendered once it held still a frame. The
look rules stay: new content shows in the frame it comes (live), and the child is live
once it settles. With a GPU renderer nothing changed.

Tried and dropped: a whole texture per idle (no bands): the cards' textures took longer
than the time between frames, so none was ever done; bands without culling: each band
cost as much as the whole card; a guess of the next frame from the frame clock's beat:
wrong by a refresh with light frames, and the test's own checks between frames made it
render into the next frame; an average of the costs: shadows' costs vary 3x with the
card's size and GSK's shadow cache, so averages ran over by up to 25 ms; not starting a
texture the costs said would take more than 8 frames: after slow frames the measured
time between frames stayed near nothing, as nothing ran to measure it again.

**Numbers** (ms; dropped frames and frames over 16.7 ms a run, the three rounds; p95,
p99 and longest frame the range over the rounds, CPU a frame the median; Cairo and the GPU
measured in separate sets of rounds, the GPU before the last change to the Cairo path):

| | | dropped | over 16.7 | p95 | p99 | max | CPU a frame |
|---|---|---|---|---|---|---|---|
| `tiles-prototype`, Cairo | before | 78, 77, 81 | 61, 58, 61 | 36–37 | 101–129 | 256–262 | 14.4 |
| | no cache | 67, 63, 61 | 114, 109, 111 | 33–34 | 36–37 | 43–45 | 14.5 |
| | after | 63, 63, 63 | 103, 116, 112 | 33–34 | 35–38 | 45–46 | 14.4 |
| `expensive`, Cairo | before | 60, 62, 61 | 42, 39, 41 | 50–51 | 103–106 | 112–114 | 12.6 |
| | no cache | 67, 61, 63 | 92, 92, 90 | 29–31 | 63–65 | 66–69 | 17.2 |
| | after | 63, 71, 59 | 90, 89, 93 | 28–31 | 62–65 | 63–75 | 17.1 |
| `expensive`, `SMTH_TICK=1`, Cairo | before | 69, 73, 66 | 87, 89, 93 | 29–31 | 63–68 | 67–69 | 17.7 |
| | no cache | 67, 65, 70 | 90, 91, 88 | 29–30 | 64–66 | 64–67 | 17.5 |
| | after | 68, 72, 69 | 90, 91, 88 | 30 | 64–67 | 65–68 | 17.9 |
| board backlog, Cairo | before | 0, 0, 0 | 6, 8, 6 | 11–12 | 18 | 18–19 | 5.6 |
| | no cache | 0, 0, 1 | 7, 8, 8 | 12 | 18 | 18–19 | 5.8 |
| | after | 2, 1, 0 | 8, 6, 7 | 11–12 | 18 | 19 | 5.5 |
| `tiles-prototype`, GPU | before | 29, 36, 38 | 22, 23, 27 | 20–29 | 59–61 | 64–85 | 6.0 |
| | no cache | 37, 35, 34 | 30, 27, 22 | 18–19 | 33–38 | 44 | 9.0 |
| | after | 42, 36, 37 | 30, 28, 27 | 22–27 | 61–62 | 83–89 | 5.9 |
| `expensive`, GPU | before | 33, 37, 44 | 25, 29, 37 | 22–25 | 52–57 | 64–69 | 5.9 |
| | no cache | 59, 59, 60 | 41, 43, 37 | 32–41 | 83–93 | 89–147 | 13.4 |
| | after | 40, 41, 37 | 31, 33, 29 | 22–25 | 60–62 | 66–68 | 5.9 |
| board backlog, GPU | before | 1, 0, 1 | 0, 0, 0 | 5 | 6 | 7–9 | 3.0 |
| | no cache | 1, 0, 0 | 0, 0, 0 | 6 | 9 | 11 | 4.6 |
| | after | 0, 0, 0 | 0, 0, 0 | 5 | 6 | 8–10 | 3.1 |

(`expensive` with `SMTH_TICK=1` on the GPU: before 25–30 dropped, no cache 57–62,
after 25–30.)

- With Cairo the cache no longer drops more frames than drawing live (as many within
  the rounds' spread: 189 against 191 in `tiles-prototype`'s three runs, 193 against 191
  in `expensive`'s), and its tail is that of drawing live (the 99th percentile in
  `tiles-prototype` 35–38 ms, was 101–129). The CPU a frame is that of drawing live
  too: in `tiles-prototype` and `expensive` the frames leave next to no time to render
  a texture between them (1–6 textures in a run, 0–2 in `expensive`, and 10–40 ms of
  bands a run spent on textures dropped unfinished), so the children are drawn live.
  The board's rows are drawn from textures (26 rendered between frames a run, 3 ms in
  all, about 200 frames from them). The gain the cache had in `expensive` with Cairo
  (CPU 17.2 → 12.6) came with frames of 110 ms; it is given up.
- Content that changes in every frame (`SMTH_TICK=1`) is drawn live with Cairo, as
  before and as without the cache: a texture for each new drawing costs more than drawing
  it, and the frames leave no time.
- On the GPU nothing changed (the same as before, within the rounds' spread). Its tail
  in `tiles-prototype` is longer with the cache than without it (99th percentile 60
  against 37 ms, the frames where many textures are rendered at once, at a new zoom),
  though fewer frames were dropped in `expensive` and as many in `tiles-prototype`.

**Tests** (`gtk-smth/tests/scaled_text.rs`): with Cairo every frame on the way draws each
card from a texture or live, close to the live drawing (on the GPU from textures in every
frame, none rendered between frames); `cairo_textures_between_frames`: with nothing
checked between the frames (the checks take the time the textures are rendered in), the
cards are drawn from textures, live in the frame new content comes, from textures of it
after, every texture rendered between frames; `no_render_without_time`: with frames that
sleep until a millisecond before the next frame's start, nothing is rendered, the renders
are put off and the cards drawn live, and textures come again once there is time. A unit
test checks the culling of a band. Six runs of the Cairo tests in a row pass. The
`board` tour (also with a model, right to left, reduced motion, timed, Cairo) and
`tiles-prototype`'s fade and hide tours (plain and Cairo) pass.

## Findings from batching scaled children's GPU textures

On 2026-12-10, the item left open above: on the GPU, `tiles-prototype` in `scale` had a
longer tail with the scaled children's textures than drawn live.

**Where the time went.** Each texture was rendered in the frame that needed it, one
`render_texture` a child. Timed one by one, a GPU render costs 1.5–3 ms whatever its
size (26 k to 670 k pixels; about 5 ns a pixel on top), and 10–30 ms now and then: GTK
waits for the GPU to finish it (it returns a dmabuf texture). The very first render of a
run costs about 26–30 ms. When 34 cards start moving or cross a zoom step together, each
renders in the same frame: 60–85 ms frames.

**The fix** (`scaled_cache.rs`). With a GPU renderer the textures are rendered after the
frame, in an idle as with Cairo, all in one render: one texture with each child in its
part of it (shelves 4096 pixels wide, 2 empty pixels between them), each child drawn
from its part (a clip over the whole texture; a texture node when it is alone). The
children that want one: those that will have no texture for the scale they get to in
their next frame, then those whose scale gets to the next zoom within 3 frames. As many
as the time before the next frame allows (its predicted start, less 2 ms), by a cost
guess fitted to the renders timed (a straight line in pixels, the older renders counting
less, and a margin above it that is a high mark of how far renders went over it). A
child with no texture for its zoom yet is drawn from its texture at the zoom next to it
(a step too small or too large for a frame or two), or live. Inside a frame a texture is
rendered only for new content (shown from a texture in the frame it comes; live, as
shown, in a frame after one where children waited) and for a child that waited 8 frames
(the first render of a frame always, others in the same render as a 4 ms budget allows).
A drawing that changes in every frame is not rendered between frames (as with Cairo).
The rules stay: new content shows in the frame it comes, live once settled.

Tried and dropped: a budget for renders inside the frame alone (one render each, the
rest from the next zoom or live): p99 45, as the renders still cost 2–3 ms each; batches
inside the frame of all that want one: fewer renders (72 against 130 a run) but 10–40 ms
each; the cost guess as high marks of a fixed part and a part per pixel: noisy renders
kept it so high that batches held one child; a guess that only comes down when a render
is timed: after the first render (26 ms) nothing fit between frames again, so nothing
was rendered and the CPU went back to that of drawing live; the guess now comes down a
tenth each time a render is put off. More time kept free before the next frame (6 ms)
and no renders between frames at all (inside a frame after waiting only) changed
nothing in the tail (99th percentile 39–44 and 44–46), so it is not the renders between
frames that make it.

**Numbers.** This machine's headless session (Intel GPU, Vulkan), 3 interleaved rounds
(the order reversed every other round, a wait for a load average below 2 before each
run). Before is 26df10d; no cache is the same build with `SMTH_SCALED_CACHE=0`. Dropped
frames and frames over 16.7 ms a run; median, p95, p99 and longest frame the range over
the rounds (ms); CPU a frame the median.

| | | dropped | over 16.7 | p50 | p95 | p99 | max | CPU a frame |
|---|---|---|---|---|---|---|---|---|
| `tiles-prototype` | before | 36, 32, 29 | 25, 30, 22 | 2.4–2.8 | 20–22 | 44–54 | 66–85 | 5.3 |
| | no cache | 64, 60, 56 | 61, 47, 50 | 9.2–9.3 | 23–24 | 28–35 | 36–47 | 10.5 |
| | after | 30, 28, 33 | 18, 18, 18 | 3.3–3.9 | 17 | 37–41 | 50–62 | 6.1 |
| `expensive` | before | 39, 43, 40 | 18, 27, 23 | 1.3–1.7 | 22–25 | 69–73 | 78–85 | 5.9 |
| | no cache | 82, 81, 81 | 57, 53, 60 | 12.2–12.4 | 44–60 | 86–104 | 93–122 | 16.4 |
| | after | 40, 47, 40 | 22, 31, 24 | 1.8–1.9 | 23–24 | 59–63 | 65–75 | 6.9 |
| `expensive`, `SMTH_TICK=1` | before | 37, 32, 33 | 22, 19, 20 | 9.6–9.9 | 20–22 | 69–73 | 76–86 | 9.6 |
| | no cache | 82, 96, 75 | 57, 76, 54 | 12.4–14.2 | 43–61 | 82–100 | 91–109 | 17.2 |
| | after | 37, 35, 43 | 22, 20, 23 | 9.0–9.1 | 21–22 | 60–62 | 66–127 | 11.1 |
| board backlog | before | 0, 0, 3 | 0, 0, 1 | 1.6–2.8 | 4–6 | 5–7 | 9–32 | 2.1 |
| | no cache | 0, 0, 0 | 0, 0, 0 | 2.1–3.3 | 6–7 | 7–10 | 10–12 | 3.1 |
| | after | 0, 0, 0 | 0, 0, 0 | 1.5–1.8 | 3–5 | 5–6 | 6–8 | 2.1 |

(`tiles-prototype` `SMTH_SEED=7 SMTH_BENCH=6`, `expensive` `SMTH_BENCH=6`, the board's
backlog `SMTH_BACKLOG_BENCH=12`, all in `scale`. The first set of rounds, before the
change, gave the same picture: `tiles-prototype` p99 60–72 with the cache, 29–37
without; `expensive` 55–61 and 77–97.)

- `tiles-prototype`: the 99th percentile 37–41 ms (was 44–54), the longest frame 50–62
  (was 66–85), frames over 16.7 ms 18 a run (was 22–30) and dropped frames 28–33 (was
  29–36), at the CPU of before within 1 ms. Against drawing live it drops half as many
  frames and has a third as many over 16.7 ms, but its 99th percentile and longest
  frame are still longer (28–35 and 36–47 live): left open. Its long frames are layout
  changes where all 34 cards start moving at once, drawn live (they had no texture at
  rest), as without the cache; in some of them a card with new content (a resized card)
  renders its texture in the frame too (5–10 ms), as it is drawn before the others show
  the frame is heavy.
- `expensive`: the 99th percentile 59–63 (was 69–73, live 86–104) at the same CPU.
  With `SMTH_TICK=1` the tail is shorter too (60–62 against 69–73) and the CPU a frame
  1.5 ms higher (11.1 against 9.6, live 17.2): the documents that change in every frame
  are rendered inside the frame only when the frame before had no child waiting.
- The board's backlog: the same or a little shorter.
- The benches print how many textures were rendered in how many renders and how often
  a child waited for one (`tiles-prototype`: about 180 textures in 50 renders a run,
  against 257 renders before).

**Tests** (`gtk-smth/tests/scaled_text.rs`): `gpu_textures_in_batches`: between frames
(nothing checked while the cards move) the textures come in batches (more textures than
renders) and are drawn; with frames that leave no time between them, the cards are
drawn live and nothing is rendered while they wait, then all four in one render inside
a frame, drawn from their parts of it within 12 of 255 a channel of the live drawing,
and new content then shows in its frame from a new texture. The other checks on the GPU
accept a card drawn live while it waits for its first texture (the checks between frames
take the time it is rendered in), as with Cairo. `list_sizes.rs`'s `scale`: a row flying
in is live in its first frames at most, then from a texture, a new one in the frame its
label changes. A unit test checks the cost guess (the line, the margin after a slow
render and how it comes down).

## Findings from the remaining text reflow cost

Details, profile and tables in
[shaping-cache.md](shaping-cache.md#line-breaking-and-gtklabel-2026-12-10).

- **Where the fork's re-layout still spends its time** (2017 machine, self-sampling
  profiler, no HarfBuzz shaping left): logical widths of each item (20% wrapped), run
  extents for `pango_layout_get_size` (22%), counting byte offsets from the item start at
  every break candidate (9%), glyph boundaries (7%), and for ellipsized text itemizing and
  shaping "…" at every width (21%). All of it but the extents depends only on the shaped
  item or the attributes, so it can be kept.
- **Fork branch `break-cache`** keeps the logical widths and glyph boundaries per cached
  item and the shaped ellipsis per attribute range, walks byte offsets incrementally, and
  lets `pango_layout_copy` keep the cache. Pango's tests as before; `pango_cache_check`
  9120 of 9120 with a new `copy+` scenario (copies under layout and context changes);
  negative controls fail it (21, 182, 4 differ).
- **`GtkLabel` per new width**: GTK's size request cache answers `measure` for widths it
  has seen (up to 64 results, each for a range of widths; cleared only by the label's own
  `queue_resize`). A width it hasn't seen is measured on a `pango_layout_copy` of the
  label's layout, which used to start empty and itemize and shape the text again; that
  made a new width cost 104 µs with `shape-cache-1` (149 on upstream `main`), now 25.
  The allocation only sets the width; the snapshot's extents query does the re-break.
  No GTK change is needed.
- **The old `GtkLabel` benchmark line was misleading**: `pango_cost`'s "measure +
  allocate" (14.6 / 11 / 3.4 µs in earlier tables) is mostly the first of ten sweeps, as
  after it the size request cache answers and nothing asks for the layout.
  `pango_breakdown` now times a width seen before and a new width separately.
- **A wrapped label's minimum width costs ~1 ms** after each `queue_resize`: without
  `width-chars` GtkLabel lays the text out at width 0 (one or two characters a line) on
  every build. Outside animations; noted, not changed.
- **Demo** (`tiles-prototype`, five interleaved rounds against `shape-cache-1`): the
  layout phase drops 0.13 ms (GPU), 0.25 (half a core) and 0.60 (a quarter core) per
  frame, whole frames 0.24 / 0.7 / 0.9 ms, the latter two inside the spread between
  rounds. The text is now a small part of the frame.


## Findings from the long frames of scaled children on the GPU

On 2026-12-10, the item left open in
[batching scaled children's GPU textures](#findings-from-batching-scaled-childrens-gpu-textures):
on the GPU, `tiles-prototype` in `scale` had a longer tail with the scaled children's
textures than drawn live (99th percentile 37–41 against 28–35 ms).

**Method.** `tiles-prototype`'s benchmark got a frame log (`SMTH_FRAME_LOG=1`; `all` for
every frame): each frame's CPU time by phase (update, layout, snapshot, render: paint
less snapshot), the change the benchmark made just before it, the clock of the CPU it ran
on when the change was made (`scaling_cur_freq`), and how the scaled children were drawn in
it (from a texture, rendered, live; GPU renders and textures). While measuring, a timer
around GTK's own `snapshot_child` of each scaled child and around each GPU render (wall
and thread CPU time) split the snapshot further (not kept). This machine's headless
session (Intel GPU, Vulkan; i7-7700HQ, `intel_pstate`, `powersave` with
`balance_performance`), `SMTH_SEED=7 SMTH_BENCH=6 SMTH_SIZE_MODE=scale`, 5 interleaved
rounds (order reversed every other round, a wait for a load average below 3.5 before each
run; an emulator of the owner's ran in the background throughout).

**What the long frames are.** Every frame over two refreshes, with the textures or live,
is the frame right after a column count or layout change, where all 34 cards are laid out
anew and start moving at once. Such a frame at 2.6–2.8 GHz (medians): GTK's layout
1.5–2.5 ms, GTK's own snapshot of the 34 cards 8–10 ms (each card's labels laid out at
the new width: it about halves with the Pango fork), GSK drawing 34 cards live at a scale
that isn't 1 (glyphs rasterized for that scale) 12–20 ms: 22–31 ms, two refreshes. What
the library does in it besides is 0.2–0.8 ms, plus, with the textures, a texture rendered
inside the frame for a card that got new content while it moved: in 23 of the 60 column
and layout changes of 5 runs (5.3 ms median, up to 11.5). That card's new content came
with a new size (it was laid out anew at another size); a GPU render inside a frame cost
1.3–8.7 ms there (CPU 0.7–7.3 of it) and bought nothing, as the other 33 cards are drawn
live in that frame anyway.

**The CPU's clock.** The same frame costs 34–38 ms when it starts with the CPU at
0.9–1.1 GHz: GTK's layout and snapshot take about 2.5 times as long (layout 4, snapshot
19–21 ms; the GSK part, partly on the GPU, barely changes). With the textures the frames
between the changes take 2–3 ms, so `intel_pstate` brings the clock down to 0.9 GHz
between them; drawn live they take 9–24 ms and keep it at 2.6–2.8 GHz. In the rounds
below, 13 of 39 such frames started below 1.8 GHz with the textures (17 of 40 before),
8 of 46 drawn live. With one core kept busy by a loop (it holds all cores' clock up: they
share it on this CPU; trap-killed after each run), all but one came at 2.6–2.8 GHz.

**The change** (`scaled_cache.rs`). New content that comes with a new size (the child is
laid out at another size than in its last frame: the container's child or the list's
row, its size passed in by both) is drawn live in the frame it comes, as it is shown, not
rendered into a texture inside that frame, and it is left out of the renders inside that
frame that other children's new content starts (it would be rendered there from its new
drawing as one of the others). Its texture is
rendered after the frame, between frames, as the others'. New content of the same size
(a hover, a focus ring, a bar that moves: `expensive` with `SMTH_TICK=1`) is still
rendered inside its frame as before. Nothing looks different: the new content shows in
the frame it comes (live), from a texture once rendered, live once settled.

**Numbers.** Before is 57ea588's `scaled_cache.rs`, after this change, live is after with
`SMTH_SCALED_CACHE=0`; the same demo build otherwise. Per run; the range over the 5
rounds (median). The frames after a change: those where at least 30 cards started moving,
their wall time and how many refreshes they took.

| | | dropped | over 16.7 | p95 | p99 | max | CPU a frame |
|---|---|---|---|---|---|---|---|
| clock free | before | 26–34 (28) | 17–24 (19) | 16.4–20.3 (17.7) | 31.1–36.5 (34.3) | 41.3–52.2 (42.9) | 5.81 |
| | after | 28–32 (31) | 20–26 (24) | 18.5–21.1 (18.8) | 25.7–34.6 (27.2) | 35.7–37.2 (36.5) | 5.83 |
| | live | 59–70 (64) | 49–61 (58) | 25.1–25.7 (25.2) | 28.9–32.8 (30.7) | 32.9–42.6 (37.4) | 10.52 |
| clock held | before | 36–50 (47) | 30–47 (38) | 20.1–23.9 (22.3) | 30.1–42.6 (34.0) | 42.0–77.4 (44.2) | 7.13 |
| | after | 30–48 (40) | 26–40 (35) | 19.1–22.9 (20.8) | 27.6–36.1 (32.2) | 35.0–41.9 (40.0) | 6.73 |
| | live | 82–91 (88) | 83–95 (86) | 29.4–31.4 (30.3) | 33.2–37.3 (36.3) | 38.1–50.1 (42.7) | 12.57 |

| frames after a change | | median | mean | 2 refreshes | 3 or more | at < 1.8 GHz | at ≥ 1.8 GHz |
|---|---|---|---|---|---|---|---|
| clock free | before | 29.0 | 30.8 | 25 | 15 | 17 of 40: 38.2 | 24.8 |
| | after | 25.7 | 26.9 | 30 | 9 | 13 of 39: 34.6 | 24.3 |
| | live | 26.2 | 26.7 | 37 | 5 (4 in 1) | 8 of 46: 33.6 | 25.7 |
| clock held | before | 29.1 | 30.9 | 30 | 12 | 1 of 42 | 28.9 |
| | after | 26.9 | 28.5 | 31 | 9 | – | 26.9 |
| | live | 30.2 | 30.7 | 37 | 11 | – | 30.2 |

(Wall ms; "at < 1.8 GHz" is how many and their median wall time.) An earlier set of the
same rounds, with the change telling a new size by the drawing's bounds (see below),
gave the same picture: clock free p99 29.2–35.3 / 27.7–38.1 / 29.3–32.9 (before / after
/ live), longest 43.0–50.1 / 36.4–44.5 / 35.8–44.7; clock held p99 31.1–49.0 / 28.1–32.7
/ 33.7–36.6.

- With the clock free, the textures' tail is now no longer than drawing live: 99th
  percentile 25.7–34.6 (27.2) against 28.9–32.8 (30.7), the longest frame 35.7–37.2
  against 32.9–42.6 (was 31.1–36.5 and 41.3–52.2), and it drops half as many frames (31
  against 64). The frames after a change: 25.7 ms median (was 29.0, live 26.2), 9 of 39
  over two refreshes (was 15 of 40, live 5 of 46).
- With the clock held: 99th percentile 27.6–36.1 (32.2) against 33.2–37.3 (36.3) live
  (was 30.1–42.6), longest 35.0–41.9 against 38.1–50.1 (was 42.0–77.4).
- At the same clock a frame after a change costs about what it costs drawn live (34.6
  against 33.6 below 1.8 GHz, 24.3 against 25.7 above); with the textures it more often
  starts at a low clock (13 of 39 against 8 of 46), as the frames before it are light.
  That is the CPU's power management (`intel_pstate`), not GTK or the library; keeping
  the clock up would mean spending CPU for nothing, which the library won't do.
- Renders inside the frame after a column or layout change went from 23 in 60 changes
  to 1 (clock free; 19 → 2 with it held; counted with the measuring build, the rule
  without leaving the card out of the others' renders yet).
- What is left of those frames is GTK's and GSK's: the cards laid out anew (layout and
  snapshot, about half of the snapshot Pango's line breaking and shaping, see
  [the shaping cache](shaping-cache.md)) and 34 cards drawn live at a new scale in the
  first frame of their move (they have no texture of their new drawing yet; drawing them
  from a texture would mean rendering one inside that frame).
- `expensive` (3 rounds): 99th percentile 69.9–75.9 (71.8) before, 65.6–71.4 (71.0)
  after, 85.0–103.3 live; longest 85.2–161.7 / 78.3–83.9 / 107.7–222.1; CPU a frame 6.9 /
  6.9 / 17.8. With `SMTH_TICK=1`: 73.1–82.8 (77.1) / 70.0–78.8 (76.5) / 90.4–155.3; CPU
  12.8 / 12.2 / 19.3. Unchanged (its documents' new content is of the same size).

The size is the child's laid-out size, not its drawing's bounds: those are the ink of
what it draws (a row that is a bare label has other bounds when its text changes at the
same size, `list_sizes.rs`'s `scale`), and content of the same size that changes in every
frame would have lost its render inside the frame.

Tried first: drawing every new content live in its frame (not only one of a new size)
and rendering it between frames: the same for `tiles-prototype` in 3 rounds (99th
percentile 27.5–37.7 against 27.6–38.3), but content that changes in every frame would be
drawn live in every frame again (`expensive` with `SMTH_TICK=1`: 19.3 ms of CPU a frame
live against 12.2 from textures).

Still open: a child drawn anew at the same size in a frame where others change size (a
sibling whose drawing GTK made again in a layout change) is still rendered inside the
frame like any new content of the same size; and a render inside a frame started by one
child takes the others not drawn yet in that frame from their drawing of the frame
before, which a layout change may have made stale (rendered for nothing). Neither showed
in `tiles-prototype` (1 render in 39 frames after a change). Both fixed since: see
[scaled children drawn anew in a layout change](#findings-from-scaled-children-drawn-anew-in-a-layout-change-on-the-gpu).

**Tests** (`gtk-smth/tests/scaled_text.rs`): `resized_content_live_in_its_frame`: after a
calm frame (every card from a texture at its zoom, none waiting), with no time between
frames and room in the frame for every card's texture, a line added to a card while it
moves (it gets taller): in that frame the card is drawn live with its eight texts, the
new line's pixels show, and with no time between frames it is still live in the next
frame (its new drawing wasn't rendered inside the first one); once there is time again,
from textures. It fails with the old rule (the card rendered inside the frame) and
without leaving it out of the other cards' renders (rendered as one of the others).

## Findings from drawing scaled children's shadows from images with Cairo

On 2026-12-10, the open item left by rendering scaled children between frames with Cairo
(above): where frames leave no time to render a texture (`tiles-prototype`, `expensive`)
or the content changes in every frame (`expensive` with `SMTH_TICK=1`), a scaled child is
drawn live, and the whole-child cache does nothing (`tiles-prototype`: 0 frames from a
texture, about 5,000 drawn live; `expensive`: 0 and 805).

**Method.** `GSK_RENDERER=cairo`, inside `demos/scripts/headless.sh`. Where a frame goes:
a sampling profiler preloaded into the demo (`SIGPROF` every 0.5 ms of the main thread's
CPU, a backtrace each), its samples sorted by the first known frame (GTK, GSK, cairo,
pixman and FreeType have no debug symbols here, so pixman's functions were told apart by
offset and by disassembling them; `perf` is not allowed on this machine). Before/after: 3
interleaved rounds (the order reversed every other round), `tiles-prototype`
`SMTH_SEED=7 SMTH_BENCH=6`, `expensive` `SMTH_BENCH=6`, `expensive` with `SMTH_TICK=1`,
the board's backlog `SMTH_BACKLOG_BENCH=12`, and `tiles-prototype` sized so that its
cards sit on whole pixels; three CPU conditions: (A) clock free, (B) a busy loop on
another core holding the clock up (killed after each run), (C) a 50 % CPU quota on one
core (`systemd-run --user --scope -p CPUQuota=50%`, `taskset -c 1`). An emulator used
about half a core throughout (load 3–5), so the numbers compare within one table only.
Frame times are wall clock from the update phase to the end of painting, judged against
a 16.7 ms refresh.

**Where a Cairo frame went** (before; share of the samples while rendering):

| | `tiles-prototype` | `expensive` | `SMTH_TICK=1` |
|---|---|---|---|
| shadow sides (pixman's repeat loop) | 50.8 % | 37.3 % | 34.1 % |
| shadow corners | 12.6 % | 3.2 % | – |
| rest of GSK's shadow drawing | 6.9 % | – | – |
| text (glyphs drawn at a new scale) | 3.7 % | 27.3 % + 9.2 % FreeType | 30.8 % + 7.7 % FreeType |
| fills (backgrounds, borders) | 10.6 % | 7.3 % | – |

GSK draws a blurred outset shadow with Cairo as four corners (masks it keeps) and four
sides, each side a blurred mask one pixel thick drawn with `CAIRO_EXTEND_REPEAT` along
the side. On the pixel grid pixman draws that the fast way. Off it (a child drawn
scaled, or moved by a fraction of a pixel) cairo draws it with a bilinear transform, and
pixman's `REPEAT_NORMAL` fetch brings each coordinate back into the mask with a loop that
steps back one mask length at a time (`while (x >= w) x -= w`): each pixel costs about
its distance along the side, so a side costs about its length times its area. A card's
libadwaita shadows (three, one blurred 1 px outline among them) were half of
`tiles-prototype`'s rendering. This is GTK's (GSK's Cairo shadow drawing) and pixman's;
the library can't change either.

Also found: about 1,300 frames a `tiles-prototype` run are cards settling (a spring near
scale 1, within 0.1 %), drawn live through the same slow path, and a child only moved (a
fractional translation, the `draw_cached` live path) too.

**What changed.** A child drawn live with Cairo (scaled, settling near scale 1, or only
moved) has each run of its blurred outset shadows with the same outline drawn from an
image instead (`scaled_cache.rs`, `lighten`): rendered once at a whole number of device
pixels per pixel (the next whole number at or above its scale), in eight pieces around
the outline (four corners as far in as their radii, four sides up to the outline; no
shadow is drawn inside it), each drawn by GSK into its own surface (two empty texels
around it, so that the scaled image blends with what is next to it, not transparent
pixels) and filled by pixel centres (`ANTIALIAS_NONE`, so pieces side by side cover each
pixel once, and pixman draws a scaled image's box its fast way). The images are kept in
one cache for the thread (least recently used out, at most 256 images or 32 MB), keyed
by what the shadows are: cards of the same size and style share them (34 cards starting
to move at once rendered 34 images with one cache a child, and made that frame longer;
with the shared cache, one). Unblurred shadows (blur ≤ 2: GSK doesn't blur them, the 1
px outline) stay live. `SMTH_SCALED_SHADOWS=0` turns it off, to compare.

Cairo quirks met on the way (cairo 1.18): a clip recorded into a Cairo node loses its
antialiasing when replayed (so GSK's clip of the shadow to outside the outline is drawn
into the image, not recorded); a Cairo node replayed at a fractional offset loses the
pixel row and column along its bounds (two nodes side by side leave an empty row at the
junction; the node's bounds are a device pixel and a half wider than what it fills);
GSK's corner mask cache is a static hash table with no lock (drawing shadows from two
test threads at once crashes; the unit tests take a lock).

**Where it goes after** (share of rendering): `tiles-prototype` fills 28 %, generic
compositing 28 %, the 1 px outline shadow drawn live with its clip 15 %, the shadow
images 12 %, text 11 %, shadow sides 3 %; `expensive` text 62.5 % (FreeType 16.9 %),
fills 9.5 %, shadow images 7.1 %; with `SMTH_TICK=1` text 60.6 %.

**Numbers** (3 interleaved rounds; dropped frames each round, frames over 16.7 ms, then
min–max (median) in ms; CPU and rendering a frame median):

(A) clock free:

| case | | dropped | over 16.7 | median | 95th | 99th | longest | CPU | rendering |
|---|---|---|---|---|---|---|---|---|---|
| `tiles-prototype` | before | 96, 75, 79 | 111, 108, 103 | 11.9–14.3 (11.9) | 37.0–42.2 (38.0) | 39.7–47.5 (42.0) | 48.9–61.1 (50.7) | 15.81 | 14.83 |
| | after | 17, 13, 10 | 53, 44, 38 | 9.5–10.9 (9.6) | 17.8–20.6 (19.5) | 29.3–35.3 (34.7) | 44.0–59.4 (57.0) | 10.28 | 9.01 |
| `expensive` | before | 89, 76, 84 | 83, 89, 98 | 14.4–16.0 (15.0) | 31.6–37.4 (35.4) | 70.0–81.5 (71.0) | 73.0–97.4 (86.0) | 20.21 | |
| | after | 28, 17, 21 | 44, 12, 10 | 12.3–14.6 (12.3) | 15.4–20.8 (16.0) | 56.3–68.4 (59.7) | 63.3–73.3 (64.1) | 13.37 | |
| `SMTH_TICK=1` | before | 93, 77, 85 | 103, 89, 97 | 14.9–16.5 (14.9) | 32.4–38.3 (35.1) | 73.2–81.5 (73.3) | 75.5–94.9 (83.6) | 20.25 | |
| | after | 24, 20, 20 | 45, 14, 8 | 13.0–14.8 (13.1) | 15.5–19.2 (15.7) | 59.6–66.7 (59.9) | 60.6–76.1 (62.2) | 14.25 | |
| on whole pixels | before | 60, 46, 41 | 134, 130, 132 | | (26.8) | 30.7–34.6 (32.9) | 34.8–41.3 (34.9) | 15.06 | 10.63 |
| | after | 50, 19, 22 | 135, 98, 93 | | (23.8) | 26.4–29.3 (27.3) | 32.1–34.6 (34.2) | 12.81 | 4.48 |
| board | before | 0 | 4–6 | | (11.5) | (17.2) | (18.5) | 4.75 | |
| | after | 0 | 4–6 | | (11.5) | (16.8) | (18.3) | 4.81 | |

(B) clock held up: `tiles-prototype` dropped 86, 89, 98 → 14, 12, 13; 95th 43.3 → 20.1;
99th 46.0–59.9 (46.2) → 28.6–32.0 (29.4); longest (62.7) → 39.1–43.2 (40.8); CPU 16.51 →
10.44. `expensive` dropped 91, 112, 93 → 22, 22, 22; 99th 80.5–88.8 (82.2) → 66.7–67.4
(67.4); CPU 21.70 → 15.39. `SMTH_TICK=1` dropped 157, 151, 116 → 25, 35, 22; 99th
83–139 (137.7) → 66.3–68.1 (66.5); CPU 30.95 → 16.35.

(C) 50 % of one core: `tiles-prototype` dropped 185, 191, 182 → 101, 106, 111; 95th 88.6
→ 63.0; 99th (96.1) → (76.6); longest 117.1 → 99.0; CPU 16.98 → 11.00. `expensive`
dropped 204, 198, 210 → 161, 173, 174; 99th 188.0 → 175.6; CPU 24.86 → 18.59.
`SMTH_TICK=1` dropped 201, 212, 216 → 177, 171, 168; 99th 198.8 → 169.1; CPU 26.86 →
19.00.

With the images off (`SMTH_SCALED_SHADOWS=0`) the numbers are those of before. The board
(its rows have time between frames and are drawn from textures) is unchanged. The tail
(99th percentile, longest) is the frames of a layout change: GTK's layout and snapshot,
and every card's first frame at a new size (the shadow images of a new size rendered
then).

**How close.** Against the same shadows drawn live by GSK at scales 0.55–2.6 and
fractional offsets: a libadwaita card's shadows differ by at most 3–5 (of 255), mean
≤ 0.013; a large shadow (28 px blur) at most 3–12, mean ≤ 0.039. Against the exact
shadow (drawn on the pixel grid at 8 times the size, 4×4 samples a pixel), the mean
error is 0.23–0.79 against GSK's own drawing's 0.24–1.60 at the same scale (smaller at
most scales, slightly larger at 1.9 and 2.6: 0.52 against 0.36); the largest is on the
outline's edge pixels, under the card's own edge. On the pixel grid at scale 1: at most
1–2.

**Tried and dropped.** Four antialiased strips around the outline (pixman's generic
bilinear path for an antialiased fill: half the gain), one cache a child (the frame where
34 cards start moving rendered 34 images: longest frame 49.7 → 57.0), the outline shrunk
and the spread grown with a live clip (the clip lost its antialiasing on replay), an
even-odd fill of the box and the outline (fills the outline's part outside the box too).
Images of each text node at the texture's zoom (what is left in `expensive`): not done;
it would make a label's text the texture's scaled text while it moves also where the
child is now drawn live, and render each new text in its frame.

**Tests.** `scaled_cache.rs`: `shadows_from_images_look_as_drawn_live` (the numbers
above, and a second draw renders nothing new),
`shadows_from_images_as_close_to_exact_as_live`. `tests/scaled_text.rs`:
`shadows_from_images` (Cairo): a card with libadwaita's shadows at rest has its 8
blurred and 4 unblurred shadows live; moving and scaled with no time between frames, its
text drawn live and its blurred shadows from images (none live), and with the images
off live again; over an opaque page its pixels differ from the live drawing by at most 6
(measured 3–4), mean below 0.05; settled, live again.

## Findings from the frames of whole-page container transforms with Cairo

On 2026-12-10, three open items: a whole-page container transform (`mail`, `long-list`'s
row, `springs`) over the budget with Cairo idle and a miss with every core busy,
`long-list`'s row with Cairo and every core busy below the slide's frame rate (the
scaled page picture, the scrim and the opacity group were suspected), and `long-list`'s
row over the GPU budget in pascal's headless session.

**Method.** On pascal (the 2017 quad-core i7, eight threads, powersave governor), all
inside `demos/scripts/headless.sh`. Where a frame goes: a sampling profiler preloaded into
the demo (`SIGPROF` every 0.5 ms of the main thread's CPU, a backtrace each; `perf` is
not allowed here). GTK and cairo have no debug symbols for this build (the debuginfod
server has none), so GSK's node draw functions were named at run time from the node
classes' vtables (`GskRenderNodeClass.draw` of each node type) and other addresses
mapped to their function's start through `.eh_frame`; pixman, glib and Pango have
symbols. GSK's sources of 4.22.4 (`gskoutsetshadownode.c`, `gskcairoshadow.c`,
`gsktexturenode.c`, `gskcaironode.c`, `gdktexture.c`) explained what was seen. Numbers
are ms of CPU a frame of the frames the page is on its way in (the demos' own meter),
"with" the difference to the same navigation without shared elements in the same round.
Before/after: the build this started from (27fd3ce) and this one side by side, in
interleaved rounds (the order reversed every other round), 8 s each: Cairo idle twice
five rounds, GPU idle four rounds, Cairo with a busy loop on every core (killed after
each run) twice three rounds. The machine had other load at times (another session's
build and a virus scanner: a 1-minute load of 4.4–4.7 at the start of two of the sets),
so the rounds spread; compare within one table.

**Where a Cairo frame went** (before; per frame of the flight):

| | rendering | blurred outset shadows | textures (the pictures) | the layer's snapshot |
|---|---|---|---|---|
| `mail`, with | 3.65 ms | 2.40 (66 %) | 0.36 | 0.64 |
| `mail`, without | 3.09 | 1.90 (62 %) | – | 0.15 |
| `long-list`'s row, with | 4.07 | 0.2 | 0.89 | 0.68 |
| `long-list`, without | 3.98 | below 0.1 | 0.07 | 0.05 |
| `springs`, with | 4.6 | 0.9 (as without) | 0.55 | 0.7 |

- **`mail`: the cards' shadows.** Under the scrim the layer draws the whole list page
  in every frame (the backdrop), and each libadwaita card has two blurred shadows.
  GSK draws a blurred outset shadow with Cairo under a clip of its rounded outline cut
  out of its bounds (an even-odd path, antialiased), in nine parts each clipped again by
  the region not drawn yet: four corners from masks it keeps, four sides blurred in
  every frame, and the rest filled (most of it clipped away). Each part is composited
  through a mask cairo makes of that clip, so even on the pixel grid, with the corners'
  masks kept, a card's shadows cost that in every frame.
- **The pictures.** `gsk_texture_node_draw` makes a new Cairo surface for the texture
  and copies the texture into it (`gdk_texture_download_surface`) in every frame it
  draws it, then composites it scaled (pixman's bilinear path, from three quarters of
  its size up; smaller from the picture's smaller copies): `long-list`'s page picture
  0.38 ms a frame for the copy and 0.57 for the composite, `springs` 0.12 and 0.52,
  `mail` 0.11 and 0.28.
- **The box's own shadow** (the full look, `software.rs`): a small shadow of the same
  geometry drawn by GSK and put together in every frame, 0.42 ms a frame in
  `long-list` and 0.14 in `mail`, most of the layer's snapshot. Its corners' places
  between pixels, its radius and strength are new in every frame, so nothing repeats to
  keep (the lighter look, `SharedEffects::Light`, keeps them).
- **Not the scrim** (one colour, 0.03 ms) **nor the opacity groups** (0.36 ms a frame
  in `long-list`'s row, as much as the slide's own, 0.40).
- **The view's own part.** The view still draws the lower page left of the sliding
  upper page, as a slide does: those shadows are GSK's, as without the transform.

**What changed.** `scaled_cache::shadows_on_grid`: the page the layer draws under a
whole-page transform's scrim (Cairo, the layer on whole device pixels of any whole
scale) has each blurred outset shadow that falls on whole device pixels (followed
through translations, clips, opacity) drawn from an image of GSK's own drawing of it,
rendered once at the surface's scale in the eight pieces around its outline of the
scaled children's images (27fd3ce) and kept in the same cache, keyed by what the shadow
is: cards of one size and style share them. On whole device pixels an image's pixels
are put down one for one (filled by pixel centres, no filter), and with one image a
shadow each is composited over what is below it as GSK composites the shadow itself:
the same bytes (a run of shadows in one image, as for scaled children, rounds them
together: up to 2 of 255 off, 9,000 bytes of a page). Shadows between device pixels
are left to GSK. What was looked through is kept by GTK's node (a page that doesn't
draw anew keeps its nodes) for this frame and the one before, so an unchanged page
costs a lookup a frame (0.02 ms measured), and let go when the layer comes to rest.
`SMTH_SCALED_SHADOWS=0` turns it off, to compare.

**Numbers, idle** (five rounds each; difference to the slide, min–max (median)):

| Cairo | without | before | after | after − before |
|---|---|---|---|---|
| `mail` | 6.96–8.16 (7.32) | +0.94–2.80 (2.01) | −0.16–+1.18 (0.64) | −2.16–−1.10 (−1.40) |
| `long-list`'s row | 6.07–6.75 (6.53) | −0.94–+0.44 (−0.15) | +0.03–0.80 (0.21) | 0.00–0.97 (0.53) |
| `springs` | 6.04–7.16 (6.59) | +0.09–1.05 (0.27) | −0.41–+0.88 (0.48) | −0.51–+0.29 (0.02) |

The first set of five rounds: `mail` −2.48–−0.45 (−1.01) after − before, `long-list`
−0.57–+0.45 (−0.19), `springs` −0.08–+0.35 (0.20): `long-list` and `springs` (no
blurred shadows under their scrim) unchanged within the spread. Every case 59–60
frames a second on screen idle.

GPU (four rounds; nothing changed there): `long-list`'s row without 1.79–2.22 ms,
before −0.01–+0.81 (0.51), after +0.22–0.92 (0.56); `mail` +0.27–0.55 (0.34) and
+0.05–0.37 (0.21); `springs` +0.11–0.54 (0.35) and +0.16–0.54 (0.32). `long-list`'s
row is over 0.3 here as on 2026-12-06 (within it on the ThinkPad).

**Every core busy** (three rounds each; frames a second on screen, median):

| Cairo | without | before | after |
|---|---|---|---|
| `mail` | 40.9 (38.3–41.3) | 31.6 (31.2–36.2) | 36.6 (35.4–37.2) |
| `long-list`'s row | 56.6 (56.6–56.7) | 45.0 (43.3–49.3) | 42.0 (41.0–43.7) |
| `springs` | 53.4 (53.2–53.4) | 37.3 (34.8–38.9) | 37.7 (37.1–37.7) |

CPU over the slide: `mail` +5.42–6.87 (6.24) → +3.37–3.81 (3.49) ms. The first set:
`mail` 33.8 → 37.3 (45.2 without), `long-list` 48.1 → 48.8 (57.4), `springs` 40.2 →
38.2 (55.2). With every core busy the transform's frames cost about twice their idle
CPU (`springs` 7.0 → 13.4 ms, every node type alike), the slide's 1.2 times (6.6 →
7.7); the transform's frames then miss more refreshes (`springs` 61 frames drawn, 31
missed, against 88 and 13), so the fixed work of each navigation weighs on fewer frames.

**Tried and dropped.** The pictures drawn from a kept Cairo surface (a Cairo node of
the picture, kept from frame to frame) to save GSK's copy: cairo replays it through an
image of its own, which is faster than the copy (a page: 1.3–1.7 ms against 1.6–2.0
with pycairo) but not the same pixels when scaled (up to 10–41 of 255 at the edges and
between, 400–900 bytes of a 300 × 200 picture); at scale 1 it is. Not done: the copy is
GSK's (`gdk_texture_download_surface` in every `gsk_texture_node_draw`), a note for GTK
at most. The box's own shadow kept from frame to frame in the full look: nothing in it
repeats during a flight (later the same day mixed from drawings kept at fixed fractions
of a pixel instead: see the next findings).

**The deferred picture of what is under the scrim** (TODO, deferred by the owner on
2026-12-06): its reasons hold. Taking it cost 2.8–10 ms in this session and has to be
done on every navigation; it would save drawing the page under the scrim (in `mail` now
mostly text and fills, its shadows coming from images; in `springs` the canvas's own
Cairo drawing), and it needs real hardware to judge. Not done.

**Tests.** `scaled_cache.rs` `shadows_on_grid_look_as_drawn`: a page of cards on whole
device pixels at scale 1 and 2, the same bytes as GSK's drawing, one image a shadow of
a style, the next frame found by GTK's nodes (nothing rendered or rebuilt), left alone
between device pixels. `demos/tests/shared_nav_cairo.rs` (Cairo renderer, a real
`AdwNavigationView`, a list of libadwaita cards, a whole-page transform): in each frame
in the middle of opening and closing the layer's drawing is the same bytes with the
images as with GSK drawing every shadow, and the cards' two shadows are rendered into
images in one frame, never again (it fails with the shadows of a card in one image:
10,884 bytes differ).

## Findings from keeping a container transform's own shadow with Cairo

On 2026-12-10, one item left from the frames of whole-page container transforms with
Cairo: the box's own shadow in the full look was blurred again in every frame (0.42 ms a
frame in `long-list`'s row, 0.14 in `mail`), because the box's size, its corners'
places between device pixels and its corner radius change in every frame. The idea: a
nine-slice of GSK's own drawing, rendered once and kept. It had to look like GSK's
drawing (no lighter look; that is `SharedEffects::Light`) for corner radii that change
during the flight, boxes smaller than two corners, edges between device pixels, scales 1
and 2, and opacity and fades.

**How GSK draws it** (4.22.4, `gskoutsetshadownode.c`, `gskcairoshadow.c`,
`gskcairoblur.c`). Under an even-odd clip of the outline and its clip box, in nine parts,
each through the region not drawn yet: four corners from masks GSK keeps by radius, put
on whole units (`floor` for the left and top ones, `ceil` for the right and bottom ones,
so a corner jumps a unit when the edge passes a fraction), four sides from a blurred
strip one pixel long, at the edge's true place, and the rest filled. So the drawing is
not a function of the edges' places that a few kept drawings could be moved to: how far
the corner's mask is from the edge depends on the edge's fraction, which corner columns
are corner and which side on the radius and the fraction. And a quirk of cairo (found
again with pycairo): `cairo_mask` through a clip of boxes (a radius of 0) counts, on the
device row a top or bottom edge crosses, only the box drawn last: the pixels beside the
box get `1 − t` of the shadow there instead of all of it, the one that straddles the
edge `(1 − t)·h`. `cairo_paint` has no such row.

**What was done** (`software.rs`, `kept_shadow_node`). For each corner radius on a whole
unit, the shadow drawn by GSK (alpha only) with its edges at fixed fractions of a unit:
the end of a unit (0 for left and top edges, 1 for right and bottom ones, where GSK's
`floor` and `ceil` meet) and `1/256, 1/s, …, (s − 1)/s, 255/256`, each edge on its own.
A frame's shadow is mixed per piece from the two drawings its edges' fractions lie
between (a corner bilinearly in its two edges, a side in its one) and the two radii its
radius lies between (linearly). Only the pixels where those drawings differ from the
first one are mixed (kept as spans per row, each side of the middle); the rest are
copied from that first one in the frame's colour. The colour is put on as cairo puts a
colour through a mask (alpha to 16 bits, its top 8, pixman's rounded multiply), and with
a radius of 0 the row the edge crosses is drawn as cairo draws it. The pieces are cut to
where the shadow reaches. Drawings not yet there are rendered between frames (an idle
callback, up to the next frame's start less the scaled children's margin; about 4 ms a
run when nothing draws) and the frame draws the shadow as before (a small one blurred
and put together). Kept: at most 32 MB, the least recently used let go. Not for a box
whose sides are under a unit between the corners' cuts, corners that differ, a
vertical offset that isn't whole, or a scale that isn't 1, 2 or 4: drawn as before.
`SMTH_KEPT_SHADOWS=0`, and `SMTH_SCALED_SHADOWS=0` with it, draw as before.

**How close to GSK's live drawing** (the shadow alone over white, every channel; 288
cases at scales 1 and 2: widths and heights of 30–300 units and corner cuts just over a
unit, edges at 0, 1/256, 0.1–0.9 and 255/256 of a unit, radii 0, 12, 12 shrinking and
7.3 plus fractions, alphas 0.18, 0.14 and 0.09, the two shadows of the full look):
worst 6 of 255 at scale 1 (mean 0.0119 of a level), 6 at scale 2 (mean 0.0072); on whole
units 0 or 1. The off pixels are at the edge of a rounded corner's mask (GSK's corner
mask, put on a whole unit, meets the side's profile at a fractional radius) and on the
4 px shadow; the wide one is at most 5 off. At full alpha (a stress case, not used) up
to ~50. Whole frames in `raster_cache.rs` (a flight of a container transform, scale 1
and 2): worst 2–5, at most 833 bytes differ, mean ≤ 0.00075; at progress 0, 0.95 and
0.999 the same bytes. `shared_nav_cairo.rs` (`AdwNavigationView`, a whole-page
transform): within 8 of GSK in every frame checked (0 in an instrumented run). The
light look is up to 16 off; the scaled children's shadow images of 27fd3ce were 3–12.

**Cost** (pascal, release, a frame of two shadows built (snapshot) / drawn by GSK;
idle machine): scale 1, radius 0, 0.067–0.076 ms against 0.42–0.44 per-frame; scale 1,
radius 12 → 0, 0.14–0.17 against 0.65–0.68; scale 2, radius 0, 0.16–0.17 against 1.02;
scale 2, radius 12 → 0, 0.39–0.47 against 1.30. GSK's drawing of the pieces is about
0.04 ms slower than of the per-frame ones. Drawings: 14 (210 kB) for radius 0 at scale
1, 418 (20 MB) for radius 12 → 0 at scale 2. In the demos (a bench, 8 s): `long-list`'s
row 276–277 shadows from kept drawings, 2–3 blurred while they were rendered, 8
rendered between frames (1.6 ms in all); `mail` 237–247, 28–35, 150–158 (37 ms);
`springs` 249–253, 16–17, 108 (22.9 ms).

**In the demos** (pascal, Cairo, `bench-all.py`, kept on and off in interleaved rounds,
the order reversed every other one, 8 s each; CPU a frame of the frames the page is on
its way, difference to the slide, min–max (median)). The machine had other load at
the time (an emulator, a JVM and a virus scanner: a 1-minute load of 4–13), so the
rounds spread wide; compare within a row.

| idle, six rounds | before (kept off) | after (kept on) |
|---|---|---|
| `mail` | +0.32–2.13 (+0.52) | +0.11–1.12 (+0.47) |
| `long-list`'s row | −0.34–+0.63 (+0.34) | +0.07–1.13 (+0.43) |
| `springs` | −0.21–+2.34 (+0.67) | −0.16–+0.71 (+0.11) |

| every core busy, four rounds | before | after | frames a second, before → after (without) |
|---|---|---|---|
| `mail` | +2.43–3.98 (+3.14) | +1.82–3.58 (+3.19) | 27.1 → 26.1 (28–32) |
| `long-list`'s row | +2.36–5.88 (+3.76) | +3.24–6.36 (+5.13) | 39.5 → 37.2 (52) |
| `springs` | +5.75–7.21 (+6.62) | +5.24–6.48 (+5.90) | 28.6 → 33.0 (42–44) |

The bench's spread is larger than what changed. In `long-list`'s row, where the change
is largest, five interleaved runs of the demo's own meter split it: the layer's snapshot
0.31–0.46 ms a frame after against 0.83–0.99 before (one run 0.89, its drawings still
being rendered), GSK's rendering 6.12–9.30 either way (the load's spread). So the
transform's own shadow costs about 0.5 ms a frame less in `long-list`'s row; the rest of
a whole-page transform's cost (the pictures drawn scaled, the page under the scrim) is
as it was, and with every core busy those frames still miss.

**Tried and dropped.** A model linear in the edges' places alone (110 of 255 off: GSK's
corners jump a unit at `ceil`, and the cairo row above); mixing every pixel in floats
(as slow as blurring again, 0.44–0.6 ms); a reference per frame's exact radius (as many
drawings as frames).

**Tests.** `software.rs`: `kept_shadows_look_as_drawn_live` (the cases above, against
GSK's live drawing, within 8 and a mean under 0.02, within 1 on whole units),
`kept_shadows_wait_and_turn_off` (nothing rendered inside a frame, the drawings used for
another place in the same brackets, off with the scaled shadows, a box too small drawn
as before). `raster_cache.rs` and `shared_nav_cairo.rs`: the kept drawing is used in
their frames and within 8 of the drawing it replaces, which is still checked for the
same bytes as GSK's.

## Findings from a list and a detail pane

2026-12-10, after 0.5.4. An app on 0.5.3 with a list and a detail pane reported three
problems. Its setup: rows of an `AnimatedContainer`, each a `SharedElement` in `Bounds`
mode keyed `row:<id>` (no scrim, `FadeMode::Through`); a detail pane on the right of a
`GtkPaned`, one unkeyed `Bounds` element that takes the key `row:<id>` of the item it
shows; `Element`-mode parts in both (`key:<id>`, `title:<id>`, `status:<id>`,
`type:<id>`). A click begins a transition for the keys of the old and the new item
(300 ms, cubic Bézier 0.65, 0, 0.35, 1), rekeys the pane and builds it again. The same
setup is now the `split` demo and `gtk-smth/tests/shared_split.rs`.

**The parts under their box.** `draw_flights` drew the flights in the order of the
`flights` vector, which within one transition was the order of the registry's
`HashMap` of keys: different from run to run. When a row's box came after its parts,
it covered them (opaque contents), and their places in both ends were holes (the parts
are hidden in place while they fly): the title and the picture were gone for the whole
flight. `parts_are_drawn_above_their_container` failed in about half the runs before
the fix; with the parts' transition begun before the box's (two transitions resolved in
that order, `parts_begun_first_are_still_above`) in every run.

The rule now (`parts_of`, `in_drawing_order`): a flight is a part of the innermost
flight in `Bounds` mode whose source box holds its source box and whose target box
holds its target box (by the boxes, to half a pixel, so ends that are gone count, as a
pane built again; two boxes that hold each other: the earlier is the container; no
loops). A part is drawn right after its container, above the box and its contents, and
cut off by the box's rounded outline and the box's own cut (scrolled windows). That is
Compose's: a `sharedElement` inside a `sharedBounds` is drawn above it in the overlay
and clipped by it (`clipInOverlayDuringTransition`, `ParentClip` by default). Material's
container transform draws its parts as part of the container too. Flights that aren't
parts of one another keep their order, which is now the order the keys were named in
`begin_transition_for` (then the captured ones, then the ones taken over), not the
hash map's; among container transforms one that opens (towards its larger end) is drawn
above one that closes: when the pane closes into the old row while the new row opens
into the pane, the screen that comes is above the one that goes (the item that
opens is the one looked at; the one that closes goes back under the list's level).
Before that last rule,
the closing pane covered the opening row's parts in about half the runs of the switch.
Checked on the pixels (the green part inside the box is green in every frame of the way,
opening and switching; with the box on a faster curve than its part, nothing of the part
shows outside the box mid-way and all of it inside) and in the render nodes (the part's
drawing after the box's contents).

**One element, two keys.** The report: switching items, nothing moved for about
300 ms (the `postpone-timeout`), the old pane's last picture stayed frozen, then both
boxes ran; the guess was that the pane was hidden in place as the source of the old key,
so the new key's targets in it counted as not shown. The code doesn't do that:
`Flight::hold` and `release` only touch an element that still has the flight's key, so
the pane, rekeyed before the first frame, is never hidden for the old key, and the
targets' readiness (`is_placed` and the key) doesn't look at an element above them. The
same setup here, with the pane's header built again or kept and rekeyed, with and
without a picture of the pane, opening, switching and switching back mid-way: every
flight is on its way from the first frame and the transition takes its 0.3 s (the
`split` tour: 18–19 frames, none held; the test bounds it at 0.56 s). The hold didn't
reproduce; the TODO asks the app to try again with this version.

What was wrong instead: the pane as the source of the old key was `live` (it was placed
when the transition resolved), so the flight's first frames recorded it again, and that
is the new item's content. With a picture of the pane taken at rest before the click
(`picture` `auto` once one was taken) the picture was drawn and it looked right; without
one (`never`, or `auto` before the first picture) the box closing into the old row
showed the new item. `switch_items` with `SharedPicture::Never` failed in every run
(0 pixels of the old item's colour in the closing box, all of the new one's). Fixed in
`resolve`: a captured source is live only while its element still has the key.

Seen on the demo's frames after that: the closing pane, drawn from what it showed at the
click, had its parts in it (the number, the title, the status), and the same parts
flew from there on their own, so they showed twice. A source that is still shown is
recorded with holes where its parts are (they are hidden in place while they fly); one
captured at the click wasn't. `begin` now records an element that has other captured
elements in it a second time with those hidden (`SharedElement::record_without`: their
`hidden` set, recorded, set back, so they draw again in the next frame), and `resolve`
gives the flight that look when every one of those keys flies in the transition (by
key: the pane's old parts are gone by then). Checked by counting the parts' pixels on
the whole screen in every frame of the switch: no more than the two flights and the
other rows' parts at rest (it failed without the change: 1735 red pixels of the
statuses where 1332 can be). Its cost: one more recording of that element's subtree at
the click, not in a frame of the flight.

**Text that wraps differently at its two ends.** One content (the larger end's) scaled
into the box: the pane's two wrapped lines at the row's width start at 0.43 of their
size in the test (dashes in the app, whose pane is wider); `FillHeight` or `Contain`
don't fix two lines into one line's height; `Clip` keeps the size and cuts the text.
What the API has already fits: the title in `Bounds` mode with no scrim and no shadow,
both looks scaled by height (`FitMode::Height`), fading through over the whole way
(`ProgressRange::FULL`): each look is drawn at 0.75 of its size or more while it shows
(`text_flies_legibly` reads the scale of every text node of the flight). That is
Material's fade through and what Compose does for text with `sharedBounds` and a fade.
No new option: the recipe is in the guide ("Text that wraps differently at its two
ends") and in the demo (`SMTH_SPLIT_TITLE=bounds`, the default; `scale` and `clip` to
compare). Around 35 % of the way neither look shows for a moment, as in any fade
through.

**Tests.** `gtk-smth/tests/shared_split.rs`: `parts_are_drawn_above_their_container`,
`parts_begun_first_are_still_above` (also the cut by the box),
`one_element_leaves_one_key_and_takes_another` (three ways: no picture, a picture, the
header kept and rekeyed; nothing waits, both boxes move at once, the closing pane shows
the old item, every part drawn once, back in place after), `text_flies_legibly`. Each
of the first three failed on 0.5.4's `shared.rs` (three runs each) and passes with the
changes; the parts drawn twice failed with only the holed look switched off.

## Findings from scaled children drawn anew in a layout change on the GPU

On 2026-12-10, the two cases left in the library by
[the long frames of scaled children on the GPU](#findings-from-the-long-frames-of-scaled-children-on-the-gpu)
(neither showed in `tiles-prototype`): a child drawn anew at its own size in a frame where
another child is laid out at a new size was still rendered into a texture inside that
frame, and a render inside a frame took the children not drawn yet in it from their last
frame's drawing, which a layout change (or new content) may have made stale.

**Tests first** (`gtk-smth/tests/scaled_text.rs`, both failing before the change):
`same_size_content_live_in_a_layout_change`: four cards in a `MasonryLayout` (each as
tall as its content: in a grid every card is as tall as the tallest, so one taller card
resizes them all), moving scaled, after a calm frame, with no time between frames and
room in the frame for every texture: card 0 (drawn first) gets new content at its size
and card 3 (drawn last) a line that makes it taller. In that frame nothing is rendered
(was one render: card 0's texture, and others' with it), card 0's new content shows, and
every card is within 12 of 255 of GSK's live drawing on the pixels.
`no_stale_drawing_in_a_frame_render`: the cards wait for textures with no time between
frames while card 3 (drawn last) draws anew in every frame; in the frame where card 0's
wait ends in a render inside the frame, no texture is dropped unused (was 1: card 3 from
its last frame's drawing), and the frame is as close to GSK's live drawing. A hidden
counter of textures dropped without being drawn (`__private::scaled_cache_unused`) tells
it.

**The change** (`scaled_cache.rs`). Each scaled child's state also keeps the child widget
and its size when last drawn. Whether a frame is a layout change is asked once a frame,
and only when a child's new content comes at its own size: one of the GPU children of
that frame clock was drawn in this frame with a new size, or, not drawn yet, is now laid
out at another size than in its last frame (the layout is done before the drawing, so
the answer doesn't depend on the order the children are drawn in). In a layout change
such new content is drawn live in its frame and left out of the renders inside it, as
new content with a new size has been since `eeeaeb7`; its texture is rendered after the
frame. A render inside a frame leaves out a child not drawn yet in that frame whose
drawing is no longer the one of its last frame: its parent's `snapshot_child` gives GTK's
node of the child now (drawing it there if it has to, which it would later in the frame
anyway), compared with the one kept.

**Numbers.** This machine's headless session (Intel GPU, Vulkan), `tiles-prototype`
`SMTH_SEED=7 SMTH_BENCH=6 SMTH_SIZE_MODE=scale SMTH_FRAME_LOG=1`, 5 interleaved rounds
(order reversed every other round), before is `99fa519`, after this change. The owner's
Android emulator and two Java processes ran throughout (about 2.5 of 8 cores; load
average 4.7 at the start, 2.4 at the end; no wait for a low load). Range over the rounds
(median):

| | dropped | over 16.7 | p95 | p99 | max | CPU a frame | frames after a column or layout change (median of medians) |
|---|---|---|---|---|---|---|---|
| before | 24–32 (29) | 15–22 (17) | 15.5–18.9 (16.5) | 33.6–36.9 (36.2) | 39.5–44.0 (42.8) | 5.39–5.82 (5.59) | 26.1 |
| after | 28–35 (30) | 19–25 (21) | 16.8–20.5 (19.3) | 33.1–36.8 (34.3) | 39.0–44.8 (41.3) | 5.45–6.56 (5.91) | 27.4 |

The same within the noise of a loaded machine. With a build that logged each case (not
kept), 2 runs: no new content of the same size came in `tiles-prototype` (its cards get
new content only with a layout change, which resizes them), and the check of a child not
drawn yet ran 77 and 83 times, 1–2 µs each (longest 22; 0.1–0.2 ms in a 6 s run), and
left out 1 stale drawing in all. `expensive` with `SMTH_TICK=1` (new content of the same
size in every frame, the case that asks whether a frame is a layout change), 3 rounds:
CPU a frame 10.70–11.07 before, 10.83–11.03 after; 99th percentile 59.7–61.6 and
59.8–60.6; textures rendered inside frames 42–44 and 43–44 a run: unchanged.

## Findings from looking for an exact cache of scaled text with Cairo

On 2026-12-10, the open item left by drawing scaled children's shadows from images with
Cairo (above): where a scaled child is drawn live (`expensive`, `tiles-prototype`), its
text is drawn again at every new scale, about 60 % of what is left of `expensive`'s
rendering. The question was whether a cache can keep the exact look of GSK's live
drawing of that text at each scale (glyph rasters, positions, hinting, antialiasing),
and not the texture's scaled text. **It can't, from the library: nothing changed.** What
was measured, and where the fix would belong:

**Method.** A probe (not kept) inside `demos/scripts/headless.sh`, drawing GSK text
nodes with GSK's own Cairo drawing (`gsk_render_node_draw`) into image surfaces, with
the fonts and font options of a widget's Pango context (grey antialiasing, slight
hinting, metrics not hinted: the headless session's defaults); `expensive`'s scales
logged in one Cairo run (`SMTH_SIZE_MODE=scale SMTH_BENCH=6`, a build with a log line,
not kept). The source read is cairo 1.18.4 (the version here). Outside load: a Gradle
daemon (about 1.2 cores), the Android emulator (0.4) and a virus scanner (0.25); load
average about 1 during the timings, so the timings compare within one run.

**Where a glyph's pixels come from** (cairo 1.18.4). The image backend draws each glyph
at whole device pixels (`POSITION(x) = floor(x + 0.125)`) from one of four rasters a
quarter of a pixel apart (`PHASE(x)`, `cairo-image-compositor.c`), looked up in pixman's
glyph cache by scaled font and glyph (with the phase). The FreeType backend rasterizes
an outline glyph at `FT_Set_Char_Size` in 26.6 fixed point (1/64 of a pixel), with the
rest of the matrix as a 16.16 `FT_Set_Transform` (none for a plain scale), the outline
moved by the phase (`cairo-ft-font.c`). So a glyph's raster is a function of the font,
the load flags (antialiasing, hinting), the 16.16 shape, the 26.6 size and the phase.
But scaled fonts, and with them every glyph cache, are keyed by the exact font matrix
and CTM (their 2 × 2 part, as doubles; `_cairo_scaled_font_init_key`).

**Measured: the rasters are the same within a 26.6 size.** Four fonts (Ubuntu Sans 11 at
14.667 px, Noto Sans Bold at 20 px, DejaVu Sans Mono at 13.733 px, Noto Serif Italic at
30.667 px), 29–34
glyphs each, all four phases, 400 scales from 0.45 to 2.12 (scales 1 and 2 among them):
for each scale three other CTMs with the same 26.6 size (near both ends of it and in the
middle): 1,200 of 1,200 identical, byte for byte, for each font; the next 26.6 size:
400 of 400 differ.

**Measured: cairo rasterizes again for any new CTM.** A column of text 300 px wide (60
paragraphs, a 400 × 1400 surface, after a warm-up), per draw: a new scale each draw
6.2–6.4 ms; a new CTM each draw 1e-7 apart, all in one 26.6 size, the same 6.4 ms (no
raster is shared); one scale every draw 0.84–0.98 ms (the glyphs only composited); the
surface alone 0.14 ms.

**Measured: how often a 26.6 size comes back in `expensive`.** In a frame all four
documents are drawn at one scale, so they already share a scaled font within the frame.
Over 206 frames each frame's scale was new (no exact repeat), but in 115 (56 %) the body
font's 26.6 size had been drawn in an earlier frame: the spring's settling tail, where
the scale moves by 0.0002–0.002 a frame, less than 1/64 of a pixel of the font's size;
on the way (steps of 0.01–0.06) every frame is a new size. Replaying that run's scales
on the column of text: drawn as GSK draws them 1.90–2.12 ms a draw (3 rounds), each
26.6 size drawn at the first scale it was seen at (what glyph rasters shared by 26.6
size would give) 1.54–1.59, one scale throughout 0.84–0.98. So an exact cache could save
about a quarter of the text's cost in `expensive` (some 15 % of its rendering), all of
it in the settling tail, none on the way.

**Why the library can't have it exactly.**
- Cairo's cache can't be hit: the CTM at a text node is the product of the transforms
  of the nodes above it (floats, multiplied as doubles). Inside a child scaled by `s` a
  transform node can only multiply: `s × k` with a float `k` is a chosen CTM only when
  `c / s` is exact as a float (`s` a power of two). So every frame is a new scaled font
  and cairo rasterizes all its glyphs again (the 1e-7 steps above), whatever the
  library does to the nodes.
- Redrawing the text nodes at another CTM in the same 26.6 size (a transform node, and
  the glyph positions divided to put each glyph back in its place) would not even give
  the same pixels: glyph positions are whole Pango units (1/1024), and rounded they move
  glyphs across a quarter-pixel phase. At 30 scales from 0.6 to 1.0: identical at 12; at
  the other 18, 27–993 bytes off, by up to 58 of 255 (once 109, once 179), with up to 21
  glyphs on another phase by an estimate of their positions. (Drawn as it was, the rewritten nodes at the same CTM were identical at all 30.)
- Glyph rasters of the library's own, put on screen through nodes: cairo puts each glyph
  on whole device pixels; an image handed to GSK inside the scaled child (a texture
  node, a Cairo node, a mask) is drawn under a matrix that is not exactly a translation
  (`_cairo_matrix_is_pixman_translation` wants `xx == 1.0`), so pixman resamples it, and
  a Cairo node is replayed through an image of its own (see the quirks above). Text drawn
  outside the child's transform instead would change the order of drawing against what
  lies over it, and clips and opacity groups (a fade) would have to be split.

**Where the fix belongs: cairo.** A glyph raster cache in the FreeType backend (or
pixman's glyph cache as cairo uses it) keyed by what the raster depends on (the unscaled
font, the load flags, the 16.16 shape, the 26.6 size, the phase) and shared by all
scaled fonts with those, not by the exact CTM. Bitmap fonts and colour glyphs keep the
shape as doubles and would stay keyed as now. GSK's Cairo text drawing would get it
with no change, and every Cairo app animating a scale with it. For the owner to write
up by hand if wanted (no merge request); facts: the numbers above, cairo 1.18.4,
`cairo-ft-font.c` `_cairo_ft_unscaled_font_set_scale`, `cairo-scaled-font.c`
`_cairo_scaled_font_init_key`, `cairo-image-compositor.c` `composite_glyphs`. (GSK's
GPU glyph cache is keyed by the exact scale too, `gsk_gpu_cached_glyph_lookup`, but
there scaled children are drawn from textures.)

So the item stays open, narrowed to what would need cairo: text drawn live while a
child is scaled with Cairo keeps costing a new rasterization of every glyph at every
new scale; the texture's scaled text (the cache's look where frames leave time, as a
layer on other platforms) stays the only cheaper drawing, and it is not the live look.

## Findings from a floating libadwaita dialog's frames with Cairo

On 2026-12-10, the open item from the dialog flights (phase 6, above): with GSK's Cairo
renderer a floating `AdwDialog` alone costs about 43 ms a frame at 900 × 700 while it
opens or closes. Where those milliseconds go, for a note to GTK (and libadwaita) the
owner writes by hand. **The cause is in GSK's Cairo shadow drawing, set off by
libadwaita's scale animation; gtk-smth isn't involved. Nothing changed in the library.**

**Method.** Versions: GTK 4.22.4, libadwaita 1.9.1, cairo 1.18.4, pixman 0.46.4; sources
read at the tags `4.22.4` and `1.9.1`. Two throwaway C programs (not kept), all runs that
open windows inside `demos/scripts/headless.sh` (one session at a time):
- a probe that links only libadwaita (no gtk-smth): an `AdwApplicationWindow` with a
  header bar and a scrolled grid of 18 cards (a picture and a label each, like the
  gallery's grid), and a floating `AdwDialog` (header bar, a 640 × 480 picture, two
  labels: a 688 × 610 sheet; `PDLG=small`, a 320 × 240 picture, a 368 × 370 sheet),
  opened and closed every 700 ms as `SMTH_DIALOG_BENCH` does. Per frame, the CPU time
  of the paint phase (from the end of layout to `after-paint`) and of the window's
  snapshot (its `snapshot` vfunc, timed around the parent's), for the frames in which the
  dimming's opacity is between 0.02 and 0.98. It wrote the window's render node to a
  file at about half way open (scale 0.914, opacity 0.57), half way closed, with no
  dialog and with the dialog settled;
- a replay of those files with GSK's own Cairo drawing (`gsk_render_node_draw`, what
  the Cairo renderer does) into an image surface, at scales 1 and 2 (a device scale on
  the surface), whole frames, with parts left out or changed (below); runs of each
  variant interleaved, CPU time of the thread. With it an `LD_PRELOAD` shim that times
  GTK's calls into cairo (`cairo_mask`, `cairo_fill`, `cairo_paint_with_alpha`, ...),
  split by whether the CTM has a scale, and logs the arguments of the slow ones.
`perf` isn't open to a user here (`perf_event_paranoid` 4) and sysprof wants its system
daemon, so the split is by leaving out and by timing the cairo calls, not by samples.
Outside load: the Android emulator (about half a core), JVMs (about one core), clamd
(0.25); load average 1.5–3 during the live rounds and 5.6–6.9 during the
replay rounds below (stable within them; an idle machine draws the replays about 1.2
times as fast: 28.4 ms for 33.7). Three interleaved rounds each, min–max (median).

**The live frame (900 × 700, Cairo).** Per animated frame, as the app counts it:

| Run | Paint, CPU ms a frame (median of a run; the gallery's: its average) | Frames a second while it moves |
|---|---|---|
| Probe, no gtk-smth | 31.0–35.8 (31.6) | 26–29 (27) |
| Probe, the smaller dialog (368 × 370) | 19.1–22.8 (19.5) | 39–47 (44) |
| Probe, nothing under the dialog but the header bar | 20.0–21.9 (20.3) | 38–42 (38) |
| Probe, reduced motion (libadwaita fades, no scale) | 15.9–17.0 (16.1) | 52–56 (53) |
| Probe, window 600 × 500 | 22.8–27.5 (23.2) | 35–38 (38) |
| Probe, window 1600 × 1000 | 41.6–48.1 (42.9) | 19–21 (20) |
| Probe, GL renderer | 1.2–2.8 (2.1) | 57–59 (58) |
| Probe, Vulkan renderer | 3.4–4.1 (3.8) | 57–59 (59) |
| `gallery` `SMTH_DIALOG_BENCH`, no flight (`SMTH_GALLERY_ELEMENTS=0`) | 38.6–40.5 (40.5) | 23.5–25.0 on screen |
| `gallery`, the photo flying | 37.0–39.0 (37.3) | 24.6–27.3 on screen |

The window's snapshot is 0.02–0.03 ms a frame (median; 0.1–0.2 on average): libadwaita
only reallocates the sheet, and every other widget's node is reused. Layout is 0.04 ms
(the gallery's update and layout 0.2–0.3). So **the frame is GSK's Cairo rendering**,
more than 99 % of it. With the dialog settled open nothing is drawn (no frames); its transform is then a plain
translation (`gsk_transform_scale` drops a scale of exactly 1, `gsk_transform_scale_3d`),
and its opacity node is gone.

**Where the rendering goes** (replay of the half-way frame, 900 × 700, the 688 × 610
sheet, CPU ms per frame):

| Variant | Scale 1 | Scale 2 |
|---|---|---|
| As drawn | 33.2–34.0 (33.7) | 142.7–146.0 (145.3) |
| The sheet's outset shadows left out | 17.2–17.7 (17.3) | 31.0–31.3 (31.3) |
| The sheet's scale replaced by a translation to the same centre | 17.7–18.0 (18.0) | 34.3–35.0 (34.8) |
| The sheet left out (the page under the dimming, and the dimming) | 14.3–14.7 (14.4) | 23.2–23.7 (23.3) |
| No dialog (the page alone) | 13.2–13.5 (13.3) | 18.4–18.6 (18.6) |
| The dimming left out | 32.4–32.9 (32.9) | 138.3–141.3 (141.3) |
| The opacity groups replaced by their child | 31.8–32.5 (32.2) | 135.3–141.4 (137.5) |

- **The page under the dimming: 13 ms** at scale 1 (19 at 2). The dimming's opacity
  changes every frame, and the dimming covers the window, so GSK's diff damages the
  whole window and the page is drawn again in full in every frame. That part is what
  any full-window fade costs with Cairo (GSK keeps no drawn layers). The dimming itself
  (0.8 ms; 4 at scale 2) and both opacity groups (1.5 ms; 8 at scale 2; the sheet's is
  a `cairo_push_group` the size of the sheet) are small.
- **The sheet's two blurred box-shadows: 16 ms** at scale 1 (49 % of the frame), **114
  ms** at scale 2 (78 %). The sheet's own drawing apart from its shadows is 3 ms (8).
  The CSS is libadwaita's `floating-sheet > sheet` (`src/stylesheet/widgets/_dialogs.scss`):
  `box-shadow: 0 0 14px 2px, 0 0 5px 2px, 0 0 0 1px`, radius 15. The third (no blur) is
  cheap. Blur 0 for the other two (same spread), in a run on the idle machine: 15.8 ms
  against 14.9 without them and 28.5 as drawn.
- **Only while the sheet is scaled.** Replace the scale by a translation and the
  shadows cost 0.7 ms (scale 1) as on any other card. `AdwFloatingSheet` scales the
  sheet from 0.8 to 1 (`MIN_SCALE`) with its opacity, on a spring with damping 0.62
  (`adw-floating-sheet.c`, `adw_floating_sheet_size_allocate` and
  `open_animation_cb`), so every frame of the open and the close is scaled, the
  spring's overshoot above 1 too. With reduced motion (`use_fade`, from
  `gtk-interface-reduced-motion`) there is no scale, and the live frame is 16 ms.

**The cause, in GSK.** `gsk_outset_shadow_node_draw` (`gsk/gskoutsetshadownode.c`)
draws a blurred outset shadow in nine parts, each clipped by the ones before
(`cairo_region_t remaining`), inside an even-odd clip of the outline and the shadow's
box. The four corners are masks cached by blur radius and corner size
(`gsk_cairo_shadow_draw_corner`, `gsk/gskcairoshadow.c`); scaled, they cost 0.35 ms a
frame for both shadows. The four sides (`gsk_cairo_shadow_draw_side`) are drawn anew
every time: `gsk_cairo_blur_start_drawing` (`gsk/gskcairoblur.c`) makes an A8 surface
one pixel long along the side (`GSK_BLUR_REPEAT`), at the CTM's scale as its device
scale (`apply_current_scale`), fills and blurs it, and `gsk_cairo_blur_finish_drawing`
masks it back along the side with `CAIRO_EXTEND_REPEAT` (`mask_surface_repeat`, the
pattern's filter left at `CAIRO_FILTER_GOOD`). The shim's count for the half-way frame:
**the eight side masks of the scaled sheet take 12.8 ms a frame at scale 1 (1.0–2.7 ms
each) and 98.6 ms at scale 2**. The page's 60 unscaled side masks take 0.8 ms together.
Logged, one of the slow ones: a 1 × 73 strip, device scale 0.914, device offset
(−31.43, 38.50), CTM `scale 0.914, translate (135.57, 71.22)`, clip 619 × 40 in user
space. Without a scale the strips land on whole device pixels as far as measured (an unscaled
side mask takes about 0.01 ms); with a scale the strip's matrix to the device is a
translation by a fraction of a pixel (the scales cancel, the offsets don't), and
cairo then has pixman resample a repeated pattern with a smoothing filter instead of
copying it. A cairo-only
test with the logged arguments: a fractional translation alone (scale 1, the strip off
by 0.57 px) costs 6.0 ms a side against 0.5 at a whole pixel, the same with
`CAIRO_FILTER_BILINEAR`; `CAIRO_FILTER_NEAREST` 0.5; the strip stretched with
`CAIRO_EXTEND_PAD` instead of repeated 0.6. Inside GTK, `NEAREST` on the side masks
alone (set by the shim) gives back a third to a half of the shadows' cost: the frame
33.7 → 28.0 ms (scale 1), 145 → 91 ms (scale 2); the rest is the clips, which under a
scale are no longer on whole pixels either.

**Size.** The sheet's shadows grow faster than the sheet's outline: 5.8 ms (scale 1) and
33 ms (scale 2) for the 368 × 370 sheet, 16 and 114 for the 688 × 610 one (replays,
three rounds each; the outline is 1.8 times as long). The page under the dimming grows
with the window (13 ms at 900 × 700; live, 1600 × 1000 is 43 ms a frame with the big
sheet). Scale 2 makes the shadows 6–7 times as dear, the page only 1.4 times.

**GL and Vulkan.** The same frames with `gtk4-rendernode-tool benchmark` (wall time per
render with the result downloaded, 20 runs): no dialog Cairo 7–8 ms, GL 5, Vulkan 6;
half way Cairo 28 ms, GL 7, Vulkan 9. Live, GL and Vulkan keep 57–59 frames a second
at 2–4 ms of CPU a frame. The GPU renderers draw a blurred outset shadow as one box
shadow operation (`gsk_gpu_box_shadow_op` from
`gsk_gpu_node_processor_add_outset_shadow_node`, `gsk/gpu/gskgpunodeprocessor.c`),
with no strips and nothing that depends on whole pixels.

**gtk-smth isn't involved.** The probe has no gtk-smth and shows the same split; the
gallery's frame (37–41 ms) is the probe's plus a heavier page under the dimming (its
own grid of photo cards), the same with and without the flight. In
the window's node the sheet and its shadows are libadwaita's widgets' and GSK's
drawing.

**What a fix upstream could be** (for the owner's note; measured where it says so):
- **GSK, Cairo renderer (the cause):** draw a blurred outset shadow in device space when
  the CTM is a scale and a translation: map the outline through the CTM, scale the blur
  radius, spread and offset by it, and draw the nine parts with the CTM's scale taken
  out, so the clips and the strips land on whole pixels as they do unscaled. Emulated
  in the replay (each shadow node rebuilt at the scaled size under a `scale(1/s)`, which
  leaves GSK a plain translation): the half-way frame **33.7 → 21.3 ms** at scale 1
  (21.3–22.4) and **145 → 45 ms** at scale 2 (44.1–45.4); the 368 × 370 sheet 21.2 →
  18.1 and 58.8 → 32.5. Pixels against GSK's own drawing: at most 3 of 255 off, in
  0.09 % (scale 1) and 0.14 % (scale 2) of the channels. A smaller change: in
  `gsk_cairo_blur_finish_drawing`, snap the strip's position to whole device pixels (or
  set `CAIRO_FILTER_NEAREST` on it: it is the same along the side anyway); measured
  with `NEAREST` only: a third to a half of the shadows' cost (above).
- **libadwaita (works around it, doesn't fix it):** the sheet's shadow could stay out of
  the scaled subtree (drawn by the floating sheet at the scaled box), or the open and
  close could fade without a scale under the Cairo renderer, as with reduced motion
  (16 ms live). Neither removes the full redraw of the page under the dimming (13 ms at
  900 × 700), which any animated full-window dimming costs with Cairo.
- Facts for a note: GTK 4.22.4, libadwaita 1.9.1, cairo 1.18.4, pixman 0.46.4;
  `gskoutsetshadownode.c` `gsk_outset_shadow_node_draw`, `gskcairoshadow.c`
  `gsk_cairo_shadow_draw_side`, `gskcairoblur.c` `gsk_cairo_blur_start_drawing`,
  `apply_current_scale`, `mask_surface_repeat`, `gsk_cairo_blur_finish_drawing`;
  `adw-floating-sheet.c` `adw_floating_sheet_size_allocate`, `MIN_SCALE` 0.8;
  `_dialogs.scss` `floating-sheet > sheet`. Reproduces with plain libadwaita and
  `GSK_RENDERER=cairo`: any floating `AdwDialog` opening over a window.

## Findings from frame checks under heavy load (2026-12-11)

`shared_nav_cairo` failed three times on 2026-12-10 with "frames in the middle were
looked at (1)" while other programs kept the load around 10, and passed once it fell
below 3. Reproduced in the headless session with 12 busy loops on the 8 cores: 10
failures in 10 runs (one frame in the middle, or none).

- **The cause: the test.** libadwaita's slide is between 15 and 85 % of the way for
  about 100 ms (idle: three frames looked at opening, two closing). Each frame looked at
  there draws the layer three times with Cairo, and under load one late frame (66–150
  ms) goes past the middle at once. libadwaita's spring can't be slowed down from
  outside. Nor is there time between frames under load to render the box shadow's
  kept references: they are rendered once the flight is over and kept, so the check
  that two frames drew the box's shadow from them failed next (2 in 10) once the first
  was fixed.
- **The fix.** The page opens and closes again until each way has had two frames in the
  middle in all and two of them drew the box's shadow from kept references (at most 30
  rounds). Every frame in the middle of every round is checked as before (byte-exact
  against GSK, the kept shadow within 8). The cards' shadows are rendered into images in
  one frame of the first opening and in no later round, which checks more than before.
  Under the same load after: 0 failures in 15 runs, idle 0 in 3.
- **The same cause:** `scaled_text::drawn_from_textures_and_live_at_rest` with Cairo
  ("checked frames on the way", 6 failures in 8 under that load). The cards now move to
  and fro until three scaled frames were checked; each move's own checks (few textures,
  drawn live and the same pixels once settled) are made after every move. Under load it
  needed two moves and no longer failed.
- **Not the same cause, left as they are:**
  - `scaled_text::cairo_textures_between_frames` and the second half of
    `no_render_without_time` ("from textures once there is time") fail every time with
    Cairo under load (8 of 8 with 12 busy loops, 6 of 6 with 8, 6 of 6 with 4). The Cairo
    frames of the four cards of text then use the whole refresh, so a texture never fits
    before the next frame, and the library never renders one inside a frame with Cairo (by
    design). Repeating the move did not help: 0 to 10 textures drawn in 20 moves. Without
    a change to that design, these two can only pass on a machine with time to spare.
    (Changed since: Cairo renders inside a frame after 8 late frames, and both pass
    under this load; see
    [inside a frame with Cairo](#findings-from-rendering-scaled-children-inside-a-frame-with-cairo-2026-12-11).)
  - `shared_nav_lists::interrupted_once_and_twice` failed 1 in 10 and 1 in 12 under
    the same load ("no faster from the first turn on"). The push's first frame came 100
    ms late, the page passed half way in one frame, and the speed before the turn was
    the mean speed across that late frame, below the element's speed at the turn.
    Repeating a case until the three steps before each turn came on time doesn't work:
    the "once" case turns at 40 %, which comes within three frames of the start even
    idle, and the other checks of that test (it gets to the page, back in the row) then
    failed more often under load, as each case ran many times. (Done 2026-12-12: see
    [late frames around a turn](#findings-from-late-frames-around-a-turn-2026-12-12).)

## Findings from `scaled_text` failing at low load (2026-12-11)

`scaled_text` failed 3 of 7 runs at a load of about 1.2–1.5 (the owner's Android emulator,
Java processes and a virus scanner running). Reproduced in the headless session, the
binary run 20 times in one session: 4 failures, all
`same_size_content_live_in_a_layout_change` (GPU) "nothing rendered inside the frame of
the layout change" (one render of one texture in it).

- **The cause: the library.** With a log of each scaled child's turn (not kept), card 0's
  new content came in that frame with `changed`, not `relaid`, and `layout_change` gave
  its answer without looking: it was kept for (the frame clock's address, frame 7). The
  test's window is new, and the one of the test before (`resized_content_live_in_its_frame`)
  had been destroyed: its frame clock's memory went to the new clock, which counts from
  0 again, and the answer kept for the old clock's frame 7 (no layout change) was taken.
  The render inside the frame was card 0's (and so the fix of `7d59301` didn't hold in a
  second window opened after one closed, whenever the frame numbers met). The same key
  kept a frame's render budget (`gpu_batch`), and the frames children waited for a
  texture in (`gpu_calm`) were told apart by the frame's number only, any clock's.
- **The fix.** A frame is kept with its frame clock held weakly (`ClockFrame`): a clock
  that went no longer matches, and another clock's frame doesn't either. No test makes
  the address come again on purpose; the sequence of the tests does in about one run in
  five (the test failed 4–9 times in 20 before).
- **Cairo, `no_render_without_time` "from textures once there is time" at low load: the
  test**, the cause of the heavy-load findings above. Logged at a load of 1: the debug
  build's Cairo frames of the four cards of text leave between −25 and +9 ms before the
  next frame, so a moment of other work (the virus scanner took 60 % of a core all along)
  leaves no time in a whole move. The library catches up within a few frames once there is
  time (the time between frames is learned again from 36 µs to 1.6 ms in four frames).
  The checks "once there is time" in it and in `cairo_textures_between_frames` now move
  the cards to and fro until a move draws them from textures, at most 6 moves; a library
  that renders none once there is time fails all of them. Under heavy load (10 and more)
  they still fail, as before.
- **Two more checks that failed at low load, both the test:**
  - `resized_content_live_in_its_frame` "the new line drawn in the frame it came: 0
    dark pixels": the frame was the same as GSK's live drawing of it on every pixel. The
    line was appended at the bottom of the card, and the card is drawn cut off at its box,
    which grows to the new size as it moves; near the end of the move (scale 1.04–1.08,
    when finding a calm frame took long) the line was not inside the box yet. The line now
    goes at the top of the card, under its band (the card grows as much).
  - "a calm frame while it moves" (`resized_content_live_in_its_frame`, the layout-change
    test) and `no_stale_drawing_in_a_frame_render` "a render inside a frame after
    waiting": a move whose frames have no time between them, or are late so that the
    move ends before the cards waited 8 frames. They now move again, at most 6 times.
- **Before and after**, the binary from before and after run in turn in one headless
  session, 20 runs each, load 0.7–1.4: before 11 passed (8 failures were the layout
  change, 1 "a calm frame"), after 20 passed. An earlier pair at 1.4–2.8, before the last
  two test changes: 11 and 19.

## Findings from keeping glyph extents in the Pango fork (2026-12-11)

The last open text item: the extents of every run at the end of a re-layout. Details,
method and tables in
[shaping-cache.md](shaping-cache.md#glyph-extents-2026-12-11).

- **What it costs**: on the 2017 machine, a C loop over the demo's text in Ubuntu Sans 11
  re-lays it out wrapped in 8.1 µs; computing the extents of its runs' 160 glyphs takes
  2.2 µs of that (one `pango_font_get_glyph_extents` per glyph; PangoCairo already has
  a small cache per font behind it, so it is the calls, not HarfBuzz). Ellipsized: 1.2 of
  9 µs.
- **Change, on the fork's `shape-cache` branch** (tagged `shape-cache-3`): a
  layout that is laid out again from the shaping cache keeps a table per font of the
  glyph extents it asked for (ink rectangle, logical y and height, all that the
  extents code uses), with the same arithmetic in the same order. Keyed by font and
  glyph, so it can't go stale; dropped and copied with the rest of the cache; at most
  1024 glyphs per font and 8 fonts; a layout laid out only once doesn't get one. The
  glyph loop goes from 2.2 to 1.3 µs; the rest is arithmetic.
- **Exactness**: a new Pango test (`tests/test-extents-cache.c`) compares every layout,
  line, run, cluster and character extent of re-used layouts with new layouts and, byte
  for byte, with the same sweep in a child process with `PANGO_SHAPE_CACHE=0`;
  `pango_cache_check` now compares the extents as well (9120 of 9120, also on
  `shape-cache-2` and 1.57). Five broken builds fail them. Pango's suite as before;
  AddressSanitizer clean.
- **Gain**: 11.7 → 10.3 µs wrapped (-12%), 11.1 → 10.4 ellipsized, `GtkLabel` wrapped at
  a new width 25.7 → 23.1. In the tile demo the difference is inside the spread between
  rounds on the GPU, half and a quarter core: text is small next to rendering there.
  A per-run cache wouldn't help further: at a new width every line breaks elsewhere, so
  every run is new.
- **Not tagged**: the owner decides whether it gets `shape-cache-3`; the guide pins the
  commit until then.

## Findings from drawing a container transform's pictures without GSK's copy (2026-12-11)

The open item: with Cairo, GSK copies a whole-page container transform's page picture
into a new Cairo surface in every frame it draws it, before compositing it scaled. Find
an exact way around the copy, or record why not. Result: there is no exact way with
GTK 4.22 and cairo 1.18, and the closest one (within 3 of 255) costs as much as the copy
it saves in real frames. Not shipped.

**Method.** pascal, all inside `demos/scripts/headless.sh`. GTK 4.22.4 and cairo 1.18.4
sources (`gsktexturenode.c`, `gskcaironode.c`, `gskopacitynode.c`, `gskclipnode.c`,
`gskroundedclipnode.c`, `gsktransformnode.c`, `gskroundedrect.c`, `gdktexture.c`,
`gdkcairoprivate.h`; cairo's `cairo-spans-compositor.c`, `cairo-image-source.c`,
`cairo-recording-surface.c`, `cairo-surface-snapshot.c`, `cairo-matrix.c`), pycairo
models, then a prototype in the library (a module that replayed GSK's drawing from kept
surfaces), compared byte for byte with GSK's drawing of the texture nodes, and timed in
the demos in interleaved rounds (kept surfaces on and off, the order reversed every
other round, 8 s each). Outside load at times: an Android emulator (qemu, about half a
core) and clamd; 1-minute load 1–5 idle.

**No texture type avoids the copy.** `gsk_texture_node_draw` calls
`gdk_texture_download_surface` for every texture that fits Cairo's size limit, and that
always makes a new image surface and downloads into it; GDK keeps no surface with a
texture for this (render data is the GPU renderers'), and `GskTextureScaleNode` draws the
same way. So the only other source GSK's Cairo renderer can be given is a Cairo node.

**Why a Cairo node of a kept surface isn't the same pixels** (three causes, found in
turn):

1. *cairo replays a recording under a scale in fixed point.* `_cairo_path_fixed_transform`
   takes a scale-and-translate matrix through `_cairo_path_fixed_offset_and_scale`, with
   the scale in 24.8 fixed point: 0.8 becomes 205/256, so a page's far edges move by a
   quarter of a pixel (pycairo: the right column 137 of 255 against GSK's 77, with a
   solid fill). This is what the earlier attempt (a kept Cairo node under the scale) ran
   into: 10–41 of 255 at the edges. Fixed by recording in device pixels, transforms
   inside, the node under a scale of one over the surface's: replayed under a scale of 1,
   the paths are where GSK puts them (pycairo, 432 cases of scales, offsets, clips and
   fades: the same bytes).
2. *cairo puts a recording onto a surface that isn't clear through an image of its own*
   (`_pixman_image_for_recording`: a clear image of the drawn area, the recording
   replayed into it, then composited); only onto a clear surface (an opacity group) does
   it replay straight onto it. For one layer that is the same result; for several layers
   put together in that image first (the box's colour, then two faded ends) it rounds
   differently: up to 2 of 255 across every see-through pixel. Fixed by one recording per
   texture, with the clips, the opacity group and the transforms above it inside (GSK's
   drawing functions replayed call for call: `gdk_cairo_rectangle_snap_to_grid` for the
   group, `gsk_rounded_rect_path` with its sums in floats, the pattern matrix from
   `width / bounds.width` in floats), and everything else left to GSK under the same
   steps rebuilt as nodes; an opacity group with more than one child left whole.
3. *pixman's source offset depends on the origin.* cairo fits pixman's 16.16 transform
   at the middle of each operation's extents (`_cairo_matrix_to_pixman_matrix_offset`),
   worked out from the origin of the surface it draws on; the image the recording is
   replayed into (and a group inside it) has another origin than the window surface, so
   a scaled picture is sampled up to about 1/65536 of a pixel elsewhere and some pixels
   round the other way. This one can't be fixed from outside: the origin is where
   cairo's damage clip and the drawn area meet. A picture at its own size (no 16.16
   offset to fit) is the same bytes.

**How close it came** (the prototype, against GSK's drawing of the texture nodes): 300
container-transform boxes at scales 1 and 2 (a page picture and its smaller copy, a
picture between device pixels, sharp and rounded corners, faded ends, a colour, a box
clip, the layer moved by whole device pixels), pictures of noise (the worst case):
within 3 of 255 in 669,059 of 698,880,000 bytes (0.1 %), mean 0.001 of a step; 72 cases
of an unscaled picture under the same clips and fades: the same bytes. In
`shared_nav_cairo.rs` (a real `AdwNavigationView`, frames in the middle of the way):
within 2, in 0–72 of 1,341,440 bytes a frame. Nothing copied: the surface was made over
the texture's own memory (`gdk_texture_downloader_download_bytes` gives the texture's
bytes for a Cairo renderer's texture), and a recording's snapshot of an image surface is
copy-on-write and shared between frames (pycairo, a 4000 × 4000 source drawn small: 0.22
ms a frame from a recording, 36 ms with a copy).

**What it saved: nothing measurable.** CPU a frame of the frames that move, the demos'
own meter, min–max (median):

| idle, 6 rounds | kept off (GSK copies) | kept on | on − off |
|---|---|---|---|
| `mail` | 9.10–10.33 (9.77) | 9.12–10.55 (9.69) | −0.36–+0.34 (−0.03) |
| `long-list`'s row | 5.80–6.59 (6.27) | 5.76–6.99 (6.27) | −0.31–+0.45 (+0.02) |
| `springs` | 6.37–7.39 (6.68) | 6.49–7.45 (6.79) | −0.01–+0.52 (+0.05) |

| every core busy, 4 rounds | kept off | kept on | on − off | frames a second, off → on |
|---|---|---|---|---|
| `mail` | 14.23–15.79 (15.70) | 14.47–16.11 (15.14) | −1.21–+0.39 (+0.14) | 35.1 → 36.0 |
| `long-list`'s row | 9.51–12.01 (10.93) | 10.31–11.48 (11.21) | −1.70–+1.78 (+0.38) | 46.0 → 45.8 |
| `springs` | 12.49–13.49 (12.96) | 12.66–13.66 (13.45) | +0.11–+0.81 (+0.20) | 37.4 → 38.7 |

Idle every case 58–60 frames a second either way; 150–220 pictures a run drawn from
kept surfaces, none left to GSK. `SMTH_RENDER_PROFILE` (frames kept and drawn again
offline, one run each) showed `long-list`'s row at 5.32 against 6.69 ms a frame, but
that offline replay is not what the window does, and the interleaved rounds don't show
it. Where the copy went: cairo's image for the recording is allocated, cleared and
composited in every frame instead, about the size of the drawn picture, which is about
what the copy cost (0.1–0.4 ms).

**Facts for the owner's notes** (no MR): GTK — GSK's Cairo renderer downloads a texture
into a new surface in every `gsk_texture_node_draw` (it could keep the surface with the
texture, as the GPU renderers keep render data); cairo — a recording replayed under a
scale has its paths scaled with a 24.8 fixed-point factor
(`_cairo_path_fixed_offset_and_scale` from `_cairo_path_fixed_transform`), so a scaled
recording's edges move by up to 1/512 of its size.

## Findings from rendering scaled children inside a frame with Cairo (2026-12-11)

The owner's decision on the open item "with Cairo and every core busy, a scaled child
never gets its texture": with the Cairo renderer, do what the GPU path does, and render
a texture inside a frame once a child has waited long enough with no time between
frames, accepting one longer frame so that the frames after it are cheap.

- **The change** (`scaled_cache.rs`). A Cairo child drawn live while it wants a texture
  counts the frames it waits, and after `WAIT_FRAMES` (8, the GPU's) its texture is
  rendered inside the frame. The GPU path's rules are reused where they apply: the
  frame's budget (shared, the first render of a frame always fits), the layout-change
  rule (the Cairo children are listed for `layout_change` too, with the per-window
  frame clock keys of f7c6568; with Cairo nothing at all is rendered inside a frame of a
  layout change), and the stale-drawing rule, which can't come up: a Cairo render has no
  fixed cost to share, so there is no batch, and each child renders its own drawing of
  this frame in its turn. Only a drawing that held still since the last frame is
  rendered (one that changes in every frame would be drawn once from it). The texture
  is drawn as between frames: the same surface, culling and clip, the rows left in one
  band (a render begun between frames goes on from its rows). New content stays live
  in its frame, as before.
- **Only late frames count as waiting.** First counted were all frames drawn without a
  texture, as on the GPU. Idle, `expensive`'s Cairo frames (about 14 ms) are on time but
  leave no time between them, so its documents waited 8 frames and were rendered inside
  one (about 4 ms each): 49–52 frames dropped (51) against 20–23 (21) before, 42–46
  over 16.7 ms against 10–22, the same CPU a frame. A render there makes a frame on
  time late, and the frames after it were on time anyway. So with Cairo a frame counts
  only when it came late (its frame time a refresh and a half or more after the frame
  before's): where drawing live misses refreshes anyway. A frame drawn again in the
  same frame (a test's check) counts once.
- **Textures are GSK's drawing.** A texture drawn in one band (a render inside a frame
  from nothing) has the same bytes as GSK drawing the child at that zoom (unit test
  `a_texture_in_one_band_is_gsks_drawing`: a card with libadwaita's shadows, and a
  large blurred one, at four zooms). Found on the way, **not fixed**: a texture rendered
  between frames in several bands is not. A card's blurred shadows differ by up to 66 of
  255 (bands of 8 rows; up to 42 in bands of 37) on some pixels, as before this change
  (fixed: [below](#findings-from-making-textures-drawn-in-bands-gsks-drawing-2026-12-11)).
- **Tests** (`scaled_text.rs`). New `cairo_in_frame_after_waiting`: with frames made
  late (each sleeps until a refresh after the next frame should start), the cards are
  live and nothing is rendered until they waited (not before the 7th frame seen of
  the move), then all four are rendered in one frame and drawn from them, within 12
  of the live drawing; while a card grows by a line in every frame (a layout change),
  nothing is rendered inside a frame however long they waited, and all four are rendered
  in the first frame after it (with the layout rule taken out, it fails in that frame).
  `no_render_without_time` keeps frames on time with no time between them: nothing
  rendered between frames, and nothing inside one unless the test itself saw 8 late
  frames (with every late check taken out of the library, it fails at frame 8).
  `cairo_textures_between_frames` now draws from textures in any move (between frames,
  or inside a frame after waiting), puts the new content in early in a move of its
  own, and counts the textures rendered inside a frame with those rendered between
  them. `shadows_from_images` and the new test use 1.5 s moves at an even pace
  (`set_timed`, linear), so a move outlasts the wait when frames come late; the
  shadow check looks at the frames before the render inside one.
- **Under heavy load** (the Cairo half of the test binary, 12 busy loops on the 8 cores
  started by the script itself, load 6.6–14.5, before and after in turn): before failed 5
  of 5 (`cairo_textures_between_frames`: no texture in 6 moves, 0 drawn from one in 260–
  288 live), after passed 5 of 5 (all 11). An earlier round with 1.5 s moves only in the
  new test failed `shadows_from_images` 2 of 4 ("checked 2 scaled frames"), fixed as
  above. **At a medium load** (4 busy loops; load 8.5–12.4, partly the loops of the run before
  dying down) both failed 2 of 3 (the
  "from textures" moves): the frames take the whole refresh but rarely come late, so
  nothing is rendered inside one, as before. Idle the binary passes.
- **Numbers** (Cairo, `scale`: `expensive` `SMTH_BENCH=6`, `tiles-prototype`
  `SMTH_SEED=7 SMTH_BENCH=6`; 3 interleaved rounds, the order reversed every other
  round; min–max (median); the release builds before and after; "busy": 8 busy loops of
  the script's own; outside load before each run idle 1.5–4.3 (the owner's processes),
  busy 2.7–11.2 with the loops):

| | | dropped | over 16.7 | p99 ms | longest ms | CPU ms a frame | from a texture | inside a frame |
|---|---|---|---|---|---|---|---|---|
| `expensive`, idle | before | 21–26 (23) | 16–25 (22) | 60–70 (68) | 64–84 (72) | 14.0–15.9 (15.8) | 0–3 | 0 |
| | after | 22–25 (24) | 11–20 (18) | 59–69 (69) | 72–77 (76) | 13.4–15.7 (15.6) | 0–44 | 0 |
| `tiles-prototype`, idle | before | 19–20 (20) | 52–57 (52) | 33–42 (37) | 53–61 (53) | 11.1–11.2 (11.2) | 8–29 | 0 |
| | after | 18–25 (18) | 55–61 (59) | 34–40 (34) | 45–50 (48) | 11.0–11.6 (11.0) | 8–53 | 0–10 |
| `expensive`, busy | before | 190–215 (198) | 81–101 (99) | 167–301 (262) | 252–360 (280) | 34.2–39.0 (36.8) | 0 | 0 |
| | after | 192–219 (192) | 62–75 (66) | 241–300 (274) | 291–333 (330) | 36.7–41.6 (37.1) | 8–31 | 7–13 |
| `tiles-prototype`, busy | before | 198–218 (201) | 98–123 (120) | 131–149 (138) | 175–187 (185) | 21.7–22.7 (21.8) | 0–6 | 0 |
| | after | 179–229 (209) | 99–125 (112) | 110–152 (149) | 118–170 (164) | 21.6–22.1 (21.8) | 43–83 | 22–33 |

  ("from a texture": frames of a child drawn from a kept texture, a run; "inside a
  frame": textures rendered inside a frame after waiting, a run, 11–16 ms each on
  average in `expensive`, 3–7 ms in `tiles-prototype` busy.)
- **What it gives.** Idle nothing changed (within the rounds' spread). With every core
  busy the scaled children now get textures (none before) and are drawn from them for
  a while, but the frame numbers stay within the spread: dropped frames, p99 and CPU a
  frame the same; `expensive` has fewer frames over 16.7 ms (66 against 99) and its
  longest frames are a little longer (the frames with renders), `tiles-prototype`'s a
  little shorter. A texture is drawn for few frames before the scale leaves its zoom or
  the benchmark changes the layout again (every 120 ms in `tiles-prototype`, 700 ms in
  `expensive`), and a frame with every core busy is long for other reasons too. The
  first variant (every frame counting) is the idle row above: more frames drawn from
  textures idle (212–602 a run), CPU a frame 9.7 against 11.0 in `tiles-prototype`, but
  `expensive` dropped twice the frames.

## Findings from leaving out what a container transform's box covers (2026-12-11)

The open item: with Cairo, a whole-page container transform (`mail`, `long-list`'s row,
`springs`) draws the whole old page under the scrim in every frame (the scrim's strength
changes, so the renderer damages the whole layer), and the owner doesn't want a picture
of it. The idea followed here: the opening (or closing) box is opaque where its colour
or an end's content is, and is drawn over the page in the same frame, so what lies
wholly under it needn't be drawn. Done, the same bytes as before; with Cairo it takes
about half of the page's drawing away over a transition, which is a small part of a
frame.

**Method.** pascal, everything inside `demos/scripts/headless.sh` (scale 2: a 2560 × 1600
monitor of the headless shell, set to scale 2 over its own `DisplayConfig`). A temporary
log in the layer measured, in every frame of the demos' benchmarks (8 s, Cairo and GPU),
how much of the page the layer draws under the scrim (its part where the upper page is)
lies inside the box's opaque whole device pixels, how many of the page's leaf nodes,
and what the page costs to draw with Cairo with and without them (the page's node drawn
again offline onto an image surface the size of that part, the best of three; the
outside load makes single numbers noisy, the totals and ratios held from run to run).

**How much the box covers** (per frame, by how open the box is; "of the part": of the
page the layer draws under the scrim, "of the page": of the whole page, as the upper
page slides in or out the layer draws less of it; Cairo):

| Cairo | openness < 0.25 | 0.25–0.5 | 0.5–0.75 | 0.75–0.9 | ≥ 0.9 | all frames: of the part / of the page; the page's Cairo cost |
|---|---|---|---|---|---|---|
| `mail`, opening | 10 frames, 1 % | 8, 35 / 15 % | 6, 61 / 41 % | 10, 82 / 70 % | 28, 95 / 92 % | 62: 67 / 59 %; 2.18 → 0.86 ms (−60 %) |
| `mail`, closing | 53, 1 % | 8, 29 / 10 % | 5, 57 / 35 % | 3, 87 / 77 % | 5, 98 / 97 % | 74: 18 / 13 %; 0.95 → 0.66 ms (−31 %) |
| `long-list`'s row, opening | 6, 0 % | 4, 39 / 15 % | 6, 63 / 40 % | 15, 83 / 70 % | 32, 96 / 92 % | 63: 77 / 68 %; 1.91 → 0.66 ms (−65 %) |
| `long-list`'s row, closing | 59, 0 % | 6, 36 / 13 % | 3, 59 / 35 % | – | 5, 98 / 97 % | 73: 12 / 9 %; 0.76 → 0.57 ms (−26 %) |
| `springs`, opening | 9, 0 % | 8, 2 / 1 % | 5, 37 / 25 % | 6, 70 / 59 % | 22, 93 / 89 % | 50: 53 / 49 %; 2.48 → 0.98 ms (−60 %) |
| `springs`, closing | 56, 0 % | 7, 0 % | 5, 41 / 28 % | 2, 81 / 72 % | 5, 99 / 99 % | 75: 11 / 10 %; 0.94 → 0.58 ms (−38 %) |

Leaves left out (whole or split), at ≥ 0.9 open: `mail` 47–50 % of 296 (114 in another
run), `long-list` 42–60 % of 98, `springs` 61–91 % of 22. The cost of the part with a
box over it: −56 % (`mail`), −64 % (`long-list`), −63 % (`springs`) in the frames with
something covered. On the GPU the covering by colour is the same for `mail` and
`springs` (65 / 57 % and 49 / 44 % of the part / page opening, 13 / 10 % and 12 / 12 %
closing); `long-list`'s row covers nothing there (see below).

Opening, Material's curve is fast at its start, so about half the frames have the box
more than nine tenths open, covering 92–97 % of the page; closing, most frames are in
the slow tail near the row (openness under a quarter), where it covers nothing. Of the
leaves, fewer go than of the area: the ones that cross the box's edge stay (a row's
border is as wide as the page, the canvas in `springs` is one Cairo drawing of the whole
page).

**When it may be left out** (in each frame, from what is drawn in the box in that
frame):

- The box's colour (`container-color`) when it is opaque: its rounded outline's inside
  (the box less `radius·(1 − 1/√2)` on each side: each corner's arc meets that rectangle
  at 45°), cut by the flight's clip.
- With Cairo, also each end's content drawn at full opacity (no opacity group: not
  while it fades in or out, nor in the middle of `FadeMode::Through` and `Cross`) where
  GSK says its drawing is opaque (`gsk_render_node_get_opaque_rect`, GTK 4.16, looked up
  at run time: on 4.14 nothing is left out for content), placed and scaled as drawn and
  cut to the rounded inside. A picture keeps the opaque part of the drawing it was
  rendered from, on whole texture pixels and one in from its edge.
- Not on the GPU for content: a picture scaled by the GPU's filtering comes out with an
  alpha a hair under 1 even between opaque pixels, so what is below shows through by a
  fraction of a step and a pixel rounds the other way (GL and Vulkan alike, with GSK's
  own optimizations off too: 3 bytes off by 1 in a frame of `long-list`-like content).
  pixman's interpolation weights sum exactly, so Cairo's is opaque there. So on the GPU
  `long-list`'s row (no colour; its page flies as a picture) leaves nothing out.
- Not for a box fading out (its target lost: under an opacity group), a box that is a
  part of another box (cut off by it), a box drawn above a dialog, nor at fractional
  scales (the box's whole pixels are found from the surface's whole scale).
- The largest of those rectangles is taken, on whole device pixels, two device pixels in
  from its edge (nothing between pixels, no sample of a picture's edge and no mipmap of
  the GPU reaches it). The scrim, the box's shadow (the full or the light look) and other
  flights are drawn between the page and the box: they are drawn over in the box as
  well, and what is drawn above the box doesn't matter.

**What is left out** (`crate::occlusion::without_covered`). The page's nodes whose bounds
lie wholly inside that box, going down through containers, translations and 2D scales,
clips and rounded clips (rebuilt with the same clip around what is left); any other
node (an opacity group, a blend, a mask, a shadow around a child) is kept or left out
whole, so no group is drawn from fewer children. With Cairo, a colour, a border, text or
a Cairo drawing at least 64 × 64 device pixels and at least half under the box is drawn
only around it: under a clip of each strip of its whole device pixels the box doesn't
cover (up to four, each pixel in one). GSK puts a clip node on the device pixels and a
clip of whole pixels is a region in cairo, so the pixels inside each strip come out as
the leaf drawn whole makes them; a Cairo drawing is replayed through an image of the
clip's pixels at a whole offset. Not a texture (pixman's sampling depends on where the
drawn area starts, see the findings on the pictures without GSK's copy) nor a blurred
shadow (blurred over the clip's area). Not on the GPU: a clipped colour or border is
drawn by another shader there and rounds a step differently at some edge pixels (seen
in `mail`: 1–6 bytes in 1–2 of 29 frames, the alpha of the box's shadow and edges 5–20
px outside the box). The layer now draws the flights first, aside, so what the box covers
is known when the page under them is drawn, and puts them above it.
`SMTH_OCCLUSION=0` (`__private::set_occlusion`) draws the whole page;
`SMTH_OCCLUSION_CHECK=1` renders each frame where something is left out both ways and
counts the bytes that differ (the demos print it).

**The same bytes.** `demos/tests/shared_nav_occlusion.rs` (a real `AdwNavigationView`, a
list page of libadwaita cards, a picture drawn scaled, a framed Cairo drawing and text):
in every frame of opening and closing twice, the layer's drawing rendered by the
window's renderer is the same bytes with the covered nodes left out as with the whole
page, for the box's colour, an opaque page (`FadeMode::In` and `Through`), the light
look, left to right and right to left, GPU and Cairo, at scale 1 and (with a 2560 × 1600
headless monitor) 2: GPU 280 frames at scale 1 and 127 at scale 2, Cairo 244 and 112 (a run under an outside load of 12–16), every one the same bytes, nodes left out in 5–20 of each case's frames (on the GPU none for content). The demos with `SMTH_OCCLUSION_CHECK=1` (4 s each,
`mail`, `long-list`'s row, `springs`, Cairo and GPU, `SMTH_RTL` 0 and 1, scale 1 and 2):
295 frames with something left out, 0 bytes differed. `occlusion.rs`'s tests:
what is left out, kept, split (on whole device pixels at scale 1 and 2), and what isn't.

**Numbers** (CPU a frame of the frames that move, the demos' own meter, difference to the
slide, `bench-all.py`, leaving out on and off in interleaved rounds, the order reversed
every other round, 8 s each; min–max (median)):

Paired runs, in one headless session, each round the slide (`without`), leaving out
off and on back to back, the order rotated every round:

| Cairo, idle (8 rounds; outside load 0.4–7.1, mostly under 1.5) | without (ms) | with, off − without | with, on − without | on − off | frames a second, off → on (without) |
|---|---|---|---|---|---|
| `mail` | 8.18–13.10 (9.07) | +0.43–+3.57 (+1.29) | +0.32–+5.38 (+0.85) | −1.67–+3.00 (−0.39) | 58.3 → 58.2 (61.3) |
| `long-list`'s row | 4.57–6.57 (6.24) | −0.65–+6.72 (+0.21) | −0.63–+2.66 (−0.03) | −4.06–+0.05 (−0.19) | 60.0 → 59.9 (60.0) |
| `springs` | 5.85–7.42 (6.77) | −1.16–+5.92 (+0.47) | −0.93–+1.73 (−0.00) | −4.85–+0.23 (−0.20) | 60.0 → 60.0 (60.0) |

| Cairo, every core busy (4 rounds; 8 loops of the script's own, load 2.6–15.6 with them) | without | off − without | on − without | on − off | frames a second, off → on (without) |
|---|---|---|---|---|---|
| `mail` | 12.81–13.13 (12.93) | +2.74–+4.19 (+3.45) | +1.20–+2.53 (+2.25) | −1.96–−0.46 (−1.59) | 32.9 → 35.4 (34.3) |
| `long-list`'s row | 5.83–7.43 (5.87) | +4.93–+8.19 (+5.32) | +1.61–+4.56 (+4.04) | −4.59–−0.37 (−2.27) | 41.1 → 49.4 (52.5) |
| `springs` | 7.63–7.73 (7.69) | +6.20–+6.59 (+6.27) | +4.70–+4.97 (+4.88) | −1.89–−1.23 (−1.39) | 33.8 → 37.5 (52.1) |

| GPU, idle (6 rounds; outside load 0.4–2.2) | without | off − without | on − without | on − off | frames a second |
|---|---|---|---|---|---|
| `long-list`'s row | 1.68–2.39 (2.23) | +0.40–+0.82 (+0.62) | −0.46–+0.75 (+0.47) | −0.86–+0.09 (−0.15) | 59.9 → 60.0 (60.0) |
| `mail` | 3.19–3.46 (3.30) | −0.07–+0.77 (+0.30) | −0.78–+0.62 (−0.10) | −0.72–−0.09 (−0.32) | 58.7 → 58.9 (60.0) |

On the GPU nothing is left out in `long-list`'s row, so its −0.15 is the rounds'
spread; `mail` (its box has a colour) was lower in every round. With `bench-all.py`
(each setting its own invocation, minutes apart, six rounds, outside load 2.3–9.2: the
owner's builds and an emulator) the spread was ±5 ms and the medians the same way
(on − off of "with": `mail` −0.49, `long-list`'s row −0.43, `springs` −0.73). So idle
with Cairo the transform's frames cost about 0.2–0.4 ms less (still over the 0.3 budget
in `mail`, within it in `long-list`'s row and `springs` in these quiet rounds); with
every core busy 1.4–2.3 ms less and 3–8 more frames a second on screen, `mail` now at
the slide's rate, `long-list`'s row and `springs` still below it. The benefit is in the
frames near the open end; the closing tail draws the page whole as before.

**Other picture-free ways looked at.** What is left of the page under the scrim once the
box covers it is small; in the frames where it doesn't (the closing tail, the first
frames of opening) the whole page is drawn, and what costs there is the page itself:
`mail` text and fills (its cards' shadows already from images), `long-list` the rows'
borders (as wide as the page, about 0.06 ms each with Cairo, 1.1 ms of 2.1 for a page)
and the page's background, `springs` its canvas, one Cairo drawing replayed through an
image of the drawn area in every frame (1.6–2.0 ms). None of those can be drawn cheaper
with exactly the same pixels from outside: a border is GSK's own path fill, the canvas
is the app's drawing (cairo replays a recording through an image of its own, see the
earlier findings), and a cache of either is a picture. Damage can't be narrowed: the
scrim changes the whole layer in every frame by design. On the GPU only the box's
colour helps (`mail`, `springs`); a GPU frame of `long-list`'s row is unchanged.

## Findings from making textures drawn in bands GSK's drawing (2026-12-11)

The open item from rendering inside a frame (above): with Cairo, a scaled child's texture
rendered between frames in several bands of rows was not GSK's drawing at its zoom, while
one drawn in one band is the same bytes. Fixed: every band now gives the same bytes as the
texture drawn in one band. GTK 4.22.4 and cairo 1.18.4 sources read for the causes.

- **Four causes, each measured on its own.**
  - *A blurred outset shadow is blurred from the clip's extents.*
    `gsk_outset_shadow_node_draw` draws a blurred shadow as four corners (masks of their
    own, the same whatever the clip) and four sides; `gsk_cairo_shadow_draw_side` blurs
    the top and bottom sides across the rows on a surface that
    `gsk_cairo_blur_start_drawing` sizes from `cairo_clip_extents` and the blur's reach
    (`gsk_cairo_blur_compute_pixels`: ⌊r · 3√(2π)/4 · 1.5 + 0.5⌋). A band's clip cut the
    blur's source short near the band's edges: up to 76 of 255 apart in bands of 1 row,
    66 in bands of 8, 42 in bands of 37. The left and right sides are blurred along one
    row (the same in any row), the middle not at all.
  - *Cairo knows a new surface is clear.* The first thing drawn on it is composited as a
    copy, not over it: a level apart where a clip's edge falls between pixels (an inset
    shadow, a rounded clip). GSK draws a frame on a surface cairo doesn't know is clear
    (GDK clears the damage with a fill), so the first band and the texture drawn in one
    were each drawn otherwise. The texture's surface is now marked dirty when made.
  - *Cairo replays a Cairo node into an image the size of the clip.* A shadow drawn from
    images (`lighten`) and a drawing area are recording surfaces; painted through a band's
    clip, cairo replays them into a clone of the clipped area
    (`_pixman_image_for_recording`), a level or more apart at the band's edges.
  - *Text through a clip.* A run of glyphs drawn through a band's clip was up to 127 of
    255 apart at the glyphs' edges. And GSK bounds a text node by its glyphs unhinted
    (`gsk_get_glyph_string_extents`) while cairo draws them hinted: ink reaches a pixel
    or two past the bounds, so a band whose edge was just above a line left the line out
    (found as 1 run in 6 of the widget test failing, 8 of 255 on one row).
  Also read: the blur node, a shadow of text, an inset shadow, a texture scaled with a
  filter and a repeat also draw from the clip's extents.
- **The fix** (`scaled_cache.rs`, `Partial`). A band clips only what GSK draws the same
  whatever the clip: a colour, and an outset shadow. Outset shadows have *zones*: the rows
  along their top and bottom sides with the rounded corners, the blur's reach and a row
  each way; no band ends inside one (a band is cut short before it, or, starting in it,
  goes on to its end; between frames a band that would have to go on past the time left
  waits). Every other node that crosses a band's edge (text, Cairo nodes, textures,
  borders, gradients, blurs, shadows, nodes not known) is kept whole, found within 8
  device rows of the band (its ink may pass its bounds), and then the band is drawn on a
  second surface like the texture's, only the band's rows copied into the texture (that
  surface's band rows cleared first). A node of that kind inside the band is drawn there
  too, so its ink past its bounds doesn't land in another band's rows.
- **Tried, not kept.** (1) Each band's clip widened by the blur's reach, the band's rows
  copied: exact, but a large shadow drawn raw at 4.74 took 660 ms in bands of 8 against
  46 in one. (2) Leaving the corners out of the zones: a pixel a level apart at scale 2,
  for next to no time saved. (3) A strip of a shadow image cut to the band's rows when
  drawn, or cut into pieces of 32 rows when made: cairo turns the image's matrix into
  pixman's fixed point around the middle of what is filled
  (`_cairo_matrix_to_pixman_matrix_offset` with the extents' centre), so a piece samples
  the image a hair apart from the whole strip, 1 of 255 inside a piece and up to 6 on
  the rows where pieces meet; and pieces drawn live cost `expensive` about 2 ms a frame
  more (13.9 → 15.9 ms CPU a frame, 5 interleaved rounds). So a strip crossing a band is
  drawn whole.
- **The planner.** With bands that may have to go on, a render put off for lack of time
  now lowers the guesses a little (×0.9, as the GPU's fit does): a band that cost much
  more than the next ones (the first glyphs drawn, the thread put aside) otherwise kept
  every render off, and none was timed to bring the guess down. A render begun between
  frames and finished inside one goes on from the job's own drawing (its shadows maybe
  from images at the zoom it began at), not from this frame's.
- **Tests.** Unit: `a_texture_in_one_band_is_gsks_drawing` now covers a card with
  libadwaita's shadows, a large blurred shadow, a small card whose rounded corners run
  into each other, text (plain and with hinted metrics), the two cards with shadows from
  images, a blurred inset shadow, a blur and a shadow of text, under a clip and an
  opacity, at five zooms and scales 1 and 2. `a_texture_in_bands_is_the_one_drawn_in_one`
  draws each in bands of 1, 5, 13 (the cards and text), 8, 37, 3/11/2/29, and 7 bands of
  8 then the rest in one (a render begun between frames and finished inside a frame):
  the same bytes. With the margin for ink past the bounds at 0 it fails (text, bands of
  1, 50 of 255). Widget (`scaled_text.rs`, Cairo): `cairo_textures_in_bands` caps bands
  between frames at 37 rows and checks every texture drawn in several bands against the
  same drawn in one as it is finished (`__private::set_scaled_cache_check_bands`), for
  cards with libadwaita-like CSS shadows: 20 runs out of 20 passed after the text fix.
  There no render was finished inside a frame (a render begun between frames only gets
  there when the child waited 8 late frames, and late frames leave few between them);
  the unit test covers that path.
- **Cost of a band** (release, a texture drawn in bands of 8 and of 37 rows; before: the
  old drawing, the band's clip around the culled nodes; ms, the least of 5; idle, load
  1.0–2.0):

| | scale | before: all bands / longest | after: all bands / longest | in one band |
|---|---|---|---|---|
| libadwaita card, raw shadows, bands of 8 | 1.33 | 4.0 / 0.60 | 3.9 / 1.13 | 2.4 |
| | 2.67 | 9.4 / 1.70 | 13.0 / 5.29 | 11.6 |
| | 4.74 | 17.6 / 4.10 | 42.7 / 21.0 | 46.2 |
| large shadow, raw, bands of 8 | 1.33 | 4.9 / 0.53 | 3.8 / 1.63 | 3.2 |
| | 4.74 | 68.3 / 5.13 | 85.8 / 48.3 | 92.3 |
| libadwaita card, shadows from images, bands of 8 | 1.33 | 2.6 / 0.23 | 7.2 / 0.67 | 1.05 |
| | 4.74 | 5.1 / 0.13 | 21.3 / 0.78 | 1.7 |
| the same, bands of 37 | 4.74 | 1.8 / 0.19 | 5.8 / 0.64 | 1.7 |
| large shadow from images, bands of 8 | 1.33 | 4.9 / 0.21 | 30.6 / 1.87 | 2.8 |
| | 4.74 | 8.4 / 0.14 | 93.6 / 3.83 | 10.0 |
| the same, bands of 37 | 4.74 | 4.3 / 0.26 | 29.2 / 3.82 | 11.5 |
| card with text, shadows from images, bands of 8 | 1.33 | 2.5 / 0.18 | 7.7 / 0.60 | 1.0 |
| | 4.74 | 6.7 / 0.13 | 23.4 / 0.74 | 2.3 |

  A band still costs a part of the whole render: with shadows from images (what a
  scaled child renders when it has blurred shadows) the longest band is under 40 % of a
  render in one band at 4.74, and up to two thirds at 1.33 (a small texture, of which 8
  rows are a fair part); the sides' strips are drawn whole in every band that crosses
  them, so the bands of a render cost 3–11 times their old sum in bands of 8 (2–7 times
  in bands of 37). With raw blurred shadows (the image switch off) a band that crosses a
  zone holds it whole: at 4.74 the longest band is about half of a render in one band.
  The planner guesses each band's cost before it draws it (`whole`: the nodes drawn whole
  in a band, a cost per pixel of the texture), so between frames a band too long for the
  time left waits for a longer gap; a render inside a frame is one band anyway.
- **Numbers in the demos** (Cairo, `scale`: `expensive` `SMTH_BENCH=6`, `tiles-prototype`
  `SMTH_SEED=7 SMTH_BENCH=6`; 5 interleaved rounds, the order reversed every other round;
  min–max (median); release builds before (1e290f3) and after; outside load before each
  run 1.1–2.4):

| | | dropped | over 16.7 | p99 ms | longest ms | CPU ms a frame | from a texture | rendered between frames |
|---|---|---|---|---|---|---|---|---|
| `expensive` | before | 21–23 (22) | 17–18 (18) | 66–68 (68) | 69–76 (71) | 15.4–15.5 (15.4) | 0 | 0 |
| | after | 20–26 (23) | 15–26 (17) | 58–69 (69) | 60–73 (70) | 13.7–15.7 (15.5) | 0–19 | 0–2 |
| `tiles-prototype` | before | 17–20 (18) | 45–61 (51) | 33–36 (35) | 45–63 (50) | 11.2–11.6 (11.4) | 26–30 | 5–7 |
| | after | 12–20 (17) | 42–54 (48) | 30–36 (35) | 44–52 (45) | 10.7–11.6 (10.7) | 0–138 | 0–25 |

  Within the rounds' spread: no frame got longer, and between frames as many textures
  or more are rendered (`tiles-prototype` 0–25 a run, 10–42 ms in all, against 5–7).
  Inside a frame at most one a run (`tiles-prototype` before; idle frames rarely come
  late).

## Findings from popups inside a flying element (2026-12-11)

Found by the owner on the ThinkPad's touchscreen, `mail`, left to right and right to left:
tap into the editor's body (GTK shows its touch caret, a red handle), swipe back. The
editor shrinks into its button, but the caret only followed the page's slide across, not
the transform's scale and move down: it stayed at its full-size height, over the shrunken
page (over the Subject field). Fixed. GTK 4.22.4 sources read (`gtktexthandle.c`,
`gtktext.c`, `gtktextview.c`, `gtkwidget.c`, `gdksurface.c`, `gtkstack.c`).

- **What the caret is.** A `GtkTextHandle`: a private `GtkNative` widget, a child of the
  `GtkText` / `GtkTextView` (`gtk_widget_set_parent`), with a popup surface of its own. It
  is placed with `gtk_widget_compute_point` from its parent to the native, i.e. from the
  allocations: a navigation view's slide is an allocation transform, so the caret follows
  it; a flight is drawn by the layer and leaves the allocations alone, so the caret stays
  where the page rests. Popovers, the emoji chooser and the magnifier are the same kind of
  surface. A surface can't be drawn scaled, so the best there is is not to show them
  while the element is drawn elsewhere.
- **What stock does.** No stock widget draws a page transformed with its popups open:
  `GtkStack` unmaps the page it leaves, a slide moves the allocation (the caret follows),
  and a text view moves its carets as it scrolls and hides one whose place is outside
  the visible text. The rule kept: a caret is never left away from its text.
- **Ways to hide one, from GTK's sources.**
  - `gtk_widget_set_child_visible(handle, FALSE)` unmaps it, and `gdk_surface_hide`
    queues the surface's `mapped` change; when it comes, the handle's
    `surface_mapped_changed` sets the handle invisible. Shown again, it stays invisible:
    the text view only sets its carets visible in `update_handles`, on its next cursor,
    selection, scroll or buffer change (`GtkText` also when it is allocated). Bringing it
    back would mean guessing what the text view wants. Not used.
  - Unmapping a popover closes it (`closed`), which an app may answer by destroying it.
    Not used.
  - Opacity 0: `gtk_widget_create_render_node2` returns no node, `gtk_widget_render`
    then renders nothing, and the surface keeps its last frame on screen. Not used.
  - Opacity 1/255 (GTK keeps opacity in 255ths): drawn again, nothing to see. **Used.**
    The text view keeps deciding whether and where its carets show; nothing about focus,
    cursor, selection or a popover's state changes.
- **The fix** (`shared_element.rs`). When an element starts drawing nothing in place (in
  any flight: a container transform or a plain one; not a source that stays visible) and
  is mapped, every `GtkNative` in it (not looking inside one: what is inside is on its
  surface) is set to 1/255 with its opacity kept; mapped later while still hidden, the
  same then. When it draws in place again, is unmapped (a page taken away: its popups are
  unmapped with it) or disposed, each is put back, unless something else changed its
  opacity meanwhile. One already at 1/255 or less is left alone.
- **Tests** (`gtk-smth/tests/shared_popups.rs`). The headless shell has no touchscreen:
  `GTK_DEBUG=touch-ui` makes GTK show its touch interface for pointer events, and a real
  click from the headless shell's remote desktop pointer shows a real caret. A text view
  with its caret and an open popover in an editor that flies back into a button as a
  container transform (a stack crossfading for 4 s, so the editor stays mapped after the
  landing): both see-through from the first frame of the flight and mid-flight, still
  shown, mapped and open, the focus, cursor and selection unchanged; landed, both at
  opacity 1, still shown, the same focus and cursor. A page taken away at once (no stack
  transition): nothing see-through, the caret at opacity 1. A popover already at opacity
  0 stays at 0.
- **Not done then** (done 2026-12-12, see below). A popup that appears while the element
  flies wasn't hidden (the element's popups were looked for when it started to draw
  nothing in place).
- **Found on the way.** `begin_transition` right after a change that queues a layout in a
  source (a popover popped up in the same turn of the main loop) records the source
  before it is laid out, and GTK warns `Trying to snapshot GtkBox … without a current
  allocation` (with the fix off too). The test waits two frames after the popup. Fixed
  2026-12-12 (see below).

## Findings from popups that appear during a flight (2026-12-12)

A popup made or shown inside an element while it flies (a touch caret from a tap during
the flight, a popover popped up) stayed at full opacity where the element rests: only
the popups there when the element started drawing nothing in place were turned
see-through. Fixed.

- **Looking again in every frame** was tried first: walk the hidden element's widgets in
  the layer's tick. It works, but costs: an element of 2414 widgets (400 rows of a box, a
  label, a button and a check button in a scrolled window, headless shell, release
  build) took a median 0.99–1.01 ms a frame and up to 1.41 ms, far over the budget's
  0.3 ms. Not kept.
- **What is kept** (`shared_element.rs`): an emission hook on `GtkWidget::map`, added the
  first time an element hides its popups and kept for the process. For each widget
  mapped it checks the type; a `GtkNative` (a popover, a text handle, the emoji chooser;
  a window has no parent and stops at once) has its parents walked up to the innermost
  element that draws nothing in place, which turns it see-through and keeps its opacity.
  A popup is mapped before it is drawn, so its first frame is already see-through. The
  walk when the flight starts stays (popups already made, mapped or not).
- **Nested elements.** A popup inside two hidden elements (a part inside a container
  transform) is put back only when neither draws nothing in place any longer: the one
  that lands first hands it to the other.
- **Test** (`gtk-smth/tests/shared_popups.rs`, `popups_that_appear_on_the_way`): the
  editor opens from its button as a container transform held half way (`seek`); a
  popover made and popped up, then a real tap in the text view (its caret, with
  `GTK_DEBUG=touch-ui`), each see-through within a frame, shown and mapped; landed, both
  at opacity 1, the focus and cursor as they were. Without the fix the new popover
  stayed at opacity 1. (A popover made before the flight and only popped up on the way
  was already caught: the walk at the start finds natives that aren't mapped.)

## Findings from a transition begun right after a change in its source (2026-12-12)

`begin_transition` called in the same turn of the main loop as a change that queues a
layout inside a source (a popover popped up in it, a label's text set) made GTK warn
`Trying to snapshot GtkBox … without a current allocation`. Fixed.

- **What happened.** `begin_transition` records each source's drawing then, before the
  frame's layout. GTK's `gtk_widget_snapshot` doesn't draw a widget that waits for its
  allocation: it warns and returns. So the warning was not only noise: the source's
  content was empty, and a source that is gone after the change (a stack page switched
  without a transition) flew as nothing.
- **What stock shows.** Without shared elements the next frame lays the page out and
  draws it laid out. The right content is that drawing.
- **The fix** (`shared_element.rs`, `shared.rs`). Before an element is recorded at the
  start of a transition (each keyed element, and the unkeyed ones whose drawing is kept
  beneath), its children are measured where they wait for it and its layout manager
  allocates them at the element's size, as GTK's layout does in the element's
  `size_allocate`. For content that is laid out, GTK's measure and allocate keep what
  they have (the size caches, the same allocation): nothing changes. The element's own
  box is as it is; if the change would give it another size, the next frame measures
  the flight's ends again as always.
- **Test** (`gtk-smth/tests/shared_popups.rs`, `begin_right_after_a_change`): the
  editor's popover popped up and its subject set to two lines (the text view below
  moves down 17.6 px), `begin_transition` and the stack switched without a transition,
  all in one turn; the flight's first frame drawn live (`SharedPicture::Never`). No
  warning; the 4 text runs in the flight are where GTK draws them once the editor is
  shown again, the same to the pixel relative to each other. Without the fix: the
  warning, and no text at all in the flight.

## Findings from late frames around a turn (2026-12-12)

`shared_nav_lists::interrupted_once_and_twice` failed about 1 in 10 under heavy load.
Measured with 12 busy loops on the 8 cores (started and killed by the test script), 20
and 40 runs: 1 failure in 20 and 3 in 40, three different checks. Two causes in the test
and one in the library.

- **The test: the speed before a turn.** It is read from the steps before the turn, per
  refresh interval. A step across a late frame is the mean speed across it, below the
  fastest the page went in it: libadwaita's spring is fastest in the push's first
  frames, and those come late most often (83–233 ms with every core busy). Then a step
  after the turn, on time, looks faster than anything before it ("no faster from the
  first turn on"). Asking only for the step just before the turn to be on time was not
  enough: with some load from other programs and none of the test's, 1 in 10 failed
  the same way, the late step being the first one.
- **The test: where the turn is.** A late frame can carry the page past where the turn
  is asked for, up to the end ("it never got to the page" failed for the case that
  turns at 40 %; once it turned at frame 2, with the page all the way in).
- **The library: a late frame after the turn.** With all steps before the turns on
  time, 1 in 40 still failed: after the second turn the element went from 109 px high
  to 10.8 in one frame 65 ms late, then caught up faster than it ever went before. On
  time it goes no lower than 38.8–50.4 px. Made late on purpose (the frame after the
  turn held 33, 50, 66 ms): lowest heights 36.6, 33.2 and −12.8 px (a height below zero)
  for an element, 45.5, 16.0 and 2.9 for a container transform. The cause: in the frame
  of a turn every element went on from where it was drawn last at its speed for all of
  the time since, in a straight line, and only then did its carry start to turn it. On
  time that is one refresh interval; a frame 66 ms late is four of them at full speed.
- **The fix** (`shared.rs`, `nav_frame`). A frame of the turn that comes on time is as
  before. One that comes late (more than one and a half refresh intervals after the
  last) shows what frames on time would have: the element went on at its speed for one
  refresh interval, and its carry started there, with its base where the page was then,
  and has been at work since. Where the page was then is libadwaita's: when the view
  turns it finishes the animation it was running at once (its page jumps to that end,
  checked by `shared_nav`'s `libadwaita_behaves_as_assumed`) and starts the new one
  from rest, from the last frame's time, on its page spring (the library's
  `Preset::Navigation`: damping ratio 1, stiffness 1000). After: with the frame after the
  turn held 33, 50 and 66 ms the lowest heights are 44.8, 38.8 and 38.8 px for an
  element and 40.2, 47.0 and 42.5 for a container transform, as on time.
- **`shared_nav`'s `a_late_frame_at_the_turn`** checked the old rule: a frame of the turn
  36 ms late had to be where the element's speed takes it in a straight line (630 px
  wide, when frames on time never take it past about 500). It now checks that the late
  frame is where a turn on time has the element (or the container transform's
  openness) that long after the frame before the turn, within 3 % of the way: +75 px,
  measured +58 to +69 px from the frame before; without the fix +228 px, and it fails.
- **The test now** (`interrupted_once_and_twice`). Each case opens and closes the page
  once first (the page's first push has the slowest frames). A turn is made only after
  steps that all came on time (all of them before the first turn; the three that are
  read before the second) and no more than 0.3 of the way past where it is asked for;
  a try whose turns couldn't be made so, or whose landing frame came late, is made
  again, up to 20 times. A try made on time has every check as before.
- **Proof.** Before (12 busy loops): 1 failure in 20 runs, 3 in 40. With the test's
  changes alone: 0 in 40 at 12 busy loops, 0 in 20 at 16, but 1 in 40 at 12 (the
  library's late frame after the turn). With the library fix too: 0 in 40 at 12 busy
  loops (other programs added a load of about 15 on top); tries made again: 2 to 4 in
  most runs, at most 11 of the 20 for one case. Without the test's busy loops (other
  programs only): 0 in 20; the case run first needs a second try about half the time
  (the process's first window).

## Findings from text that flies between two sizes (2026-12-11)

Found by the owner on the ThinkPad (3840 × 2400 at scale 2, `Ubuntu Sans 11`, the GPU
renderer), `long-list`, **Open: number**: going back, the page's large number moved to
the row's number but didn't shrink enough, staying visibly larger than the row's number
until the flight ended; in the grid it looked closest. The boxes (and container
transforms) were right in every case. Fixed.

- **Measured** (`demos/tests/shared_nav_text.rs`, the demo's rows and page with its CSS,
  `Ubuntu Sans 11`, headless shell, scale 1; the same numbers at scale 2): the row's
  number `#3` is a bold label with `min-width: 4em`, in a box 59 × 34 (4 em wide, as tall
  as the row's buttons); its glyphs' ink is 16.6 × 10.6. The page's number (72 px, weight
  800, `halign: start`) is a box 91 × 87 with glyphs 82.6 × 52.1. The boxes' ratio is
  0.648 wide and 0.391 tall, the glyphs' 0.202 and 0.204. One content flies (the page's,
  the larger), scaled into the moving box by `ScaleFit::FillWidth`, so in the row's box
  it is 0.648 of its size: glyphs 53.6 × 33.8 in the last frame of the way back, 3.2
  times the row's, clipped at the box's top and bottom. Opening jumped from 10.6 to 35 px
  tall in the first frame. Right to left the glyphs went to the box's left edge, while
  the row's number (`xalign: 0`, mirrored) is at its right edge. The grid's boxes are the
  same here; with the demo's longer numbers (`#1234` fills more of 4 em) the boxes' ratio
  comes closer to the glyphs', which is likely why the grid looked closer by hand.
- **The cause** is the hypothesis: a label's box is not its text. Its minimum width, the
  row's height (a horizontal box fills its children's height) and its alignment make
  extra space that differs at the two ends, so the box ratio is not the font-size ratio.
- **How others do it.** Compose's `sharedBounds` with `ScaleToBounds` scales by the
  bounds, but a `Text` there is usually wrap-content: its bounds are its line of text,
  so the two agree. Android's `ChangeBounds` animates only the view's bounds; a
  `TextView` lays out at its own text size (apps write a text-size transition for that).
  Neither has a box wider than its text to deal with. The way kept here: fly text by its
  glyphs.
- **The fix** (`shared_element.rs`, `shared.rs`). A recording that draws only text
  (through the nodes that only group, place, scale, clip or fade; not rotated) has its
  glyphs: their ink, exact, from each text node's glyphs and font (`GlyphString::extents`;
  a text node's own bounds are whole pixels and a pixel larger), the number of glyphs and
  runs. Worked out when first asked; a picture has its recording's. When both ends and
  the content drawn are that same text (as many glyphs in as many runs, about the same
  proportions), where the glyphs are in each end's box, as parts of the box, goes from
  the source's to the target's with the flight's look (its progress and what a turn
  carries), in the box as it is drawn, and the content is scaled so its glyphs fill
  that by the element's `scale-fit` and alignment. Not clipped to the box: only glyphs
  are drawn. The end whose glyphs are larger is the one drawn. A flight turned around by
  a new transition keeps where the end it was flying to has its glyphs. Content with
  anything else (a background, an icon), different text, `SharedResize::Clip`, a place
  without an element and a container transform are as before.
- **After** (every frame, list and grid, left to right and right to left, live and from
  a picture, scale 1 and 2): the glyphs are within 1 px of where the parts say in x and
  width, and within 4 % in y and height (the page's weight 800 is a little taller for
  its width than the row's bold: 10.55 against 10.62 px at the end, scaled by width);
  their size changes one way only; the last frames are the target's glyphs, within what
  is left of the way.
- **Open: row** (the whole row as a container transform): the number fades with the
  row's content. That is the container transform as Material has it
  (`MaterialContainerTransform`: one box grows, the start content fades out and the end
  content in, `FadeMode::In` by default here as there, nothing inside flies on its own).
  Not a bug. A number that should fly inside an opening row would be a shared element of
  its own nested in it, as `split`'s parts are.
- **Suite** (2026-12-11, load 6–10 from outside): everything passed but `scaled_text`'s
  Cairo band check (`cairo_textures_in_bands`: no texture was rendered in bands, there
  was no time between frames); alone afterwards (load 8.5) all of `scaled_text` passed.
  `shared_nav_text` at scale 2 runs where the headless monitor allows it
  (`headless.sh -s 2560x1600`); at the default 1280 × 800 it says so and runs at scale 1.
- **Not done then** (done 2026-12-12, see below). Back to a row that isn't built (over
  the list's edge, a `Resolve` place) the place had no glyphs, so the number was scaled
  by its box there.

## Findings from text that flies back to a row that isn't built (2026-12-12)

Text flown by its glyphs needed both ends to be elements. Back to a row that isn't built
any more (the list scrolled to its end while the page showed), the number flew over the
list's edge to a place without an element and was scaled by the place's box: at the
place, 76 × 48 px of glyphs over the first frames scaled by width, and in the end about 3
times the row's number. Fixed.

- **What a place could go by.** A place is a box (`edge_place`: as large as the nearest
  built row's element, where the lattice of rows puts the row) with no content. The row
  that would be there isn't built, so its glyphs can't be measured. The other built
  rows show other numbers (another text, other ink), so they don't give the glyphs
  either. What is known exactly is the row's own number from when it opened the page:
  it was the source of that flight, its content recorded, its glyphs worked out.
- **The fix** (`shared.rs`). When a flight lands, each end that is an element and showed
  only text leaves where its glyphs were in its box, with its key, its element and its
  box's size (the last 64 per layer). A place made later for the key (`edge_place`, a
  `Resolve::Bounds` or `Resolve::Widget` place) takes the glyphs of an element other
  than the end it flies from whose box was as large as the place (within 0.5 px: the
  same layout); the flight then goes by its glyphs as between two elements. A place
  that takes over a lost target mid-way keeps what that target had. Anything else (a
  row that never flew, a place of another size) is scaled by its box, as before.
- **Test** (`demos/tests/shared_nav_text.rs`, `over_the_edge`): open row 3 with the
  animation, scroll the list to row 299 while the page shows, go back. Every frame the
  glyphs are where the two ends' glyphs are as parts of the box, between the page's and
  the row's by one fraction (read from their width; the flight starts from where the
  page has slid to when the place is found, so not the page's progress), that fraction
  only grows, and the last frame is within the rest of the way of the row's glyphs. List
  and grid, left to right and right to left, `SharedPicture::Never` and `Auto`: 14–16
  frames, the last glyphs 10.57–10.70 px tall against the row's 10.62, at scales 1 and
  2 (`headless.sh -s 2560x1600`). Without the fix the first frame already failed (the
  glyphs 48.2 px tall where the parts say 45.3, scaled by width).
- **Not done.** A row that never flew (the page went on to another item with "Next",
  then back over the edge) has no glyphs kept: its number is scaled by its box there.
  Exact glyphs for it would need the row built.

## Findings from opening a row into an empty pane (2026-12-12)

Found by the owner on the ThinkPad, `split`: with nothing open the detail pane shows an
`AdwStatusPage` ("Nothing open"); a click on a row made that page vanish at once,
leaving the bare background, while the row's box grew into the pane. Fixed in the
library.

- **The cause.** The pane is one unkeyed `SharedElement` in `Bounds` mode. A click
  begins a transition for the row's keys, then rekeys the pane to `row:<id>` and builds
  it again for the item. At the start the pane had no key, so nothing of it was
  captured; in the next frame it is the target of `row:<id>` and draws nothing in place
  until the box lands (as every target does); and its old child was already gone. The
  empty page was part of no flight, so nothing drew it. Reproduced in
  `shared_split.rs` before the fix: 0 of 151 725 pixels of the pane outside the box were
  the empty pane's colour in the first frame (the window's background instead), and with
  reduced motion 0 of 249 128 were the empty pane's or the item's.
- **Closing** to the empty pane was already right: the pane has no key after the
  click, so it isn't hidden as the source of the old key (it flies from the picture
  taken at the click) and draws its empty page live, under the box that shrinks, from
  the first frame. Switching items is unchanged: the pane's content at the click is the
  source of the old key there.
- **What should happen.** Material's container transform grows one container over the
  screen behind it, which stays as it was (only the scrim dims it); closing, the screen
  is there under the container as it shrinks. The empty page is part of the screen
  behind: it stays, whole, and the box covers it as it lands. Fading it by the
  transform's fade mode was the other candidate (the owner would have taken either), but
  it can't be mirrored: closing with `FadeMode::Through`, the empty page would come back
  only in the last part of the fade range, leaving the pane blank until then, while
  closing draws it whole today. Whole both ways, then; under `Through` with no
  `container-color` the box is see-through for a moment mid-fade, and the empty page
  shows through it, as it does closing.
- **The fix** (`shared.rs`, `shared_element.rs`). Mapped elements without a key are
  listed with the layer. A transition keeps, when it begins, what each of them in
  `Bounds` mode shows and where (`Beneath`: its recording, cheap while it doesn't change).
  When it pairs its keys, an element among them that is now the target of a key, and
  whose content at the start isn't the source of any flight, gives that flight its
  `Beneath`: drawn at the target's place (cut off where the target is), whole, under
  every flight, while the target draws nothing there itself. It goes when the flight
  lands. A flight that takes over one with a `Beneath` (another item clicked mid-way:
  the pane, now keyed, is the source of the interrupted key from where its box is drawn)
  passes it on to the flight that targets the same element. With reduced motion the
  item's pane fades in over it.
- **Checked** (`the_empty_pane_stays_under_the_box`,
  `the_empty_pane_under_interruptions`): every frame, opening and closing, left to
  right and right to left, the pane outside the box (and its shadow) is the empty
  pane's colour, the whole pane in the first frame of the opening; with reduced motion
  the pane below the header is the empty pane's colour, the item's or a mix of them in
  every frame; afterwards the pane draws itself. Another item clicked before the first
  has opened, and the pane opened again 5 frames into closing, keep the empty page
  outside the boxes. Each check fails without its part of the fix. The `split` tour
  checks that the empty page is drawn under the box in every frame of the opening
  (LTR, RTL, reduced motion).
- **Suite** (2026-12-12): `cargo test --workspace --all-features --no-fail-fast` in the
  headless shell passed (load 1–15 from outside during the run); clippy with and without
  `relm4` and the docs clean. A first run, cut off while it was compiling, left stale
  incremental objects that failed to link (`undefined hidden symbol`) on the next run;
  `cargo clean -p gtk-smth-demos` cleared it.

## Findings from an outside review's bugs and quick wins (2026-12-12)

An outside review of the library proposed three bugs and some quick wins; the owner
approved this batch. Each claim was checked against the code first.

- **Bug: the list of scaled children grew with Cairo** (`scaled_cache.rs`). Confirmed.
  `ScaledCache::image` lists a child's state (a `Weak`) for `layout_change` and the GPU
  batches; `ScaledCache::clear` (a child settling) makes a new state, so every move and
  settle listed it again, and dead entries were only dropped in `wanted()`, which only
  the GPU path calls. With Cairo the list grew for as long as the window lived, and
  `layout_change` looked through all of it once a frame. Now dead entries go when a
  child is listed and when `layout_change` looks. Test
  `the_list_of_scaled_children_keeps_only_those_there` (503 entries for 3 children
  before, at most 4 after).
- **Bug: a kept shadow image reused at another scale** (`shadow_image`). Not a bug in
  practice. The images are kept by (zoom, shadows), and where the strips end inside the
  outline (`edge`) and the pieces' bounds (`margin`) come from the `pixels` they were
  made at, so an image made near the top of a zoom (1.99) and drawn near its bottom
  (1.01) has a margin of less than the 1.5 device pixels it is meant to have. Measured
  against an image made at the scale it is drawn at, at zooms 1 to 4, a libadwaita card
  and a large shadow, three offsets between pixels: at most 1 of 255 on a few dozen
  bytes where pieces meet, and never further from GSK's live drawing (the same largest
  difference, the summed difference within 0.1 %). No pixel is lost at an edge. The new
  test `a_shadow_image_kept_draws_as_one_made_at_its_scale` keeps it so; with the
  pieces' margin taken out it fails (and so do the two older shadow tests). Nothing is
  keyed by the scale (that would render up to several images per zoom).
- **Bug: a test's rows** (`shadows_from_images_as_close_to_exact_as_live`). Confirmed:
  the rows ran to `300 · scale + dx` (the exact drawing's width, from the across offset)
  instead of `220 · scale + dy`. Fixed; it passes.
- **One band** (`Partial::draw`). A band over the whole texture (a render inside a
  frame, a small one) now draws the node as it is on the new surface (marked dirty, as
  07cc7fc made it) instead of culling it, finding its zones, and drawing what is drawn
  whole on a second surface and copying its rows. The same bytes for every node of the
  band tests at 7 zooms (scales 1 and 2) and 4 boxes each (whole, top and bottom half, a
  middle part): 280 hashes the same before and after; new test
  `a_part_in_one_band_is_the_part_in_bands`. `one_band_cost` (new ignored microbench, 3
  interleaved rounds, least of 30): text 24–36 % less (73 → 57 µs at 1, 395 → 253 at
  3), cards with shadows from images 3–22 % less (a large one at 3: 4.7 → 1.1 ms), the
  rest (raw blurred shadows, an inset shadow, a blur) 0–3 %.
- **The kept shadow** (`kept_shadow_node`). Arrays instead of small `Vec`s for the
  references a piece mixes, each reference looked up once a frame, the colour table on
  the stack, one row buffer for all pieces, the pieces' bytes written in place, the
  references' layout kept (it made a shadow node to measure in every frame). 720
  shadows (scales 1 and 2, radius 0 and 12 to 0, three styles, one coloured) hash the
  same. `kept_cost`, 5 interleaved rounds (load 4.6–7.3), median ms a frame: scale 1
  0.079 → 0.074 (radius 0) and 0.153 → 0.143 (12 to 0); scale 2 the same (0.168 →
  0.170, 0.447 → 0.444): the mixing is what is left.
- **Per frame, not per child** (`animated_container.rs`, `list_animator.rs`,
  `scaled_cache.rs`). The visible part, the container's scale on the surface and what a
  scaled child's texture needs (renderer, device scale, frame) are worked out once a
  frame (`DrawingFrame`, `scaled_cache::frame_of`); the layer above is looked for only
  when a child is lifted or flying (or a picture flies); `ScaledCache::image` keeps the
  widgets' weak references while they are the same widgets; the drawing `draw_scaled`
  or `draw_cached` took out is passed to `keep_drawing` instead of snapshotting the
  child again.
- **A drop's items** (`list_animator_model.rs`). `begin_drop` and `update_drop` borrow
  the model's items (`with_inner_items`, the list's items in two parts around the
  stand-ins) instead of copying them on every pointer motion. The binary search for a
  sorted drop is the same as `partition_point`'s for a sorted model. Not measured in a
  demo: `long-list` has no drop, and the board's backlog is short.
- **Allocations on the way** (`occlusion.rs` `prune`, `replace_shadows`,
  `on_grid_new`): the output is made at the first child that changed.
  `draw_flights`: `software::pixels_of` works out the grid, the Cairo device place and
  the place at once (they called `compute_transform` four times); the backdrop
  `frame()` found is reused (checked to name a flying box still; above the dialogs none
  is looked for); with one flight, nothing is looked through for parts.
- **Exactness.** Besides the hashes above, the unit tests, `scaled_text` (Cairo bands,
  shadows from images, every texture rule), `raster_cache`, `shared_nav_cairo` (the same
  bytes as GSK under the scrim) and `shared_nav_occlusion` (the same bytes in every
  frame) pass.
- **In the demos** nothing measurable: 3 interleaved rounds with load 0.8–5, and the
  rounds of two more runs where the 1-minute load was at most 3 (the owner's builds
  and an emulator pushed it to 15–23 in between, so most rounds of those runs are out),
  median CPU ms a frame before → after: `tiles-prototype` scale, GPU 5.23 → 6.04
  (4.87–6.29 against 5.14–9.17, the high end a loaded round), Cairo 10.40 → 9.90;
  `expensive` scale, GPU 6.42 → 6.50, Cairo 15.38 → 15.77 (one round at 18.3 with 54
  dropped frames, the others 13.3–15.6); `mail` (Cairo) 10.01 → 9.87; `long-list`'s
  row (Cairo) 6.25 → 6.19; `springs` (Cairo) 6.84 → 7.15. Every pair within the
  rounds' spread: the savings are microseconds a frame against frames of 5–16 ms. The
  long-list drag-over with 5000 items wasn't driven (no drop there).
- **Not in this batch** (deferred by the owner, in the to-do list): keeping `arrange`'s
  targets across frames, and drawing a shadow once and slicing it.

## Findings from batched list textures and the container transform's covered end (2026-12-12)

- **The flaky split test** (`shared_split`, `parts_begun_first_are_still_above`, the
  box on a faster curve than its parts). It failed in about half of the runs with
  "looked at 1 frames", at low load too. Not a library bug, and not from f0b5412: the
  frames it looks at are those where the box's left side is inside the 32 px part (more
  than 4 px from each of its sides). With the parts over 0.6 s and the box over 0.3 s,
  the box's side passes the part at 10–13 px a frame, so only 1 to 3 frames fall in
  that window, by where the frames happen to fall (logged: the box's side at 26.5,
  37.0, 49.9, 64.9 against the part's at 24.0–35.3, two frames in, the third just at
  the edge). Now the parts take 1.2 s and the box 0.6 s in that case: the box is still
  twice as fast, 5–6 frames fall inside, and the test asks for at least 3. 10 runs of
  the whole file in a row pass (load 1.5–3.3).
- **Rows' textures in one render** (`ListAnimator`, rows that leave or crossfade: one
  `to_texture` each). Tried and dropped: it can't be the same bytes and cheaper.
  Rendering the rows together into one texture, each moved by whole device pixels and
  cut to its own box, gives each row's part the same bytes as its own render (7 kinds
  of row: text, markup, a card with a shadow, an icon, a faded label, an entry, a
  button; Vulkan and GL, scales 1 and 2), but only for a picture drawn at its own size:
  one drawn at another size (by fractions of a pixel) has its text 1 of 255 off here
  and there, as the whole pixels it is moved by become parts of a pixel inside its
  scale. Drawing a row from its part of that texture (a clip over the larger texture,
  as `render_batch` does for scaled children) is not the same as drawing its own
  texture: up to 48 of 255 at the edges when it is moved between pixels and faded, and
  1 of 255 on a few bytes even at whole pixels at scale 2. So each row's part has to
  become a texture of its own: download the texture and make one memory texture per
  row (these draw the same bytes as the rows' own textures, both renderers, both
  scales). The download is what costs: the rows' own textures stay on the GPU
  (dmabufs), the downloaded ones go back up when drawn. For 7 rows, made and then drawn
  once (least of 15, interleaved, load about 4): Vulkan 4.12 → 3.58 ms at scale 1,
  4.46 → 4.60 at scale 2; GL 3.77 → 3.31 and 4.86 → 5.93. The render of all of them
  takes about 0.9 ms (Vulkan) against about 0.4 ms for each alone, and reading a
  3240 × 64 texture back takes about 1 ms. Once per change, not per frame, and at most
  0.5 ms either way, so nothing changed in the library.
- **The box under its upper end** (`draw_container`). With Cairo, where the upper end
  of a container transform is drawn at full opacity and GSK says its drawing is opaque,
  the box's own colour and its lower end are now drawn only around that part: the same
  rule as for the page under the scrim (`occlusion::without_covered` on whole device
  pixels, two in from the edge, inside the rounded corners, large colours and the like
  drawn in strips around it). On the GPU nothing changes: a GPU's filtering of a
  picture isn't quite opaque, and GSK leaves out what is under an opaque node there
  itself. Leaving all of the covered end and the colour out, as first thought, isn't
  the same bytes: at the box's edges and corners its pixels are only partly covered,
  and the colour and the lower end show through there. With `SMTH_OCCLUSION_CHECK=1`
  each such box is also drawn as before and compared. `mail`, `long-list`'s row and
  `springs` with Cairo, left to right and right to left: in 37–40, 23–27 and 29–40
  frames a run some of the box was left out, every checked frame the same bytes.
  `shared_nav_occlusion` has a new case, `Both` (the box's own colour and a page with
  an opaque background): with Cairo the box's colour is left out under the page in
  24–34 frames at scale 1 and 16 at scale 2, left to right and right to left, the same
  bytes as with it drawn; with the GPU renderer in none. (Its other cases never reach
  it: there the lower end is a picture scaled over the whole box, and a texture isn't
  drawn in strips, so most of what goes is the box's colour.)
- **What it saves** is a large colour a frame (and parts of a live lower end): little
  against frames of 6–12 ms. 5 interleaved rounds of 8 s, Cairo, load 1.2–7.3 (other
  builds on the machine), median CPU ms a frame before → after: `mail` 11.52 → 11.15
  (rounds 9.66–15.77 against 9.78–11.87), `long-list`'s row 6.26 → 6.22 (6.06–10.19
  against 6.00–10.35), `springs` 7.48 → 7.16 (6.90–13.14 against 6.36–12.84); in the
  quietest round (load at most 2.4) 10.03 → 9.78, 6.26 → 6.21 and 6.90 → 6.36. The GPU,
  3 rounds (load 0.9–5.9), drawing the same: `mail` 2.60 → 2.88, `long-list`'s row
  2.21 → 1.88, `springs` 5.86 → 5.93, all noise. `long-list`'s list and grid weren't
  measured: with the rows' textures left as they were (above), nothing they draw
  changed.

## Findings from a gap where the open row was (2026-12-14)

A hand check of the `split` demo: after opening #104, its row was still drawn in the
list, which looks wrong after watching it grow and move into the pane. The owner chose
a gap: the open item's row keeps its place and size but draws nothing while the item is
open; closing, the pane flies back into the gap and the row is drawn when it lands;
switching, the old pane flies back into its row's gap while the new row becomes the gap.

- **Library or demo.** The demo couldn't do it cleanly with what the API had. Turning
  the row's child see-through (opacity 0) is drawn by GTK as nothing, but a transition
  records an element by snapshotting its child, so the row's look at the click (the
  source of the opening flight) and its live drawing (the target of the closing one)
  would be blank unless the app put the opacity back and took it away in exactly the
  right frames (after the click is recorded, before the row's first frame as a target,
  at the landing), which it doesn't see. The layer knows all of it: which elements
  have which key, and which are drawn elsewhere. So it is a library option, general
  for any list beside a detail pane: `SharedElement`'s `leave-gap`.
- **The rule.** An element with `leave-gap` draws nothing in place (its `snapshot`
  returns, as while a flight draws it elsewhere) while another mapped element in the
  layer has its key and doesn't have `leave-gap` itself and isn't inside it. It is
  worked out again whenever an element with the key is registered or unregistered (it
  is mapped or unmapped, or its key changes) or the property changes
  (`shared::refresh_gaps`), not in a frame. Recordings (`SharedElement::record`) draw the
  child directly, so a gap is still recorded as the row: the source of the opening
  flight looks as before, and so does the target of the closing one. A flight's hold
  is separate: the row that the pane closes into is no gap from the click on (the pane
  has no key) but is the flight's target, so it draws nothing until the flight lands
  and then draws itself. The click's rekey and the transition's first frame are in the
  right order by themselves: the layer resolves the transition at the start of its
  snapshot, before the rows are drawn.
- **Kept the same.** Popups anchored in a gap stay as they are (a popover opened on the
  row points at the gap; while a flight draws it elsewhere they still turn
  see-through). A box on a canvas (`register_bounds`) gets `element-hidden` for a gap
  too. Elements without the property: nothing changes, and with it the rest of the
  window is the same bytes (checked).
- **Focus and accessibility.** The row stays in the widget tree: mapped, sensitive,
  focusable, in the accessible tree with its role, name and state, only not drawn. The
  library doesn't move the focus. A stock list beside a detail pane (libadwaita's split
  view sidebar, Settings' panel list) keeps the focus on the row that was activated, so
  the demo does too: after a click or Enter the focus stays on the open row, arrows and
  Tab go on from it, a screen reader reads it as before. Its focus ring isn't drawn
  while it is a gap; the pane shows what is focused. Moving the focus into the pane
  instead would be a choice of the app (the guide says how); not done here, as it
  isn't what stock does.
- **Checked** (`gtk-smth/tests/shared_split.rs`): `the_open_row_leaves_a_gap`, left to
  right and right to left: in every frame of the opening the row draws nothing in
  place; open, no pixel of the row's colours where it is, its box and every other
  row's where they were, it is mapped with its child and in the list's accessible
  children; with `leave-gap` turned off the row is drawn and every other pixel of the
  layer is the same byte, turned on again the same bytes as before; closing, the pane's
  flight goes to the gap's box, the row draws nothing until the flight lands and draws
  itself from that frame on. `switching_moves_the_gap`, both directions: A → B (B the
  gap in every frame, A drawn again when the pane lands in it), then B → C and C → D 4
  frames later (B and C drawn again when their flights land, D the gap); afterwards
  only the open row is a gap and nothing moved. Both fail with the gap not drawn. The
  `split` tour checks that the opening row draws nothing in place in every frame of
  each transition and which row is the gap after each (LTR, `SMTH_RTL=1`, reduced
  motion, `SMTH_SPLIT_TITLE=scale` and `clip`: 18–19 checks ok each).
- **Suite** (2026-12-14): `cargo test --workspace --all-features --no-fail-fast` in the
  headless shell passed (`shared_builder`'s every-property check now counts 28 element
  properties, `leave-gap` set in its `.ui` file); clippy with and without `relm4` and
  the docs clean.

## Hand checks on the ThinkPad (2026-12-11 and 2026-12-14)

The owner checked these by hand on the ThinkPad (scale 2, GPU) and all passed:

- `gallery`: the touchpad swipe back (slowly, half way and back, a flick), the
  touchscreen edge swipe, and `SMTH_RTL=1` (2026-12-11).
- `mail`: the swipes back, quick turns and `SMTH_RTL=1` (2026-12-11);
  `SMTH_MAIL_EXPLICIT=1` works with clicks (it has no navigation view, so no swipe).
- `mail` on the touchscreen: the touch caret is hidden while the editor shrinks and
  shows again when it comes back, half way and all the way, LTR and `SMTH_RTL=1`
  (2026-12-14, on cbb77da).
- `long-list`, **Open: number**, list and grid, LTR and `SMTH_RTL=1`, by click, Escape
  and a swipe back: the number lands at the row's number's size and place (2026-12-14).
- `long-list` with `SMTH_RETURN=reveal`: after **+1000** and a pause, a pop and a swipe
  back find the list already at the row, with no pause at the start, list and grid
  (2026-12-14).
- `split`: the "Nothing open" page stays under the box as it grows and shrinks, and
  under an interrupted open (2026-12-14). The owner then asked for the open row to leave
  a gap (f1173f7, `leave-gap`).
- `split` with `leave-gap` (f1173f7) and the keys (cf03f84, 5b1dd13): the open row is an
  empty gap and nothing else moves, the pane flies back into it on close and switch and
  the row shows when it lands, switching mid-way, Enter right after the start, Down and
  Space, LTR and `SMTH_RTL=1` (2026-12-14). The titles were compared on 2026-12-12.
- `long-list`, **Open: row** and **number**, after **+1000**: a swipe back slowly, half
  way and back, a flick; **Back: scroll to the row** picked after +1000 (eb3a3ab); the
  grid; Tab, Enter and Escape back with the focus on the row; LTR and `SMTH_RTL=1`
  (2026-12-14, on 8f401e9).
- `long-list`, **Open: number**, a row, **Next**, **+1000**, back over the edge: the number
  lands at a row's number size, list and grid, LTR and `SMTH_RTL=1` (2026-12-14, on
  205e3e7, the row built off the screen from 5a159d3).
- `tabs` with `SMTH_TABS_MULTIPLE=1`, LTR and `SMTH_RTL=1`, touchpad and touchscreen
  (2026-12-14, on bb31812): a single tab dragged into and out of a group; a tab dragged
  back past a group right after the pinned tabs lands before its header, in no group
  (found by hand on f48ba9e and fixed in bb31812); a pinned tab joins no group; a
  header's drag collapses the group, passes others whole and opens where dropped, and
  Escape puts it back; Ctrl+Shift+Page Up/Down move only the active tab and join or
  leave a group at its edge; Shift+arrows on a tab and on a header; Ctrl+Shift+Home/End;
  the 16 px rule; a mixed pinned selection's two gaps and the glide on the drop.

## Findings from Enter on a row of the split demo (2026-12-14)

The owner's hand check of `split` after `leave-gap` (f1173f7): Tab to a row and Enter
opened nothing; a click did. A stock list beside a detail pane (`GtkListBox` with
activatable rows, a split view's sidebar, Settings' panel list) opens a row with Enter,
Space and keypad Enter as well as a click.

- **Cause: the demo, not the library.** Each row's content was a flat `GtkButton` and
  the item opened on its `clicked`. The row is a child of an `AnimatedContainer`, which
  holds it in an `AnimatedContainerItem`: focusable, with Enter, Space, keypad Enter
  (and `ISO_Enter`, `KP_Space`) bound to its `activate`, which makes the container emit
  `child-activated`, as `GtkFlowBoxChild` does. Tab from the header lands on that item
  first (GTK focuses a focusable widget before its children), and its Enter emitted
  `child-activated`, which the demo didn't connect. Nothing in the gap, the shared
  element or the layer takes the key or the focus: the same keys open the row once the
  demo listens (and opened it before when the button itself had the focus, a second
  Tab stop per row, or after a click, which focused the button). Shown by the new test
  against the old wiring: it times out waiting for the opening after Enter.
- **Fix** (`demos/src/bin/split/`): the rows open from the list's `child-activated` (a
  click, Enter, Space, keypad Enter on the focused row), the button is gone (the row's
  look is on its box, one Tab stop per row like a stock row), the list's selection is
  off (the open row is marked by its gap and the pane; arrows move only the focus, as
  the selection would otherwise sit on a gap or on a row that isn't open). The open
  row's item keeps the focus; its focus ring is drawn by the item, outside the shared
  element, so it would be drawn around the gap: the demo hides it with a CSS class on
  the open row's item (`split-open`), as the guide says the gap has none. Another row
  focused with an arrow has its ring as usual. The window is built in
  `demos/src/bin/split/view.rs` (the binary is `split/main.rs`), so the test drives the
  demo's own code.
- **The guide** (`docs/shared-elements.md`, a list and a detail pane): open from the
  list's activation (`child-activated`, `row-activated`, a list view's `activate`), not
  a button's `clicked` inside the row; the ring of a focusable row around a gap is the
  row's own and the app decides about it.
- **Other demos.** None opens an item from a click only: `gallery` opens from the grid's
  `child-activated` (its details dialog from a right click, a long press or the info
  button), `mail` from `row-activated`, `long-list` and `columns` from the views'
  `activate`, `springs` from a click or the keys 1 to 6 (its canvas boxes are checked
  over AT-SPI), `board`'s buttons move a card (with Ctrl+arrows as well).
- **Checked** (`demos/tests/split_keys.rs`, real keys and a real click through the
  headless shell's remote desktop, left to right and right to left): Tab from the close
  button lands on the first row with its ring; Enter opens it from the empty pane;
  Enter on the open row begins nothing and the focus stays; Down then keypad Enter, Down
  then Space, a click on another row and Up then Enter each switch; in every frame of
  each opening nothing is held back, the opening row is a gap and no other row is one,
  the row's box is on its way and, switching, the old pane's box too (17–18 of 18–19
  frames, the same with keys as with the click); after each only the open row is a gap,
  the focus is on its item and only that item has its ring hidden; closed with the close
  button nothing is a gap. The `split` tour: 19 checks ok LTR and `SMTH_RTL=1`, 18 with
  `SMTH_REDUCED_MOTION=1`.

## Findings from rows of the split demo that opened nothing (2026-12-14)

The owner's check of `split` at cf03f84 on the ThinkPad (release build, GNOME Wayland,
scale 2, touchpad and touchscreen): no row opened, not with a click, a tap, Enter or
Space. `demos/tests/split_keys.rs` passed there and here.

- **Cause: the demo's state was dropped, not the input.** cf03f84 moved the window to
  `split/view.rs`; `Split::new` connects `child-activated` and the close button with
  weak references to the `Rc<Split>`, and `build` in `split/main.rs` drops its only
  strong one when it returns. From then on each handler's upgrade fails and it returns:
  the container's activation runs (the clicked or Entered row takes the focus) but the
  pane never opens, and the close button does nothing either. Before cf03f84 each row's
  button and the close button held strong clones, so the split lived. Nothing logs.
- **Why the test passed.** It holds the `Rc<Split>` for the whole test, and the
  `SMTH_SPLIT` tour holds clones in its steps: both kept alive what the demo's `main`
  lets go. Input, scale, renderer and the libinput devices played no part.
- **Reproduced** with `target/release/split` in the headless shell (1280 × 800, and
  2560 × 1600 with the GPU and with Cairo), driven with real keys and clicks through
  the remote desktop and read over AT-SPI: Tab, Enter, Space, keypad Enter and clicks
  moved the focus between rows, the pane stayed on "Nothing open". With the fix every
  one opens its row. The window's first focus is the first row (no ring until a key);
  Enter there opens it, Tab goes on to the second row (one stop per row, as
  `GtkFlowBox`).
- **Fix** (`demos/src/bin/split/view.rs`): the window owns the split until it is
  closed (a strong reference in its `close-request` handler, let go there; the
  handlers keep their weak ones). Not until `destroy`: GTK 4 emits that only when the
  window's last reference goes, and the split holds one, so it would never be freed.
- **Checked** (`split_keys.rs`): the test now drops its own reference after building
  the window, as `main` does, and drives it holding only a weak one: Enter from the
  window's first focus opens the first row, a real click on the close button closes
  it, then the earlier sequence; after the window is closed the split is gone. Against
  cf03f84's `view.rs` it fails ("the window keeps the demo's split"); with the fix it
  passes left to right and right to left, at 1280 × 800 and at 2560 × 1600 with the GPU
  and with Cairo.
- **Touch** wasn't driven: the remote desktop's touch calls need a screencast stream
  (PipeWire), which the headless session doesn't have. A tap goes to the same
  `GestureClick` and `child-activated` as a click; what failed was after the signal.
- **`both: 0` for the first Enter** in the test's output is expected: that opening is
  from the empty pane, with no old box to close; `both` counts only switches.

## Findings from long-list's "Back: scroll to the row" set on the page (2026-12-14)

The owner's hand check of `long-list` on the ThinkPad (release build of 5b1dd13, GNOME
Wayland, scale 2, GPU): with the page's **Back** drop-down on "Back: scroll to the row",
open a row, **+1000**, go back: the list wasn't scrolled to the row. The same flow had
passed by hand that morning on cbb77da, started with `SMTH_RETURN=reveal`.

- **What failed, exactly.** Reproduced in the headless shell with the demo's own window
  (its `build_ui`) and real input: the element flew over the list's edge in every frame
  (`to_place`, cut off by the list), nothing was scrolled, and the list didn't show the
  row after; never lost, never a fade. Only when the drop-down was set **after**
  **+1000**, while the page rested: set before it, the way back went to the row. The
  other way round too: "Back: scroll to the row" before **+1000** and "Back: over the
  edge" or "Back: fade" after it still scrolled the list and flew into the row. The
  same by Escape, the back button and a swipe, list and grid, scales 1 and 2, GPU and
  Cairo. Whatever the drop-down said when **+1000** was pressed was what happened.
  `SMTH_RETURN=reveal` sets the answer before the page is opened, which is why the
  earlier hand check (and `drive-long-list.py`, and the tour, which sets the way back
  before **+1000**) never saw it: the in-app drop-down set after **+1000** was never
  exercised.
- **Breaking commit: 0884b1f** ("scroll and lay out a Reveal list ahead of the way
  back", 2026-12-10, first in 0.5.4), older than cbb77da: its parent passes every case
  of the new test, list and grid; 0884b1f fails the same cases as 5b1dd13. Nothing
  since cbb77da (`leave-gap`, the split demo) is involved.
- **Cause.** Since 0884b1f the layer asks `resolve` while the page rests, right after
  it goes on to another item (the registry changes), scrolls the hidden list for
  `Reveal` and keeps the answer for the first way back, "which doesn't ask again". The
  demo's `resolve` returns what the drop-down says at that moment; a drop-down changed
  afterwards was never asked about. With `Auto` kept, the way back pairs nothing and
  goes over the edge; with `Reveal` kept, the row is built and the element pairs with
  it, whatever the app would say now.
- **Fix (library, `shared.rs`).** When a way back begins (the leaving page's `hiding`,
  which libadwaita emits for a pop and at the start of a swipe, outside any frame), the
  keys asked about ahead are asked again (`nav_recheck`). The same answer: nothing more
  is done, what was done ahead stands. Another: it replaces the kept one, so a
  `Reveal` or `ScrollTo` now goes the way it went before 0884b1f (the list laid out
  before a pop starts, between two frames of a swipe); and a list the first answer
  scrolled while hidden is scrolled back where it was and the page laid out again, so
  `Auto` leaves over the edge and `Lost` stays with the page. The scroll is put back
  only if nobody scrolled the list since: the hidden page is laid out first (a
  `scroll_to` of the app's on a hidden list reaches its adjustment only then), and the
  adjustments must still read what the look ahead left. `resolve` is now called twice
  for such a key, at rest and when the way back begins; `Wait` said ahead is asked
  again then as before. Cost when nothing changed: one signal emission per key at the
  start of the way back.
- **Tests.** `demos/tests/long_list_input.rs` (new): the demo's own window, built by
  `build_ui` and held by nothing but itself, driven through the headless shell's
  remote desktop as the owner does: a click on a row's arrow, the drop-down opened with
  a click and picked with Home, the arrows and Enter, **+1000** clicked, then Escape, a
  click on the back button or a touchpad swipe (finger scroll events); every frame read from the layer; list
  and grid, and at scale 2 when the shell's monitor can be set to it (`-s 2560x1600`).
  On 5b1dd13's library 11 of its checks fail in the list (the drop-down set after
  **+1000**, three ways back, and set back to the edge or to fade); with the fix all pass, also with
  `GSK_RENDERER=cairo` at scales 1 and 2. `demos/tests/shared_nav_lists.rs`
  `an_answer_changed_while_the_page_rests` (list and grid: `Auto` ahead then `Reveal`,
  `Reveal` ahead then `Auto` and `Lost`, and a list the app scrolled after the look
  ahead left where it put it) fails without the fix ("into the row in every frame");
  `reveal_ahead_of_the_way_back` now expects the second ask, outside any frame.
  `long-list`'s tour (list and grid, 43 checks each) and `drive-long-list.py` (reveal
  list and grid, over the edge) pass.

## Findings from text that flies back to a row that never flew (2026-12-14)

Left from 2026-12-12: text flown by its glyphs back over a list's edge to a row that
isn't built and never flew (the page went on to another item with **Next** or **+1000**,
then back) had no glyphs at the place, so its number was scaled by the place's box,
about 3 times the row's number. Fixed in the library.

- **What could give the row's glyphs.** Three ways were weighed. (1) The glyphs of
  another built row of the same kind: they are another text (`#12`, not `#1003`), and
  the target's text can't be had from a drawing (glyph ids of another font), so not
  exact. (2) An API for the app to give the place's look: every app would write its
  row twice, once in its factory and once for the layer, and a builder or relm4
  factory can't be called from outside. (3) The row built the way the list would build
  it: a `GtkListItem` can't be made or given an item from outside, but a list view of
  our own can make one. Taken: (3), nothing for the app to do.
- **The fix** (`resolve.rs` `probe_row`, `shared.rs` `row_glyphs`). When a place over
  a list's edge is made for a key (the `Auto` answer) and no kept glyphs fit it, the
  layer builds the row off the screen, once, as the way back begins (in the update
  phase): a `GtkListView` or `GtkGridView` of the list's kind with the list's own
  factory, a one-item slice of its model (the item selected if it is), the list's CSS
  classes, name, direction, orientation, columns and separators, put under the layer
  (not drawn, not a target, hidden from screen readers), measured at the list's width
  and allocated. Its element with the key is recorded; if it is as large as the place
  (within 0.5 px) and shows only text, its glyphs are the place's. Then the probe's
  model is taken away (the factory's `unbind` runs) and it is unparented. Elements in
  it don't register with the layer, and a `ListAnimator` on the list ignores the rows
  bound while a probe is built (they may be bound before they are put in it). The
  glyphs kept from a row that flew still come first (no probe then). Not for a column
  view's cells, a `Resolve::Bounds` or `Resolve::Widget` place (the app's box need not
  be the row's), or content that is more than text.
- **What it can't see.** Styles that depend on where the list is (a class on an
  ancestor that sets the font) and a factory that uses the row's position. A row whose
  element differs in size from the place falls back to the box, as before.
- **Test** (`demos/tests/shared_nav_text.rs`, `over_the_edge` with the page gone on to
  the next row): open row 3, the page goes on to row 4, the list scrolls to row 299, go
  back. Before: the first frame failed (glyphs 46.1 px tall where the parts say 43.3,
  scaled by the box). After, every frame passes, list and grid, left to right and right
  to left, `SharedPicture::Never` and `Auto`, scales 1 and 2: 14–16 frames, the last
  glyphs 10.12–10.25 px tall against row 4's 10.16. The other cases are as before.
- **The demo** (`long-list`'s tour, its step to a row 1000 further, list and grid): a
  new check that the number flew by its glyphs and its last glyphs are as tall as a
  built row's number (within 4 % + 0.5 px, plus what is left of the way). Without the
  probe it fails in both (41 ok, 2 failed); with it 43 of 43 pass, left to right and
  right to left, at scale 1 and at scale 2 (the headless monitor set to 2 for the run).
- **Cost.** The probe runs once per way back in this case only: 1.2–1.5 ms in pascal's
  headless session (load about 4; up to 4.7 ms once), in the frame the way back
  begins. Nothing changes for any other flight. `FlightInfo` (doc-hidden, for tests)
  has where the glyphs go in each frame.

## Findings from keeping `arrange`'s targets from frame to frame (2026-12-14)

From the outside review (deferred then, approved now): while children move,
`AnimatedContainer` asks its layout for every child's final place in every frame (the
tick queues an allocation, `size_allocate` calls `arrange`), though the answer only
changes when something it depends on does. Dropped: the most it could save is about 1 %
of a frame, and it can't be made safe for every layout. The library is unchanged.

- **What it costs** (an instrumented build, not kept; pascal's headless session, load
  1.4–2.5; `arrange` timed in the real frames of each benchmark, about one call a
  frame): `tiles-prototype` (`SMTH_BENCH`, 34 tiles) 42–56 µs a call, of it 15 µs the
  children's measuring, in frames of 5.5–6.5 ms CPU (layout phase 0.76–0.86 ms);
  `board` (`SMTH_BACKLOG_BENCH`, 5 cards) 20 µs, 4 µs measuring, frames of 2.3 ms;
  `expensive` (`SMTH_BENCH`) 19 µs against frames of 28.6 ms; `springs`' canvas
  (`SMTH_CANVAS_BENCH`) doesn't call it. A cache that stays exact still has to measure
  the children again each frame to know their sizes held (a child's size can change
  without the container being told before its next allocation), so it could save at
  most 40 µs of 5.5–6.5 ms in `tiles-prototype` and 16 µs of 2.3 ms in `board`: 0.7 %
  of a frame. Three runs of `tiles-prototype` without any change already spread over
  0.8 ms (5.7–6.5 ms CPU a frame), and the review batch's savings of this size were
  not measurable in any demo (see the findings of 2026-12-12). A microbench of
  `arrange` alone would only show a cache hit against a call, which says nothing about
  frames: the calls timed inside the frames are the upper bound.
- **What it depends on.** The size, the direction, the children and their order, who
  is laid out (hidden, filtered, hidden by the layout), spans and `featured`, the
  children's sizes for any size the layout asks about, and the layout's own state. That
  last part is open: `AnimatedLayoutManager` is public, and `allocate` gets the
  container and the app's widgets. Built-in layouts already read more than their
  properties: `PaneLayout` the scrolled window's extent (it changes without the
  container's size changing), `FlowLayout` the container's alignment, and
  `TabStripLayout`'s `allocate` keeps its own state across calls (which tabs were there,
  widths held while the pointer is over the strip, the container's drop child), so
  skipping a call changes what it does next. An app layout (`tiles-prototype`'s
  `RadialLayout`) watches the container itself. A safe cache would need every layout to
  declare its inputs, or an opt-in for layouts whose `allocate` depends on nothing else:
  a new contract for the public API, for at most 0.7 % of a frame.

## Findings from drawing a shadow image once and cutting its strips from it (2026-12-14)

From the outside review (deferred then, approved now): `shadow_image` (`scaled_cache.rs`,
the blurred shadows of scaled children and, with `shadows_on_grid`, of the page under a
container transform's scrim, with Cairo) draws its run of shadows into each of its
eight strips' own surfaces, so GSK draws the shadows eight times. Drawing them once over
their bounds and copying each strip out of that was tried. Dropped: it isn't the same
bytes. The library is unchanged.

- **Exactness** (an ignored test, not kept, hashed what each image draws: 96 runs (4
  box sizes, radii 0, 6, 12 and 24, on whole units and at 0.3, 0.6; a card's two
  shadows, a large one, a coloured one moved sideways) made at 12 (zoom, scale) pairs
  from zoom 1 at 0.3 to zoom 4 at 4.0, each drawn at its scale and its zoom at three
  places between device pixels: 6912 hashes). Before and after differ in 636, the same
  in a fresh process for each case (GSK's corner masks kept from earlier cases don't
  matter). Compared strip by strip: at most 1 of 255, on 228 283 of 499 million bytes,
  in 692 strips at zoom 3 and 1, 4 and 6 strips at zooms 1, 2 and 4 (small boxes).
- **Why** (GSK 4.22.4, `gsk/gskcairoshadow.c`): what GSK draws depends on the surface
  it draws into, not only on the shadow. Its blur surfaces and the masks for the sides
  are laid out from the clip's extents in units, floored and ceiled
  (`gsk_cairo_blur_start_drawing`), so at zoom 3 a strip starting at a device pixel
  that isn't on a whole unit gets them at another phase than the whole drawing; and
  corners that run into each other (a small box, a large blur) take the generic path
  sized by the clip. A strip cut from a larger drawing is GSK's drawing of the larger
  surface, not of the strip's. Exact only where the two can be shown to agree, which
  would mean copying GSK's rules (they could change with GTK).
- **Cost** (`shadow_image` alone, no image kept, least of 30, 3 interleaved rounds of
  two builds, load 1.05): a libadwaita card's two shadows (210 × 130) 527–616 → 217–302
  µs at zoom 1, 847–934 → 632–646 at 2, 1277–1406 → 1040–1063 at 3; a large blur
  (28 px) no faster: 411–442 → 314–321 at zoom 1, 1640–1665 → 1641–1699 at 2, 3305–3345
  → 3551–3731 at 3 (slower: the whole drawing covers the inside of the box too); a 400
  × 300 box with a large blur 445–460 at 1, the same at 2, 4532–4805 → 4782–4946 at 3.
  An image is made once for its zoom and kept, so in the demos this was a saving in the
  frames that meet a new zoom only, a few hundred µs once.

## Findings from the tab strip's open decisions, done like Chrome (2026-12-14)

The owner decided the four open tab strip questions on 2026-12-14: follow Chrome. Read
in Chromium's source (main, December 2026): `chrome/browser/ui/views/tabs/tab_strip.cc`,
`chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc` and
`dragging_tabs_session.cc`, `chrome/browser/ui/tabs/tab_strip_model.cc` and
`tab_style.cc`.

- **Single tabs and group headers dragged like Chrome.** `TabDragContextImpl::MaybeStartDrag`
  (`tab_strip.cc`): pressing a group's header drags the header and every tab of the
  group; pressing a tab drags the selection (a tab alone is a selection of one) and the
  header of every group whose tabs are all selected. `StartedDragging` collapses an open
  group whose header is dragged (`SetGroupHeaderWasCollapsedFromDrag`), and
  `StoppedDragging` opens it again; changing a group's look doesn't change the active
  tab. `DraggingTabsSession::MoveAttachedImpl` moves a header's drag with
  `TabStripModel::MoveGroupTo` (its `ConstrainMoveIndex` keeps the group after the pinned
  tabs), and any other drag with `MoveSelectedTabsTo(to, CalculateGroupForDraggedTabs(to))`.
  `CalculateGroupForDraggedTabs` gives no group when a header is dragged and none to a
  pinned tab. `IsValidInsertionIndex` puts no header inside another group and nothing
  inside a collapsed group or a split (joined tabs).
  The strip now does the same for every drag: a single tab, a selection, a header, and
  tabs dropped in from another strip. A single tab passes single tabs, also inside
  groups. It joins the group on both sides of where it lands, else the one it leans
  towards by a quarter of a tab, never a collapsed one. It is drawn with that group's
  line and lands after its header. Leaving a group, it lands before the header. Each
  tab whose group changed gets `tab-group-changed`. Before, a tab in a group was dragged
  only inside it, and a tab outside one passed every group whole.
  A header's drag collapses its group from an idle after the drag starts, not from
  inside the container's question. The group's tabs are then hidden but stay in the
  container's run. That needed a container change: a run member that the layout hides
  stays in the run and isn't drawn, where before it left the run. A removed or
  filtered-out child still leaves. The group passes other groups whole and opens again
  when the drag ends, whichever way: drop, Escape, drag out, or the layout taken off.
  This collapse skips the passing on of the selection that a collapse by the user does,
  so the active tab stays active.
  - **The group's edge.** In Chrome the left edge is the left tab's right end minus
    `tab_left_inset`: tabs overlap there, so a tab at rest starts exactly at the edge.
    Here the spacing lies between tabs, so the edge is now where a tab right after the
    left one starts. Before, it was the left tab's right end. A group's last tab that
    was picked up and held still then counted as leaning out by the spacing and left
    its group (a dragged selection's tabs did too, before this change).
  - **A swap back and forth.** With the pointer held still, a narrow collapsed header
    over a wide tab swapped places with it on every frame. The drag gets the same pointer
    position again after each layout. The middle rule widened the dragged box by a whole
    spacing on each side, but a passed unit moves by the run's width plus one spacing.
    A neighbour's middle within one spacing of the box's edge was therefore covered both
    before and after the swap. The box is now widened by half a spacing on each side, the
    room its place takes. Unit test: `a_pointer_held_still_does_not_swap_back`.
  - **Screen readers.** Positions in the set follow every drop (the test reads them).
    Chrome names a tab's group in its accessible name ("Mail - Part of group Work",
    `IDS_TAB_AX_LABEL_NAMED_GROUP_FORMAT`). It announces a group change only for a
    keyboard move (`TabStrip::ShiftTabRelative`), not for a drag. Here a tab's name and
    description are the app's, so the strip doesn't set them. The `tabs` demo and the
    guide set the description to "Part of group …" in `tab-group-changed`.
  - **Tests.** `single_tabs_and_headers_dragged_like_chrome` (`tab_strip.rs`) drives the
    real pointer through Mutter's remote desktop, left to right and right to left. The
    pointer is moved in window coordinates and checked against what the window receives.
    Covered: a tab dropped into a group (gliding to its place, accessible position),
    dragged out past the header, and joining and leaving by leaning at the edge; a pinned
    tab never joining; a collapsed group passed whole; a header's drag (the group
    collapsed, its tabs in the run, the active tab kept, the group landing open and
    whole, the accessible positions); and Escape on a header's drag (a real key). It
    fails before the change at its first check: the tab passed the group whole. The
    `groups` test drags a header now and glides a tab out of its group to the strip's end.
    The `tabs` tour passes, left to right and right to left.
  - **Differences from Chrome, on purpose.** The place a drag takes is still the middle
    rule, from `AdwTabBox`; Chrome picks the index nearest the dragged tab's ideal
    position. A header dragged out of the strip emits `drag-out` with the header and its
    tabs (`drag_out_children`), where Chrome tears the group off into a new window.
    Taking a group to another window is up to the app; the `tabs` demo doesn't, and
    leaves the group where the drag left it, open.

- **Keyboard moves like Chrome.** `TabStripModel::MoveTabRelative` (`tab_strip_model.cc`,
  Ctrl+Shift+Page Up/Down) moves only the active tab, or the split it is in, whatever
  else is selected. It passes the neighbouring tab (a split whole) in its section; a
  pinned neighbour is a wall. When the neighbour's group differs from the tab's, the tab
  doesn't move: a tab in a group leaves it, and a tab outside one joins the neighbour's
  open group. A collapsed group is passed whole. `TabStrip::ShiftTabRelative` (the
  focused tab's keys in `tab.cc`) does the same and announces "Tab moved into group …"
  or "Tab removed from group …". `TabStrip::MoveTabFirst` and `MoveTabLast` take the
  tab to its section's start or end and out of its group. `TabStrip::ShiftGroupRelative`
  moves a group (keys on its header) past the next tab, or the next group whole, never
  among the pinned tabs.
  The strip now does the same. Ctrl+Shift+Page Up/Down and Ctrl+Shift+Home/End act on
  the active tab, and Shift+arrows and Shift+Home/End in the strip on the focused tab or
  header; the container's Alt+Shift+arrows and `reorder_step` go the same way. Before,
  the selected tabs of the active tab's section and group moved together, a tab in a
  group moved only inside it, and a header didn't move.
  The container's step goes through the layout's `reorder_target`, which can only move a
  child. Joining or leaving where the tab is changes no order, or only moves the tab past
  the header, which Chrome's model doesn't have. So the container takes a crate-private
  hook, as for clicks and the end of a drag: the strip does the whole step itself,
  through `reorder` (a bound model follows), and the container still announces and
  scrolls to a tab that moved. Joining going forward puts the tab after the header, and
  leaving going back puts it before the header, so the header stays right before its
  group's tabs.
  - **Screen readers.** Chrome's announcements, without the group's contents ("Google
    Search and 3 other tabs"): a tab's name is the app's. A tab that moved is announced
    with the container's "Moved to position …", as before, where Chrome says "Tab moved
    right".
  - **Tests.** `keyboard_moves_like_chrome` (`tab_strip.rs`) presses the real keys through
    Mutter's remote desktop, left to right and right to left. It covers the active tab
    with others selected (only it moves, the selection stays), joining and leaving at both
    edges with `tab-group-changed`, a collapsed group passed whole, a pinned wall,
    Ctrl+Shift+End, Shift+arrows on a focused tab (screen sides, reversed right to left),
    Shift+Home, and a header's Shift+arrows. It fails before the change at its first
    check. `groups` and `multiple_selection_like_a_browser` now expect Chrome's steps.

- **A dragged selection with pinned and other tabs, and the 16 px rule, like Chrome.**
  `DraggingTabsSession::MoveAttachedImpl` runs on every drag (a single tab, a selection,
  a group's header), not only for this case. It asks for an insertion index
  (`TabDragContextImpl::GetInsertionIndexForDraggedBounds` / `CalculateInsertionIndex`:
  the place where the dragged views, laid out together, would start nearest to where
  they are). It changes the model only if the drag just started, or if the pointer is
  more than a threshold away along the strip from where it last changed the model. The
  threshold is `kHorizontalMoveThreshold` (16 DIPs) times the width of the tab at that
  index over `TabStyle::GetStandardWidth` (`kTabWidth` 232 plus two bottom extensions,
  `tab_style.cc`). The change is `MoveSelectedTabsTo(to, CalculateGroupForDraggedTabs(to))`,
  so the group is decided only then too. The anchor moves only when the tab's index
  changed, not for a group change alone. `MoveSelectedTabsTo` puts the selected pinned
  tabs among the pinned and the others after them, so a mixed selection lands apart in
  the model while it is dragged. The dragged views stay together at the pointer
  (`CalculateBoundsForDraggedViews`), with a gap in each section.
  The strip now does the same. Every drag's place and group change only once the pointer
  moved past the threshold from where the place last changed; the first look of a drag
  always counts. The full tab here is `max-tab-width` (220 by default), so the threshold
  is 16 px for a full-width tab and less for narrow ones. A mixed run stays together in
  the container's order (its run), and the strip lays out the other children in the
  order the drop would give (`selection_landing`): one gap at the end of the pinned tabs
  (or where the run is among them) and one among the others. The run's own children are
  laid out side by side next to the dragged tab, so the container draws them together
  at the pointer. Its place is Chrome's insertion rule, the place where the run would
  start nearest to where it is drawn, never inside joined tabs or a collapsed group. The
  middle rule could swap back and forth there: passing a tab moves it only by the pinned
  or the other part of the run, not by the whole run.
  - **Tests.** `mixed_selection_and_the_16_px_rule_like_chrome` (`tab_strip.rs`) drives the
    real pointer, left to right and right to left. A tab moved 2 px at a time takes the
    next place; moved back by 4 px less than the threshold it stays; 4 px more, it gives
    the place back. Then a pinned tab and another tab are selected and dragged back by
    1.3 tabs. It checks the order, the pinned gap and the other gap (measured along the
    row), the run drawn side by side, the landing order and pins, every frame of the
    glide into the gaps, and the accessible position. On the old code it fails at the
    threshold check (the tab gave the place back within 13 px). With that part skipped,
    it fails at the pinned gap (no gap: 24 against 30).
  - **Differences from Chrome, on purpose.** Other drags keep the middle rule from
    `AdwTabBox` for their place (with Chrome's threshold now in front of it). The full
    width the threshold scales by is `max-tab-width`, the strip's own full tab.

- **Joined tabs' menu: the app provides it** (decision, no library change). The strip
  keeps no context menu or gesture of its own to join or unjoin tabs. A browser has a
  menu on its tabs, but its wording and other items are the app's (the `tabs` demo uses
  buttons and Ctrl+J / Ctrl+Shift+J). The guide now shows a tab menu with "Unjoin Tabs"
  that opens on a right click, a long press on a touchscreen, or Shift+F10 / the Menu
  key on the focused tab, and calls `unlink_tabs`. The tab strip's module docs point to
  it. The example was built and run once in the headless session (not kept as a test):
  the menu opened over the strip (124 × 70) and its action took the unit apart. A popover
  parented to the container must be unparented when the container goes (the example
  does it on `destroy`), or GTK warns that a child is left at finalization.

## Findings from a tab that couldn't get before a group after the pinned tabs (2026-12-14)

The owner found by hand on the ThinkPad (`tabs` demo, left to right,
`SMTH_TABS_MULTIPLE=1`): with a pinned tab, then a group, then other tabs, a tab dragged
back could not be dropped between the pinned tab and the group's header. In Chrome it
passes the group and lands right before the header, after the pinned tabs.

- **Cause: the group's stickiness, against the pinned wall.** Chrome's
  `DraggingTabsSession::CalculateGroupForDraggedTabs` (`dragging_tabs_session.cc`) keeps
  dragged tabs in the group on their right a little longer: it moves the edge back by a
  buffer (a quarter of the dragged tab), so they leave only once drawn left of the edge
  itself. It does that only `if (... left_edge > tab_left_inset)`, past the start of the
  strip, where they can't be drawn further left and could never leave.
  `DraggingTabsSession::GetAttachedDragPoint` clamps the dragged tabs to
  `[0, max_x]`, the whole strip: an unpinned tab is drawn over the pinned tabs, so a
  group right after them has its edge well past where the tab can go, and the tab
  leaves it there. The strip here holds unpinned tabs out from under the pinned ones
  (`drag_position`, as `AdwTabBox` does). Their first place is at the group's edge, and
  so the edge moved back put the tab in the group however far it was dragged:
  `x >= edge - buffer + buffer` held at the wall. The place itself was right (before the
  header), but joining the group sent the tab after the header. Read with a debug print
  in the headless session: the drawn x stopped at 15 (the header's start), the edge 15,
  the start of the strip 0.
- **Not the cause.** The 16 px rule (the place changed, the group didn't), the closest-fit
  insertion rule (used only for mixed runs), the gap layout. A collapsed group is
  never joined, and keyboard moves have rules of their own (`step`): both already
  reached the place, left to right and right to left.
- **The fix.** Where unpinned tabs alone are dragged, the lean rule's start is where
  they can be drawn first: the end of the pinned tabs (their section's start), not the
  start of the scrolling area. At the wall the edge is not moved back, as Chrome doesn't
  move it back at the strip's start, so the tab drawn against the pinned tabs leans out
  of the group (by more than a quarter of a tab, the buffer). With no pinned tabs
  nothing changes. (`lean_group` now compares with half a pixel to spare: the boxes are
  rounded.)
  - **Difference from Chrome, on purpose (kept).** The dragged tab still isn't drawn over
    the pinned tabs; the pinned tabs stay where they are while the others scroll under
    them, and a tab dragged over them would be drawn above sticky tabs it never goes
    among. Leaving the group happens at the end of the pinned tabs instead.
- **Touch.** A touch drag goes through the same `GtkGestureDrag` and the same
  `reorder_drag_update` as the pointer (only a long press first, in a scrolled
  window), so it has the same rule and the same fix. No real touch was driven: the
  remote desktop's touch events (`NotifyTouchDown`) take a screen cast stream, which the
  tests don't set up. The ThinkPad hand check covers the touchscreen.
- **Tests.** `before_a_group_after_the_pinned_tabs_like_chrome` (`tab_strip.rs`) drives
  the real pointer and keys through Mutter's remote desktop, left to right and right to
  left: a pinned tab, a group of two, then other tabs; a tab from after the group
  dragged back over the pinned tab (held before the header, landed there in no group, its
  accessible position), the group's first tab (it leaves, `tab-group-changed`), two
  selected tabs, the group collapsed, then Ctrl+Shift+Page Up four times (join, pass
  two, leave before the header; the pinned tab a wall) and Shift+arrows on a focused
  tab. On the old code it fails at its first check, left to right and right to left
  (held after the header, in the group); its pointer cases each fail there, the
  collapsed group and the keys pass. Unit test: `a_selection_leans_into_a_group_as_in_chrome`
  (the edge at the start isn't moved back).

## Findings from a move back during a flight into a container shown later (2026-12-16)

- **The case.** A child is moved with `move_child_to` into a container that is hidden at the moment of the move and shown in the same main-loop turn (a view switch that moves children into a pane it shows). It flies there from where it was. Moved back before that flight ends, it should fly back from where it is drawn. It appeared at its old place at once and faded in instead.
- **The cause.** `remove_index` leaves a fading picture (a ghost) of the child in the container it left. The receiver takes that ghost away in `insert_slot` only when `Departure::usable_for` holds, which needs the receiver mapped. A hidden receiver resolves the arrival later, in its first mapped layout pass, and the `(MotionLevel::Full, Some(from))` branch there flew the child without taking the ghost. So the ghost faded on at the old place during the flight (with the source shown, a faded copy stayed there). Moved back while it still faded, the child re-entered the source, `insert_slot` adopted the ghost, and an adopted ghost blocks the departure: it grew in where it was.
- **Lists too.** A child from a `ListAnimator` list into such a container had the same gap: `hand_over` (the list's side of `take_source_picture`) ran only from `insert_slot`, so the list made its own fading picture of the row in its next pass, and `arrival_picture` (the row's look that `content-fade` crossfades from) stayed empty.
- **The fix.** The receiver's `take_source_picture` runs when the flight starts: in `insert_slot` when the receiver is shown, otherwise in the first mapped layout pass that flies the child. The slot notes that it ran (`source_taken`), so it runs once. A second `hand_over` would leave the item marked as flown in the list until the list's next pass, and a removal of the item in that pass would then leave no picture. A list's picture goes to `arrival_picture`, as from `insert_slot`.
- **Unchanged.** Reduced motion and a departure the receiver can't use (another window, too old) fade the child in at its new place: the source's picture fades out as before. Off: at once. A receiver that is never shown keeps the arrival pending, and the source's picture fades out; moved back, the child takes that fade up, which is right because it never showed anywhere else. A child moved on before the receiver's first mapped pass carries the pending departure on (`departure_of_slot`), and the next receiver takes the picture.
- **Not the same gap.** A `ListAnimator` decides whether an item flies when it claims the departure (`claim_arrivals`): hidden then, the row doesn't fly at all and the source's picture fades out, so nothing is left behind during a flight.
- **Tests.** `shown_later_and_back_mid_flight` (`gtk-smth/tests/moves.rs`): between two containers, the receiver in a hidden `GtkScrolledWindow` shown in the same turn. It flies from where it was, the source's picture is gone, and moved back after two frames it flies back from where it was drawn and settles. On the old code it fails at "flown: no picture left behind". `list_to_container_shown_later` (`gtk-smth/tests/list_moves.rs`): from a list row into a container hidden and shown in the same turn, then back into the list mid-flight. On the old code it fails at "no picture left in the list".

## Findings from the agent's phase 1: the read-only tree and settled (2026-12-17)

- **What was built.** The `introspect` feature in gtk-smth (`motions`, `is_idle`, `widget_facts`, the ticking drivers in `driver.rs`), the `gtk-smth-agent` crate (`start()`, the `GTK_SMTH_AGENT` switch, a Unix socket with JSON lines on the main loop, `hello`, `windows`, `tree`, `node`, `find`, `motion`, `wait`), every demo calling `start()`, the tests in `demos/tests/agent.rs` and `demos/scripts/check-agent-atspi.py`. The design is [docs/agent-design.md](docs/agent-design.md); its "What phase 1 changed" lists where the build went another way.
- **GTK's accessible attributes can be read in-process.** `GtkAccessible` has no getter for properties, states or relations, but the public test functions do it: `gtk_test_accessible_has_property` says whether one is set, and `gtk_test_accessible_check_property` returns the real value as text when it differs from the one given, so a value no label has (a string starting with U+0001; NaN for a number) always returns the real one. A state probed with 0 returns NULL when it is false. A reference list (labelled-by) comes back as `GtkLabel<0x…> …`, matched against the window's widgets by address. So the agent doesn't guess names from widget properties: a label an app set with `update_property` comes out as GTK says it.
- **GTK's naming table differs from what one would guess from ARIA.** `gtk_at_context_get_text_accumulate` takes labelled-by and the label property only for roles named by their author, and the content only for roles named from content (`button`, `checkbox`, `tab`, `label`, `row`, `widget`, …). `toggle-button`, `list-item` and `combo-box` are not named from content: a list row is unnamed unless the app labels it, and its labels are read as its children. Prohibited roles (`generic`, `none`, `presentation`, …) have no name at all. A text box's text or a range's value enters a name only as a child or a reference, and only for the `text-box` role (a `search-box` falls through to its children) and ARIA's range subclasses (meter, progress bar, scrollbar, slider, spin button; `value-text`, else `value-now` printed with `%g`). The tooltip comes last, for children too.
- **A menu button's inner toggle is named "Layout" without a label of its own.** AT-SPI read `button 'Layout'` with a child `toggle button 'Layout'`, while the inner toggle has no label, labelled-by or tooltip. `gtk_at_context_get_text` first swaps a nested button for its wrapper (`gtk_at_context_is_nested_button`: a toggle button in a `GtkDropDown` or `GtkMenuButton`, a button in a colour, font or scale button), up to two levels. The agent does the same and then prunes the inner toggle as a repeat of its parent.
- **The role nick is `checkbox`,** not `check-box` as the other compound roles might suggest (`toggle-button`, `combo-box`, `menu-item-checkbox`); the agent's list of interactive roles had it wrong, so an unnamed check box would not have been marked `unlabeled`.
- **The AT-SPI comparison.** Over the 15 demos at rest, 927 nodes were paired by role and size (±1 px), nearest place first: 926 names the same. The one left is `long-list`'s status label, whose fps numbers changed between the agent's read and AT-SPI's. No agent node is missing over AT-SPI. Four AT-SPI objects are left out on purpose: `panes`' three `grouping` objects named like the pane inside them (pruned as repeats) and a label of a `board` card that shows one pixel inside its column's scrolled view (outside the clip; AT-SPI reports `showing` without clipping). Before the naming steps followed GTK's table there were 4 different names (the menu buttons' inner toggles in the three tiles demos, and the live label) and a closed search bar of no size listed by the agent only, now pruned as `offscreen`.
- **AT-SPI's boxes leave out the parents' padding.** AT-SPI extents in window coordinates differ from `compute_bounds` by the CSS padding of the ancestors, summed: (7, 6) for the header bar's children, (6, 4) inside the tab strip, (12, 6) and (20, 18) deeper. The agent's boxes are self-consistent (a tab sits 4 px inside the strip at top and bottom, as drawn), so the comparison pairs by role and size and reports the offsets instead of pairing by place.
- **The headless a11y bus works.** `headless.sh` sessions have an AT-SPI bus that `Atspi` (through PyGObject) reads, so the comparison runs in the test session like the other scripts (with the `SMTH_TEST_SESSION` guard).
- **A tree walk is cheap.** `long-list` at rest (78 lines): 3.1 to 3.7 ms at scale 1, 10 to 11 ms for the first walk at scale 2; `tabs` 1.5 to 2.6 ms; `board` 2.0 ms. Boxes are the same at scale 1 and 2 (window logical pixels): the flight in `long-list`'s tour read `@15,193 62×39 → @24,70 91×87` at both.
- **A card's id changed when it moved to another column.** `move_child_to` wraps the moved widget in a new `AnimatedContainerItem`, so an id kept on the item changed (92 became a new number) at the move. The item and the widget it wraps are now one node with the widget's id (or the model item's), and the board test checks that id 92 goes from the column at 80 to the one at 131 and stays through the arrival.
- **No socket cleanup on SIGTERM.** glib 0.22 moved `unix_signal_add_local` to a separate crate, so the agent doesn't remove its socket when killed. A dead socket file in the default directory is removed by the next agent that starts there, and a path where an app still answers is refused; the tests give every launch a fresh path in a temporary directory they delete.
- **Release builds open nothing.** With `GTK_SMTH_AGENT` set to a path or `1`, `target/release/long-list` opens no socket and prints nothing; the release binaries don't contain the "listening on" text at all (`cfg(debug_assertions)`).
- **Tests.** `demos/tests/agent.rs` (`harness = false`, through `headless.sh`): `long_list_at_rest`, `long_list_rows_moving`, `board_card_moves`, `long_list_flight_and_settled`, `tabs_at_rest`, `switch_off_and_default_path`, and in a `-s 2560x1600` session `long_list_at_rest (scale 2)` and `long_list_flight_and_settled (scale 2)`; `cargo test -p gtk-smth-agent` has the switch parser and the query parser.

## Findings from the agent's phase 2: the picture (2026-12-17)

- **What was built.** The `picture` command in `gtk-smth-agent` (`src/picture.rs`): the window drawn by its own renderer (`GtkWidgetPaintable` snapshotted, `gsk_renderer_render_texture()` with the window's renderer, no portal), popovers and other popups drawn where they are, numbered marks with the tree's ids, a crop to a node (`clip`), `scale` (a number or `"device"`, default 1), `max_side`, `marks`, `ids`, `tree` and `path`; the PNG comes back as base64 or is written to `path`. The tests are in `demos/tests/agent/picture.rs`, run from `demos/tests/agent.rs`. "What phase 2 changed" in [docs/agent-design.md](docs/agent-design.md) lists where the build went another way than the design.
- **At rest the picture is the screen, byte for byte.** One frame of the headless shell's monitor, taken through `org.gnome.Mutter.ScreenCast` and PipeWire, against the picture at the screen's scale, both renderers: `long-list` 1092×820 (in the 2560×1600 session; 1280×768 in the default one) and 2560×1536 at scale 2, `tabs` 1000×480 and 2000×960. 0 of the opaque pixels differ in each, with GskVulkanRenderer and GskCairoRenderer. Two things are left out of the comparison. Pixels that aren't opaque: the window's rounded corners, blended with the desktop on the screen. And `long-list`'s status label: it counts the app's own frames and repaints every 250 ms, so it is masked (1069×18 pixels at scale 1). The screen frame is taken between two pictures that agree, so the window didn't change in between.
- **`org.gnome.Shell.Screenshot` refuses the tests.** The shell's screenshot call returns AccessDenied to any program that isn't on its allow-list, in the headless shell too. The screen cast (CreateSession, RecordMonitor with the cursor left out, Start, the `PipeWireStreamAdded` node read with `gst-launch-1.0 pipewiresrc num-buffers=1`) works and needs nothing from the desktop.
- **A popover is the screen within 1 or 2 of 255.** The popover of `long-list`'s "Store order" drop-down, opened with a real click (Mutter's remote desktop), differs from the screen in 526 of the 33124 pixels of its box at scale 1, by 1 at most, and in 1774 of 132496 at scale 2, by 2 at most; 0 pixels differ around it or anywhere else. The popover's shadow and translucent edge are blended onto the window: once by the shell from two 8-bit surfaces, once in the picture's single offscreen render. The test allows 2 inside the popover's box and 0 outside it.
- **`gtk_widget_compute_bounds()` misses a popover's surface transform.** Against the window it put the popover 6 px too high (the popover's surface transform: its shadow's margin). The first popover picture was drawn there, and phase 1's tree boxes inside popovers were off by the same 6 px. Phase 1's AT-SPI comparison paired nodes by size, which this doesn't change. A popup is now placed by its surface's position (`gdk_popup_get_position_x/y`, through the parent popups) plus its surface transform, less the window's. Its picture and its tree boxes are where the screen has them.
- **Marks don't change the window.** An unmarked picture before a marked one and after it are byte-equal, and the marked one differs from them. The marks are drawn into the picture's own snapshot, never the window's.
- **Marks land on the tree's boxes.** At scale 1 and 2, every mark's box is its node's box from `tree`. At least 3 of the 4 midpoints of each box's edges are in the mark colour (#d9008c with a white halo; it stands out on light and dark). Every button, toggle, combo box, search box and list item is marked, and labels are not.
- **The first render is slow.** A renderer's first `render_texture()` took 32 to 48 ms on the main loop (Vulkan: shaders and the offscreen path). In a flight that dropped a frame or two: `long-list`'s tour failed "it opened from its row, in every frame" in 2 of 3 runs. The agent now makes a 16 px picture, and lays out the digits the tags use, at each window's first settled moment after a client connects. With that, the tour passed 6 of 6 runs.
- **Cost at rest (medians of 5 marked pictures at the screen's scale; render on the main loop / the whole turn of the main loop with the tree walk / until the PNG is made):**

  | Window | Renderer | Render | Main loop | With the PNG |
  |---|---|---|---|---|
  | `long-list` 1092×820 to 1280×768, scale 1 | Vulkan | 4.6 to 7.7 ms | 10 to 23 ms | 75 to 136 ms |
  | | Cairo | 3.2 to 13 ms | 8 to 35 ms | 72 to 144 ms |
  | `tabs` 1000×480, scale 1 | Vulkan | 2.5 to 3.1 ms | 3.9 to 5.5 ms | 36 to 47 ms |
  | | Cairo | 1.9 to 3.3 ms | 3.2 to 5.7 ms | 33 to 54 ms |
  | `long-list` 2560×1536, scale 2 | Vulkan | 11 to 14 ms | 17 to 23 ms | 350 to 420 ms |
  | | Cairo | 9.7 to 22 ms | 15 to 35 ms | 270 to 380 ms |
  | `tabs` 2000×960, scale 2 | Vulkan | 5.3 to 7.2 ms | 6.7 to 10 ms | 139 to 192 ms |
  | | Cairo | 4.7 to 5.1 ms | 6 to 6.5 ms | 123 to 142 ms |

  The ranges are over runs on different days and session sizes. The PNG (`gdk_texture_save_to_png_bytes`) is most of the time and runs on a worker thread. A picture without marks or a crop skips the tree walk (2 to 11 ms of the main-loop time above).
- **It blocks the main loop, but only in short turns.** The renderer isn't thread-safe, so the render runs on the main loop. In one idle callback right after a frame, the first version took 25 to 55 ms during a flight: the walk, the snapshot, the render and the Vulkan renderer's dmabuf read-back. The app's next frame came that much later. Now it is split in three:
  1. While the window paints (it painted less than 50 ms ago), the walk and the snapshot run in an idle callback at default priority, right after the frame clock's `after-paint`. That is the frame clock's quiet moment: nothing else runs until the next frame's layout.
  2. The render runs at the same point after the next frame, from the same node, so the marks and the pixels are of one frame.
  3. The read-back and the PNG run on a worker thread (textures are thread-safe).

  At rest everything runs in one go. During `long-list`'s tour at scale 1, a turn takes 2 to 12 ms for the walk and the snapshot and 3 to 9 ms for the render. The frame after a turn came 16.3 to 22.7 ms after the one before (median over a run) against 16.7 to 16.9 usually. The tour's 43 checks pass with a picture every 100 ms, and `wait` settles after it. A picture reports what it cost: `walk_ms`, `snapshot_ms`, `render_ms`, `main_ms`, `encode_ms`. During motion it also reports `frame_gaps_ms` (the frames after its turns) and `typical_gap_ms`.
- **Requests held back the app's frames.** The agent read and ran its requests at GLib's default priority, above GTK's layout and redraw (`GDK_PRIORITY_REDRAW`, 120). GLib runs only the highest priority that is ready, so while a client sent request after request (the flight test polls `motion` with no pause until a flight starts) the next request was always ready before the frame's paint. The page's first frames came hundreds of milliseconds late, and the tour's first open failed "it opened from its row, in every frame" (2 frames of flight, or none). It failed in 3 of 9 runs with pictures, also with 16 px pictures, and in 0 of 10 runs of the tour without the agent. Requests are now read, run and answered at `G_PRIORITY_DEFAULT_IDLE` (200), below layout and redraw: 0 failures in 11 runs since. The picture's own steps still run in an idle at the default priority right after a frame, where they delay no paint.
- **The frame pacing.** The method: `long-list`'s open bench (`SMTH_OPEN_BENCH=6`, a row opened and closed every 700 ms for 6 s), run without pictures and with a marked picture every 100 ms.
  - At scale 1 with the default picture: 0 to 3 frames dropped without pictures and 0 to 4 with them, 0 refreshes missed, 59.1 to 60 fps on the screen, with both renderers. On a busy machine (another program's emulator running), Cairo once dropped 9 against 4.
  - On a scale 2 screen with the default picture (1280×768): 2 to 5 dropped against 0, 0 or 1 refreshes missed, 58.7 to 59.6 fps.
  - The main-loop turns don't explain these drops. A picture without marks has turns of 5 to 6 ms and still dropped 3. A 16 px picture (`max_side: 16`) with the same walk (turns of 9 to 11 ms) dropped none in four runs. Writing the PNG to a file instead of returning it dropped 0 and 4.
  - So the full-size work off the main loop disturbs the frames: most likely the read-back and the PNG on a worker thread competing with the app's frames and the compositor. This is not found yet.
  - At the screen's scale on a scale 2 screen (2560×1536), the render alone is 11 to 18 ms, and 13 to 15 pictures dropped 3 to 8 frames and missed 3 to 6 refreshes (55 to 58 fps): one late frame at most for each picture, its own render time.
  - The test allows one frame for every four pictures with the default picture (it takes 20 or more) and one for each at the screen's scale. Agents use the default scale. The device scale is for a close look, not for every step.
- **Release builds have none of it.** `mod picture` is `cfg(debug_assertions)` like the rest of the agent. With `GTK_SMTH_AGENT` set, `target/release/long-list` opens no socket, and the release binaries don't contain the picture's strings.
- **Tests.** `demos/tests/agent.rs` (through `headless.sh`; at scale 2 too in a `-s 2560x1600` session) runs the picture tests for each renderer and scale:
  - `picture_matches_screen` (`long-list` and `tabs`, GPU and Cairo)
  - `picture_marks_on_boxes`
  - `picture_node_crop`: a node's crop is the full picture's pixels in its box
  - `picture_popover`
  - `picture_during_flight` (GPU and Cairo): no picture of an earlier frame than the one before, most differing from the one before (the frame on screen, not an old one), the tour's checks, `wait` settling after
  - `picture_frame_pacing` (GPU and Cairo)
  - `picture_size_caps`: `max_side`, `scale`, `"device"`, a crop with a cap, and the bad arguments refused

  `SMTH_AGENT_PICTURE_TO=<dir>` saves a marked picture of `long-list` there.

## Findings from the agent's phase 3: actions by id (2026-12-17)

- **What was built.** The `act` command in `gtk-smth-agent` (`src/act.rs`, keys in `src/keys.rs`): `click`, `activate`, `focus`, `type`, `key`, `toggle`, `check`, `uncheck`, `expand`, `collapse`, `select`, `unselect`, `set_value`, `scroll_to`, `scroll`, `drag` and `action`, each followed by a wait until settled and a diff of the tree; `node`'s `actions`, `widget_actions` and `shortcuts`; `[id]` as a query part; the Python client `demos/scripts/smth_agent.py` with `agent-long-list.py` and `agent-dialog.py`; the `controls` demo. "What phase 3 changed" in [docs/agent-design.md](docs/agent-design.md) lists where the build went another way than the design.
- **GTK 4 has no event injection, but every action has an entry point a user's input reaches too.** Buttons, check and toggle buttons, switches, expanders, entries and list rows have an activate signal (`gtk_widget_class_get_activate_signal`), which is what Enter and AT-SPI's click run. List and tree rows answer to the class actions `listitem.select`, `listitem.scroll-to`, `listitem.expand` and `listitem.collapse` (found with `gtk_widget_class_query_action`); a list view to `list.activate-item`. Keys go through the `GtkShortcutController`s of the focus chain, which hold the classes' key bindings too (Tab, the arrows, Return, a navigation view's Escape), and the window's global ones (an application's accelerators). Only a widget's own `GtkEventControllerKey` or gesture can't be reached: those are `needs-real-input`.
- **A button's `clicked` comes 250 ms after its activation.** `gtk_real_button_activate` shows the button pressed and emits `clicked` from a timeout, as for Enter on a focused button. The action waits for the pressed state to clear before it settles, so a `click` on a button takes about 530 ms (250 ms, then the quiet time).
- **`grab_focus()` on an entry selects all its text** (`gtk-entry-select-on-focus`): a `type` after focusing replaced the text instead of adding to it. A click into an entry doesn't select; `type` now moves the focus with `gtk_text_grab_focus_without_selecting`, as a click does.
- **An entry's focus is its inner `GtkText`,** which the tree leaves out, so the entry never showed `focused`. GTK tells AT-SPI the entry is focused through `gtk_editable_delegate_get_accessible_platform_state`; the tree does the same.
- **A drop-down's popup row runs on the popup's selection.** `list.activate-item` on the popup's list view alone left the drop-down's `selected` where it was: the row's activation reads the popup list's own selection. Selecting the row first and then activating it does what a click on it does.
- **A disabled action's button is refused with its action named:** a `GtkButton` bound to a disabled `win.never` is insensitive, and `act` answers `disabled` with the hint "its action `win.never` is disabled".
- **Menu items have no names.** The items of a `GtkPopoverMenu` (`GtkModelButton`) have no accessible name: AT-SPI reads `''` for them too (checked with an Atspi script), so the agent agrees with GTK. An agent clicks them by id, after reading the menu's tree, where their labels are child labels.
- **The headless shell's window is not active until a real click.** A window there has no keyboard focus until the pointer clicks it, and GTK's `is-active` stays false even after the click, while real keys do arrive (the first key the remote desktop sends after a click can be lost). The tree's `focused` is therefore the window's focus widget, not GTK's `has-focus`.
- **Right to left, Shift+Tab from the toggle button goes to the check button on its left,** not back to the first button. A real Shift+Tab through the shell does the same, so it is GTK's own focus order; the test expects it.
- **The real-input comparison.** The same steps on `long-list` done twice in the headless shell: once with real keys through `org.gnome.Mutter.RemoteDesktop` (Escape on an open row's page, then "garden" typed into the focused search box), once with the agent's `key` and `type`. The trees after each step, without ids and the live status line, are the same line for line, the focus included: 73 of 73 lines after Escape (the focus back on the row's Open button) and 73 of 73 after typing, at scale 1 and 2.
- **`long-list` sorted by "Number ↓" shows a blank list until it is scrolled.** It happens through the drop-down's popup too, and with `SMTH_ANIMATE=0` (a stock list view without the animator), so it isn't the agent's doing. Kept in TODO.md.
- **Release builds have none of it.** `mod act` and `mod keys` are `cfg(debug_assertions)` like the rest of the agent, reached only from the server `start()` starts with the switch set. With `GTK_SMTH_AGENT` set, `target/release/controls` and `target/release/long-list` open no socket, and the release binaries contain none of the actions' strings.
- **Tests.** `demos/tests/agent/act.rs`, run from `demos/tests/agent.rs` through `headless.sh`:
  - `act_controls` and `act_controls_rtl`: every action on the `controls` demo, its diff, `node`'s actions, the refusals (`disabled` with the action named, `needs-real-input` for the canvas's gesture and keys, `not-actionable`), Tab and the arrows in both directions
  - `act_tabs` and `act_tabs_rtl`: a tab selected and clicked, dragged to the end of the strip, a drag cancelled (`drop: false`), Ctrl+Page Down, a drag off the strip `needs-real-input`
  - `act_board`: a card reordered in its column; a drag to another column is `needs-real-input`
  - `act_long_list_end_to_end`: filter, open a row, Escape back (the focus back on its Open button), select, extend, unselect, clear the filter, a disabled drop-down refused
  - `act_mid_animation`: a gliding row's Open clicked, a row selected while the page flies back, a tab dragged while the strip moves
  - `act_python_client`: `agent-long-list.py` (6 checks) and `agent-dialog.py` (5 checks, with the demo's 15 frame checks)
  - `act_real_input_compare`: above
  
  `act_controls`, `act_tabs` and `act_real_input_compare` run again at scale 2 in a `-s 2560x1600` session. `cargo test -p gtk-smth-agent` has the key parser and the diff.

## Findings from the agent's phase 4: the MCP server (2026-12-17)

- **What was built.** `gtk-smth-mcp`, a binary of `gtk-smth-agent` (`src/bin/gtk-smth-mcp/`): an MCP server over stdio that passes tool calls on to an app's agent socket, with eight tools (`smth_apps`, `smth_launch`, `smth_tree`, `smth_find`, `smth_node`, `smth_wait`, `smth_picture`, `smth_act`). `serde_json` and std only: no async runtime, no MCP crate, no GTK in the binary. "What phase 4 changed" in [docs/agent-design.md](docs/agent-design.md) lists where the build went another way than the design.
- **The current MCP revision has no handshake.** Revision 2026-07-28 removed `initialize`, `notifications/initialized` and `ping`: every request carries its version and the client's capabilities in `_meta`, a server must answer `server/discover`, an unknown version is -32022 with the versions served, and results carry `resultType`. The revision lets a server serve both eras on one stdio connection (a request with `_meta` statelessly, `initialize` choosing the older one), which this server does, since clients still send `initialize`: 2025-11-25, 2025-06-18 and 2025-03-26 after it (batches only for 2025-03-26, which is the only one that has them).
- **`PR_SET_PDEATHSIG` follows the thread, not the process.** Launched apps should end with the server even when it is killed (a client that stops it with a signal never closes its standard input). The parent-death signal is sent when the thread that forked ends, and tool calls run on threads that end with the call, so a launched app would have been killed right after `smth_launch` answered. Apps are started from one thread that lives as long as the server.
- **A launched app's standard output would break the protocol.** It inherits the server's standard output, which is the protocol's; a demo that prints a line would hand the client a line that isn't JSON-RPC. The server passes the app its standard error for both (`echo noise` launched as a check: the next answer is still the first line).
- **Answers after standard input closes.** A client that writes its last requests and closes its end (a script, `printf … | gtk-smth-mcp`) lost the answers of calls still running when the server exited at once. It now waits for them, 10 s at most, then stops the apps it launched and exits.
- **A cancellation must not outlive its call.** Ids of cancelled calls were kept until the call answered; one cancelled after its answer stayed, and dropped the answer of a later request that used the id again. Only calls still running are marked now (tested).
- **An app that dies mid-call.** A reader thread per connection hands each reply to the call waiting for its id; when the app's socket closes, every waiting call learns it at once: a `smth_wait` with 20 s to go ends within a moment of the app being killed, with `app-gone: … ended by signal 9` for an app the server launched. The next call says the app is gone; one started again on the same socket, or under the same app id with a new pid, is reconnected to.
- **The sizes an agent pays.** On `controls` (560 × 720 at scale 1): an action's answer is 210 to 300 characters (`click`, `type`, `set_value`: the target's line and a one- or two-line diff), the compact tree 1659 characters in 36 lines (the JSON form with `all`, 9049), a picture 47.7 KB of base64 at its size, 44.4 KB at `max_side` 600, and 114.8 KB at scale 2 (1120 × 1440), each on one line without trouble.
- **The MCP inspector wasn't tried:** it needs Node, which isn't on this machine, and nothing was to be installed for it. The tests check every answer against the spec's shapes instead.
- **Tests.** `gtk-smth-agent/tests/mcp_protocol.rs` (7 tests, any machine, a runtime directory of its own): `legacy_handshake_and_version_negotiation`, `stateless_requests`, `json_rpc_errors`, `batches_in_2025_03_26`, `launching_something_that_never_listens`, `answers_still_come_after_standard_input_closes`, `a_cancelled_call_is_not_answered`; the binary's own unit tests (3: tool names and schemas, an action's text, an error's text). `demos/tests/agent_mcp.rs` (`harness = false`, through `headless.sh`): `one_app_by_socket` (initialize, `tools/list`, tree, find, node, type, click, a refusal, waits, pictures decoded by GDK, an action answered with a picture, large replies, calls under way at once, the app killed mid-call and between calls, started again and reconnected) and `launch_and_several_apps` (2026-07-28 requests: two apps launched, a third started with `GTK_SMTH_AGENT=1`, picked by `app` and `attach`, a launched app killed, `stop`, the launched apps stopped when standard input closes, the outside one left running).

## Findings from a dialog flight on a curve of its own (2026-12-17)

- **The case.** A container transform from a ~100 px block on a canvas (`register_bounds`) into an `AdwDialog` whose child is a `SharedElement` in `Bounds` mode (`FadeMode::Through`, no scrim) jumped: the box reached about 60 % of the dialog within ~40 ms and landed in the next frame. Closing faded at nearly full size over about three frames and never visibly shrank into the block. With the window hook and full motion, a dialog flight always followed the sheet's openness, so neither `SharedTransition::set_curve` nor anything else changed it.
- **libadwaita's springs (1.9.1).** The floating sheet opens and closes on a spring with damping 0.62, mass 1, stiffness 500 and epsilon 0.01, and scales the sheet from 0.8 about its center. In every tick, `open_animation_cb` sets the dimming's and the sheet bin's opacity to the clamped value. The bottom sheet's spring has damping 0.8, stiffness 400 and epsilon 0.0001; it slides the sheet up (`sheet_y = H - round(height * p)`), stretches it taller where the spring overshoots 1, and sets the bin's opacity only with reduced motion (`use_fade`).
- **Why it jumped.** libadwaita's animations run on the frame clock's wall time. The dialog's first frame draws everything in it for the first time and is slow, so the spring's next value is far along: a sheet spring that is meant to grow in place covers most of a long way in one frame. gtk-smth's own `AnimationClock` paces the first two intervals after `started()`, so a curve of the app's own doesn't jump there.
- **How closing ends.** The `closed` signal comes at the start of closing. When the spring is done (progress under 0.5 from then on), the sheet hides its child, calls back, `AdwDialog` removes itself, and the dialog host unparents it, about 130 ms after `close()` on the floating sheet. The bottom sheet's spring settles later (its epsilon is 0.0001), so its dialog is removed later. `present()` on a dialog that closes, or that is gone, opens it again at once.
- **Hiding the sheet.** CSS opacity is multiplied with the widget's opacity, but a CSS class change only applies in the next frame's style pass, so it would show the sheet for a frame. The layer sets the sheet bin's own opacity instead, in its snapshot: the layer is drawn before the dialog host in the same frame, so the sheet is hidden in the frame the box starts. The floating sheet sets that opacity again in every tick, so the layer sets it again in each of its frames. The opacity before is kept on the sheet (qdata), and it is put back when the box lands, when the layer stops, and when the run is dropped.
- **The design.** `TransitionLayer::set_dialog_curve` makes a dialog's opening or closing start a run of its own: a `SharedTransition` driven by a channel on that curve from the frame the sheet starts to move. When the dialog's element covers the whole sheet bin (within 0.5 px), the sheet is hidden while the box flies, and the dialog's end is measured where the sheet rests: the floating sheet's scale (its drawn width over the bin's) about its center, or the bottom sheet's slide, taken out. The box lands and the transition ends only when the sheet draws the dialog at rest within half a device pixel, so the dialog shows exactly where the box lands; then the sheet is shown again. Otherwise the sheet is not hidden, and the element flies to where the sheet draws its place. A close while opening, or `present()` while closing, starts a new run that takes over the flights from where they are drawn, with their speed. A swipe down on a bottom sheet still follows the sheet, and reduced motion and off fly nothing.
- **The card.** The sheet draws the dialog's background, corners, outline and shadow. With the sheet hidden, a box whose content has no background lands as floating text and pictures, and the card appears under it in the landing frame. The app gives the flown content a background and the sheet's radius (15 px: libadwaita's `$dialog_radius`, `$button_radius` 9 + 6), as the gallery does with `SMTH_DIALOG_CONTAINER=1`. The sheet's outline and thin shadow, and on a bottom sheet the square lower corners, still show in the landing frame (see the guide's known limits).
- **Tests.** `demos/tests/shared_dialog_curve.rs` (`harness = false`, 9 tests, through `headless.sh`): a floating dialog and a bottom sheet (per frame on the curve to 1e-9, at least three frames in the middle, no step over 0.3, the sheet hidden and the content not drawn in place while flying, the dialog or the block drawn in every other frame, the box shrinking back into the block on closing), a photo among other content (the sheet shown), closed while opening for both kinds and presented while closing and after the dialog was gone (turns with no jump in speed), right to left, without the curve (the old behavior: a step over 0.4 and the sheet shown) and reduced motion and off. The dialog's content takes 0.1 s to draw the first time, as in the reported case. With `set_dialog_curve` made a no-op, the floating test fails "on the curve at 0.0167 s: 0.948 vs 0.044", the bottom sheet "0.772 vs 0.044", and the turn tests at the turn. The gallery's dialog tour (`SMTH_GALLERY_DIALOG`) judges its frames against the curve with `SMTH_DIALOG_CURVE` and passes 25 of 25 checks without a curve, with `expressive`, with the container in a floating dialog and in a bottom sheet with `material`, right to left, and as an alert with `expressive-slow`; with reduced motion 18 of 18.
- **A list row's margin.** The full suite failed in `gtk-smth/tests/shared_moving.rs` ("closing a gap, grid false, timed true": the flight's first step 2 px to the side, against a tolerance that came to 1.999 px), on this work and on the v0.5.10 code alike. GTK puts a row's origin, its content box, its CSS margin, border and padding away from the transform `ListAnimator` allocates it with: 2 px right and down in the tests' theme. `ListAnimator::motion_of` placed a gliding row at its base plus its offset, without that offset, so a shared element leaving a gliding row was measured 2 px up and left of where it was drawn, and its flight's first frame jumped there. The animator notes the offset each time it places a gliding row (`Bound::inset`), and `motion_of` adds it. The test now also requires a side that stood still before the flight to stay put in its first frame (within 0.5 px); without the fix it fails on the first case ("rows gliding apart, grid false, timed false ... side 0: -2.0").
- **The GPU renderer draws one frame two ways (open).** `demos/tests/shared_nav_occlusion.rs` failed in its scale-2 run with the GPU renderer, in 4 of 5 runs on this work and 4 of 4 on the v0.5.10 code: 32 bytes (8 pixels) differ, worst 170-173, with what the box covers left out. Rendering the same frame twice with nothing left out, one right after the other, differs by the same 32 bytes, so it is the renderer in that session, not leaving out. Kept in TODO.md.

## Findings from a real-app test of the agent (2026-12-18)

Driving a real app built on gtk-smth through `gtk-smth-mcp` found eleven problems; the
design doc's "Findings from a real-app test" says what changed for each. What was found
on the way (GTK 4.22.4, libadwaita 1.9.1, read in their sources):

- **How the caret blinks.** `GtkText` and `GtkTextView` blink from a tick callback (`blink_cb`), not a timeout: a cycle of `gtk-cursor-blink-time` (1200 ms) split into on, fading out, off and fading in, for `gtk-cursor-blink-timeout` (10 s) after the last key. They queue a draw only when the alpha changes, and draw the caret under `gtk_snapshot_push_opacity (cursor_alpha)`. It blinks only while the widget is mapped, focused, editable, without a selection (`GtkText`), in the active window (`gtk_window_is_active` of its root) and with `gtk-cursor-blink` on. A tick callback keeps the frame clock running, and `GdkFrameClockIdle` emits `after-paint` on every frame while any phase is asked for, so every one of those frames looked like the window changing.
- **Telling a caret frame apart.** `GtkWidgetPaintable` hands out the widget's last render node without drawing again, and GTK reuses the render nodes of widgets that didn't redraw, so two frames' nodes share every unchanged subtree by pointer. The diff stops at shared pointers; containers pair their children (aligned greedily when the counts differ); transform, opacity, clip, rounded-clip and debug nodes compare their own parameters, then their child; a texture node its texture and bounds; anything else its bounds and `gsk_render_node_serialize`. With a caret blinking in the `agent-cases` demo the changed boxes are the caret's opacity node and nothing else, and a frame counts as a caret frame if every changed box is inside a blinking caret's box (from `compute_cursor_extents` or `cursor_locations`, widened by 3 px + 8 % of the line height on each side, 2 px above and below). A walk is capped at 20 000 nodes; past that the frame counts. Before: an act on the focused entry waited out its timeout (3028 ms of 3000, "the last frame 13 ms ago"); after: settled in well under the 1.5 s the test allows, `motion` saying `"blinking":[30],"caret_frame_ms":17`.
- **What blocks input under a dialog.** `AdwDialogHost` sets `can-target` and `can-focus` false on its content bin while a dialog is open, and an `AdwDialog` under another does the same to itself; a modal `GtkWindow` takes its transient parent's input; an autohide `GtkPopover` grabs the clicks outside it. The agent marks a node inert on the first two at or above it within its native, when a modal window is transient for its window, or when an autohide popover is open and the node is neither in it nor its ancestor. AT-SPI marks none of these: with the dialog open, the main window's buttons stay `showing`, `sensitive` and `focusable` over AT-SPI (checked with an Atspi script while `agent-cases`' dialog was open).
- **GTK names a menu button after its open popover.** Step 2F of `gtk_at_context_get_text_accumulate` walks every child of the widget and skips only those with the hidden state, which GTK sets on unmap and clears on map; a `GtkPopover` is a child of its menu button. Over AT-SPI, with the popover open, `agent-cases`' menu button and its inner toggle are both `Options Pick one Inside`, and a button whose second label is at opacity 0 is `Send (failed)`. The agent stops at natives and skips what isn't drawn (unmapped, opacity 0, no size), so it says `Options` and `Send`, as they look. A deliberate difference.
- **A bare `GtkText` isn't in AT-SPI.** `GtkText` has the role `none`, and `gtk_accessible_should_present` is false for `none` and `presentation`, so a custom field made of a box and a `GtkText` (no `GtkEntry`) shows over AT-SPI only as its placeholder's label. The agent shows it as a `text-box` with the state `role-none` (one that isn't an editable's delegate: an entry's inner text stays hidden as before), so it can be found and typed into.
- **Keys can't reach key controllers.** `gdk_event_key_new` and `gtk_event_controller_handle_event` are private, and `gtk_event_controller_key_forward` needs an event in flight, so no public way makes a key event in-process. An app's own `GtkEventControllerKey` on the way (an entry that sends on Enter in the capture phase) is now named in a `warning`. GTK's and libadwaita's own controllers are left out by name (`gtk-…`, `adw-…`, as `gtk-text-key-controller`, `gtk-window-toplevel-focus`) or by count: `gtk_widget_init` adds the class's shortcut controller before a subclass's init runs, so a widget's first controllers are those a stock instance of its nearest GTK or libadwaita type has (made once per type and counted).
- **The tags at `max_side` 800.** At scale 0.625 the tags were clamped to 10 px and put just above the top left corner or inside it; on a boxed list's rows the inside corner is the title's place, and the numbers covered the rows' titles. They now shrink to 8 px, try above, left, right and below first, and pay 40 per pixel of drawn text they cover (labels' ink boxes, text boxes). A test checks that no button or row tag covers text at `max_side` 800; the old placement fails it on the boxed list.
- **The AT-SPI comparison.** Over the 16 demos at rest (`agent-cases` added), 1050 nodes were paired: 1048 names the same. The two left are `long-list`'s live fps label and `agent-cases`' `Send (failed)` (above). The one agent node AT-SPI doesn't have is `agent-cases`' bare `GtkText`; the four AT-SPI objects the agent leaves out are the same as in phase 1.
- **A killed app's socket closes before it can be waited for.** The full suite failed once in `agent_mcp.rs`'s `launch_and_several_apps`: the launched `controls` app, killed with SIGKILL, was said to be gone instead of `ended by signal 9`. The test waits until `/proc/<pid>/stat` shows the app as a zombie, but that is the main thread's state: the other threads of a GTK app are still ending, and `waitpid` can't reap the process until they have. So the server's `try_wait` found nothing yet. When a launched app's socket won't open, the server now tries to reap it for up to a second before it answers.
- **Tests.** `demos/tests/agent/cases.rs`, nine tests on the `agent-cases` demo, each run alone failing before its change: `cases_caret_blink`, `cases_modal`, `cases_popover_name`, `cases_key_controller`, `cases_wait_gone`, `cases_node_pruned`, `cases_custom_entry`, `cases_tags`, `cases_act_until`. `agent_mcp.rs` checks `smth_act`'s `until` and `smth_tree`'s `inert` through the MCP server.

## Findings from the agent's phase 5: real input (2026-12-18)

GNOME Shell 50.1, Mutter 50.1, xdg-desktop-portal 1.21.1, xdg-desktop-portal-gnome 50.0,
GTK 4.22, read in their sources where it says so.

- **What was built.** `real: true` on `act` (and `long_press`, `hover`, `tap`, `swipe`), run inside the app (`gtk-smth-agent/src/real/`, debug builds only): the remote desktop portal with a window source and a restore token, or in the test session Mutter's `RemoteDesktop` and `ScreenCast` on the app's own window streams. The design doc's "What phase 5 changed" says why it runs in the app and how it goes.
- **Mutter takes absolute motion on a window stream.** `handle_notify_pointer_motion_absolute` and the touch handlers (`src/backends/meta-remote-desktop-session.c`) map the point with the stream's `transform_position`; a window stream's (`meta_screen_cast_window_stream_transform_position`, `src/backends/meta-screen-cast-window-stream.c`) calls `meta_window_actor_transform_relative_position` (`src/compositor/meta-window-actor.c`), which clamps the point to the surface's buffer bounds and maps it through the surface actor. The point is the surface's logical pixels from its corner, the client-side shadow included: a node's box plus `gtk_native_get_surface_transform` (25, 25 for a libadwaita window's shadow here). Clicks landed on the node's centre at monitor scales 1, 1.25, 1.67 and 2 (`layout-mode` logical), wherever the window was; the window stream's EIS viewport says scale 1.0 for the same reason. A stream recorded after the session's `Start` takes input too.
- **Which window.** `RecordWindow` takes `window-id`, which only `org.gnome.Shell.Introspect.GetWindows` gives, and the shell answers that only for its own portals (`DBusSenderChecker`) unless it runs with `--unsafe-mode` (`global.context.unsafe_mode`): `headless.sh` starts the headless shell so. Its `wm-class` is the Wayland app id: the application's id for an application window, the program name for a plain `GtkWindow` (a modal window of `agent-cases` was `agent-cases`). Without an id, `RecordWindow` records the focused window.
- **The portal.** portal-gnome restores a window from its restore data by app id and title (`find_best_window_by_app_id_and_title`), and passes `NotifyPointerMotionAbsolute` with the stream's PipeWire node id on to the same Mutter stream path. Its `NotifyPointerAxis` has only a `finish` option: the source is taken to be a finger. In the test session the portal runs (D-Bus activation): its "Remote Desktop" dialog opens 0.3 s after `Start`, Escape cancels it, and `Start` answers 1 (cancelled).
- **Events that get lost.** The first motions of a session, its first touch and its first key can be lost; each is checked against the events the app gets and sent again. A first touch arrives only once GTK's seat has the touch capability: Mutter makes its virtual touchscreen with the first touch, and the seat learns of it a moment later (waiting for `GdkSeatCapabilities::TOUCH` fixed a touch swipe on `long-list` that failed four tries in a row).
- **Mutter ignores a press of a virtual button it thinks is held** ("Received multiple virtual … presses"): after a drag that failed with the button down, every later click did nothing. Every action now lets go of what it holds, a failed one too.
- **Separate clicks merge.** Two real clicks within `gtk-double-click-time` (400 ms) and a few pixels are a double click to GTK, so a test's third click on the pad read `×3`. A click waits until that time has passed since the last release; the presses of one double click are 60 ms apart.
- **Scrolling.** A `GtkScrolledWindow` moves 2.5 px per unit of a finger axis event, at scale 1 and 2 alike; lifting the fingers 200 ms after the last event leaves no kinetic scrolling. A wheel click moves `page^(2/3)` px (78 px for a 692 px page). 300 px of smooth scrolling moved `long-list` by 299 px, the in-app `scroll` by 300.
- **Typing by code goes through IBus,** which GNOME runs (the headless shell starts `ibus-daemon --panel disable` too) and which answers Ctrl+Shift+U input in its own time: keys sent quickly came out of order or were lost. Each character typed by its code is now waited for in the text before the next; characters the layout has are plain keys (Mutter picks the level). "Zoë Ünal €5 ✓" and "ä" after a newline come out the same as through the in-app `type`.
- **GTK's pick leaves out rounded corners:** a button's corner pixel picks its parent, so a click there is refused (`covered`), as a user's click there would miss the button.
- **A rubber band drawn with a mouse never selected** (`AnimatedContainer`). The drag gesture's end applied the band only when `current_sequence()` was `Some` and handled; a mouse's sequence is `None`, so the band was dropped when the button came up. The scripted band skips the gesture, so no test saw it. GtkFlowBox passes the sequence as it is to `gtk_gesture_handles_sequence`, which takes `NULL`; so does the container now.
- **A long press from a timeout.** `GtkGestureLongPress` emits `pressed` from a timeout; there the gesture's current event device was the pointer after an earlier mouse long press, so `agent-cases`' pad said "mouse" for a touch. The pad now notes the source at `begin`.
- **Drops on `board`.** A card dragged out of the side of the window and let go is put back where it was; dragged straight down past the window's bottom it stayed a drag within its column and was let go at the column's end.
- **Costs.** The first real action of an app starts the session and finds its window's stream: 2.3 s in the test session. A tap took 0.13 s, a rubber band 1.3 s, a touchpad swipe back 1.5 s, each with its settle.
- **Tests.** `demos/tests/agent/real.rs`, 12 tests at scale 1 and 4 again at scale 2 (`real_controls`, `real_pointer`, `real_scroll`, `real_swipe_back`), through `headless.sh`: `real_controls` (nine actions on `controls` done in the app and for real, the same tree after each, the focus aside; and right to left), `real_pointer` (the pad's clicks, double click, right and middle buttons, long presses with mouse and finger, tap, touch and mouse drags; Enter taken by `agent-cases`' key controller; a modal dialog), `real_scroll`, `real_swipe_back` (touch and touchpad, the same tree as Escape; and right to left), `real_board`, `real_rubberband`, `real_tabs` (and right to left), `real_status`, `real_portal_declined`. Three unit tests on the token's storage and the modes; `agent_mcp.rs` checks `smth_apps` `real` and a real click through the MCP server.

## Findings from hidden sessions (2026-12-18)

GNOME Shell 50.1, Mutter 50.1, xdg-desktop-portal 1.21.1, GLib 2.86, dash as `sh`.

- **What was built.** `smth_launch` `session: "hidden"` (and `gtk-smth-mcp --hidden`, `--run-hidden`, the Python client's `launch(…, session='hidden')`): the app in a private, invisible GNOME session of its own, with real input through Mutter and no dialog. `headless.sh`'s session became a core (`gtk-smth-agent/src/bin/gtk-smth-mcp/session.sh`) both run. The design doc's "Hidden sessions" says how it goes.
- **The death signal can come more than once.** A child started with `PR_SET_PDEATHSIG` gets the signal when the thread that started it ends; when a process with many threads is killed, the child can be reparented thread by thread and get it several times. The second SIGTERM cut the core's EXIT trap short and left the shell and the session's directory behind (two of four kills). The core now ignores INT, TERM and HUP once it is ending; then four of four kills left nothing.
- **A command in the background ignores SIGINT** in a non-interactive `sh` (POSIX: an asynchronous list without job control gets SIGINT and SIGQUIT ignored). The hidden mode runs the program in the background so a signal to the core is handled at once, not after the program ends; `headless.sh` keeps it in the foreground so Ctrl+C still reaches a test run.
- **The virtual monitor.** `--virtual-monitor WxH` makes a monitor `Meta-0`/`MetaVendor`/`MetaVirtualMonitor`/`0x00` at scale 1, even at 2560×1600. Its scale comes from a `monitors.xml` in the session's configuration directory with that spec, `layoutmode` logical, and the physical size (`size` × `scale`).
- **The owner's look reaches the app only through every process.** GTK and libadwaita read the color scheme, accent color and fonts through the settings portal, which runs on the session's bus in a process of its own; `GSETTINGS_BACKEND=memory` (the tests') is per process, so the portal answered defaults. The `keyfile` backend in the session's own configuration directory, seeded from `dconf dump` (read only), gives every process the same values. With a dark color scheme and a text scale of 1.5 seeded, the app came up dark (brightness 0.19 against 0.96) and its status line 27 px high against 18.
- **What a GNOME session starts on the bus,** found in a hidden session that shared the owner's directories: Evolution's data server and gvfs's metadata daemon (on the owner's `~/.local/share`), the keyring, and the document portal, whose FUSE file system was mounted on the owner's `$XDG_RUNTIME_DIR/doc`. The shell also creates and removes `$XDG_RUNTIME_DIR/gnome-shell-disable-extensions` as its crash guard. Hidden sessions now have their own `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME` and `XDG_RUNTIME_DIR`, with the owner's fonts, icons and themes linked in and `GVFS_DISABLE_FUSE=1`; mounts inside the session's directory are unmounted (lazily) at the end. `headless.sh` sessions still use the owner's directories (TODO).
- **xdg-desktop-portal won't start without the document portal** ("No document portal"), so it can't be left out (an `Exec=/bin/false` override broke the settings portal); a private runtime directory moves its mount instead.
- **Screen casts need PipeWire,** which the session doesn't start: `PIPEWIRE_RUNTIME_DIR` points at the owner's runtime directory, where their PipeWire's socket is. Window streams go there; nothing appears on the owner's desktop.
- **The owner's document portal had no mount** at `$XDG_RUNTIME_DIR/doc` during this work, its process still running since an earlier day. `headless.sh` test sessions (before this work too) mount their own document portal there while they run; whether one of them took the owner's place is not known. Not touched (TODO, Needs the owner).
- **The viewer, `mutter-devkit`.** Mutter 50.1's `--devkit` starts `/usr/libexec/mutter-devkit`, from the package `mutter-dev-bin`, which isn't installed here. Run from the package's files (extracted, not installed), with the hidden session's bus and the outer session's Wayland display, it records a virtual monitor of its own (`RecordVirtual` with `is-platform`, the preferred scale its window's surface scale), shows it in a window and sends what is done in that window through EIS (`ConnectToEIS`). The session then starts without `--virtual-monitor`; the core waits until `GetCurrentState` lists a monitor. An app showed in the viewer, a real click inside worked, and the outer session's pointer stayed where it was. Closing the viewer leaves the session with no monitor.
- **Costs.** A hidden session starts in about 3 s; the first real action then 2.3 s as in the test session. The eight tests below took 2 min 5 s.
- **Tests.** `demos/tests/agent_hidden.rs`, through `headless.sh` (hidden sessions inside the test session): `hidden_real_input` and again at scale 2, right to left, right to left at scale 2 (a real click, a canvas click, typing "Zoë Ünal €5 ✓", a slider drag, a touch swipe, an in-app check, the picture's device scale; the pad's click, mouse drag and touch swipe in a second app at once), `hidden_ends` (the app killed, `stop`, a program that never listens, the server killed with two apps: no processes, directories or sockets left), `hidden_owner_look`, `hidden_viewer` (skipped without `mutter-devkit`; run with `GTK_SMTH_MDK` pointing at the extracted one), `hidden_python`. Three unit tests on sizes, the settings file and signals.

## Findings from a sweep for bugs and frame times (2026-12-18)

GTK 4.22.4, libadwaita 1.9.1, GNOME Shell 50.1, the system's Pango (not the fork). Release builds of `eb8650a`; the baseline is `v0.5.8`, built in a worktree of its own.

- **Method.** Every run went through `headless.sh` with a 120 Hz virtual monitor (`-s 1280x800@120` or `-s 2560x1600@120`; Mutter takes `WxH@R`, and the frame clock ran at 120 Hz). `-s 2560x1600` alone gives scale 1, so scale 2 came from DisplayConfig's `ApplyMonitorsConfig` inside the session before the app started (GDK then reported scale 2). Both renderers: GSK's default (Vulkan) and `GSK_RENDERER=cairo`. The demos' `FrameStats` was extended for the sweep only (reverted) to dump every frame's wall time (update start to paint end) and CPU time by phase, and was attached to `tabs`, `board`'s tour and `controls` (which had none). The budget is 8.33 ms; the counts below are frames over 8.33 and over 16.67 ms per run. The machine was not idle: an emulator, a build daemon and a virus scanner kept running (load average 1.5-7 on 16 threads), so the counts vary between runs and only the patterns are firm.
- **Frame times, scale 1, GPU** (wall p50 / p95 / max in ms; over 8.33 / over 16.67 per run):

  | Path | p50 | p95 | max | > 8.33 | > 16.67 | Where the misses are |
  |---|---|---|---|---|---|---|
  | `tiles` bench (shuffle, resize, layout) | 4.1 | 16.3 | 31 | 154-179 of ~530 | 2-59 | snapshot: Exact mode lays the labels out again at every size (Clip mode: 25 over); the frame after each change 7-14 ms in snapshot |
  | `tiles` drag | 1.0 | 1.7 | 3.8 | 0 | 0 | |
  | `tiles` rubber band (selection tour) | 2.2 | 4.5 | 32 | 17 | 5 | first frames |
  | `tiles` Scale mode | 3.0 | 24.8 | 55 | 136-143 | 56-60 | GSK's render while ~34 cards are drawn live under a changing scale (text drawn again at each scale: GTK's); one in-frame batch of 7 cache textures took 33.7 ms against the 4 ms budget (below) |
  | `long-list` bench | 2.1 | 6.3 | 113 | 18-27 | 15-22 | the stock list has the same spikes (`SMTH_ANIMATE=0`: 15-18 over, max 74): GTK's; `ListAnimator` adds ~0.7 ms at the median and its `to_texture` renders (below) |
  | `long-list` grid | 3.5 | 15.5 | 198 | 47-59 | 19-24 | the stock grid the same (44-52 over): GTK's |
  | `long-list` open (number, row, off) | 1.2-2.6 | 2.4-6.0 | 13.6 | 0-1 | 0 | |
  | `mail` push and pop | 1.8 | 6.5 | 21 | 6-9 | 1-4 | the first frame of each push and pop (11-21 ms); without shared elements the same (8-43 ms): libadwaita's and GTK's |
  | gallery | 2.4 | 6.4 | 58 | 6-10 | 1-2 | the first frame of each navigation (9-58 ms); plain navigation the same (52 ms) |
  | dialog, floating | 3.6 | 7.6 | 14 | 1-4 | 0 | |
  | dialog, sheet | 1.7 | 2.0 | 5.5 | 0 | 0 | |
  | dialog on its own curve | 1.2 | 2.3 | 3.1 | 0 | 0 | |
  | `springs` open (canvas box) | 4.8 | 13.1 | 20 | 6-45 | 0-6 | paint: the page with the Cairo canvas under the scrim (known) |
  | `springs` canvas | 6.9 | 11.7 | 17 | 30-263 | 0-2 | paint: the canvas `DrawingArea` drawn with Cairo and uploaded; very variable with the load |
  | `columns` | 1.6 | 3.4 | 11 | 3 | 0 | first frame |
  | `declarative` | 2.2 | 3.4 | 10 | 1 | 0 | |
  | `board` backlog | 1.4 | 3.1 | 6.5 | 0 | 0 | |
  | `board` tour | 1.9 | 5.6 | 27 | 55 | 4 | |
  | `tabs` tour | 1.8 | 4.0 | 14 | 6 | 0 | |
  | navigation swipe back | 0.9 | 5.7 | 35 | 26 | 12 | the first frames of each swipe, ~30 ms in update; the plain `AdwNavigationView` the same (25 over, 9 over 16.67): libadwaita's (known) |
  | `controls` (stock widgets toggling) | 1.0 | 2.1 | 69 | 1-2 | 1 | the window's first frame |

- **Scale 2, GPU.** Like scale 1 except: `tiles` p50 5.1, p95 13.8 (147-168 over); dialog floating p50 6.1, p95 13.4 (10-21 over); `springs` canvas p50 15.8, p95 27 (nearly every frame over); `springs` open p95 26 (30 over); swipe, `mail`, gallery, `tabs`, `board`, `controls` as at scale 1.
- **Cairo** misses nearly everywhere, at scale 1: `tiles` p50 11 / p95 31, `mail` 10.9 / 18.7, gallery 24 / 73, floating dialog 94-177 per frame, sheet 67 / 92, `declarative` 12 / 45, `springs` open 7.7 / 19, rubber band 3.6 / 22.6, `long-list` 6.7 / 15, `controls` 2.3 / 7.7 (5-22 over: the stock widgets miss too). Scale 2 is about twice as slow (`tiles` p50 26, `mail` 24, `tabs` p95 10.5, floating dialog up to 367 ms). Known items in TODO cover the dialog and the container transforms. The kept container-transform shadows hit their cache in 2-168 of ~250 frames from run to run on both versions, the biggest source of the Cairo spread.
- **The first frame of every window and tour is 30-110 ms** (creating the window); left out of the tours' numbers above.
- **`ListAnimator::to_texture`, timed** (temporary instrumentation, reverted), `long-list` bench, GPU: 138 renders, 200 ms in all, median 0.83 ms, max 27.8 ms. 18 of the 21 frames over 16.67 ms had renders in them: 197 of their 912 ms (the worst frame, 96 ms, had 14 renders taking 31 ms). Each removed or cross-faded row is one synchronous `render_texture` inside layout. Cairo: 34 ms in all.
- **No regressions against v0.5.8.** The first round (both versions, every path, four configurations) showed candidates: `springs` open, `mail` and `board` backlog with Cairo, `long-list` open number and `springs` canvas with the GPU, and the Cairo tail of the rubber band. None held up when repeated with the two versions run alternately: at a higher load v0.5.8 was the worse one on `board` backlog (94 and 86 frames over against 14 and 41). The `board` "regression" was whole flights at about 8.5 ms a frame, which is what contention looks like. None of the commits since v0.5.8 adds work to every frame (the rubber band's gesture end, the list's inset, the source picture, the equivalent range; introspection costs about 0.1-0.2 µs a transition), so there was nothing to bisect.
- **Bugs confirmed.** Each has a test in `gtk-smth/tests/sweep_bugs.rs` that failed on that day's code (some by aborting the binary). All were fixed on 2026-12-19 and their tests run with the suite; the agent's have tests of their own (`gtk-smth-agent`'s unit tests and `tests/mcp_protocol.rs`):
  - **A narrow `PaneLayout` container is never freed.** `SnapState.held` (`animated_container.rs:930`, set at 4459) keeps a strong reference to the ancestor `GtkScrolledWindow` and its controller, which own the container: a cycle. Closing the window leaks the whole subtree; a wide layout is freed. (`snapping_panes_are_freed_with_their_window`) **Fixed** (`478c039`): the scrolled window is held weakly.
  - **A container unmapped mid-animation ticks for ever.** In a `GtkStack` page that is switched away (unmapped, still realized), `on_tick` (4649) keeps running because nothing settles in `unmap` (1844) and `moving` never clears. (`container_unmapped_in_a_stack_stops_ticking`) **Fixed** (`6844935`): unmapped, every motion ends where it is going and the tick stops, as a `GtkRevealer`'s does.
  - **A child's allocation can't ask its index.** `layout_and_place` holds `slots.borrow_mut()` (3868-4214) while it allocates the children; `item.index()` from a `DrawingArea`'s `resize` panics "already mutably borrowed" (4974) and aborts. (`child_allocation_may_ask_its_index`) **Fixed** (`e16335b`): while the slots are busy, the order is read from the children (kept in the slots' order).
  - **A covered tab taken out and put back stays untargetable.** `remove_index` drops a covered slot without giving back `can_target`, and putting the item back in the same turn reuses it (`update_covered` 3699-3723, put back at 5563). (`covered_tab_put_back_can_be_targeted_again`) **Fixed** (`a753468`).
  - **`SpringAnimation` never settles when its widget leaves.** The driver (`driver.rs`) doesn't handle unrealize: removed mid-flight, it stays animating and `settled` never comes. (`spring_animation_settles_when_its_widget_leaves`) **Fixed** (`7e4de87`): while it ticks it watches the widget's `unmap` and ends at its target there, as `AdwAnimation` does (`TimedAnimation` too).
  - **A NaN target poisons a spring for ever** (`spring.rs:231`): the value stays NaN and never settles, even after a finite target. `timed.rs` has the same pattern (not tested). (`spring_recovers_from_a_nan_target`) **Fixed** (`ec58cbf`): a non-finite target is ignored, a non-finite state rests on the next target; `Timed` and the container's channels too.
  - **`SpringValue` with precision 0 never settles** (`is_settled_within`, `spring.rs:249`). (`spring_with_precision_zero_settles`) **Fixed** (`ec58cbf`): a precision not above 0 is the type's default.
  - **`SharedTransition::progress()` panics from a draw inside the target** (`shared.rs:361`): the frame holds `borrow_mut` while the take-off records the target. (`progress_from_a_drawing_inside_the_target`) **Fixed** (`25087c0`): the clock's time is kept beside the state.
  - **`SharedBounds::key()` panics** "a box has a key" (`shared_element.rs:1611`) after its element's key is set to `None`. (`bounds_key_without_a_key`) **Fixed** (`d389360`): it gives the key the box was registered with.
  - **With reduced motion, the leaving picture of a row that arrives out of view stays on screen.** The leaving arrival doesn't start the tick (`list_animator.rs:2519`, 2728-2754; `is_animating` 3324), so the flight never fades. (`reduced_motion_picture_of_a_row_out_of_view_fades_out`) **Fixed** (`e047d4e`).
  - **A tab group stays collapsed when its header is removed mid-drag.** `collapse_for_drag` (`tab_strip.rs:1539`) is undone only by the drag-end hook, which `leave_drag` (`animated_container.rs:2632`) skips. (`group_opens_again_when_its_header_goes_mid_drag`) **Fixed** (`437e896`): `leave_drag` runs the drag end hook, not dropped.
  - **`smth_launch`'s `env` overrides a hidden session's isolation.** `apps.rs:735` applies the caller's variables after `hidden::prepare`, so `SMTH_HEADLESS_TMP`, `GSETTINGS_BACKEND`, `XDG_*` and `DBUS_*` can point the session at the owner's directories; with `SMTH_HEADLESS_TMP` set to a directory of the caller's, that directory was deleted when the session ended. Reproduced in a test session. **Fixed** (`92f7778`): refused, with the other variables the isolation rests on (refusing is safer than applying them first, which would still let through what the session doesn't set, `HOME` or `DBUS_SYSTEM_BUS_ADDRESS`).
  - **The agent deletes a regular file at the `GTK_SMTH_AGENT` path** (`server.rs:202-205`; `session.sh`'s `rm -f` too): a file `notes.txt` given as the path was replaced by the socket. **Fixed** (`8dcfa5b`): only a socket nobody listens on is replaced; `session.sh` removes only a socket.
  - **The agent's startup can hang for ever.** The stale-socket sweep (`server.rs:171-178`) and `quick_hello` (`apps.rs:201`) connect without a timeout; a socket whose owner doesn't accept and whose backlog is full blocks the app in `unix_wait_for_peer` (over 12 s, until killed). **Fixed** (`8dcfa5b`, `f636196`): the app tries without waiting (a non-blocking connect: refused means stale, would-block means live); the server connects with a 0.5-1 s timeout.
  - **The scaled cache's zoom steps miss their own levels.** `zoom_for` (`scaled_cache.rs:104`) computes `STEP.powf(k)` and the stepping `zoom * STEP`; they differ in the last bit (0.5625 against 0.5625000000000001, 0.75 against 0.7500000000000001), so the `==` checks between them fail and the same level can be rendered twice. Checked with glibc's `pow`. **Fixed** (`897364b`): every zoom is made from its level index (`zoom_at`), so zooms of one level are equal.
- **Suspected, from the code, not reproduced:** the rubber band can start in a non-multiple selection mode after a reorder drag ends mid-gesture (`animated_container.rs:1656-1690`); a width change mid-animation snaps every moving child to its end (3824-3853, maybe deliberate); a shared element dropped from a flight while unmapped stays hidden (`shared.rs:2204`, 4727); `finished` lost if the layer is freed right after unmap (1759-1771); a stale `expecting` entry gives a 100 ms timer loop (2568); `element-hidden` is emitted inside a `borrow_mut`; `skip()` doesn't land waiting flights; re-entry in nested Scale-mode GPU batches (`scaled_cache.rs:1188-1276`, `list_animator.rs:1301`); a Cairo job uses the current height mid-render (`scaled_cache.rs:1630`); opening a collapsed group scrolls the strip (`tab_strip.rs:1193`, 2723); a drop gap at 0 with `Join::Prev` (`list_animator_model.rs:301`); the agent's portal typing goes on after focus is lost (`real/mod.rs:1011`, 1182); a scripted drag never ends if its container leaves (`act.rs:1760`); `wait` keeps polling after the client is gone, with no cap on its timeout (`commands.rs:728`; **fixed**, `295ac0c`: it stops when its client disconnects, `timeout_ms` at most 600000); `GtkText` in password mode is read in clear (`tree.rs:911`; **confirmed and fixed**, `a56988f`: a bare `GtkText` and a password row, an editable delegating to a hidden `GtkText`, were read in clear in the tree, in names and in real typing's warning; now `text=•••` and the state `password`); `smth_picture` has no pixel cap (`picture.rs:68`; **fixed**, `edb4429`: at most 8192 px a side and 32 Mpx, `capped`); hidden sessions are left behind when the server is killed with SIGKILL.
- **Learned while fixing** (2026-12-19): other public calls into an `AnimatedContainer` from a child's own measure, allocation or drawing still borrow the slots and would panic the same way (`item_for`, `child_at_index` and others that read the slots directly); only what is read through the order (`index`, `layout_children_items`, `selected_children`) comes from the children now. `SharedTransition::finish` and `skip` from a drawing inside the target still borrow the layer's state mutably (`progress` doesn't any more). `gtk-smth-mcp`'s writes to an app (`Conn`) have no timeout: an app whose main loop hangs with a full socket buffer would block that call's thread. `gtk-smth-mcp` added 15 s to 240 s to a client's `timeout_ms` with `+`, which overflowed (a panic in a debug build) on a huge value; fixed with the wait's cap (`295ac0c`). The three others **fixed** the same day, each class of call tested in `gtk-smth/tests/reentry.rs` (every test there aborted the binary on the code before):
  - **`AnimatedContainer`** (`af25528`). Audited: every public method of `AnimatedContainer` (and its property setters), `AnimatedContainerItem` and the layouts (`TileLayout` and its kinds, `PaneLayout`, `TabStripLayout`, `AnimatedLayoutManager`'s setters, which all reach the container through `layout_changed` and `layout_features_changed`). Where children's code runs while the container holds its slots: the layout pass (each child's measure and allocation, and the picture a child leaves at reduced motion, with the slots held mutably), the drawing (shared borrow; overlays drawn with the overlay list borrowed) and `update_covered` (`can-target` notified with the slots held). Unsafe there were every read of the slots from inside the pass (`item_for`, `child_at_index`, `child_at_pos`, `drawn_placement`, `position_of`, `shown_fraction`, `final_rects`, `child_at_slot`, `layout_children`, `drop_child(ren)`, `is_flying`, `is_drawn_*`, `content_fade*`, `fading_of`, `scroll_to`, `set_child_layout`, `child_layout`, `select_child`/`unselect_child`, `reorder_step`, `request_reorder`, `accessible_position`) and every change, from the pass or the drawing (`append`, `prepend`, `insert*`, `arrive_with`, `move_*`, `set_order`, `remove*`, `set_pinned`, the filter and sort functions and their invalidation, `AnimatedContainerItem::changed`, a bound model's `items-changed`, `bind_model`, the drops, `add_overlay`/`remove_overlay`, `script_*`, the `layout` property, `reorderable` off, and every layout setter); reads through the order, the selection, `crossfade_content`, `relayout` and the other property setters were safe. Now the pass lets the slots go whenever it calls into a child (an object reference and a borrow flag more per child: no allocation, nothing else per frame), so reads answer with what is true at that point of the pass; changes made while a pass measures or places the children, or they are drawn, wait (`busy`, `later`) and are made right after, in order, from an idle at `G_PRIORITY_HIGH`, before the next frame. That is how GTK treats a resize queued from inside an allocation (a layout pass of its own), and how the container already did its own changes from inside a pass (a dragged child that hid, a stale measure); making them at the end of the same pass instead would put a resize inside the allocation, which GTK may drop. Calls that give something back: `append` and the like make and give the item at once (it goes in right after, where the position is then; an arrival set with `arrive_with`/`insert_from` goes with it); a bound model's change keeps the items the model had then; `move_child_to` and `begin_drop` give `None`, `reorder_step`, `request_reorder` and `script_drag_begin` `false`; `finish_drop_with` has the app add the dropped children at once and closes the drop's places as if the drag had left. A widget taken out of a container that is busy and given to another waits for the first one's changes.
  - **`SharedTransition`** (`6a091f9`). Audited: every public method of `SharedTransition`, `TransitionLayer` and `SharedBounds` (and `SharedElement`'s key, which registers it), from a drawing inside a target or a source while the layer records it (its frame holds the state mutably) or draws its content. Unsafe: `finish`, `skip` (the bug), `begin_transition(_for)`, `set_navigation_view`, `navigation_view` (and the property), the test helpers `shared_flights`, `shared_ticking`, `shared_picture_counts`, `n_shared_elements`, `SharedElement::set_shared_key` (and `clear_shared_key`), `register_bounds` and dropping a `SharedBounds`. Safe already: `progress` (fixed before), `seek` (a `Driver` of its own, but it changed the frame being drawn), `keys`, `is_finished`, `curve`, `layer`, `follows_*`, the layer's settings, `n_flights`, `flight_*`, and `SharedBounds`' `update`, `rect`, `is_hidden`, `accessible*`, `set_current`. Now `seek`, `finish` and `skip` from inside the layer's drawing are made right after it, from an idle at high priority: before the next frame and at the same clock time, so the transition ends where the same call right after the frame ends it (tested: back at the sources, like the call outside). A transition begun inside the frame can't capture what is shown and is over at once, as with animations off; `set_navigation_view` and `set_child` wait the same way; an element registers or unregisters right after; the navigation view is kept beside the state for reading; the test helpers give nothing from inside the frame. This also makes safe a handler of `element-hidden` (emitted inside the frame) that calls these.
  - **`gtk-smth-mcp`** (`0274d8b`): sending a request takes 5 s at most, however many writes it needs; then the call fails with `not-reading`, the connection is closed (part of the request may have gone) and the next call reconnects. Tested with a socket that accepts and never reads (`apps::tests::an_app_that_never_reads_holds_nothing_up`).
- **Static performance findings,** expected gains rough:
  - `ListAnimator` renders each gone or cross-faded row with a synchronous `render_texture` inside layout; batching them, or a GSK node instead of a texture, saves 10-30 ms in the worst removal frames (measured above). Tried and dropped on 2026-12-19: [below](#listanimators-row-textures-dropped).
  - The scaled cache's in-frame GPU budget is a fixed 4 ms (`scaled_cache.rs:924`), not tied to the refresh rate, and the first render of a batch isn't checked against it (1268-1297): one batch took 33.7 ms. At 120 Hz the budget would have to be about 2 ms and checked before the first render. Tried and dropped on 2026-12-19: [below](#the-scaled-caches-in-frame-budget-dropped).
  - Shared elements take their warm-up pictures inside the layer's snapshot (`shared.rs:3536`) whatever else is animating; doing it in an idle after the frame keeps them out of animation frames.
  - A shared transition held still in a seek or swipe queues a draw every frame.
  - `AnimatedContainer::fade_out` renders a `WidgetPaintable` to a texture per removed child (reduced motion, `remove_all`): the same cost as the list's.
  - `TabStripLayout`'s `info()`/`kind()` scan linearly, O(n²) per pass; scroll frames run a whole allocate (`ScrollFollow::Place`).
  - `reorder_drag_update` calls `final_rects` at every pointer motion; `layout_and_place` and the driver's `emit` allocate `Vec`s every frame; `FastLabel::lines_for` has a one-entry cache that two widths thrash. Small (well under 0.1 ms a frame), but every frame. Exact mode's labels and `FastLabel`'s cache were looked at on 2026-12-19 and dropped: [below](#exact-mode-tiles-dropped).
- **Not measured.** No profiler (phases only). Fractional scales; the NGL renderer; a real touchpad, touchscreen or portal; the tabs' drag out to a real compositor drag; the rubber band other than through the selection tour; the Pango fork. The full matrix ran once on both versions; the second round was the alternating repeats of the candidates only.

### ListAnimator's row textures (dropped)

Speed fix 1 of the sweep, investigated on `e8e011e` (2026-12-19) and dropped: no code changed. The aim was no frame over 8.33 ms at 120 Hz with byte-identical frames. `ListAnimator` renders each gone or cross-faded row to a texture with a synchronous `render_texture` inside layout (above).

- **Measured,** 10 s `long-list` bench runs at 120 Hz, release builds, timed per frame with temporary instrumentation (reverted). "Under 8.33 without the renders" counts the frames that had renders in them and would have been under 8.33 ms without the renders' time.

  | Configuration | Frames over 8.33 | With texture renders | Under 8.33 without the renders | Render time in frames |
  |---|---|---|---|---|
  | list, scale 2, GPU (3 runs) | 39–85 | 24–30 | 3 | 340–390 ms |
  | list, scale 1, GPU | 140 | 28 | 1 | 422 ms |
  | list, scale 1, Cairo | 317 | 27 | 0 | 152 ms |
  | list, scale 2, Cairo | 155 | 26 | 0 | 396 ms |
  | grid, scale 2, GPU | 121 | 20 | 0 | 852 ms |
  | grid, scale 1, GPU | 189 | 28 | 0 | 540 ms |

  The scale 1, Cairo and grid rows ran once each, at a load average of 12–16.
- **Why the renders aren't the cause.** The frames with renders are the frames of a change. They take 20–130 ms because of GTK's own update and layout: the stock list (`SMTH_ANIMATE=0`) has 26–35 frames over 16.67 ms per run at scale 2 with the GPU. Taking the renders out would bring at most 3 of 39–85 misses under the budget. The other misses come in the ~10 frames after a change: 8.5–14 ms, with a snapshot of ~0.1 ms and ~8 ms of CPU in GSK's render phase. That looks like waiting on the GPU at 2560×1600; unconfirmed, as `perf` is closed to users here.
- **Tried:**
  1. **Drawing the row's render node instead of a texture.** Not byte-identical. With the GPU, rows at whole-pixel positions differ by 1 per channel and rows at fractional positions by up to 142; with Cairo they match only at whole-pixel positions.
  2. **Batching all rows into one render and cutting it into slices.** The slices are byte-identical, but the GPU renderer returns a `GdkDmabufTexture`, so cutting it means a readback and a new upload. No cheaper: 11–12 ms against 9 ms rendered one by one, at scale 2.
  3. **Rendering ahead into a cache keyed by the row's render nodes.** Right after a frame, each render waits for that frame's GPU work: 3–4 ms a row at scale 2. At the start of frames with spare time, the median frame rose from 2.3 to 3.0 ms and the misses stayed the same. Only while the window is still does it cost nothing, but then only 50–80% of rows came from the cache: GTK makes some nodes anew (a `BorderNode`, which comparing values fixed, and text nodes, cause unknown).
- **Left open:** the ~8 ms render-phase waits in the frames after a change at scale 2 are the bigger target for 120 Hz (TODO).

### The scaled cache's in-frame budget (dropped)

Speed fix 2 of the sweep, investigated on `d61c7ee` (2026-12-19) and dropped: no code changed. The aim was the same: no frame over 8.33 ms at 120 Hz, frames byte-identical.

- **What the cache does in a frame.** A child scaled while it moves is drawn from a texture of its drawing at a fixed zoom (steps of 4/3). With a GPU renderer the textures are rendered after the frame in one batch, as many as fit before the next frame. Inside a frame a texture is rendered only for new content (not in a layout change) or for a child that waited 8 frames (`WAIT_FRAMES`), with the others that want one as far as the budget allows. The budget was a fixed 4 ms. The first render of a frame wasn't checked against it, because a render guessed over it would otherwise never be made and the child would be drawn live for ever. With Cairo, a child that waited 8 late frames gets its render inside a frame under the same budget, the first one unchecked too.
- **What a put-off render changes on screen.** A child whose render is put off is drawn from its texture at the zoom next to its own if there is one (a step too large or too small), or live. New content always shows in its own frame: the textures of the old drawing are dropped, so it is drawn live. That is what already happens today when the budget runs out or a frame has no time for a child. Settled children are drawn live, never from the cache, so settled frames don't depend on the budget. Only the frames in between would have differed: more of them drawn live or from the zoom next to the child's.
- **Tried:**
  - **Fix:** a budget of a quarter of the refresh interval (2.1 ms at 120 Hz, 4.2 ms at 60 Hz). The first render was checked too, by the guess from the renders timed so far (GPU: a line fitted to cost against pixels, with a margin; Cairo: the cost per pixel). A child that waited 16 frames (`2 × WAIT_FRAMES`) still got its render as the first of a frame, alone, so nothing starves.
  - **2 ms only:** the same budget, the first render unchecked as before.
- **Measured.** 10 s benches, 120 Hz virtual monitor (`-s 2560x1600@120`; scale 2 through DisplayConfig), release builds. The `tiles` bench in Scale mode (`SMTH_SIZE_MODE=scale SMTH_BENCH=10`, seed 7), `expensive` in Scale mode and `board`'s backlog bench in Scale mode (`SMTH_BACKLOG_MODE=scale`). The three builds alternated in one session for each scale, 3 rounds, both renderers. Load average 2.3–13.4 (an emulator and a build daemon). Each frame was timed with temporary instrumentation (reverted), which also counted the time of our renders inside each frame. "Less our in-frame renders" counts the frames still over 8.33 ms with that time taken off: an upper bound on what any in-frame budget can save, because a render put off leaves its child drawn live, which costs more. Ranges are over the 3 runs. About 250–550 frames were drawn per run (of 1200 refreshes), fewer with Cairo.

| Scale, renderer, app | Build | p50 | p95 | p99 | max | > 8.33 | > 16.67 | > 8.33 less our in-frame renders | In-frame renders: ms per run, worst frame |
|---|---|---|---|---|---|---|---|---|---|
| 1, GPU, `board` | before | 2.7–4.7 | 5.3–9.1 | 8.3–12.8 | 10–16 | 4–34 | 0 | 4–33 | 3–30, 2.6–7.0 |
| 1, GPU, `board` | 2 ms only | 2.5–4.6 | 4.7–9.1 | 5.8–13.2 | 8–21 | 0–34 | 0–2 | 0–32 | 3–22, 1.6–7.4 |
| 1, GPU, `board` | fix | 2.6–4.3 | 5.2–8.1 | 6.8–11.0 | 8–18 | 1–22 | 0–1 | 1–21 | 4–15, 2.7–4.8 |
| 1, GPU, `expensive` | before | 6.0–11.3 | 46.5–56.9 | 159.0–203.2 | 177–214 | 177–217 | 138–143 | 168–209 | 247–330, 44.8–83.1 |
| 1, GPU, `expensive` | 2 ms only | 5.3–18.9 | 32.5–82.5 | 111.1–207.8 | 173–244 | 169–227 | 100–146 | 158–222 | 286–440, 72.8–88.5 |
| 1, GPU, `expensive` | fix | 17.1–23.2 | 82.5–174.1 | 182.5–227.2 | 197–271 | 157–220 | 147–188 | 150–218 | 202–302, 42.7–75.0 |
| 1, GPU, `tiles` Scale | before | 5.1–13.6 | 38.5–53.5 | 54.1–66.1 | 75–110 | 230–240 | 143–178 | 217–222 | 574–850, 58.1–65.4 |
| 1, GPU, `tiles` Scale | 2 ms only | 9.5–19.3 | 39.7–63.1 | 55.9–94.6 | 72–160 | 203–258 | 161–172 | 189–246 | 502–789, 45.1–72.2 |
| 1, GPU, `tiles` Scale | fix | 17.2–31.6 | 48.1–67.6 | 64.0–83.0 | 85–158 | 201–251 | 180–189 | 199–249 | 434–529, 67.5–113.5 |
| 1, Cairo, `board` | before | 3.3–3.7 | 9.7–12.3 | 18.3–20.7 | 20–29 | 111–161 | 6–7 | 111–161 | 0–2, 0.2–1.0 |
| 1, Cairo, `board` | 2 ms only | 2.9–3.2 | 9.5–10.5 | 13.8–18.6 | 20–21 | 85–129 | 4–6 | 85–129 | 0–1, 0.1–0.3 |
| 1, Cairo, `board` | fix | 2.8–3.5 | 9.6–10.3 | 12.0–17.5 | 21–26 | 101–138 | 4–5 | 101–138 | 1–2, 0.3–1.0 |
| 1, Cairo, `expensive` | before | 24.4–37.7 | 47.5–193.8 | 139.2–207.5 | 181–218 | 187–266 | 152–231 | 187–266 | 238–364, 30.9–39.5 |
| 1, Cairo, `expensive` | 2 ms only | 24.1–29.9 | 53.8–66.4 | 164.5–185.6 | 175–198 | 237–256 | 175–226 | 237–255 | 264–331, 21.3–27.2 |
| 1, Cairo, `expensive` | fix | 25.8–32.5 | 54.1–124.2 | 156.1–187.1 | 166–193 | 221–271 | 199–266 | 221–270 | 19–51, 10.2–25.4 |
| 1, Cairo, `tiles` Scale | before | 12.7–26.7 | 36.7–66.9 | 56.5–103.0 | 100–123 | 267–361 | 201–215 | 265–351 | 367–387, 15.4–16.1 |
| 1, Cairo, `tiles` Scale | 2 ms only | 11.9–18.7 | 40.5–55.5 | 58.0–87.6 | 72–109 | 329–371 | 191–221 | 326–364 | 295–348, 12.7–13.2 |
| 1, Cairo, `tiles` Scale | fix | 15.0–21.6 | 39.7–54.1 | 56.9–91.8 | 92–110 | 324–389 | 224–228 | 323–386 | 256–303, 11.3–15.8 |
| 2, GPU, `board` | before | 1.9–2.8 | 3.9–6.5 | 5.3–9.9 | 9–15 | 1–6 | 0 | 1–5 | 4–14, 1.9–8.5 |
| 2, GPU, `board` | 2 ms only | 2.4–2.5 | 4.6–5.7 | 5.6–9.4 | 7–24 | 0–5 | 0–1 | 0–5 | 5–7, 1.2–2.5 |
| 2, GPU, `board` | fix | 2.1–4.4 | 5.8–7.7 | 7.0–10.3 | 11–24 | 3–9 | 0–1 | 3–7 | 2–11, 1.4–3.5 |
| 2, GPU, `expensive` | before | 8.3–9.9 | 26.7–36.1 | 97.8–149.3 | 145–171 | 207–272 | 78–110 | 191–249 | 406–517, 50.4–71.9 |
| 2, GPU, `expensive` | 2 ms only | 9.4–10.7 | 27.5–33.6 | 99.5–136.1 | 119–169 | 239–269 | 75–96 | 222–239 | 399–456, 41.8–71.2 |
| 2, GPU, `expensive` | fix | 10.5–15.0 | 29.3–48.0 | 96.2–152.3 | 179–206 | 270–299 | 74–127 | 265–286 | 276–349, 36.1–53.1 |
| 2, GPU, `tiles` Scale | before | 7.1–10.3 | 28.0–39.9 | 44.7–55.9 | 51–76 | 232–250 | 110–140 | 202–220 | 675–840, 34.7–55.4 |
| 2, GPU, `tiles` Scale | 2 ms only | 6.4–13.0 | 26.7–48.9 | 37.7–69.2 | 58–88 | 229–253 | 91–150 | 206–222 | 576–813, 26.9–64.2 |
| 2, GPU, `tiles` Scale | fix | 9.5–14.8 | 32.0–43.6 | 41.7–65.3 | 55–88 | 239–276 | 134–164 | 230–261 | 364–497, 39.8–43.5 |
| 2, Cairo, `board` | before | 3.9–8.0 | 20.9–25.7 | 36.7–42.4 | 47–67 | 137–162 | 49–97 | 137–162 | 2–3, 0.6–1.3 |
| 2, Cairo, `board` | 2 ms only | 3.3–14.9 | 20.3–28.3 | 27.7–46.9 | 44–77 | 136–160 | 40–98 | 136–160 | 2–3, 0.6–1.0 |
| 2, Cairo, `board` | fix | 5.7–13.9 | 17.4–28.4 | 26.4–49.9 | 53–59 | 141–176 | 20–102 | 141–176 | 2–3, 0.6–1.0 |
| 2, Cairo, `expensive` | before | 26.7–40.0 | 94.4–141.4 | 175.3–229.2 | 244–905 | 152–239 | 152–221 | 152–239 | 910–1321, 212.0–857.8 |
| 2, Cairo, `expensive` | 2 ms only | 27.0–41.9 | 96.4–165.3 | 222.1–526.9 | 252–938 | 135–242 | 135–220 | 135–242 | 958–1733, 219.3–892.3 |
| 2, Cairo, `expensive` | fix | 28.6–43.8 | 84.5–177.0 | 128.4–532.1 | 141–641 | 145–239 | 145–239 | 145–239 | 40–1168, 20.2–589.2 |
| 2, Cairo, `tiles` Scale | before | 20.7–30.7 | 61.7–81.8 | 98.0–127.5 | 119–161 | 235–302 | 202–232 | 234–294 | 342–401, 15.3–17.4 |
| 2, Cairo, `tiles` Scale | 2 ms only | 19.2–34.3 | 52.9–102.2 | 76.8–152.1 | 128–179 | 205–340 | 184–225 | 203–333 | 340–416, 14.4–23.8 |
| 2, Cairo, `tiles` Scale | fix | 19.4–25.6 | 50.8–59.9 | 81.0–87.9 | 98–134 | 279–341 | 226–240 | 279–341 | 145–201, 9.5–20.6 |

- **Why it can't reach the bar:**
  - **The misses aren't the cache's.** With our in-frame renders taken off, `tiles` in Scale mode still has 200–260 frames over 8.33 ms per run with the GPU, and `expensive` 150–285. That is GSK rendering the ~34 cards drawn live under a changing scale, their text rasterized again at each scale: GTK's. At most 10–30 frames a run are over only because of a render.
  - **Fewer in-frame renders means more cards drawn live.** That costs more than the renders saved. With the fix, `tiles` on the GPU rendered half the textures (46–81 against 122–231 a run), its median frame went from 5–14 ms to 10–32 ms, and fewer frames were drawn. 2 ms only is the same as before within the noise: it only makes the batches smaller.
  - **A render's cost isn't its size.** A GPU render inside a frame waits for the GPU to finish the work queued before it. A single texture, rendered alone when forced, took up to 113 ms in one frame. The guess learns from these waits, so a budget can't bound them: the worst frames are as long with the fix as without.
  - **Cairo misses nearly every frame anyway** (`expensive` and `tiles` 85–100% over 8.33). Checking the first render did take out `expensive`'s worst in-frame renders at scale 2 (up to 858 ms in one frame, a whole document rendered at once). But a child forced after 16 frames still renders the same document: 589 ms in one run.
- **Not run:** the byte checks of settled frames (no code was kept); `scaled_text.rs` sets a 100 ms budget for its checks, so it wouldn't have seen the change.
- **Left open:** the ~34 cards drawn live under a changing scale in GSK's render phase (GTK's) are what misses at 120 Hz in Scale mode. On our side, a GPU render inside a frame should not wait for the GPU work queued before it: render without waiting, or after the frame only. A one-render cap for Cairo documents as large as `expensive`'s is a separate change, which only matters where every frame misses anyway (TODO).

### Exact-mode tiles (dropped)

Speed fix 3 of the sweep, investigated on `06863ef` (2026-12-19) and dropped: no code changed. The aim was the same: no frame over 8.33 ms at 120 Hz, frames byte-identical. The sweep put `tiles`' misses in Exact mode down to the snapshot, where the labels are laid out again at every size.

- **Method.** 10 s `tiles` benches (`SMTH_SEED=7 SMTH_BENCH=10`, 34 cards), 120 Hz virtual monitor (`-s 2560x1600@120`; scale 2 through DisplayConfig, GDK reported scale 2.0 at 120 Hz), release builds, the system's Pango 1.57 (the fork wasn't built), GSK's default renderer (Vulkan) and `GSK_RENDERER=cairo`. Five setups alternated in one headless session per scale and renderer, 3 rounds: Exact with `GtkLabel` (the demo's default), the same cards in `tiles-libadwaita` (stock: a `GtkFixed`, one `AdwSpringAnimation` per edge, `set_size_request` every frame, no `AnimatedContainer`), Clip with `GtkLabel`, and Exact with `FastLabel` (`SMTH_TEXT=fast`), before and with a two-entry line cache. Load average 1.5–4.3 on 8 threads, an emulator running throughout. Each frame was labelled with temporary instrumentation (reverted): our container's allocation and snapshot, split into the children's measure, allocation and snapshot and the rest; and, through an `LD_PRELOAD` wrapper around Pango's public calls from GTK, how many layouts were made, how many were laid out again (a query to a layout whose serial changed since it was last laid out) and their time, and `pango_renderer_draw_layout`'s calls and time. "Ours" is the container's own allocation and snapshot time without the children's; "less our own time" and "less Pango's" count the frames still over 8.33 ms with that time taken off.
- **Where the time goes (GPU).** Nearly all of it is the labels. Each card has two labels whose width changes with the card (the text, wrapped and ellipsized after 2 or 9 lines, and the title, ellipsized); at a new width `GtkLabel` sets the width on its layout in its allocation and Pango lays it out again at the next query, in the snapshot, then draws it: 70–130 µs a re-layout and 50–80 µs a draw with Pango 1.57. An average frame (scale 1) has ~30 re-layouts (2.4 ms) and ~31 draws (1.7 ms) in a 4.6 ms snapshot; a frame right after a change has 68–94 re-layouts (7–12.6 ms) and 68 draws (3.9–5.5 ms), every label of every card, in a 10–15 ms snapshot. Our container's own work is 0.25–0.4 ms a frame (0.1–0.2 of allocation, ~0.1 of snapshot, ~0.1 keeping drawings for `animate-hiding`).
  - **No re-layout is wasted.** Re-layouts equal the width changes (1.00–1.04 per `pango_layout_set_width` that changed the width), so each label is laid out once per new width, the least `GtkLabel` can do. Our `measure` of each moving child before its allocation is the one GTK's own allocation would make (the allocation then hits GTK's measure cache). A label comes back to one of its last four widths in 8% of the changes (2153 of 26793 at scale 1, 1880 of 22120 at scale 2), so a per-width layout cache, even inside GTK, would save at most that. A layout isn't laid out again when only the position changes (GTK keeps a child's drawing then), and every card is in view.
  - **The stock way does the same work.** Over a run `tiles-libadwaita` lays out and draws as many labels (scale 1, GPU: 20–25 k re-layouts and 22–26 k draws against 24–27 k and 25–28 k) and misses about as often (256–265 frames over 8.33 against 295–317). At scale 2 ours does more per frame (34–36 re-layouts against 26–27) in fewer frames, about as many over a run (18–20 k against 17–18 k), never more than one per width change.
  - **`FastLabel`'s one-entry cache** (sweep: "two widths thrash") costs 10 µs a frame in all (at most 75 µs), with ~16 misses a frame. A second entry left them at ~15: almost every miss is a new width, not the other key. In the frames (below) it is within the spread between runs, except at scale 2 with the GPU, where it came out worse (59–82 frames over against 35–52) with the same time in `lines_for`: the load, not the cache.
- **Measured** (ranges over 3 runs; per run about 820–1150 frames with the GPU at scale 1, 500–850 at scale 2, 240–740 with Cairo):

| Scale, renderer | Configuration | frames | p50 | p95 | p99 | max | > 8.33 | > 16.67 | > 8.33 less our own time | > 8.33 less Pango's | Pango ms/frame | ours ms/frame | snapshot ms/frame | re-layouts/frame |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1, GPU | Exact, GtkLabel | 820–902 | 3.8–4.2 | 14.0–22.2 | 18.5–25.8 | 25–28 | 295–317 | 17–84 | 281–304 | 0–11 | 3.34–4.08 | 0.25–0.30 | 3.76–4.54 | 29–30 |
| 1, GPU | stock (libadwaita variant), GtkLabel | 823–956 | 3.1–4.1 | 11.7–20.1 | 14.7–22.5 | 18–30 | 256–265 | 2–82 | – | 0–1 | 2.82–3.90 | – | 3.05–4.19 | 25–26 |
| 1, GPU | Clip, GtkLabel | 1064–1106 | 1.8–2.1 | 5.9–7.1 | 17.2–17.8 | 28–32 | 41–45 | 12–16 | 41–44 | 2–8 | 0.47–0.54 | 0.22–0.24 | 0.57–0.63 | 3 |
| 1, GPU | Exact, FastLabel | 1089–1155 | 3.0–3.6 | 6.1–7.4 | 7.3–9.2 | 21–44 | 7–26 | 1 | 5–14 | 2–6 | 0.39–0.49 | 0.25–0.29 | 1.01–1.22 | 15 |
| 1, GPU | Exact, FastLabel, 2-entry cache | 1099–1152 | 3.2–3.5 | 5.8–7.4 | 7.0–9.6 | 22–36 | 5–26 | 1 | 2–19 | 0–9 | 0.37–0.48 | 0.25–0.29 | 0.99–1.19 | 15 |
| 1, Cairo | Exact, GtkLabel | 353–578 | 13.4–25.2 | 31.2–54.9 | 35.2–65.8 | 43–72 | 282–398 | 223–249 | 123–194 | 276–381 | 3.59–6.57 | 9.21–17.05 | 9.15–16.98 | 32–38 |
| 1, Cairo | stock (libadwaita variant), GtkLabel | 364–474 | 19.0–23.0 | 34.2–52.2 | 44.6–64.8 | 54–72 | 328–408 | 257–305 | – | 316–394 | 3.25–4.38 | – | 3.39–4.39 | 31–33 |
| 1, Cairo | Clip, GtkLabel | 1047–1086 | 3.5–3.8 | 13.1–16.0 | 27.8–30.2 | 40–48 | 102–116 | 34–50 | 25–31 | 92–107 | 0.36–0.44 | 1.37–1.62 | 1.31–1.56 | 3 |
| 1, Cairo | Exact, FastLabel | 626–724 | 10.7–13.1 | 24.9–28.8 | 28.0–33.4 | 30–39 | 442–470 | 157–213 | 142–197 | 438–456 | 0.44–0.57 | 5.76–7.06 | 5.68–6.98 | 15–16 |
| 1, Cairo | Exact, FastLabel, 2-entry cache | 713–744 | 10.4–11.0 | 23.6–25.0 | 27.8–35.7 | 32–100 | 457–467 | 155–169 | 143–155 | 445–460 | 0.42–0.50 | 5.57–5.89 | 5.50–5.83 | 15 |
| 2, GPU | Exact, GtkLabel | 497–595 | 6.0–10.8 | 18.9–25.5 | 27.9–31.2 | 37–50 | 263–277 | 49–106 | 262–271 | 12–26 | 4.69–6.56 | 0.32–0.42 | 5.34–7.28 | 34–36 |
| 2, GPU | stock (libadwaita variant), GtkLabel | 655–689 | 4.2–4.4 | 16.2–19.6 | 21.1–24.4 | 26–38 | 216–220 | 30–54 | – | 0–3 | 3.57–4.06 | – | 3.76–4.17 | 26–27 |
| 2, GPU | Clip, GtkLabel | 820–893 | 2.2–2.5 | 9.4–11.5 | 22.3–24.5 | 35–43 | 48–51 | 21–28 | 48–51 | 6–18 | 0.68–0.81 | 0.27–0.30 | 0.80–0.92 | 4 |
| 2, GPU | Exact, FastLabel | 807–846 | 3.7–4.0 | 8.0–8.8 | 10.0–16.0 | 16–59 | 35–52 | 0–7 | 20–40 | 8–22 | 0.58–0.61 | 0.32–0.34 | 1.39–1.42 | 17 |
| 2, GPU | Exact, FastLabel, 2-entry cache | 716–806 | 4.0–5.1 | 9.1–10.3 | 12.4–14.3 | 22–35 | 59–82 | 1–4 | 45–65 | 28–43 | 0.60–0.77 | 0.34–0.40 | 1.45–1.77 | 17 |
| 2, Cairo | Exact, GtkLabel | 237–305 | 31.0–42.3 | 51.3–68.7 | 54.3–80.7 | 65–97 | 223–283 | 203–242 | 192–249 | 222–280 | 5.15–6.99 | 17.37–25.23 | 17.29–25.09 | 43–49 |
| 2, Cairo | stock (libadwaita variant), GtkLabel | 244–263 | 36.5–41.7 | 67.9–69.7 | 76.9–86.8 | 82–92 | 208–227 | 193–205 | – | 207–224 | 3.70–3.82 | – | 3.65–3.74 | 33–34 |
| 2, Cairo | Clip, GtkLabel | 656–690 | 8.5–8.8 | 35.9–38.6 | 53.9–60.9 | 69–80 | 367–377 | 102–104 | 252–286 | 361–371 | 0.63–0.70 | 3.82–4.31 | 3.76–4.24 | 5 |
| 2, Cairo | Exact, FastLabel | 335–358 | 25.1–26.9 | 42.8–49.1 | 49.0–60.8 | 60–66 | 309–337 | 260–278 | 269–291 | 308–336 | 0.74–0.84 | 12.43–13.88 | 12.36–13.80 | 21–22 |
| 2, Cairo | Exact, FastLabel, 2-entry cache | 336–356 | 25.2–27.0 | 45.8–47.2 | 54.8–57.8 | 60–68 | 308–323 | 266–271 | 271–282 | 307–322 | 0.75–0.83 | 12.74–13.45 | 12.67–13.39 | 20–21 |

  With Cairo, "ours" is the container drawing the moving cards' shadows and pictures into images (about 2200 shadows and 50 pictures a run), which GSK's Cairo renderer draws otherwise: the whole paint is the same as stock (scale 1: 14.7–24.7 ms a frame against 18.5–24.1), so taking it off is not a saving. Cairo misses nearly every frame in every setup, stock included (known: the sweep, TODO).
- **Why there is no fix on our side:**
  - **Our share can't reach the bar.** With our own time taken off, Exact with `GtkLabel` still has 281–304 frames over 8.33 ms at scale 1 and 262–271 at scale 2 (GPU): 1–14 frames a run are over because of us. With Pango's time taken off, 0–11 and 12–26.
  - **Exact mode means a new width every frame,** and a `GtkLabel` at a new width is laid out again and drawn again: GTK's and Pango's, done once per width already. Reusing a layout across widths, skipping labels or keeping the drawing at the old width would change the frames in between.
  - **Clip** (labels laid out once at the final size) has 41–51 frames over with the GPU: the remaining misses, GSK's rendering and the first frames of changes, not text.
- **What a faster re-layout buys:** `FastLabel` (shaped once, re-wrapped with arithmetic, its drawing reused) in Exact mode has 7–26 frames over 8.33 at scale 1 and 35–52 at scale 2 with the GPU, from ~300: the same work in Pango, at a fraction of the cost, would bring Exact mode close to the bar. The Pango fork's shaping cache is that change for `GtkLabel`: Pango alone re-lays out the ellipsized card text at a new width in 10–11 µs with `shape-cache-3` against 96–99 µs with 1.57 ([shaping-cache.md](shaping-cache.md)). The fork wasn't built for these runs, so its frames at 120 Hz weren't measured. Taking ~85% off the re-layout time measured here, the frames right after a change would still be about 9–12 ms (the draws, the rest of the snapshot and GSK's render stay), so the fork alone wouldn't be enough for those frames either; an estimate, not a measurement.
- **Not run:** the byte checks (no code was kept; the two-entry cache only skips recomputing the same lines); the fork at 120 Hz; other `FastLabel` users (none: only `tiles` with `SMTH_TEXT=fast`).
- **Left open:** in Exact mode with `GtkLabel`, the misses at 120 Hz are Pango's re-layout and drawing of every resizing label, as with the stock way; measure the fork at 120 Hz (TODO).

### The Pango fork at 120 Hz (2026-12-19)

The fork's shaping cache measured against the system's Pango at 120 Hz, on `v0.5.13`. Measurement only: no code changed. The question was whether the fork brings the frames that re-lay out every label under 8.33 ms.

- **Setup.** The ThinkPad (16 threads), GTK 4.22.4, libadwaita 1.9.1, GLib 2.88, HarfBuzz 12.3.2, GNOME Shell 50.1. The system's Pango is 1.57.0. The fork is the `shape-cache` branch at `bb1ac70c` (tag `shape-cache-3`, version 1.59.0), a release build (`meson setup _build --buildtype=release`) in the clone's own `_build`, not installed, loaded with `LD_LIBRARY_PATH=<clone>/_build/pango`. Each run read the app's `/proc/<pid>/maps` and was refused if `libpango-1.0.so.0` came from the wrong place. The fork's GLib and HarfBuzz requirements match the system's, and the system's GTK runs against it unchanged. A third build, "fork, cache off", is the same fork with `PANGO_SHAPE_CACHE=0 PANGO_ELLIPSIZE_REUSE=0`: it separates the cache from what upstream 1.59 already does better than 1.57.
- **Method.** As in the sections above: 10 s benches (`SMTH_SEED=7 SMTH_BENCH=10`), release builds, every run through `headless.sh -s 2560x1600@120` (the frame clock ran at 120 Hz), scale 2 through DisplayConfig's `ApplyMonitorsConfig` inside the session (GDK reported scale 2). One headless session per scale and renderer, the builds alternating run by run, 3 rounds (`tiles` Exact and `expensive` at scale 1 got 2-3 more in a second session, with the cache-off build). GSK's default renderer; Cairo (`GSK_RENDERER=cairo`) for `tiles` only. Paths: `tiles` in Exact mode with `GtkLabel` (the default), the stock `tiles-libadwaita`, `tiles` with `FastLabel` (`SMTH_TEXT=fast`), `long-list`'s bench (list and `SMTH_GRID=1`), and `expensive` in Exact mode (documents of 150 wrapped labels, the most text in the demos). Temporary instrumentation, reverted: `FrameStats` wrote every frame's wall time (update start to paint end) and phases, and an `LD_PRELOAD` wrapper around Pango's public calls counted per frame the re-layouts (a query to a layout whose serial changed since it was last laid out, timed) and `pango_renderer_draw_layout`'s calls and time. The wrapper adds a lookup and two clock reads per call, the same in every build.
- **Load.** The machine was idle while the numbers below were taken: load average 0.4-3.6, the whole CPU 2-8% busy during a run, the app included (besides it an emulator, an IDE and the desktop). An earlier attempt ran into another session's builds (16 compilers at once, load 50-140, the CPU 96-99% busy); those runs were thrown away.
- **Measured** (ms; ranges over the runs; "≥ 60 re-layouts" are the frames in which nearly every label changed width: in `tiles` all 68 labels of the 34 cards while a column or layout change moves every card, in `expensive` all ~600 labels of the documents; "Pango ms" is the re-layouts' and draws' time):

| Scale | Path | Pango | runs | frames | p50 | p95 | p99 | max | > 8.33 | > 16.67 | re-layouts per frame | µs per re-layout | Pango ms per frame | frames with ≥ 60 re-layouts | of them > 8.33 | their p50 | their max | their Pango ms |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | `tiles` Exact, `GtkLabel` | 1.57 | 6 | 1190-1196 | 1.1-1.2 | 2.8-3.1 | 3.5-3.8 | 4-6 | 0 | 0 | 30 | 14.5-15.4 | 0.72-0.77 | 403-405 | 0 | 2.2 | 4-6 | 1.5 |
| 1 | `tiles` Exact, `GtkLabel` | fork | 6 | 1192-1196 | 0.9-1.0 | 2.0-2.4 | 2.5-3.1 | 3-4 | 0 | 0 | 30 | 3.0-3.3 | 0.38-0.42 | 402-405 | 0 | 1.4-1.5 | 3-4 | 0.7 |
| 1 | `tiles` Exact, `GtkLabel` | fork, cache off | 3 | 1195 | 1.1-1.2 | 2.8-2.9 | 3.3-3.9 | 4-5 | 0 | 0 | 30 | 13.3-13.9 | 0.70-0.72 | 403-404 | 0 | 2.1-2.2 | 4-5 | 1.4 |
| 1 | `tiles-libadwaita` (stock) | 1.57 | 3 | 1188-1189 | 1.1-1.2 | 2.4-2.8 | 3.2-3.6 | 4-5 | 0 | 0 | 30 | 14.0-14.5 | 0.70-0.72 | 372-375 | 0 | 2.1-2.2 | 4-5 | 1.5 |
| 1 | `tiles-libadwaita` (stock) | fork | 3 | 1188-1190 | 0.9 | 1.9-2.1 | 2.6-2.7 | 3 | 0 | 0 | 30 | 2.8-2.9 | 0.37-0.38 | 372-375 | 0 | 1.3-1.4 | 3 | 0.7 |
| 1 | `tiles` Exact, `FastLabel` | 1.57 | 3 | 1194-1196 | 0.7 | 1.4-1.6 | 1.9-2.0 | 2-3 | 0 | 0 | 15 | 4.0-4.4 | 0.08 | - | - | - | - | - |
| 1 | `tiles` Exact, `FastLabel` | fork | 3 | 1195 | 0.6 | 1.4-1.5 | 1.7-2.0 | 2-3 | 0 | 0 | 15 | 1.7 | 0.04 | - | - | - | - | - |
| 1 | `long-list` list | 1.57 | 3 | 1188-1190 | 0.5 | 1.5-1.6 | 9.5-9.8 | 20-21 | 22-25 | 4 | 15-16 | 4.5-4.7 | 0.09 | 23 | 14-17 | 8.9-9.2 | 20-21 | 2.9-3.0 |
| 1 | `long-list` list | fork | 3 | 1186-1187 | 0.5 | 1.6-1.8 | 9.5-9.9 | 20 | 23 | 4 | 14-16 | 3.6-3.8 | 0.07-0.08 | 23 | 14-15 | 8.6-8.8 | 20 | 2.3 |
| 1 | `long-list` grid | 1.57 | 3 | 1113-1117 | 0.7 | 3.6-4.1 | 25.7-27.1 | 51-58 | 30-31 | 30-31 | 52 | 5.6-5.7 | 0.31-0.32 | 168-169 | 21 | 3.0-3.2 | 51-58 | 0.9-1.0 |
| 1 | `long-list` grid | fork | 3 | 1122-1124 | 0.7 | 2.9-3.3 | 21.7-22.5 | 47-49 | 31-33 | 29-33 | 53-54 | 3.1 | 0.18-0.19 | 169-174 | 21-22 | 2.5-2.6 | 47-49 | 0.5 |
| 1 | `expensive` Exact | 1.57 | 5 | 762-764 | 0.8-1.0 | 18.8-19.7 | 25.6-26.5 | 32-36 | 291-297 | 161-171 | 233-238 | 21.0-21.3 | 5.70-5.77 | 291-297 | 291-297 | 16.8-17.0 | 32-36 | 14.6-14.8 |
| 1 | `expensive` Exact | fork | 5 | 1099-1107 | 0.9-1.2 | 8.3-8.5 | 10.1-10.4 | 12-13 | 54-61 | 0 | 268-270 | 4.0-4.1 | 1.90-1.94 | 485-489 | 54-61 | 6.0-6.2 | 12-13 | 4.0-4.2 |
| 1 | `expensive` Exact | fork, cache off | 3 | 916-928 | 0.8-1.2 | 12.8-13.6 | 17.5-18.4 | 21-24 | 371-381 | 12-15 | 247-251 | 12.5-12.8 | 3.90-3.95 | 371-381 | 371-381 | 11.2-11.4 | 21-24 | 9.3-9.4 |
| 2 | `tiles` Exact, `GtkLabel` | 1.57 | 3 | 1192 | 1.2-1.3 | 3.0-3.1 | 3.6-3.8 | 5 | 0 | 0 | 30 | 15.1-15.4 | 0.75-0.77 | 402-403 | 0 | 2.2 | 5 | 1.5 |
| 2 | `tiles` Exact, `GtkLabel` | fork | 3 | 1191-1192 | 1.0 | 2.2-2.4 | 2.8-3.0 | 4 | 0 | 0 | 30 | 3.2-3.4 | 0.40-0.42 | 403-405 | 0 | 1.4 | 4 | 0.7 |
| 2 | `tiles-libadwaita` (stock) | 1.57 | 3 | 1185-1195 | 1.1-1.3 | 2.8-2.9 | 3.5-3.7 | 4-5 | 0 | 0 | 30 | 14.7-15.0 | 0.72-0.75 | 371-374 | 0 | 2.1-2.2 | 4-5 | 1.5 |
| 2 | `tiles-libadwaita` (stock) | fork | 3 | 1186-1187 | 0.9-1.0 | 2.1-2.2 | 2.7-2.8 | 4 | 0 | 0 | 30 | 3.1-3.3 | 0.40-0.41 | 371-374 | 0 | 1.4 | 3-4 | 0.7 |
| 2 | `tiles` Exact, `FastLabel` | 1.57 | 3 | 1192-1193 | 0.7 | 1.6-1.8 | 2.0-2.5 | 3-5 | 0 | 0 | 15 | 4.3-4.7 | 0.08-0.09 | - | - | - | - | - |
| 2 | `tiles` Exact, `FastLabel` | fork | 3 | 1191-1193 | 0.6-0.7 | 1.6-1.7 | 2.1 | 3-4 | 0 | 0 | 15 | 1.9-2.1 | 0.05 | - | - | - | - | - |
| 2 | `long-list` list | 1.57 | 3 | 1185 | 0.5-0.6 | 1.7-1.9 | 9.8-10.1 | 20-22 | 22-23 | 3-4 | 16 | 4.6-4.7 | 0.09 | 23 | 13-16 | 8.8-9.4 | 20-22 | 2.8-2.9 |
| 2 | `long-list` list | fork | 3 | 1166-1184 | 0.5-1.5 | 1.6-2.7 | 9.8-13.8 | 19-28 | 19-31 | 4-5 | 14-15 | 3.6-4.7 | 0.07-0.11 | 23 | 12-21 | 8.4-13.8 | 19-28 | 2.2-2.9 |
| 2 | `long-list` grid | 1.57 | 3 | 1104-1109 | 0.7-0.8 | 3.8-4.5 | 26.6-27.2 | 51-54 | 32 | 32 | 55 | 5.5-5.6 | 0.32-0.33 | 170-172 | 21 | 3.2-3.3 | 51-54 | 1.0 |
| 2 | `long-list` grid | fork | 3 | 1117-1119 | 0.7 | 3.4-3.7 | 21.1-22.5 | 46-50 | 32 | 32 | 55-56 | 3.1 | 0.19 | 172-174 | 21 | 2.7-2.8 | 46-50 | 0.5 |
| 2 | `expensive` Exact | 1.57 | 2 | 752-755 | 1.0-1.1 | 18.1-18.4 | 21.5 | 31-32 | 309 | 96-107 | 249-250 | 20.2-20.3 | 5.80-5.86 | 309 | 309 | 16.1-16.2 | 31-32 | 14.0-14.2 |
| 2 | `expensive` Exact | fork | 2 | 1097-1098 | 1.1-1.2 | 8.1 | 10.3 | 11 | 48 | 0 | 277-278 | 3.8 | 1.88-1.90 | 499-502 | 48 | 5.7 | 11 | 3.9 |
| 1 | `tiles` Exact, `GtkLabel`, Cairo | 1.57 | 3 | 1184-1186 | 4.2-4.4 | 8.7-8.8 | 9.4-9.6 | 10-11 | 78-83 | 0 | 30 | 16.9-17.5 | 0.83-0.85 | 397-401 | 78-81 | 6.7-7.0 | 10-11 | 1.7 |
| 1 | `tiles` Exact, `GtkLabel`, Cairo | fork | 3 | 1192-1194 | 4.0-4.3 | 7.7-7.8 | 8.5-9.0 | 10-12 | 22-30 | 0 | 30 | 4.1-4.4 | 0.46-0.49 | 401-409 | 19-29 | 6.1-6.3 | 10-12 | 0.9 |
| 2 | `tiles` Exact, `GtkLabel`, Cairo | 1.57 | 3 | 943-955 | 7.6-7.7 | 15.0-15.2 | 16.9-17.1 | 18-20 | 403-414 | 12-17 | 28-29 | 19.3-19.5 | 0.90-0.93 | 309-313 | 272-287 | 11.9-12.0 | 18 | 1.9 |
| 2 | `tiles` Exact, `GtkLabel`, Cairo | fork | 3 | 979-993 | 7.3-7.4 | 13.8-14.0 | 15.5-16.1 | 17-18 | 372-403 | 1-3 | 28-29 | 5.3-5.5 | 0.52 | 323-325 | 265-275 | 10.9 | 16-18 | 1.0 |

- **On the ThinkPad `tiles` never misses at 120 Hz, with either Pango.** No frame over 8.33 ms in any run with the GPU, at scale 1 or 2, in Exact mode, stock or with `FastLabel`. The frames that re-lay out every label take 2.2 ms (median, max 4-6) with 1.57 and 1.4 ms (max 3-4) with the fork. The 263-317 misses per run in the sections above were on the 2017 laptop (8 threads, under load), where a re-layout took 70-130 µs; on the ThinkPad it takes 14-15 µs with 1.57.
- **What the fork saves.** A re-layout of a `tiles` label takes 3.0-3.4 µs with the fork against 14.5-15.4 µs with 1.57 (about 80% less), nearly all of it the cache's: with the cache off the fork takes 13.3-13.9 µs. In the frames that re-lay out every label, Pango's time goes from 1.5 ms to 0.7 ms; what is left is mostly the draws (68 draws, ~0.55 ms, about 8 µs each, the same in every build). The stock `tiles-libadwaita` gains the same. `FastLabel` barely uses Pango (0.08 against 0.04 ms a frame).
- **`expensive` is where the fork changes the outcome.** With 1.57 every frame of a column switch re-lays out ~600 labels in 16.8-17.0 ms (Pango 14.6-14.8 of it, 21 µs a re-layout): 291-309 frames over 8.33 ms and 96-171 over 16.67 per run, 82 fps on screen at scale 1. With the fork those frames take 5.7-6.2 ms (Pango 3.9-4.2, 4 µs a re-layout): 48-61 frames over 8.33, none over 16.67, 119 fps at scale 1. The cache does most of it: 1.59 with the cache off takes 11.2-11.4 ms (12.5 µs a re-layout, 371-381 frames over). The fork's remaining misses are frames of a switch whose re-layouts cost more than usual (in one run, their median: 9.4 ms, of which 3.9 ms re-layouts, 2.2 ms draws and 1.9 ms the layout phase).
- **`long-list` doesn't change.** Its misses are GTK's change frames, as found before (the list's 23 frames a run with hundreds of re-layouts, median 8.4-9.4 ms, 13.8 in one fork run at scale 2; the grid's 29-33 frames over 16.67 ms). The fork halves Pango's share (grid: 0.31 to 0.18 ms a frame) and lowers the grid's p99 from 26-27 to 21-22 ms, but the counts stay the same.
- **Cairo.** `tiles` with Cairo at scale 1 goes from 78-83 frames over 8.33 to 22-30 with the fork; at scale 2 both miss most frames (372-414 over), the fork with fewer over 16.67 (1-3 against 12-17). Pango is small next to Cairo's drawing there.
- **The frames right after a change** (the question of this section). On the ThinkPad, yes: in `tiles` they are 1.4 ms median and 3-4 ms at most with the fork, and they already fit with 1.57 (2.2 and 4-6 ms). In `expensive`, the fork brings them from 17 to 6 ms, under the budget, with 48-61 frames a run still between 8.33 and 13 ms. On the 2017 laptop it isn't measured. There the frame right after a change had a 10-15 ms snapshot with 7-12.6 ms of re-layouts and 3.9-5.5 ms of draws; if the fork takes the same 80% off the re-layouts there, the snapshot would be about 4-5 ms, the draws its largest part, before the layout phase and GSK's render. That is an extrapolation, not a measurement, and it leaves out the layout phase and GSK's render there, so it doesn't settle whether those frames fit (the estimate in the section above was 9-12 ms for them).
- **The pixels are the same.** Settled frames compared byte for byte (temporary code, reverted): `tiles` Exact, stock and `FastLabel` after exactly 80 bench changes (seed 7) and 3 s to settle, `tiles` Exact with Cairo the same way, and `long-list`'s list and grid at rest, each window rendered by its own renderer at the device scale, at scale 1 and 2. 1.57, the fork and the fork with the cache off, each run twice: every pair is identical, byte for byte, apart from the status line at the bottom (36 logical px), which shows the live frame statistics and differs between any two runs. Frames in the middle of an animation weren't compared; the fork's own checks (`pango_cache_check`, `tests/test-extents-cache.c`) compare every layout at every width with a new one.
- **Profiler.** `perf` 7.0.14 is installed, but `/proc/sys/kernel/perf_event_paranoid` is 4: closed to unprivileged users. Nothing was profiled.
- **Not run:** the 2017 laptop; `expensive`'s pixels; the NGL renderer; fractional scales; other paths with little text.
- **Conclusion.** On the ThinkPad the fork isn't needed for `tiles` at 120 Hz: GTK with 1.57 already fits. It is worth having where text dominates: it takes about 80% off every `GtkLabel` re-layout, with the same pixels, and in `expensive` it turns a 17 ms change frame into a 6 ms one. Whether it brings the 2017 laptop's `tiles` frames under 8.33 ms needs the same runs there.
