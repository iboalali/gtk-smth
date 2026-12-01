# Layout animation prototype

A tile demo in Rust (gtk4-rs 0.11 + libadwaita-rs 0.9 + relm4 0.11), built three times:

| Binary | How layout changes animate |
|---|---|
| `tiles-libadwaita` | Stock libadwaita, the way an app can do it today: tiles in a `gtk::Fixed`, one `AdwSpringAnimation` per tile edge (x, y, width, height). A retarget starts a new spring from the current value with the old spring's velocity. Size changes are real (`set_size_request`), so each frame re-lays out every moving tile. |
| `tiles-relm4` | The same demo as a **relm4** app ([src/bin/tiles-relm4.rs](src/bin/tiles-relm4.rs)): a `FactoryVecDeque` of tile components (stock widgets only) inside an `AnimatedLayout`. See [relm4](#relm4) below. |
| `tiles-prototype` | `AnimatedLayout` ([src/animated_layout.rs](src/animated_layout.rs)): a container that owns its layout (kind, columns, a span per child) and animates every child that changes place. Child order is layout order and GTK sibling order (so keyboard focus follows the screen); hidden children take no space; the layout mirrors for right-to-left. One tick callback for the whole container, four closed-form springs per tile ([src/spring.rs](src/spring.rs)), position through the allocation transform. Size mode, default **Exact**: every moving tile is laid out at its exact in-between size every frame, like Compose, so nothing jumps when it settles. **Reflow text** changes the real width in 12 px steps with the height on a rounded clip, and **Clip** draws the size as a clip only; both are cheaper, but lay the tile out bigger than what's visible, so right- and bottom-aligned content snaps into place on the settle frame. |

Tiles, controls, layouts ([src/layouts.rs](src/layouts.rs)), spring settings (damping 0.75,
mass 1, stiffness 300) and frame stats are identical in both ([src/demo.rs](src/demo.rs)).

Tile text is stock `gtk::Label` by default. **`FastLabel`** ([src/fast_label.rs](src/fast_label.rs))
can be switched on (**Fast text**) for comparison, but it is a measuring stick only: it lacks
most of `GtkLabel` (RTL, full line breaking, selection, markup), and these widgets have to
match stock GTK in functionality. `FastLabel` shapes its text once and re-wraps with arithmetic, like Android's
`PrecomputedText`; `gtk::Label` makes Pango re-shape the whole text at every new width.
[examples/pango_cost.rs](examples/pango_cost.rs) measures the difference
(`cargo run --release --example pango_cost`), and
[examples/pango_breakdown.rs](examples/pango_breakdown.rs) splits a re-layout into its stages
(see [shaping-cache.md](../shaping-cache.md)), and
[examples/pango_cache_check.rs](examples/pango_cache_check.rs) checks a patched Pango's
shaping cache against fresh layouts.

## Run

```bash
cargo run --release --bin tiles-libadwaita
cargo run --release --bin tiles-prototype
```

- Header: **layout** (Grid, List, Masonry, Featured), column count, shuffle, add a tile,
  add 20 tiles, **Fast text**, **Slow** (20% speed), and in the prototype the size mode
  (Exact / Reflow text / Clip).
- Layouts: **Grid** packs tiles of 1–2 columns and rows into homogeneous cells. **List**
  puts one tile per row, full width. **Masonry** gives each tile its content's natural
  height and drops it into the shortest column. **Featured** puts the starred tiles (or the
  first tile) large across the top and the rest in a grid below; starring a tile in this
  layout moves it up. Switching layouts mid-animation retargets like any other change, and
  drag to reorder works in all of them.
- Each tile: **↔** wider/narrower, **↕** taller/shorter, ★ toggle, ✕ remove. Press again
  before the tiles settle to retarget mid-animation.
- **Drag a tile** (from its text or background; presses on its buttons stay with the
  buttons) to move it. It follows the pointer and gets a shadow. When the pointer is over
  another tile's slot, the dragged tile takes that place and the others move to make room.
  On release it settles into its slot.
- Drag uses its own spring: **400 ms, bounce 0.05**, defined like SwiftUI's
  `spring(duration: 0.4, bounce: 0.05)` (stiffness (2π/0.4)² ≈ 247, damping ratio 0.95).
  It is a spring rather than a 400 ms curve so tiles still retarget smoothly when the
  pointer keeps moving. Buttons, shuffle and column changes keep the bouncier default
  spring (damping ratio 0.75).
- Bottom bar: frame stats while something animates (fps, frames, dropped frames, ms per
  frame from the start of the update phase to the end of painting, wall clock, and the
  CPU time the GTK thread spent in those frames, which stays comparable when other
  programs load the machine).

## relm4

`tiles-relm4` checks that `AnimatedLayout` works as a relm4 factory parent
([src/relm4_support.rs](src/relm4_support.rs) implements `FactoryView`):

- The factory order is the layout order. `guard.swap`, `guard.move_to`, `push_back` and
  `remove` go through `factory_move_after` / `factory_insert_after` / `factory_remove`, and
  every tile that changes place animates. Shuffle and drag to reorder are plain factory
  operations in the app's `update`.
- The factory *position* is the child's `ChildLayout` (span, featured), like `GridPosition`
  for `gtk::Grid`. relm4 only re-sends positions when the order changes, so a tile that
  changes its own span (↔ ↕ ★) calls `set_child_layout` on its root in `update_with_view`.
- Layout kind and column count are `#[watch]`ed container properties; the header controls
  follow the model with `#[block_signal]`.

Found on the way: relm4's `Position` trait has a blanket impl for every type, so
`.position(...)` on an iterator resolves to it in a file that imports `Position`; use
`Iterator::position(...)`.

## Benchmark

`PROTO_BENCH=<seconds>` adds 20 tiles (34 in total), then every 120 ms shuffles, resizes a
random tile, or alternately changes the column count or the layout, so most changes land
mid-animation. It prints the
stats and quits. `PROTO_CAPTURE=<dir>` also saves four mid-animation frames as PNGs, and
`PROTO_SIZE_MODE=text` or `clip` starts the prototype in that size mode (default: exact),
and `PROTO_TEXT=fast` switches the tile text to `FastLabel` (default: `gtk::Label`).
The prototype's bench output also shows the time spent snapshotting the tiles per frame.

`PROTO_DRAG=1` instead drags the first tile along a path across the grid for 2.4 s, drops
it, prints the stats and quits (with `PROTO_CAPTURE`, it saves frames during the drag).

`PROTO_SHOWCASE=<file.mp4>` records a scripted ~16 s run into a video (shuffle, resize,
two shuffles 150 ms apart, column changes, List, Masonry, Featured, back to Grid, drag and
drop) and quits. `tiles-relm4` supports `PROTO_SHOWCASE` too (driven by app messages). Every painted frame is
rendered inside the app and piped to ffmpeg on a 60 fps timeline, so the video plays at
real speed. Capturing costs frame time, so judge motion from the video and performance from
the benchmarks. `PROTO_SEED=<n>` fixes the random tiles and choices, so both binaries record
the same run:

```bash
PROTO_SEED=7 PROTO_SHOWCASE=libadwaita.mp4 target/release/tiles-libadwaita
PROTO_SEED=7 PROTO_SHOWCASE=prototype.mp4 target/release/tiles-prototype
ffmpeg -i libadwaita.mp4 -i prototype.mp4 -filter_complex hstack side-by-side.mp4
```

A locked screen stops frame callbacks, so run it in a headless GNOME Shell:

```bash
dbus-run-session sh -c '
  gnome-shell --headless --wayland --no-x11 --virtual-monitor 1280x800 --wayland-display proto-wl &
  sleep 3
  WAYLAND_DISPLAY=proto-wl PROTO_BENCH=6 target/release/tiles-prototype
  kill %1'
```

Simulated low-end device: software rendering plus a CPU cap on one core:

```bash
GSK_RENDERER=cairo systemd-run --user --scope -q -p CPUQuota=25% taskset -c 0 target/release/tiles-prototype
```

Results are in the [project README](../README.md#prototype-results).
