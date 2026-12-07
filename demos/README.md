# gtk-smth demos: animated layouts, springs and Pango benchmarks

The demo apps of the [gtk-smth library](../gtk-smth/) (crate `gtk-smth-demos`, in the
repository's Cargo workspace): a tile demo that animates layout changes with springs, a
panes demo, a springs-and-curves demo on cairo canvases, and three small Pango programs
that measure the cost of re-laying out text and check the
[Pango fork](https://github.com/iboalali/pango)'s shaping cache for correctness. They use
stock GTK 4, libadwaita and Pango through gtk-rs, so they run against either the system
Pango or the fork's build.

Written in Rust (edition 2024): gtk4-rs 0.11 (GTK ≥ 4.14), libadwaita-rs 0.9
(libadwaita ≥ 1.6) and relm4 0.11. The library's API docs:
`cargo doc -p gtk-smth --features relm4 --open`; how an app depends on it: the
[repository README](../README.md#using-it-in-an-app).

## Why a tile demo

The Pango fork exists for animated layouts. A grid of cards changes columns, a card grows,
another one is dragged into its place, and every card in between springs to its new
spot. While a card changes width its text re-wraps on every frame, the way it does on
macOS or in Jetpack Compose. Each of those frames gives every resizing `GtkLabel` a new
width, and stock Pango then itemizes and shapes the label's whole text again. The demo
makes that cost visible and measurable.

## The apps

All show the same 14 cards (34 after **+20**) with text, buttons and a size label, and
nearly the same controls. They differ in how the animation is done, and in where the
cards come from.

| Binary | How layout changes animate |
|---|---|
| `tiles-libadwaita` | What an app can do with stock libadwaita today: the cards sit in a `gtk::Fixed`, each with four `AdwSpringAnimation`s (x, y, width, height). A change in the middle of an animation starts new springs from the current value and velocity. |
| `tiles-prototype` | `AnimatedContainer` ([../gtk-smth/src/animated_container.rs](../gtk-smth/src/animated_container.rs)), a container that owns the layout and animates every child that moves or resizes: one frame clock callback for the whole container, closed-form springs ([src/spring.rs](../gtk-smth/src/spring.rs)), position through the allocation transform. Child order is layout order and focus order; hidden children take no space; the layout mirrors for right-to-left. It measures like a stock container (height-for-width), has GObject properties, accessible roles and keyboard reordering, and fades removed children out ([below](#animatedcontainer-as-a-container)). |
| `tiles-relm4` | The same as `tiles-prototype`, written as a [relm4](https://relm4.org) app: a `FactoryVecDeque` of card components (stock widgets only) inside an `AnimatedContainer` ([src/relm4_support.rs](../gtk-smth/src/relm4_support.rs) implements relm4's `FactoryView`). Shuffling, sorting and drag to reorder (the container's, `reorderable`, through `reorder`) are plain factory operations; the filter is the container's filter function; homogeneous and spacing are `#[watch]`ed properties; the trash button removes the selected cards from the factory. |
| `panes` | `PaneLayout` in an `AnimatedContainer` ([src/bin/panes.rs](src/bin/panes.rs)), a layout far from tiles: two to four panes side by side that become a horizontal, snap-scrolling row, one view wide, when the view is too narrow (**Narrow** squeezes it). **+** opens a pane, ✕ closes one, the arrows (or Alt+Shift+←/→) move the focused pane; the drop-down swaps the same container to Grid or List and back. All of it animates. |
| `tiles-model` | `AnimatedContainer` driven by a `gio::ListStore` of `TileObject`s through `bind_model`, for apps without relm4 ([src/bin/tiles-model.rs](src/bin/tiles-model.rs)). Every button changes the store: shuffle and sort (one `splice`), move the first card to the end (remove + insert), insert, remove the selected. Spans are object properties bound to the items. Keyboard reordering and dragging (the container's, `reorderable`) move the item in the store, through `reorder`. The search field and sort drop-down use a `GtkFilterListModel` over a `GtkSortListModel` over the store, as `GtkFlowBox` wants it with a model. |
| `tabs` | `TabStripLayout` in an `AnimatedContainer` ([src/bin/tabs.rs](src/bin/tabs.rs)): a browser-like tab strip over a stack of pages, on the public layout interface only. **+** (Ctrl+T) opens a tab (it grows in sideways), ✕, a middle click or Ctrl+W closes one; closed with the pointer over the strip, the other tabs keep their widths until the pointer leaves, so the next tab slides under it. Many tabs shrink to their minimum, then the strip scrolls (a vertical mouse wheel scrolls sideways) and the selected tab is scrolled into view smoothly. **Pin** pins the selected tab (narrow, at the start), **Group** puts it in a new coloured group with a header; click the header to collapse or open the group. Pinned tabs stay at the start while the others scroll; the scrolled edges fade. **Ping** marks a tab out of view as needing attention: a mark under it (sized from the tab's icon and title, `set_tab_content`) and an indicator at the edge it is scrolled past (selecting it clears it). Drag a tab and the others glide out of its way; drag it well off the strip and it becomes a drag and drop: over another window's strip (**New window**) the tabs there glide apart to make room and the gap follows the pointer; drop it there to move it, on no window at all (the desktop, the shell's top bar) for a new window (on X11, and on GNOME's Wayland through `DragReturn::with_drop_on_nothing`; elsewhere on Wayland it flies back), on any other window or with Escape it flies back from where the pointer let it go, also from another window of the app (`DragReturn`, drawn above the page by a `TransitionLayer`); the strip it left scrolls back by half a tab meanwhile and holds the widths, and a tab put back is scrolled into view. `SMTH_TABS_MODEL=1` binds every window's strip to a `GListStore`: all of this goes through the models (a tab dropped in is inserted with `finish_drop_with`), except **Group**, which is off. Keyboard as in libadwaita: Ctrl+Page Up/Down, Ctrl+Tab, Alt+1…9 select, Ctrl+Shift+Page Up/Down move the selected tab; arrows and Shift+arrows in the strip. **Natural widths** sizes tabs by their titles. |
| `board` | Cards moving between containers ([src/bin/board.rs](src/bin/board.rs)): three columns (To do, Doing, a narrower Done), each an `AnimatedContainer` in its own scrolled window, under one `TransitionLayer`. A card's ← → buttons or Ctrl+← / Ctrl+→ on a focused card (focus goes with it) move it to another column: it flies from where it was to its new place, drawn above both columns (not cut off by their scrolled windows), and keeps its speed when sent on mid-flight. Drag a card and it is the container's own drag (`reorderable`): within its column the others make room; dragged well out of it (the container's `can-drag-out`) it becomes a drag and drop (`drag-out`): its column closes the gap, and over a column, in this window or a second one (**New window**), the cards glide apart where it would land (`begin_drop`); dropped there it settles from where it is let go; Escape or a drop elsewhere flies it back into its place from where the pointer let it go (`DragReturn`). **Scale** moves cards laid out once and scaled (`SizeMode::Scale`), so a card going into the narrow column keeps its line breaks in flight. `SMTH_BOARD_MODEL=1` binds each column to a `GListStore`: a move removes the item from one store and inserts the same item into the other, and the containers match it by identity. |
| `expensive` | Children with expensive layout ([src/bin/expensive.rs](src/bin/expensive.rs)): four long documents of 150 wrapped labels each (a stand-in for markdown rendered into labels) and a small card in a grid; **Columns** switches between two and three columns. The drop-down picks how they move: Exact, Reflow width, Clip, Scale (laid out once, scaled; fit from the second drop-down), Scale as picture (`move-as-picture`), or Scale for the documents only (the item's own `size-mode`). The line at the bottom shows the CPU time per frame and the document layouts per frame of the last animation. |
| `gallery` | Shared element transitions ([src/bin/gallery.rs](src/bin/gallery.rs)): a grid of photo tiles and a detail page in an `AdwNavigationView`, under one `TransitionLayer` that follows the view (`navigation-view`). A tile's photo, title, star, date and author are `SharedElement`s with the same keys as their counterparts on the detail page: opening a tile (the app only pushes the page) flies each from its place in the tile to its place on the page, in step with the page sliding in (laid out once, scaled; the photo cropped like the tile's), and back. Open or go back (the header's back button, Escape, Alt+←) in the middle of the other: they turn around from where they are, with their speed. **Swipe back** (two fingers on a touchpad, a drag from the edge on a touchscreen): the elements follow the fingers; let go early and they run back to the page. **Slow photos** makes the large photo take a moment (`postponed`): the element waits at the tile, then catches up. `SMTH_GALLERY_STACK=1` holds the pages in a `GtkStack` instead, with transitions the app begins itself (`begin_transition_for`); there, **drag the photo down** to close it: the transition follows the pointer (`SharedTransition::seek`); let go early and it runs back. **Details**: the photo page's Details button, or a right click (a long press on a touchscreen) on a tile, opens the photo's details in an `AdwDialog`; the photo flies into the dialog with its opening and back as it closes (its close button, Escape, a swipe down on a bottom sheet), drawn above the dialog: the window is a `SmthApplicationWindow`. `SMTH_DIALOG=floating\|sheet\|alert` picks the dialog (libadwaita's choice by default). |
| `mail` | The container transform ([src/bin/mail.rs](src/bin/mail.rs)): a mail list in an `AdwNavigationView` under a `TransitionLayer` that follows it. A row's card and the message's page are `SharedElement`s in `Bounds` mode with the same key, and so are the **Compose** button and the editor's page: opening one, a rounded box grows from the row (or the button) to the page with both contents in it, the one fading into the other, above a scrim and with a shadow; the list stays where it is underneath (the transform takes the place of the view's slide). Back (the header's button, Escape, Alt+←) closes it into the row again; do either in the middle of the other and it turns around from the look it has. **Swipe back** (two fingers on a touchpad, a drag from the edge on a touchscreen): the box closes with the fingers; let go early and it opens again. `SMTH_MAIL_EXPLICIT=1` shows the pages above the list without a navigation view, with transitions the app begins itself on Material's motion (300 ms, emphasized). |
| `long-list` | A long list (5000 rows) in a stock `GtkListView` or `GtkGridView`, animated from outside by `ListAnimator` ([src/bin/long-list.rs](src/bin/long-list.rs)). GTK does the virtualization, recycling, scrolling, selection (multiple, rubber band), sections and accessibility. The model chain is an app's: `gio::ListStore` → `GtkSortListModel` (drop-down; **Sections** by hundreds) → `GtkFilterListModel` (search field) → `GtkMultiSelection`. **+** inserts near the top of the view, the bin removes the selected rows, ✕ on a row removes it, **Shuffle** is one `splice`, **Live** inserts and removes near the view every 300 ms (also while scrolling), **List / Grid** swaps the view, a narrower window changes the grid's column count (animated), **Animate** off shows the stock list view, **Slow** runs at 20%. A row opens into a page of an `AdwNavigationView` as a shared element (its number flies, or the row opens as a container) and flies back to where its row is now, also when that row has no widget any more. |
| `columns` | Shared elements in a `GtkColumnView` ([src/bin/columns.rs](src/bin/columns.rs)): 3000 files in three sortable columns (name, size, kind) in an `AdwNavigationView` under a `TransitionLayer`. A row opens the file's page; its name cell (made by the column's factory) is a `SharedElement` with the file for its key and flies to the page's title, or opens into the whole page as a container (`SMTH_COLUMNS_OPEN=bounds`). Back closes it into the cell that shows the file now: wherever the view was scrolled or sorted (a click on a header) meanwhile, over the edge of the rows below the header if its row isn't built (`SMTH_RETURN=reveal` scrolls to it, `fade`: nothing flies). |
| `springs` | Springs without a container ([src/bin/springs.rs](src/bin/springs.rs)), on a cairo `DrawingArea`: a click on a box (or its number key) opens it into its page, a container transform on an `AdwNavigationView` under a `TransitionLayer`; the boxes aren't widgets, the canvas registers each with `register_bounds`, updates them as they move and zoom, and leaves a box out while it flies; back closes the page into the box wherever it is by then. Click elsewhere and six boxes spring to a ring around the point, each a little softer than the one before; click again while they move and they turn towards the new point keeping their speed (`SpringValue<graphene::Point>`s stepped from one tick callback). Ctrl+scroll, a pinch, or Ctrl+plus/minus/0 spring the zoom (`SpringAnimation<f64>` on the area's frame clock). The drop-down picks the spring from `motion::Preset` (Material 3's included). The **Curves** page plots every easing preset (`motion::EasingPreset`: Material 3's standard and emphasized curves, the emphasized one as Android's two-piece path, legacy and CSS) with a dot running along the curve and a box along a track; **Play** sends them all across, a click sends one back, also mid-flight (the retarget adds a curve on top: no jump), and the drop-down picks the duration (`motion::DurationToken`). On both pages **Slow** runs at 20%, **Slow start** makes the first frame of each animation take 300 ms (like a frame that builds many widgets) and **Guard** switches the frame-pacing guard: on, the animation still starts from its beginning; off, it skips the first 300 ms. With reduced motion or animations off everything jumps. |
| `declarative` | Shared elements declared the way apps declare stock widgets ([src/bin/declarative/](src/bin/declarative/main.rs)): one photo app built three ways, the same on screen. `SMTH_BUILD=ui` (the default) is a composite template in a `.ui` file ([window.ui](src/bin/declarative/window.ui)) whose parent is `SmthApplicationWindow`: the layer's `navigation-view` by `id`, a `GtkGridView` whose `GtkBuilderListItemFactory` template binds each tile's `key-item` to its item, the photo page's elements bound to the template's `opened` property, the albums' container transform as properties only, template callbacks. `SMTH_BUILD=relm4` is a relm4 component: the window, the layer and the elements in `view!` (children nested, keys `#[watch]`ed), the grid a `TypedGridView` keyed with `bind_list_item`, the album cards a factory, the zoom begun in `update_with_view` from a message and its end reported back as one. `SMTH_BUILD=rust` is plain Rust, the reference. A photo opens into its page (back over the grid's edge when it was scrolled away), an album card opens into its page as a container transform, **Details** opens a dialog the photo flies into, and the zoom button flies the photo to fill the page (an explicit transition). |

What to try:

- **Layout** drop-down: **Grid** (cards of 1–2 columns and rows), **List** (one per row),
  **Masonry** (each card at its text's natural height, in the shortest column),
  **Featured** (starred cards large across the top), **Flow** (`tiles-prototype`:
  `GtkFlowBox`'s lines, each as tall as its tallest card) and **Ring (app's own)**
  (`tiles-prototype`: a layout the demo writes itself, see [below](#an-apps-own-layout)):
  click a card or move with the arrow keys and the ring turns it to the front. Switch
  while cards are still moving: they turn towards the new target and keep their speed.
- Column count, **shuffle**, add one card or **+20**.
- On a card: **↔** wider or narrower, **↕** taller or shorter, **★** star, **✕** remove.
- **Drag a card** anywhere on it (buttons too, once the pointer moves past the drag
  threshold). The others make room; past the bottom of the view it scrolls; Escape puts
  the card back; a drag from a gap draws a rubber band instead. In `AnimatedContainer` this
  is the container's own drag (`reorderable`); the libadwaita variant has no container,
  so there it is app code. Drag uses a spring defined like SwiftUI's
  `spring(duration: 0.4, bounce: 0.05)`; everything else uses a bouncier one (damping
  ratio 0.75).
- **Filter** (the search button in `tiles-prototype`, the search field in `tiles-model`
  and `tiles-relm4`): cards that don't match fade and shrink away, the others close the
  gap; clearing it grows them back in (also mid-fade).
- **Sort** (`tiles-prototype`: ⋮ menu; `tiles-model`: drop-down; `tiles-relm4`: sort
  button): by number or by size; the cards move to their sorted places. While a sort
  decides the order, dragging and Alt+Shift+arrows are refused (the keyboard rings the
  error bell).
- **⋮ menu** (`tiles-prototype`, `tiles-model`): **Homogeneous**, row and column
  **spacing**, and the **minimum** and **maximum children per line**, which switch the
  column count to **Fit** (0): as many columns as fit, like `GtkFlowBox`. `tiles-relm4`
  has homogeneous and spacing, and column count 0 fits. Changes animate.
- **Slow** runs animations at 20% speed, to watch the text re-wrap.
- **Fast text** swaps every card's `GtkLabel` for `FastLabel` (see below).
- **✕** on a card fades it out while the others close the gap; **Undo** in the toast puts
  the same card back, and if it is still fading, it turns around mid-way (selected again
  if it was).
- **Selection** (`tiles-prototype`, `tiles-relm4`, `tiles-model`; multiple, like a file
  manager): click a card, Ctrl+click adds or removes, Shift+click selects the range from
  the last plain click, double click activates. Drag from a gap (padding, between cards,
  below them) for a rubber band; Shift adds, Ctrl toggles, Escape cancels, past the bottom
  of the view it scrolls. Arrow keys move and select, Shift+arrows extend, Ctrl+arrows
  move without selecting, Ctrl+Space toggles, Ctrl+A / Shift+Ctrl+A. The bottom bar says
  how many are selected and which card was activated. In `tiles-prototype` the **⋮** menu
  switches the mode (none, single, browse, multiple) and single-click activation.
- Keyboard: Tab to a card (the card itself takes focus, then its buttons), then
  **Alt+Shift+←→↑↓** moves it, **Alt+Shift+Home/End** to the start or end. Screen readers
  hear the new position. Focusing a card off screen scrolls it into view.
- In `tiles-prototype`, the **⋮** menu: **Right to left** (the layout and drag mirror),
  **Hide every third tile** (hidden tiles take no space; try it mid-animation), and
  **Scrolled** (off: the container sits directly in the window, which takes the
  container's measured size).
- In `tiles-prototype`, the size mode:
  - **Exact** (default): each moving card gets its exact in-between width and height every
    frame, so text re-wraps continuously and nothing jumps when the card settles. This is
    the mode the fork speeds up.
  - **Reflow text**: the width changes in 12 px steps and the height is drawn as a clip.
    Cheaper, but right- and bottom-aligned content jumps a little when a card settles.
  - **Clip**: the card keeps its size and the change is drawn as a clip. Cheapest; text
    doesn't re-wrap until the card settles.
- Bottom bar while something moves: fps, frames, dropped frames, wall-clock ms per frame
  (from the start of the frame to the end of painting), and the CPU time the GTK thread
  spent per frame, which stays comparable when other programs load the machine.

### FastLabel

[src/fast_label.rs](../gtk-smth/src/fast_label.rs) is a measuring stick, not a widget to use. It
shapes its text once as a single line and re-wraps at a new width with arithmetic, the
way Android's `PrecomputedText` does, so it shows the lower bound for text cost. It lacks
most of `GtkLabel` (right-to-left, full Unicode line breaking, selection, markup), which
is why the real fix belongs in Pango.

## The Pango programs

| Example | What it does |
|---|---|
| [`pango_cost`](examples/pango_cost.rs) | Microseconds for the steps of re-wrapping one card's text: a new width, the same width again (cached), ellipsized after two lines, drawing it into a snapshot, and a whole `GtkLabel` measure + allocate at a new width. |
| [`pango_breakdown`](examples/pango_breakdown.rs) | Splits a re-layout into its stages: wrapped and ellipsized re-layout at a new width, one unwrapped line, `pango_itemize` alone and HarfBuzz shaping alone. Shows that stock Pango spends most of a re-layout redoing work that doesn't depend on the width. |
| [`pango_cache_check`](examples/pango_cache_check.rs) | Correctness check for the Pango fork. One layout is re-used across 95 width steps per text and compared, line by line and glyph by glyph, with a freshly made layout at every step. Five scenarios: layout setters (each on its own), vertical text, context changes the layout isn't told about, `pango_layout_copy`, and font map changes. 12 texts across Latin, Arabic, Hebrew, Devanagari, CJK, emoji, tabs, markup and soft hyphens. Exits non-zero on any difference. |

The examples print the Pango version they loaded, which shows whether `LD_LIBRARY_PATH`
took effect: the fork reports 1.59.0.

## Run

To run against the patched Pango, build the fork first (see its README) and set
`PANGO=/path/to/pango/build/pango`. Then:

From the repository root (the workspace puts everything in `target/` there):

```bash
cargo build --release --workspace --bins --examples

# Against the system Pango
target/release/tiles-prototype

# Against the fork's Pango, no install needed
LD_LIBRARY_PATH=$PANGO target/release/tiles-prototype
LD_LIBRARY_PATH=$PANGO target/release/tiles-libadwaita
LD_LIBRARY_PATH=$PANGO target/release/tiles-relm4
LD_LIBRARY_PATH=$PANGO target/release/tiles-model
target/release/panes
target/release/springs
target/release/long-list
target/release/board
target/release/expensive

LD_LIBRARY_PATH=$PANGO target/release/examples/pango_breakdown
LD_LIBRARY_PATH=$PANGO target/release/examples/pango_cache_check
```

To compare the two parts of the Pango change separately, switch one off with
`PANGO_SHAPE_CACHE=0` or `PANGO_ELLIPSIZE_REUSE=0`.

## Scripted runs

| Variable | Effect |
|---|---|
| `SMTH_BENCH=<seconds>` | Adds 20 cards (34 in total), then every 120 ms shuffles, resizes a card, or changes the column count or layout, so most changes land mid-animation. Prints the frame stats, the CPU time per frame by phase (update, layout, paint, and paint split into snapshot and rendering) and the frames presented (how many, the rate on screen, the refreshes without a new frame), and quits. `tiles-prototype` also prints the time spent snapshotting the cards per frame and how many moving cards were drawn from cached images (software rendering). |
| `SMTH_RENDER_PROFILE=1` | With `SMTH_BENCH` in the tile demos and `mail` (or `SMTH_OPEN_BENCH` in `long-list` and `springs`, a few frames of each opening while the page is on its way): keeps a few frames' render nodes and, at the end, draws them again with Cairo, printing the whole frame's time and what each render node type costs (the time saved when it is left out). |
| `SMTH_SOFTWARE_EFFECTS=light` | In the demos with shared elements: the layer draws the container transform's scrim and shadow the lighter way with software rendering (`TransitionLayer:software-effects`); `full`, the default, is the full look. `springs`' `SMTH_OPEN_BENCH_AB=1` measures both in turn in one run. |
| `SMTH_RASTER_CACHE=0` | With software rendering, draw moving children live instead of from cached images (`AnimatedContainer`), to compare. |
| `SMTH_DRAG=1` | Drags the first card along a path across the grid for 2.4 s, drops it, prints the stats and quits. |
| `SMTH_SHOWCASE=<file.mp4>` | Records a scripted ~13 s run (shuffle, resize, column changes, List, Masonry, Featured, back to Grid, drag and drop) into a video and quits; needs `ffmpeg`. Every painted frame is rendered inside the app onto a 60 fps timeline, so the video plays at real speed. Recording costs frame time: judge motion from the video and speed from `SMTH_BENCH`. |
| `SMTH_CAPTURE=<dir>` | With a bench or drag run, saves a few mid-animation frames as PNGs. |
| `SMTH_FEATURES=<file.mp4>` | `tiles-prototype`: records the container features (removal and Undo mid-fade, hiding and showing mid-animation, keyboard reordering, scrolling a focused card into view, right to left), then switches to the unscrolled window and prints the measured sizes. With `SMTH_CAPTURE`, saves PNGs of each step. The relm4 showcase also removes two cards and moves one with the keyboard at the end, then selects with a rubber band and Ctrl+click, shuffles and removes the selected. |
| `SMTH_SELECTION=<file.mp4>` | `tiles-prototype`: records selection (Ctrl and Shift clicks, rubber bands with and without Shift, the selection riding along through a shuffle, a drag and keyboard reordering, keyboard selection, Ctrl+A, removing a selected card and Undo, right to left, a rubber band that autoscrolls). With `SMTH_CAPTURE`, saves PNGs of each step. |
| `SMTH_FLOWBOX=<file.mp4>` | `tiles-prototype`: records what came from `GtkFlowBox`: filtering (and turning around mid-fade), sorting by number and size and back, homogeneous Masonry, spacing, children per line, a drag to reorder that autoscrolls and is cancelled with Escape. With `SMTH_CAPTURE`, saves PNGs of each step. The `tiles-model` and `tiles-relm4` scripted runs also filter, sort, and change homogeneous and spacing. |
| `SMTH_LAYOUTS=<file.mp4>` | `tiles-prototype`: swaps the container through every layout in the drop-down (Flow and the ring included), selecting three cards in turn on the ring so it turns (once mid-turn), and prints each layout's roles and features. With `SMTH_CAPTURE`, saves each swap mid-animation and settled. |
| `SMTH_PANES=<file.mp4>` | `panes`: opens and closes panes, reorders one, squeezes the view into the row, scrolls to a focused pane, lets go between two (it snaps), swaps to Grid and back and widens again, printing the boxes and the scroll position after each step. With `SMTH_CAPTURE`, saves PNGs of each step. |
| `SMTH_SPRINGS=<file.mp4>` | `springs`: clicks (the second one mid-flight), zooms in and back out mid-flight, sends the boxes while zoomed out, printing box 1's position and velocity around each retarget, and quits. With `SMTH_CAPTURE`, saves PNGs. `SMTH_SPRINGS=-` runs it without a video: the recorder writes an idle stretch's frames in one go when drawing resumes, which stalls the frame clock for a moment, so take PNGs from a run without it. |
| `SMTH_CURVES=<file.mp4>` | `springs`: the curves page; plays every curve, sends the emphasized one back at about 40 % of its time, prints the linear curve's progress after the first frames (the time that counted) and value and speed around the retarget, and quits. `-` for no video; `SMTH_CAPTURE` saves PNGs. |
| `SMTH_REDUCED_MOTION=1` | Asks GTK for reduced motion first (GTK ≥ 4.20): in `springs` everything jumps; in the tile demos and `long-list` the container and the list animator crossfade instead of moving. |
| `SMTH_TIMED=<ms>[,<easing>]` | The tile demos (`AnimatedContainer`) and `long-list` (`ListAnimator`) run on a timed curve instead of their springs; the easing is a preset's label in lower case with dashes (`emphasized`, the default, `standard`, `standard-decelerate`, `ease-in-out`, ...). |
| `SMTH_SLOW_FIRST_FRAME=<ms>` | The first frame of each animation sleeps that long after painting (`springs`, the tile demos, `long-list`), like a frame that builds many widgets; `SMTH_PACING_GUARD=0` turns the frame-pacing guard off to see the jump it prevents. Not for benchmarks. |
| `SMTH_BOARD=<file.mp4>` | `board`: moves a card on by its button (checks that it flies, starts where it was, is drawn by the layer and lands), one with Ctrl+→ (focus follows), one on mid-flight into the next column (no jump), one out of a scrolled column, drags one down its column (the container's own drag), drags one out of Doing (`drag-out`: it leaves, no picture is left) into To do (`begin_drop`, `drop_motion`, `finish_drop`, as the drop target does; it settles from where it is let go and gets the right position in the set), drags one out and cancels (it flies back from where it was let go, and is back where it was), with Scale on moves one into the narrow column (laid out at its final width while it flies), and drags one into a second window, printing `check ...: ok` lines and `checks: N ok, M failed` (exit status 1 if one failed). `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs; works with `SMTH_BOARD_MODEL`, `SMTH_RTL`, `SMTH_REDUCED_MOTION` and `SMTH_TIMED`. |
| `SMTH_GALLERY=<file.mp4>` | `gallery`: opens a photo (checks that every shared element flies, that the photo's progress is the page's and its box in step with the page in every frame, that it is drawn by the layer and not in place, grows all the way and ends in the large photo's box), goes back, turns around mid-flight (libadwaita's page jumps there, the photo doesn't), opens one that loads slowly (held at the tile, then catches up), and opens the last tile of the scrolled grid; for every step it checks on every painted frame that the photo was drawn exactly once (never missing, never twice). With `SMTH_GALLERY_STACK=1` it runs on the stack (the photo starts in its tile's box) and also drags the photo down and lets go early (it follows the drag, then runs back to the detail page), then drags it far (it closes). Prints `check ...: ok` lines and `checks: N ok, M failed` (exit status 1 if one failed). `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs; works with `SMTH_RTL` and `SMTH_REDUCED_MOTION` (the checks of the path are left out then; on the navigation view nothing flies then, the pages crossfade). |
| `SMTH_MAIL=<file.mp4>` | `mail`: opens a message (checks in every frame that one container transform is drawn by the layer, that it is as far open as the page is in, that neither end draws itself in place meanwhile, that it starts in the row's box and ends in the page's), goes back, turns around mid-way (the look goes on from where it was at its speed, no jump), opens the editor out of the Compose button and closes it, and opens a row far down the scrolled list. With `SMTH_MAIL_EXPLICIT=1` the same on the app's own transitions. Prints `check ...: ok` lines and `checks: N ok, M failed` (exit status 1 if one failed). `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs; works with `SMTH_RTL` and `SMTH_REDUCED_MOTION` (the checks of the way are left out then: on the navigation view nothing flies, the pages crossfade; the app's own transitions crossfade in place). |
| `SMTH_MAIL_PROBE=1` | `mail`, for [scripts/drive-mail.py](scripts/drive-mail.py): maximized, opens a message, prints `probe: ready`, then checks every frame of each navigation transition it sees and prints how it ended. |
| `SMTH_BENCH=<seconds>` (`mail`) | Opens and closes a message every 700 ms for that long, prints the CPU time per frame (by phase) and how many pictures were taken and used, and quits. `SMTH_MAIL_SHARED=0` is the same navigation without shared elements, `SMTH_MAIL_FADE=in\|out\|cross\|through` sets the fade mode, `SMTH_MAIL_PICTURE=always\|never` the picture policy, `SMTH_MAIL_PLAIN=1` leaves out the scrim and the shadow (`scrim` or `shadow`: only that one). |
| `SMTH_GALLERY_DIALOG=<file.mp4>` (`gallery`) | The details dialog's tour (`-` for no video): a photo opens into the dialog from its tile and closes back into it, is closed while it opens (it turns around), and opens from the photo's page; every frame checked (drawn by the window's hook above the dialog, in step with the dialog's sheet, never missing, never twice), and the focus back where it was. `checks: N ok, M failed`, exit status 1 on a failure. Works with `SMTH_DIALOG=floating\|sheet\|alert`, `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` (nothing flies) and `GSK_RENDERER=cairo`. |
| `SMTH_GALLERY_DIALOG_PROBE=1` | `gallery`, for [scripts/drive-dialog.py](scripts/drive-dialog.py): maximized, opens photo 4's details from the grid and prints `probe: ready close=X,Y photo=X,Y` when the dialog is open (with a bottom sheet, its drag handle shown, so the mouse can swipe it), `probe: pointer X,Y` as the pointer moves, checks every frame of each opening and closing (`check dialog: ...`) and prints how it ended (`probe: finished committed=... open=...`); it opens the dialog again after it has closed. |
| `SMTH_DIALOG_BENCH=<seconds>` (`gallery`) | Opens photo 7's details from the grid and closes them every 700 ms, prints the CPU per frame of the frames in which the dialog moves. `SMTH_GALLERY_ELEMENTS=0`: the same dialog with nothing shared. `SMTH_DIALOG_METER=1` splits the window's content's snapshot from the rest. |
| `SMTH_GALLERY_PROBE=1` | `gallery`, for [scripts/drive-gallery.py](scripts/drive-gallery.py): maximized, opens a photo, prints `probe: ready`, then checks every frame of each navigation transition it sees (`check swipe: ...`) and prints how it ended (`probe: finished committed=... on_detail=...`). |
| `SMTH_BENCH=<seconds>` (`gallery`) | Opens and closes a photo every 700 ms for that long, prints the CPU time per frame (by phase) and the large photo's layouts per frame, and quits. `SMTH_GALLERY_ELEMENTS=<0..5>` sets how many of the five elements are shared (0: the same page switch without shared elements), `SMTH_GALLERY_PICTURE=always` flies them as pictures and `never` live (the default, `auto`: live, and text from a picture when one is there; the line printed says how many pictures were taken and how many frames drew from one that was there), `SMTH_GALLERY_RESIZE=clip` clips instead of scaling. The frames per second it prints count the pauses between two switches as dropped frames: compare the CPU time. |
| `SMTH_BOARD_MODEL=1` | `board`: each column bound to a `GListStore`. |
| `SMTH_BOARD_PROBE=1` | `board`: maximized, printing `probe:` lines with every card's place (window coordinates), the pointer, and the drag and drop's events (`drag-begin`, `drop-enter`, `drop column … taken`, `cancel`, `put-back … flying`), for driving it with real input from outside, such as a headless GNOME Shell's remote desktop pointer (see below); with `SMTH_CAPTURE` it saves frames after a cancel. |
| `SMTH_BENCH=<seconds>` (`expensive`) | Switches the columns every 700 ms for that long, prints the frame stats (with the CPU per phase and the frames presented), the document layouts and measures per frame, and quits. `SMTH_SIZE_MODE=exact\|text\|clip\|scale\|picture\|documents` picks the mode (default exact), `SMTH_LABELS=<n>` the labels per document (default 150). |
| `SMTH_TABS_PROBE=1` | `tabs`: the first window maximized, printing `probe:` lines with its tabs' places (window coordinates), the pointer, every window's tab count and the drag and drop's start and end (`drag-out`, `drag-begin`, `cancel` with `on nothing`, `dnd-finished` with `not taken` and `on nothing`, `put-back` with the window coordinates it flies back from, `tear-off`), for driving it with real input from outside, as `SMTH_BOARD_PROBE` does for `board`. `SMTH_TABS_PROBE=2` also opens a second window over the first, which reports the pointer as `pointer2` (`drag-pointer2` during a drag and drop). |
| `SMTH_TABS_MODEL=1` | `tabs`: every window's strip is bound to a `GListStore`; with `SMTH_TABS` the tour runs on it (the group steps are skipped). |
| `SMTH_TABS=<file.mp4>` | `tabs`: opens tabs until the strip scrolls, selects the last (it scrolls there), closes two with the pointer held over the strip (widths held) and lets go, pins one, groups two and collapses the group, drags a tab past the group and moves one with the keyboard, scrolls with the pinned tab staying put, marks a tab out of view as needing attention, opens a second window and drags a tab into it (live placeholder) and another one past it, drags a tab out of the first window (the strip scrolls back by half a tab and holds the widths) and cancels (it flies back from where it was let go, and is in view), printing the order, the widths and the scroll position after each step, `check ...: ok` lines and `checks: N ok, M failed` (exit status 1 if one failed). `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs of each step. |
| `SMTH_A11Y_CYCLE=<seconds>` | `panes`: the next layout every few seconds (Panes, Grid, List, ...), for watching the roles change in an AT-SPI client. |
| `SMTH_SELECTION_MODE=none\|single\|browse\|multiple` | `tiles-prototype`: start in that selection mode (default multiple). |
| `SMTH_FEATURES=<file.mp4>` (`tiles-model`) | Selects three cards, then shuffles and sorts (one `splice`), moves the first card to the end (remove + insert), reorders with the keyboard and by dragging, inserts, removes the selected and widens a card through its object; after each step checks that the container matches the store (`check ...: ok`). |
| `SMTH_BENCH=<seconds>` (`long-list`) | Scrolls up and down continuously (10 px per frame over 6000 px) while inserting, removing, filtering, sorting and shuffling every 150 ms; prints the frame stats (with the CPU per phase and the frames presented) and quits. `SMTH_ANIMATE=0` runs it on the stock list view (no animator in the widget tree), `SMTH_GRID=1` on a grid view, `SMTH_ITEMS=<n>` with another size. |
| `SMTH_DEMO=<file.mp4>` (`long-list`) | Records a tour (insert, remove, move, filter, sort, shuffle, sections, live changes while scrolling, grid view, removal and reflow in the grid) and prints, two frames after each step, whether rows move and how many pictures of gone rows fade. `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs mid-animation. |
| `SMTH_COLUMNS_TOUR=<file.mp4>` (`columns`) | Opens a file and closes it into its cell, then with the view sorted by a header, scrolled away, scrolled away in the middle of the way back, the file removed, and `Resolve::Reveal`; every step checked on every painted frame (from and into the cell, or over the edge of the rows below the header and cut off there; drawn once; no jump), and the focus back in the view. `checks: N ok, M failed`, exit status 1 if any failed. Works with `GSK_RENDERER=cairo`, `SMTH_RTL=1`, `SMTH_COLUMNS_OPEN=bounds`, `SMTH_REDUCED_MOTION=1` and `SMTH_ANIMATIONS=0`. `SMTH_OPEN_BENCH=<seconds>` opens and closes a file every 700 ms and prints the CPU per frame while the page is on its way; `SMTH_COLUMNS_SHARED=0` is the same without shared elements. |
| `SMTH_LIST_TOUR=<file.mp4>` (`long-list`) | The tour of the rows that open into a page (shared elements in a list): opens a row and goes back into it, to the row the page went on to, over the list's bottom edge to a row that isn't built (nothing scrolled), with the list scrolled to the row (`Resolve::Reveal`), with `Resolve::Lost`, after the row was removed, after a sort, with the list scrolled away in the middle of the way back (over the top edge), open-back-open in quick turn, then the same in the grid and with rows that open as containers. Every step is checked on every painted frame (it flew from the row, it is drawn exactly once, where it went, no jump, nothing left hidden); ends with `checks: N ok, M failed`, exit status 1 if any failed. `-` for no video. Works with `GSK_RENDERER=cairo`, `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` and `SMTH_ANIMATIONS=0` (nothing flies then, and the checks say so), `SMTH_ANIMATE=0` (the stock list view), `SMTH_GRID=1`, `SMTH_OPEN=row`. |
| `SMTH_OPEN_BENCH=<seconds>` (`long-list`) | Opens a row and goes back every 700 ms for that long, prints the CPU time per frame (by phase) of the frames in which the page is on its way, and quits. `SMTH_OPEN=number\|row\|off` picks what is shared (`off`: the same navigation without shared elements), `SMTH_OPEN_FAR=1` has the page go on to the row 1000 further before it goes back (over the edge, or with `SMTH_RETURN=reveal` to the row the list is scrolled to; `SMTH_RETURN=fade`: nothing flies), `SMTH_GRID=1` and `SMTH_ANIMATE=0` as above. |
| `SMTH_SPRINGS_TOUR=<file.mp4>` (`springs`) | Opens a box of the canvas into its page and closes the page into it: at rest, with the boxes sent elsewhere while the page is open, moving on the way back, opened while they move, zoomed in, and turned around mid-push; every step checked on every painted frame (the flight's closed end where the box is in that frame, its box the container transform's at its openness, the box drawn once: by the canvas or by the layer), and the focus back on the canvas. `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs of the first opening and closing. Works with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1`, `SMTH_ANIMATIONS=0` and `GSK_RENDERER=cairo`. |
| `SMTH_TOUR=<file.mp4>` (`declarative`) | The same tour for every `SMTH_BUILD`: the look each build declared (the album's container transform, the photos' fit, the layer following the view, every tile keyed), a photo opened and closed, closed after the grid was scrolled away (over the edge, nothing scrolled, the recycled tiles keyed with their new items), an album opened and closed as a container transform, the details dialog opened and closed (drawn by the window's hook), and the zoom in and out (an explicit transition, its end counted by the app: a template callback, a closure, or a relm4 message); every transition checked on every painted frame (flown, landed where its end is, never missing, never twice). `-` for no video. `checks: N ok, M failed`, exit status 1 on a failure. Works with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` (nothing flies on the navigation view or into the dialog; the zoom crossfades) and `GSK_RENDERER=cairo`. |
| `SMTH_BENCH=<seconds>` (`declarative`) | Opens and closes photo 8 every 700 ms (`SMTH_BENCH_CASE=album`: album 2, a container transform; `dialog`: photo 8's details dialog from its page), prints the frame stats of the frames that move (with the CPU per phase and the frames presented), and quits; with `SMTH_BUILD`, to compare the three builds. |
| `SMTH_IDLE_BENCH=<seconds>` (`declarative`) | With a photo's page open and nothing moving: the process's CPU time a second and the frames drawn, and quits. |
| `SMTH_SPRINGS_PROBE=1` (`springs`) | For [scripts/drive-springs.py](scripts/drive-springs.py) and [scripts/check-springs-a11y.py](scripts/check-springs-a11y.py): maximized, focuses the canvas and opens box 3, prints `probe: ready`, then checks every frame of each navigation transition it sees and prints how it ended. |
| `SMTH_OPEN_BENCH=<seconds>` (`springs`) | Opens a box and goes back every 700 ms, prints the CPU time per frame of the frames in which the page is on its way. `SMTH_CANVAS_BENCH=<seconds>` sends the boxes around every 700 ms instead, for the frames in which they move. `SMTH_SPRINGS_SHARED=0`: either without shared elements (nothing registered). |
| `SMTH_LIST_PROBE=1` (`long-list`) | For `scripts/drive-long-list.py`: opens a row (with `SMTH_OPEN_FAR=1` the page then goes on to a row that isn't built), prints `probe: ready`, and checks every frame of each navigation that follows. |
| `SMTH_ANIMATIONS=0` (`long-list`) | Turns GTK's animations off in this process (no setting is written). |
| `SMTH_RTL=1` | Starts right to left (`gtk::Widget::set_default_direction`); `SMTH_DRAG` mirrors its path. |
| `SMTH_SEED=<n>` | Fixes the random cards and choices, so different binaries and Pango builds run the same sequence. |
| `SMTH_SIZE_MODE=text` or `clip` | Starts `tiles-prototype` in that size mode (default: exact). |
| `SMTH_TEXT=fast` | Starts with `FastLabel` instead of `GtkLabel`. |

The scripted tours (`board`, `tabs`, `tiles-model`, `long-list`) run on
`gtk_smth_demos::tour` ([src/tour.rs](src/tour.rs)): steps keep their order and spacing, and
each check waits for its condition (an animation settled, a card landed; up to 15 s)
instead of looking at a fixed time, so a recording or a busy machine makes a tour longer
rather than failing it. The last line says how long the checks waited in all.

A locked screen stops frame callbacks, and a tour on the desktop opens windows there, so
tests, tours and benchmarks run in a headless GNOME Shell of their own.
[scripts/headless.sh](scripts/headless.sh) starts one (its own session bus, its own
Wayland display, `GSETTINGS_BACKEND=memory` and a throwaway `XDG_CONFIG_HOME`: nothing
shows on the desktop and no setting of it is read or written), runs a command in it and
stops it again; the exit status is the command's:

```bash
demos/scripts/headless.sh cargo test --workspace
demos/scripts/headless.sh env SMTH_SEED=7 SMTH_BENCH=6 target/release/tiles-prototype
demos/scripts/headless.sh env SMTH_LIST_TOUR=- target/release/long-list
demos/scripts/headless.sh env SMTH_COLUMNS_TOUR=- target/release/columns
demos/scripts/headless.sh env SMTH_SPRINGS_TOUR=- target/release/springs
demos/scripts/headless.sh env SMTH_BUILD=relm4 SMTH_TOUR=- target/release/declarative
demos/scripts/headless.sh -s 1920x1080 env SMTH_MAIL=- target/release/mail
```

Real input in the headless shell: its remote desktop interface
(`org.gnome.Mutter.RemoteDesktop`, on the session's bus) takes pointer motion, buttons and
keys, so GTK runs a real `gdk::Drag` (mutter's grab, its drag icon, Escape, drops on other
surfaces). [scripts/drive-board.py](scripts/drive-board.py) drives `board` that way with
`SMTH_BOARD_PROBE` (where the cards are, what the drag does): a drop into another column,
a cancel with Escape, a drop on the header bar and one outside the window, each checked
(`checks: N ok, M failed`, exit status 1 on a failure); with `a11y` it prints a column's
AT-SPI children while a drag hovers over it. (It ran on X11 as well, against
a headless shell started without `--no-x11`; `headless.sh` is Wayland only.) The scripts move
the pointer of the session they run in, so they run in the test session only and refuse
to start anywhere else (they look for `SMTH_TEST_SESSION`, which `headless.sh` sets to
its own display):

```bash
demos/scripts/headless.sh demos/scripts/drive-board.py target/release/board captures/real
```

[scripts/drive-dialog.py](scripts/drive-dialog.py) closes the gallery's details dialog
with real input through the headless shell's remote desktop: Escape, a click on its
close button, and on a bottom sheet (`SMTH_DIALOG=sheet`) a swipe down half way and
back (it opens again) and all the way. libadwaita takes a bottom sheet's swipe from a
finger on a touchscreen, or from the mouse when the sheet shows its drag handle (a
dialog hides it; the probe shows it); touchpad swipes don't move a bottom sheet. Works
with `SMTH_DIALOG=alert`, `SMTH_RTL=1` and `GSK_RENDERER=cairo`:

```sh
demos/scripts/headless.sh env SMTH_DIALOG=sheet demos/scripts/drive-dialog.py target/release/gallery
```

[scripts/drive-gallery.py](scripts/drive-gallery.py) swipes the gallery's detail page
back the same way (a touchpad scroll with a finger source, which libadwaita's navigation
view takes for its swipe gesture): half way and back and let go (the page and the shared
elements run back), then all the way (the photo lands in its tile). The gallery checks
every frame of both (the photo's progress is the page's, it is on the straight line
between its two places, it is drawn exactly once); the script checks how each ended and
exits with 1 if anything failed. `SMTH_RTL=1` swipes the other way:

```bash
demos/scripts/headless.sh demos/scripts/drive-gallery.py target/release/gallery
```

[scripts/drive-mail.py](scripts/drive-mail.py) does the same to an open message in
`mail` (run it the same way, with `target/release/mail`): the container transform
closes with the swipe, opens again when it is let go early, and closes into the row
when it is swiped all the way. Works with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` and
`GSK_RENDERER=cairo`.

[scripts/drive-springs.py](scripts/drive-springs.py) does the same to a box's page in
`springs` (`target/release/springs`): the page closes into the box on the canvas (a
`register_bounds` box) with the fingers, opens again when let go early, and lands in
the box when swiped all the way; the canvas leaves the box out in every frame the
layer draws it. Works with `SMTH_RTL=1` and `GSK_RENDERER=cairo`.

[scripts/check-springs-a11y.py](scripts/check-springs-a11y.py) checks what a screen
reader sees of the boxes of `springs`' canvas, over AT-SPI: the canvas, a group under
it, six buttons "Box 1" to "Box 6" inside it, and, after going back from box 3's page
with Alt+Left and with the back button pressed through AT-SPI, box 3 focused with the
canvas. Works with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1`, `SMTH_ANIMATIONS=0` and
`GSK_RENDERER=cairo`:

```sh
demos/scripts/headless.sh demos/scripts/check-springs-a11y.py target/release/springs
```

[scripts/drive-long-list.py](scripts/drive-long-list.py) swipes back the page of a row
of `long-list` (`SMTH_LIST_PROBE`): half way and back (the element returns to the
page), then all the way: the row's number lands in its row, or, with `SMTH_OPEN_FAR=1`,
leaves over the edge of the list towards a row that isn't built, in step with the
fingers in every frame. `SMTH_RETURN=reveal` scrolls the list to the row instead,
`SMTH_OPEN=row` swipes a row that opened as a container, `SMTH_GRID=1` the grid; also
with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` and `GSK_RENDERER=cairo`:

```bash
demos/scripts/headless.sh env SMTH_OPEN_FAR=1 demos/scripts/drive-long-list.py target/release/long-list
```

What it can't show: the compositor's own drag icon (a window capture doesn't contain it),
so how GNOME Shell's cancel animation and the card flying back look together needs a real
session.

A simulated low-end device (software rendering, half of one CPU core):

```bash
GSK_RENDERER=cairo systemd-run --user --scope -q -p CPUQuota=50% taskset -c 1 \
  env LD_LIBRARY_PATH=$PANGO target/release/tiles-prototype
```

## The shared-element benchmark

[scripts/bench-all.py](scripts/bench-all.py) runs every shared-element benchmark above in
one go, in interleaved rounds without and with shared elements, and prints one table:
CPU time per frame without, the difference with shared elements per round (min–max and
median), the budget from the [design](../shared-element-design.md#performance-budget-and-benchmark),
the verdict (below) and the frames a second on screen. Above the table it says what drew
the frames: the CPU and power profile, the 1-minute load average at the start and the end
of the run, the GPU the headless GNOME Shell renders on (from its log) and the GSK
renderer and device GTK picked (from `GSK_DEBUG=renderer`), and it flags software
rendering. Started anywhere, it builds the demos and runs itself through `headless.sh`,
so nothing shows on the desktop:

```sh
demos/scripts/bench-all.py                 # every case, GPU and Cairo, 3 rounds of 8 s: ~24 min
demos/scripts/bench-all.py --busy          # the same with a busy loop on every core
demos/scripts/bench-all.py --quick         # 1 round of 4 s: a smoke test (~5 min)
demos/scripts/bench-all.py --cases gallery,mail --renderers gpu --rounds 5
demos/scripts/bench-all.py --wait-idle     # wait (up to 10 min) for the machine to be idle first
demos/scripts/bench-all.py --list          # the cases and the runs behind them
python3 demos/scripts/test_bench_all.py    # unit tests of the verdict and the estimate
```

| Option | What |
|---|---|
| `--rounds N` | interleaved rounds (default 3; the order of the runs flips every round) |
| `--seconds N` | each run's benchmark length (default 8) |
| `--renderers gpu,cairo` | which renderers (default both); `gpu` is GTK's own choice |
| `--gpu-renderer vulkan\|gl` | force a GPU renderer for the `gpu` runs |
| `--cases LIST` | case names or prefixes: `gallery`, `mail`, `long-list`, `columns`, `springs`, `declarative`, … |
| `--busy` | a busy loop on every hardware thread while it measures; killed on any exit (signal handlers, and the kernel kills them if the script dies) |
| `--wait-idle [S]` | before measuring, wait until the 1-minute load average is below one per four hardware threads, for at most S seconds (default 600), then measure anyway |
| `--out DIR` | where `raw.tsv`, every run's output (`runs.log`) and `table.md` go (default `captures/bench/<date>-<time>/`) |
| `--no-build` | skip `cargo build --release -p gtk-smth-demos` |

The cases: the gallery with one and five elements (`SMTH_BENCH`, `SMTH_GALLERY_ELEMENTS`
0/1/5), its details dialog (`SMTH_DIALOG_BENCH`), `mail` (`SMTH_MAIL_SHARED=0` against
the container transform), `long-list` (`SMTH_OPEN=off` against `number` and `row`),
`columns`, `springs` (`SMTH_OPEN_BENCH`, `SMTH_*_SHARED=0`), and `declarative`'s photo,
album and dialog, where "without" is the Rust build and "with" the `.ui` or relm4 build
(budget: nothing more than Rust). A run that gives no numbers is tried three times; the
exit status is 1 if any still didn't. The environment is passed on (GTK's and Mesa's
variables, e.g. `MESA_VK_DEVICE_SELECT=<vendor>:<device>` for another Vulkan device).

The verdict for a case and renderer, with B the budget and one difference per round:

| Verdict | When |
|---|---|
| `within` | every round's difference is at most B |
| `**over**` | every round's difference is above B |
| `noisy` | some rounds above B and some not, and the rounds spread by more than B: max − min of "without", or of the difference. The run can't tell; measure again idle, or with more `--rounds` |
| `within` / `**over**` | some above and some not, the spread at most B: the median against B |

With one round (`--quick`) that round decides. `few frames (n)` in front of the verdict:
a run drew fewer than 30 frames that move (e.g. the gallery dialog with Cairo under load,
8–9 frames in 8 s), so its CPU time per frame isn't reliable. On screen shows `n/a` when a
run presented no two frames in a row: there is no interval to take a rate from. (The rate
isn't frames over the whole run, which would count the pauses between animations.)

Idle or not: an idle run (no `--busy`) that starts with a 1-minute load average above one
per four hardware threads gets a warning on stderr and in the table's header; other
programs then take CPU and the rounds spread more. `--wait-idle` waits for the load to fall
first. The time estimate is the runs times `--seconds` plus 2.2 s each (start, the
1.5 s before measuring, quitting; measured on the ThinkPad: 23–24 min for the full set);
each progress line shows the time left from the measured time a run.

On the development machine (a 2017 quad-core i7 with Intel HD Graphics 630 and an NVIDIA
GTX 1050 Ti) the headless session renders on the Intel GPU: GNOME Shell with GL on
`renderD128` (i915) and GTK with Vulkan on the HD 630, not in software. It reads 3–4 times
the CPU per frame of the ThinkPad because of the machine, so its tables are compared
within themselves. Choosing the NVIDIA GPU for GTK (`MESA_VK_DEVICE_SELECT=10de:1c8c`)
is far slower there (37 ms a frame: every frame crosses to the Intel GPU the shell
composites on), so the default is the right one.

## What the numbers say

Measured with these programs on Ubuntu 26.04 (GTK 4.22, libadwaita 1.9, HarfBuzz 12.3);
details are in [shaping-cache.md](../shaping-cache.md) and the fork's README.

- Re-laying out the card text at a new width: 114–126 µs with Ubuntu's Pango 1.57, 56–58
  µs with upstream `main`, 17–21 µs with the fork; ellipsized after two lines, 96–99,
  86–88 and 22 µs.
- `tiles-prototype` benchmark (34 cards, Exact mode, `GtkLabel`, GPU): 6.5–7.6 ms per frame
  with Pango 1.57, 4.3–4.9 ms with the fork; `FastLabel`, the lower bound for text, 2.9–3.0
  ms.
- With software rendering on half a core, the fork saves about 3 ms of CPU per frame (20.5
  → 17.8 ms). There `FastLabel` doesn't do better, so the rest of the frame is rendering,
  not text.
- That rest, measured (`SMTH_RENDER_PROFILE`): rendering is ~80% of the CPU per frame and
  the cards' blurred shadows ~75% of the rendering. Moving cards drawn from cached images
  take Exact mode from 15.3 to 13.8 ms of CPU per frame and Clip mode from 8.8 to 7.5 ms
  (on screen 32 → 35 and 52 → 55 fps); cards that resize still draw their shadows every
  frame. Details in [TODO.md](../TODO.md), "Findings from the software rendering split".

## AnimatedContainer as a container

What it does like a stock GTK container (compare `GtkFlowBox`, `GtkGrid`):

- **Size.** Height-for-width. The minimum width gives every child at least its minimum
  width in its cell for the column count, the natural width its natural width, and the
  height at a width is the layout's height there; rows grow so no child gets less than its
  minimum height. It works in a `GtkScrolledWindow`, a box, a window or a pane.
- **Items.** Every child is wrapped in an `AnimatedContainerItem`, like `GtkFlowBoxChild`.
  Methods take the app's widget or its item; `layout_children()` returns the app's widgets.
  API: `append`, `prepend`, `insert`, `insert_after`, `move_after`, `move_to`, `set_order`,
  `remove`, `remove_all`, `item_for`, `child_at_index`, `child_at_pos`, `scroll_to`,
  `layout_children_items`, and the selection and model API below.
- **Properties** (notify, `.ui` files, bindings, relm4 `#[watch]`): `layout` (the layout
  object, [below](#layouts); a `GridLayout` by default), `reorderable`, `size-mode`,
  `spring-damping-ratio`, `spring-mass`, `spring-stiffness`,
  `reorder-spring-damping-ratio`, `reorder-spring-mass`, `reorder-spring-stiffness`,
  `time-scale`, `selection-mode`, `activate-on-single-click`, `scale-fit`,
  `scale-xalign`, `scale-yalign`, `move-as-picture`; on each item
  `column-span`, `row-span`, `featured`, and `size-mode`, `scale-fit`, `move-as-picture`
  (each with a `*-set` flag) to move differently from its siblings. The layout's own settings (`columns`, spacing,
  ...) are properties of the layout object. In a `.ui` file a plain `<child>` is wrapped;
  a `SmthAnimatedContainerItem` child keeps its span:

  ```xml
  <object class="SmthAnimatedContainer">
    <property name="layout">
      <object class="SmthMasonryLayout">
        <property name="columns">3</property>
      </object>
    </property>
    <child><object class="GtkLabel"><property name="label">One cell</property></object></child>
    <child>
      <object class="SmthAnimatedContainerItem">
        <property name="column-span">2</property>
        <child><object class="GtkLabel"><property name="label">Two cells</property></object></child>
      </object>
    </child>
  </object>
  ```

  (Call `gtk_smth::init()` before building, so GtkBuilder knows the names.)
- **Accessibility.** The layout decides the roles; the tile layouts use `list` and
  `list-item`, with position in set and set size (`posinset` / `setsize` over AT-SPI), and
  the reorder shortcuts as `keyshortcuts`. Swapping to a layout with other roles changes
  them while shown (see [Layouts](#layouts)).
- **Keyboard.** Items are focusable (focus ring `animatedcontaineritem:focus-visible`, at the
  lowest style priority so themes override it); Enter or Space select the item and emit
  `child-activated`. Alt+Shift+arrows, Home and End emit `reorder(item, position) -> bool`: return true when
  the app moved the child in its own model (the demos do), otherwise the container moves
  it. The new position is announced (GTK ≥ 4.14) and scrolled into view.
- **Scrolling to focus.** When an item (or something in it) gets focus, the nearest
  scrollable ancestor scrolls to the item's final place, so this also works while it moves.
  A `GtkViewport` with `scroll-to-focus` off is respected.
- **Removal.** `remove` unparents the child at once, as stock containers do, so it can go
  elsewhere straight away; a picture of it fades and shrinks out while the others close
  the gap. Adding the same widget back mid-fade continues from the picture's state.
- **Hidden children** take no space and leave the accessibility tree; showing one grows it
  in like a new child.
- **Selection**, like `GtkFlowBox` (its rules, ported from GTK 4.22): properties
  `selection-mode` (`GtkSelectionMode`, default single) and `activate-on-single-click`
  (default true); `selected_children`, `select_child`, `unselect_child`, `select_all`,
  `unselect_all`; signals `selected-children-changed`, `child-activated`; keybinding
  signals `move-cursor`, `toggle-cursor-child`, `activate-cursor-child`, `select-all`,
  `unselect-all` with `GtkFlowBox`'s bindings; on the item `is_selected()`, `index()`,
  `:selected`, the accessible `selected` state; `multiselectable` on the container in
  multiple mode. A click selects (Ctrl toggles, Shift extends, a tap on a touchscreen adds)
  or activates; arrows, Home/End, Page Up/Down move the cursor where the layout says (by
  default left/right through the order, up/down to the nearest child on screen). Focus coming
  into the container lands on the selected child. The selection belongs to the items: it
  survives moves, reordering, animations and right to left; a removed child leaves it
  (signalled).
- **Rubber band** (multiple mode): a drag that nothing else claims draws the stock
  `rubberband` CSS node and selects the children it touches when let go (Shift adds, Ctrl
  toggles, Escape cancels). By area, like `GtkGridView`, because in Masonry and Featured
  the child order doesn't run along the rows (`GtkFlowBox` selects an order range). While
  dragged, the children it would select are `:active` and the container has the
  `rubberband-active` class; past the view's edge it scrolls. It runs in the bubble phase:
  an app's own drag on the children (to reorder) claims first if it uses the capture phase
  or sits on the item, as in the demos.
- **List models.** `bind_model(model, create_widget_func)` like `GtkFlowBox::bind_model`
  (`unbind_model()`, `model()`): the function makes each item's widget (return an
  `AnimatedContainerItem` to set its span, or bind its properties). `items-changed` animates:
  new items grow in, removed ones fade out, and an item removed and added again in the same
  change, or in the same main loop turn (`GListStore` has no move), keeps its widget and
  moves, with its selection and focus. While bound, `append`, `insert`, `remove`,
  `move_to` and the other mutators refuse. Keyboard reordering still emits `reorder`: with
  a bound `GListStore` and no handler that takes it, the container moves the item in the
  store; with another model the app does. `request_reorder(widget, position)` sends an
  app's own drag the same way. There is no `GtkSelectionModel`: the selection stays on the
  items as in `GtkFlowBox` (see the repository README for why).
- **Filter and sort functions**, like `GtkFlowBox`: `set_filter_func`,
  `unset_filter_func`, `invalidate_filter`, `set_sort_func`, `unset_sort_func`,
  `invalidate_sort`, and `AnimatedContainerItem::changed()` to re-check one child. Children
  filtered out fade and shrink away (the removal animation) and grow back in; they keep
  their selection, as in `GtkFlowBox`, but keyboard navigation, `select_all`, the rubber
  band and the accessibility tree skip them (position in the set counts shown children).
  New children go where the sort puts them. While a sort is set, `move_to`, `move_after`,
  `set_order` and unhandled `reorder`s are refused. With a bound model both are ignored
  with a warning, as in `GtkFlowBox`: use `GtkFilterListModel` / `GtkSortListModel`.
- **Spacing and padding.** Spacing is the layout's (the tile layouts' `row-spacing` and
  `column-spacing` animate when they change). The padding around the children is CSS:
  `animatedcontainer { padding: 12px; }` at the lowest priority, so an app or theme sets its
  own.
- **Drag to reorder** (`reorderable`, default off: no stock container reorders by
  itself, so an app opts in): a drag on a child past the drag threshold lifts it (style class `dragging`, a
  bigger shadow), it follows the pointer, and when it hovers over another child it takes
  that place through `reorder`, so a relm4 factory, a bound `GListStore` (also under a
  `GtkFilterListModel` or a `GtkSortListModel` without a sorter) or the container moves
  it. Past the view's edge it scrolls; it mirrors for right to left; Escape puts the
  child back; the drop settles with the reorder spring. A drag from a gap still draws the
  rubber band. Touch: a swipe scrolls, a long press then drag reorders (the scrolled
  window gives the drag up after a long press). Drags between containers use GTK's drag
  and drop (`GtkDragSource` / `GtkDropTarget`) with `begin_drop` on the receiving
  container (`board`, `tabs`).
- **Moving between containers.** A child removed from one `AnimatedContainer` and added to
  another in the same main loop turn (`move_child_to`, or `remove` and `append`), or a model
  item moved from one bound model to another (the same object), flies from where it was
  drawn, keeping its speed, above both containers through the `TransitionLayer` above them.
  From a plain GTK container: `Departure::remember(&widget)` before removing it; for a
  widget the app or a relm4 factory makes anew: `insert_from` / `arrive_with` with a
  `Departure::capture`d one. Reduced motion crossfades, animations off jump, another window
  or a container shown only later fades in.
- **Expensive children.** `size-mode` `scale` lays a moving child out once at its final size
  and scales it into its box (`scale-fit`, `scale-xalign`, `scale-yalign`), per container or
  per item; `move-as-picture` draws it as a texture while it moves.

## Layouts

The container animates whatever its layout decides. The layout is a GObject,
`AnimatedLayoutManager` ([src/layout_manager.rs](../gtk-smth/src/layout_manager.rs)), an abstract class
like `GtkLayoutManager`: an app subclasses it, or uses a built-in one, and sets it with the
container's `layout` property (`.ui` files and bindings work, relm4 `#[watch]`es it).
Setting another layout animates every child from where it is to its new place, also in
the middle of another animation. A layout object serves one container at a time.

What a layout answers (all but `allocate` and `measure` have defaults):

| Virtual method | What for | Default |
|---|---|---|
| `request_mode` | height-for-width, width-for-height or constant | height-for-width |
| `measure(children, orientation, for_size)` | minimum and natural size, either direction | — |
| `allocate(children, width, height)` | an `Arrangement`: one `ChildPlacement` per child (a box, a `ChildTransform`, an opacity, a drawing order), an arrangement key (when it changes, a resize animates instead of snapping), and optionally a scroll direction to snap in | — |
| `navigate(cx, from, step)` | keyboard: the child left/right/up/down, start/end, a page back/forward | left/right through the order (mirrored right to left), up/down to the nearest child on screen, a page along the main direction |
| `orientation` | the main direction: paging, scroll-to-focus margins | vertical |
| `accessible_role`, `child_accessible_role` | the container's and the children's roles | `list`, `list-item` |
| `features` | `LayoutFeatures`: `SELECTION`, `RUBBERBAND`, `REORDER`, `SPANS`, `LIST_SEMANTICS` (positions in the set) | all |
| `mirrors_itself` | the layout handles right to left (otherwise the container mirrors it) | false |
| `scroll_margins` | room kept around a child scrolled into view | none |
| `attached(container)`, `detached(container)` | install and remove what the layout needs on its container: event controllers (pointer tracking, shortcuts), signal handlers | nothing |
| `hides_child(item)` | the layout hides this child (a collapsed group): it fades away and leaves the layout, keyboard navigation and the accessibility tree, like a filtered-out child | false |
| `child_accessible_role_for(item)` | a role per child (a group header among tabs is a button) | `child_accessible_role` |
| `enter_rect(rect)`, `exit_rect(rect)` | where a new child starts, where a removed child's picture goes (clipped to a box animating there) | grow down from no height; shrink and fade |
| `reorder_target(cx)` | where a dragged or keyboard-moved child goes (`ReorderContext`: every child, final boxes, a drag's drawn box and pointer or a keyboard step) | the child under the pointer (not the one just swapped with); a step where `navigate` goes |
| `drag_position(cx)` | where a dragged child is drawn: kept on an axis or in an area, `Out` (dragged out: the drag ends, the container emits `drag-out`), or `Refuse` (can't be dragged) | where the pointer puts it |
| `snapshot_below(cx, snapshot)` | decorations under the children at their drawn places (`DecorationContext`): separators, a group's colour | nothing |
| `scroll_animated` | scrolling a child into view animates | false |
| `accessible_positions(items)` | each child's position in the set and the set's size for screen readers, or none (a group header outside the set of tabs) | every shown child counts (`default_accessible_positions`) |
| `motion()` | the layout's own timing (`LayoutMotion`: curves for changes, reorders and scrolling), used while the container's `layout-motion` is on; setting a spring or timed curve on the container turns that off | none: the container's spring or timed curve |
| `children_mask(cx)` | a mask over the scrolling children (edge fades), with `DecorationContext::visible`, `scroll_area` and `scrolled_out` | none |

A `ChildPlacement` can be **sticky** (`with_sticky(Sticky::start(orientation, inset))`,
`Sticky::end`, `.within(from, to)`, `.covering(margin)`): like CSS `position: sticky`,
the child stays at least `inset` from the visible edge of the view while it scrolls (inside
`within`, measured inside the container's padding). Scrolling doesn't animate it; a change
of its place or stickiness does, without a jump. A covering sticky child hides what
scrolls under it (clipped, not clickable there, scrolled out from under it when focused,
and kept out of a drag's way through `ReorderContext::scroll_area`). Pinned tabs and
section headers use it. `Arrangement::follows_scroll` asks for a redraw while the view
scrolls. The container can also hold **overlays** (`add_overlay`), widgets above the
children placed over the uncovered visible area, like `GtkOverlay` (the tab strip's
edge indicators), and take a child dragged in from outside (`begin_drop`, `drop_motion`,
`finish_drop`, `cancel_drop`): its place opens and follows the pointer, then it shows or
closes again. With a bound model (or a relm4 factory) the app adds the dropped child
itself, `finish_drop_with(|position| ...)`, and the new child takes over the place.

`LayoutChildren` hands the layout the children that take space (shown, not filtered out),
in order: their sizes (never measured below their minimum in the other direction), their
items (span, `featured`, `is_selected()`), and `scroll_extent(orientation)`, how much a
scrolling view shows (the container measures again when that changes). A layout calls
`layout_changed()` when its own settings change, `features_changed()` when its features or
roles do. `ChildTransform` has translation, rotation, scale, skew, a 3D tilt
(`rotation_x`/`rotation_y` with `perspective`) and a pivot (`origin_x`/`origin_y`, the
middle by default); `ChildTransform::from_affine` takes any 2D matrix. Every channel is
sprung, and clicks, drop targets and the rubber band hit the child as drawn.

A layout of its own, in short (the full one is the ring below):

```rust
mod imp {
    #[derive(Default)]
    pub struct Diagonal;

    #[glib::object_subclass]
    impl ObjectSubclass for Diagonal {
        const NAME: &'static str = "MyDiagonal";
        type Type = super::Diagonal;
        type ParentType = AnimatedLayoutManager;
    }
    impl ObjectImpl for Diagonal {}

    impl AnimatedLayoutManagerImpl for Diagonal {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }
        fn measure(&self, children: &LayoutChildren, _: gtk::Orientation, _: i32) -> (i32, i32) {
            let n = children.len() as i32;
            (100 + 40 * n, 100 + 40 * n)
        }
        fn allocate(&self, children: &LayoutChildren, _width: i32, _height: i32) -> Arrangement {
            Arrangement::new((0..children.len()).map(|k| {
                ChildPlacement::new(Rect::new(40.0 * k as f64, 40.0 * k as f64, 100.0, 100.0))
                    .with_transform(ChildTransform::rotated(5.0 * k as f64))
                    .with_opacity(1.0 - 0.1 * k as f64)
                    .with_z(-(k as i32)) // the first on top
            }).collect())
        }
        // No selection or spans; reordering only. Navigation and roles: the defaults.
        fn features(&self) -> LayoutFeatures {
            LayoutFeatures::REORDER
        }
    }
}

glib::wrapper! {
    pub struct Diagonal(ObjectSubclass<imp::Diagonal>) @extends AnimatedLayoutManager;
}

container.set_layout(glib::Object::new::<Diagonal>().upcast_ref::<AnimatedLayoutManager>());
```

(`set_layout` is the property setter, so it takes an `AnimatedLayoutManager`: pass
`layout.upcast_ref()`.)

### Built-in layouts

| Layout | What it does | Its settings |
|---|---|---|
| `GridLayout` | Cells in equal columns, all rows alike; children span cells (first fit) | `columns` (0: as many as fit, between `min-children-per-line` and `max-children-per-line`, like `GtkFlowBox`), `homogeneous` (no effect: rows are always alike), `row-spacing`, `column-spacing` |
| `ListLayout` | One child per row, full width; each row as tall as its child (`homogeneous`: all as tall as the tallest) | the same |
| `MasonryLayout` | Each child at its natural height in the shortest column (`homogeneous`: a packed grid) | the same |
| `FeaturedLayout` | Featured children large across the top, the rest in a grid below | the same |
| `FlowLayout` | `GtkFlowBox`'s allocation, ported line for line from GTK 4.22 ([src/flow.rs](../gtk-smth/src/flow.rs)): lines that each take their tallest child, aligned columns, horizontal or vertical, `halign`/`valign` of the container as item and line alignment; no spans | `orientation`, `homogeneous`, `min-children-per-line` (0), `max-children-per-line` (7), `row-spacing`, `column-spacing` (0), as `GtkFlowBox`; `children_per_line()` |
| `TabStripLayout` | A row of tabs, like `AdwTabBar`: tabs share the width between a minimum and a maximum (or by their natural widths), then the strip scrolls; pinned tabs (narrow, at the start); groups (`TabGroup`: a header, a colour line, collapse); closing with the pointer holds the widths until it leaves; drags stay on the row and pass groups as a whole; pinned tabs stay while the others scroll; edge fades; needs-attention marks and edge indicators; a live placeholder for a tab dragged in (`begin_drop`); libadwaita's timing (200 ms `ease`, 250 ms reorders); libadwaita's shortcuts; roles `tab-list`, `tab`, headers `button` (positions count tabs only). See the module docs | `spacing` (6), `min-tab-width` (120), `max-tab-width` (220), `expand-tabs`, `homogeneous`, `enabled-shortcuts` (`TabStripShortcuts`: one flag per shortcut as `AdwTabViewShortcuts`, all on; `add_shortcuts`, `remove_shortcuts`), `shortcuts` (all on or off), read-only `resize-frozen` (drag out: the container's `can-drag-out`); per child `set_tab_pinned`, `set_tab_group`, `set_group_header`, `set_tab_content`; `begin_drop`, `finish_drop`, `finish_drop_with`, `cancel_drop`; signal `close-request` |
| `PaneLayout` | Panes side by side, sharing the width; when the scrolling view is narrower than all of them at `min-pane-width`, a horizontal row of panes one view wide that snaps to a pane when scrolling stops. Roles `group`; reordering only | `min-pane-width` (320), `spacing` (12), read-only `narrow` |

The five tile layouts share `TileLayout` (`TileLayoutExt` has the setters, `columns_in_use()`
and `copy_settings_from()`); `TileLayoutKind::create()` makes one by kind. Grid keeps all rows
alike, as it always did, and Flow is there for lines sized on their own: that settles the
old open question of a non-homogeneous Grid.

`PaneLayout` needs a view that scrolls sideways (a `GtkScrolledWindow` whose horizontal
policy isn't `never`); without one it asks for the width of the panes side by side, as
any container asks for what it needs. Focusing something in a pane scrolls the row to it.
The switch between side by side and the row animates (its arrangement key changes); a
plain window resize snaps, like every layout.

### An app's own layout

[`src/bin/tiles-prototype/radial.rs`](src/bin/tiles-prototype/radial.rs) is the ring in
`tiles-prototype`'s drop-down, written outside the library with nothing but the public
interface: the cards stand on a ring seen from slightly above, each tilted (in 3D) to face
the middle, smaller, fainter and further back the further they are from the front. The
selected card turns to the front, so clicking or the arrow keys turn the ring, and turning
again mid-turn retargets. It uses `measure`, `allocate` (box, transform with perspective,
opacity, drawing order), `features` (selection and reordering, no rubber band or spans)
and the default navigation and roles. `SMTH_LAYOUTS=<file.mp4>` (with `SMTH_CAPTURE`)
records the container going through every layout, the ring turning included.

### Accessibility when the layout changes

GTK fixes a widget's accessible role once assistive technology may have seen it. The
container and its items therefore get a new accessible object with the new roles when a
layout with other roles comes in (the old one leaves, the new one arrives; checked over
AT-SPI). Accessible properties an app set on the container or an item itself, like a
label, can't be carried over (GTK has no getter): set them again on
`notify::accessible-role`. `accessible_role()` reports the new role once a screen reader
has asked for the object.

### Moving existing code over

| Before | Now |
|---|---|
| `layout-kind` property, `set_layout_kind(LayoutKind::Masonry)` | `layout` property: `container.set_layout(MasonryLayout::new().upcast_ref())`, or `TileLayoutKind::Masonry.create()` |
| `columns`, `min-children-per-line`, `max-children-per-line`, `homogeneous`, `row-spacing`, `column-spacing` on the container | the same properties on the tile layout (`TileLayoutExt`): `GridLayout::new().set_columns(3)`; for the current one, `container.layout().downcast::<TileLayout>()` |
| `container.columns_in_use()` | `tile_layout.columns_in_use()` |
| `.ui`: `<property name="layout-kind">masonry</property>` | `<property name="layout"><object class="ProtoMasonryLayout">…</object></property>` (now `SmthMasonryLayout`, see below) |
| Switching kinds and keeping `columns` and spacing | one layout object per kind, settings bound or copied (`copy_settings_from`), or keep one object and only change its settings |
| relm4: `#[watch] set_layout_kind: model.kind`, `#[watch] set_columns: model.columns` | `#[watch] set_layout: model.layout()`, where `layout()` returns the current layout object with its settings applied (see `tiles-relm4`) |
| `animated_layout::Rect` | still there (now `gtk_smth::Rect`) |

Nothing else changed: springs, retargeting, size modes, removal, selection, rubber band,
keyboard, drag, scroll-to-focus, model binding, filter and sort, right to left and hidden
children work as before with every layout, as far as its features allow.

### Moving to the library (0.1.0)

The prototype crate (`gtk-smth-prototype`, `prototype/`) became the library `gtk-smth`
and these demos. Behaviour is the same; names changed:

| Prototype | gtk-smth 0.1.0 |
|---|---|
| `gtk_smth_prototype::animated_layout::AnimatedLayout`, `...::AnimatedLayoutItem` | `gtk_smth::AnimatedContainer`, `gtk_smth::AnimatedContainerItem` |
| other paths (`layout_manager::`, `tile_layouts::`, `pane_layout::`, `layouts::`, `fast_label::`) | the crate root: `gtk_smth::GridLayout`, `gtk_smth::Arrangement`, ...; extension traits in `gtk_smth::prelude`, subclassing traits in `gtk_smth::subclass::prelude`, springs in `gtk_smth::spring` |
| `LayoutKind` | `TileLayoutKind` |
| `ChildLayout` (alias of `layouts::Item`) | `ChildLayout`, a struct of its own |
| GTypes `ProtoAnimatedLayout`, `ProtoAnimatedLayoutItem`, `ProtoAnimatedLayoutManager`, `ProtoTileLayout`, `ProtoGridLayout`, `ProtoListLayout`, `ProtoMasonryLayout`, `ProtoFeaturedLayout`, `ProtoFlowLayout`, `ProtoPaneLayout`, `ProtoFastLabel` (in `.ui` files) | `SmthAnimatedContainer`, `SmthAnimatedContainerItem`, `SmthAnimatedLayoutManager`, `SmthTileLayout`, `SmthGridLayout`, `SmthListLayout`, `SmthMasonryLayout`, `SmthFeaturedLayout`, `SmthFlowLayout`, `SmthPaneLayout`, `SmthFastLabel` |
| enums and flags `ProtoAnimatedLayoutSizeMode`, `ProtoLayoutKind`, `ProtoLayoutFeatures` | `SmthAnimatedContainerSizeMode`, `SmthTileLayoutKind`, `SmthLayoutFeatures` |
| CSS nodes `animatedlayout`, `animatedlayoutitem` | `animatedcontainer`, `animatedcontaineritem` |
| log domain `AnimatedLayout` | `AnimatedContainer` |
| relm4 support always built | the `relm4` cargo feature |
| calling each type's `static_type()` before GtkBuilder | `gtk_smth::init()` |
| `AnimatedLayout::script_*`, `child_at_slot`, `n_fading`, `avg_snapshot_ms` | still there for the demos and tests, hidden from the docs, not part of the API |
| `layouts::{compute, Config, PADDING, SPACING, ROW_HEIGHT}`, the flow and pane arithmetic | private (the libadwaita demo and the tests use `gtk_smth::__private`) |
| animations off only with `gtk-enable-animations` | also with `gtk-interface-reduced-motion` set to reduce (GTK ≥ 4.20): children go straight to their places |

`ListAnimator` has its own widget tests ([`gtk-smth/tests/list_animator.rs`](../gtk-smth/tests/list_animator.rs):
removal, insertion, moves by splice and by remove + insert, the selection and sections
passing through, rows arriving from and leaving out of view, scrolling during a move, rows
created mid-flight, filter and sort models, grid moves and reflow, keyboard focus on a moved
row, reduced motion) and a relm4 one ([`tests/relm4_list.rs`](tests/relm4_list.rs)).
[`tests/relm4_tabs.rs`](tests/relm4_tabs.rs) drops a tab into a `TabStripLayout` driven by
a relm4 `FactoryVecDeque` (`finish_drop_with`: the factory inserts the tab, which takes
over the placeholder's place).

Tests: `cargo test --workspace` runs the layout, spring, motion, keyboard-target and
rubber-band unit tests, `demos/tests/ring.rs` (the ring below in a real container) and
[`gtk-smth/tests/widget.rs`](../gtk-smth/tests/widget.rs), which drives the real widget (measure in a box and a window, a `.ui`
file, notify and bindings, keyboard reordering with and without a `reorder` handler, right
to left, removal and re-adding, hidden children; selection in every mode with clicks,
modifiers and keys, through moves, reordering, removal and right to left; the rubber band
with each modifier, cancelled, in right to left; model binding with inserts, removals,
splice moves, remove + insert moves, keyboard reordering into a `GListStore`, a handler
taking over, another model type, unbinding; filter and sort functions with selection,
keyboard, accessibility and the warnings with a model; `.ui` properties for
homogeneous, spacing and children per line; spacing animating; drag to reorder with the
threshold, Escape, a gap, right to left, a sort set and a bound store; swapping layouts
animates, one layout per container; a test layout with transforms, opacity, drawing order,
picking by the drawn shape and its own navigation; features turned off (selection, rubber
band, reordering); roles changing while shown and after leaving the window; `FlowLayout`
against a real `GtkFlowBox` at three widths, homogeneous or not; `PaneLayout` turning into
a row, scrolling to focus sideways, snapping and back; a `SpringAnimation` on a real frame
clock, retargeted, unmapped and dropped, and the same for a `TimedAnimation`; reduced
motion making the container crossfade and springs jump, effects still run; the container on
a linear timed curve, checked against the curve every frame; a 300 ms first frame for
`SpringAnimation`, `TimedAnimation` and the container, each also run with the guard off to
show the test would catch the jump; `gtk-smth/tests/list_animator.rs` does the same for
`ListAnimator`). The unit tests
also cover the default navigation, transforms (matrix round trip, pivots, mirroring), the
`GtkFlowBox` port, the pane arithmetic, the easing curves (exact ends, monotonic, against a
densely sampled Bézier, slopes), additive retargeting (no jump or jolt, on time, folding
after eight curves), switching between a spring and a timed curve, Material 3's values and
the animation clock with a simulated slow first frame. Every widget test also fails on any GTK warning
or critical. Clicks and rubber bands go through the same
code as the gestures (`script_click`, `script_rubberband_*`; GTK 4 can't synthesize
pointer events). It needs a display and skips itself without one.

## ListAnimator: a stock list view, animated

For long lists the widget stays a stock `GtkListView` or `GtkGridView`
([src/list_animator.rs](../gtk-smth/src/list_animator.rs)), so nothing of what GTK does
for lists is lost: widgets only for the rows near the view, recycled; scrolling;
selection with clicks, keys and the rubber band; sections; the accessibility tree.
`ListAnimator` sits around the scrolled window and makes model changes move, like
Android's `ItemAnimator` does for a `RecyclerView`:

- `set_child(scrolled_window)`, `set_list(list_view)`: the list view's model is wrapped
  in a pass-through `ListAnimatorModel` (list, selection and section model), so the
  animator hears of a change before the list view and notes where each item's row is
  drawn (and takes pictures of the rows). The factories must be
  `GtkSignalListItemFactory`s: their `bind`/`unbind` say which row shows which item.
- After the list view lays out again, each row whose item was drawn elsewhere glides
  there (a translation on GTK's own row widget, so its background, focus ring and click
  area move along); new rows fade in; removed rows fade out as pictures above the list;
  rows come into view from the edge they come from and leave as pictures; rows the list
  view creates while others move start mid-flight; a grid that changes its column count
  reflows.
- `set_spring`, `time-scale` (the demo's **Slow**), `is_animating`, `finish`. Reduced
  motion: fades only; animations off: nothing.

What it can't do, the benchmark against the stock list view, and whether a virtualized
`AnimatedContainer` is still needed: [TODO.md](../TODO.md#findings-from-animating-a-stock-list-view-listanimator).

## Status

The library is at 0.1.0 (see [CHANGELOG.md](../CHANGELOG.md)). `AnimatedContainer` covers
the stock container behaviour above, `GtkFlowBox`'s included, with any layout. What's left
is in [TODO.md](../TODO.md).

License: LGPL-2.1-or-later, like the rest of this repository.
