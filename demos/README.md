# gtk-smth demos

The demo apps of the [gtk-smth library](../gtk-smth/) (crate `gtk-smth-demos`, in the
repository's Cargo workspace), and three small Pango programs that measure the cost of
re-laying out text and check the [Pango fork](https://github.com/iboalali/pango)'s
shaping cache. Written in Rust with gtk4-rs 0.11, libadwaita-rs 0.9 and relm4 0.11.

More here:

- [docs/guide.md](../docs/guide.md): how to use the library in an app, part by part.
- [testing.md](testing.md): the variables that turn each demo into a benchmark, a
  recorded tour or a check; the headless session; the scripts that drive the demos with
  real input; what the tests cover.
- [benchmarks.md](benchmarks.md): the shared-element benchmark script and what the
  benchmarks measured.
- How the library's pieces work: [docs/animated-container.md](../docs/animated-container.md)
  (the container, layouts, `ListAnimator`), [docs/shared-elements.md](../docs/shared-elements.md),
  [docs/drag-and-drop.md](../docs/drag-and-drop.md). How an app depends on it: the
  [repository README](../README.md#using-it-in-an-app).

## The demos

| Binary | What it shows |
|---|---|
| `tiles-libadwaita` | The baseline: cards in a `gtk::Fixed`, each moved by four stock `AdwSpringAnimation`s. |
| `tiles-prototype` | The same cards in an `AnimatedContainer`: every layout (Grid, List, Masonry, Featured, Flow, and a ring the demo writes itself), selection, rubber band, drag to reorder, filter, sort, size modes. |
| `tiles-relm4` | The same as a relm4 app: a `FactoryVecDeque` of card components in an `AnimatedContainer`. |
| `tiles-model` | The same driven by a `gio::ListStore` through `bind_model`, with a filter and sort model. |
| `panes` | `PaneLayout`: panes side by side that become a snap-scrolling row when the view is too narrow. |
| `tabs` | `TabStripLayout`: a browser-like tab strip with pinned tabs, groups, attention marks, and tabs dragged between windows or torn off. `SMTH_TABS_MODEL=1` binds it to a `GListStore`. |
| `board` | Cards flying between three columns under a `TransitionLayer`, by button, keyboard or drag and drop, also into a second window, and into and out of a Backlog that is a stock `GtkListView` with a `ListAnimator`. `SMTH_BOARD_MODEL=1` binds the columns to models. |
| `expensive` | Long documents in a grid, moved Exact, reflowed, clipped, scaled or as pictures, with the CPU time per frame shown. |
| `gallery` | Shared elements: a photo grid and a detail page in an `AdwNavigationView`, with swipe back, slow photos and a details dialog. `SMTH_GALLERY_STACK=1` uses a `GtkStack` and lets the photo be dragged down to close. |
| `mail` | Container transforms: a mail row or the Compose button opens into a page. `SMTH_MAIL_EXPLICIT=1` runs it without a navigation view. |
| `split` | A list and a detail pane side by side: a row opens into the pane (a click, or Enter or Space on the focused row) with its parts flying to the pane's header, and another row while one is open closes the pane into its row as the new one opens. |
| `long-list` | 5000 rows in a stock `GtkListView` or `GtkGridView`, animated by `ListAnimator`; rows open into pages and fly back to where their row is now. |
| `controls` | Stock widgets in one window for the agent's actions (`gtk-smth-agent`): buttons, a disabled one, toggles, a switch, a slider, a spin button, an entry, a text view, an expander, a revealer, a drop-down, a menu, a tree list, a canvas with its own gesture and a long scrolled column. `SMTH_RTL=1` lays it out right to left. |
| `agent-cases` | The cases a real-app test of the agent found, in one window for `demos/tests/agent/cases.rs`: an `AdwDialog`, a modal window, a menu button whose popover holds a hidden label, a button with a label at opacity 0, a custom search field (a bare `GtkText`), an entry that sends on Enter from its own key controller, a label rebuilt after a click, a label that changes 1.2 s after a click, a spinner and a boxed list. |
| `columns` | Shared elements in a sortable `GtkColumnView` of 3000 files. |
| `springs` | Springs on a cairo canvas (boxes that open into pages through `register_bounds`, a springy zoom) and a page plotting every easing curve. |
| `declarative` | One photo app built three ways, the same on screen: a `.ui` template (`SMTH_BUILD=ui`, the default), relm4 (`relm4`) and plain Rust (`rust`). |

In the tile demos, try:

- the **Layout** drop-down, the column count, **shuffle** and **+20**; switch while the
  cards still move, and they turn towards the new target keeping their speed
- on a card: **↔**, **↕**, **★**, and **✕** (then **Undo** in the toast)
- **dragging a card** (Escape puts it back; a drag from a gap draws a rubber band)
- **filter** and **sort**
- selecting with clicks, Ctrl, Shift and the arrow keys; **Alt+Shift+arrows** moves the
  focused card
- the **⋮** menu: homogeneous, spacing, children per line, right to left, hidden tiles
- the size mode in `tiles-prototype`: **Exact** re-wraps text every frame (the cost the
  Pango fork lowers), **Reflow text** and **Clip** are cheaper
- **Slow** (20% speed) and **Fast text**, which swaps every label for `FastLabel`, a
  measuring stick for text cost, not a widget to use

The bottom bar shows fps, dropped frames and the CPU time per frame while something
moves.

## The Pango programs

| Example | What it does |
|---|---|
| [`pango_cost`](examples/pango_cost.rs) | Microseconds for the steps of re-wrapping one card's text at a new width. |
| [`pango_breakdown`](examples/pango_breakdown.rs) | Splits a re-layout into itemizing, shaping and line breaking, and times a `GtkLabel` at a width it has measured before and at a new one. |
| [`pango_cache_check`](examples/pango_cache_check.rs) | Correctness check for the fork: one layout re-used across 95 widths, compared glyph by glyph and extent by extent (ink and logical, of the layout and each line, run and cluster) with a fresh layout, over 12 scripts and six scenarios (copies of the layout among them). Exits non-zero on any difference. |

They print the Pango version they loaded: the fork reports 1.59.0.

## Run

From the repository root (the workspace puts everything in `target/` there):

```bash
cargo build --release --workspace --bins --examples
target/release/gallery

# Against the fork's Pango (build it first, see its README), no install needed
LD_LIBRARY_PATH=/path/to/pango/build/pango target/release/tiles-prototype
LD_LIBRARY_PATH=/path/to/pango/build/pango target/release/examples/pango_cache_check
```

`PANGO_SHAPE_CACHE=0` or `PANGO_ELLIPSIZE_REUSE=0` switches off one part of the fork's
change, to compare them.

Tests, tours and benchmarks run in a headless GNOME Shell of their own, never on the
desktop: [scripts/headless.sh](scripts/headless.sh) starts one, runs the command in it and
stops it again.

```bash
demos/scripts/headless.sh cargo test --workspace
demos/scripts/headless.sh env SMTH_TOUR=- target/release/declarative
demos/scripts/bench-all.py --quick
```

What each variable does is in [testing.md](testing.md).

License: LGPL-2.1-or-later, like the rest of this repository.
