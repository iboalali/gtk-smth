# Prototype: animated layouts and Pango benchmarks

A tile demo that animates layout changes with springs, and three small Pango programs
that measure the cost of re-laying out text and check the
[Pango fork](https://github.com/iboalali/pango)'s shaping cache for correctness. They use
stock GTK 4, libadwaita and Pango through gtk-rs, so they run against either the system
Pango or the fork's build.

Written in Rust (edition 2024): gtk4-rs 0.11 (GTK ≥ 4.12), libadwaita-rs 0.9
(libadwaita ≥ 1.6) and relm4 0.11.

## Why a tile demo

The Pango fork exists for animated layouts. A grid of cards changes columns, a card grows,
another one is dragged into its place, and every card in between springs to its new
spot. While a card changes width its text re-wraps on every frame, the way it does on
macOS or in Jetpack Compose. Each of those frames gives every resizing `GtkLabel` a new
width, and stock Pango then itemizes and shapes the label's whole text again. The demo
makes that cost visible and measurable.

## The three apps

All three show the same 14 cards (34 after **+20**) with text, buttons and a size label,
and the same controls. They differ in how the animation is done.

| Binary | How layout changes animate |
|---|---|
| `tiles-libadwaita` | What an app can do with stock libadwaita today: the cards sit in a `gtk::Fixed`, each with four `AdwSpringAnimation`s (x, y, width, height). A change in the middle of an animation starts new springs from the current value and velocity. |
| `tiles-prototype` | `AnimatedLayout` ([src/animated_layout.rs](src/animated_layout.rs)), a container that owns the layout and animates every child that moves or resizes: one frame clock callback for the whole container, closed-form springs ([src/spring.rs](src/spring.rs)), position through the allocation transform. Child order is layout order and focus order; hidden children take no space; the layout mirrors for right-to-left. |
| `tiles-relm4` | The same as `tiles-prototype`, written as a [relm4](https://relm4.org) app: a `FactoryVecDeque` of card components (stock widgets only) inside an `AnimatedLayout` ([src/relm4_support.rs](src/relm4_support.rs) implements relm4's `FactoryView`). Shuffling and drag to reorder are plain factory operations. |

What to try:

- **Layout** drop-down: **Grid** (cards of 1–2 columns and rows), **List** (one per row),
  **Masonry** (each card at its text's natural height, in the shortest column),
  **Featured** (starred cards large across the top). Switch while cards are still moving:
  they turn towards the new target and keep their speed.
- Column count, **shuffle**, add one card or **+20**.
- On a card: **↔** wider or narrower, **↕** taller or shorter, **★** star, **✕** remove.
- **Drag a card** by its text or background. The others make room. Drag uses a spring
  defined like SwiftUI's `spring(duration: 0.4, bounce: 0.05)`; everything else uses a
  bouncier one (damping ratio 0.75).
- **Slow** runs animations at 20% speed, to watch the text re-wrap.
- **Fast text** swaps every card's `GtkLabel` for `FastLabel` (see below).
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

[src/fast_label.rs](src/fast_label.rs) is a measuring stick, not a widget to use. It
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

```bash
cd prototype
cargo build --release --bins --examples

# Against the system Pango
target/release/tiles-prototype

# Against the fork's Pango, no install needed
LD_LIBRARY_PATH=$PANGO target/release/tiles-prototype
LD_LIBRARY_PATH=$PANGO target/release/tiles-libadwaita
LD_LIBRARY_PATH=$PANGO target/release/tiles-relm4

LD_LIBRARY_PATH=$PANGO target/release/examples/pango_breakdown
LD_LIBRARY_PATH=$PANGO target/release/examples/pango_cache_check
```

To compare the two parts of the Pango change separately, switch one off with
`PANGO_SHAPE_CACHE=0` or `PANGO_ELLIPSIZE_REUSE=0`.

## Scripted runs

| Variable | Effect |
|---|---|
| `PROTO_BENCH=<seconds>` | Adds 20 cards (34 in total), then every 120 ms shuffles, resizes a card, or changes the column count or layout, so most changes land mid-animation. Prints the frame stats and quits. `tiles-prototype` also prints the time spent snapshotting the cards per frame. |
| `PROTO_DRAG=1` | Drags the first card along a path across the grid for 2.4 s, drops it, prints the stats and quits. |
| `PROTO_SHOWCASE=<file.mp4>` | Records a scripted ~13 s run (shuffle, resize, column changes, List, Masonry, Featured, back to Grid, drag and drop) into a video and quits; needs `ffmpeg`. Every painted frame is rendered inside the app onto a 60 fps timeline, so the video plays at real speed. Recording costs frame time: judge motion from the video and speed from `PROTO_BENCH`. |
| `PROTO_CAPTURE=<dir>` | With a bench or drag run, saves a few mid-animation frames as PNGs. |
| `PROTO_SEED=<n>` | Fixes the random cards and choices, so different binaries and Pango builds run the same sequence. |
| `PROTO_SIZE_MODE=text` or `clip` | Starts `tiles-prototype` in that size mode (default: exact). |
| `PROTO_TEXT=fast` | Starts with `FastLabel` instead of `GtkLabel`. |

A locked screen stops frame callbacks, so benchmarks run best in a headless GNOME Shell:

```bash
dbus-run-session sh -c '
  gnome-shell --headless --wayland --no-x11 --virtual-monitor 1280x800 --wayland-display demo-wl &
  sleep 3
  WAYLAND_DISPLAY=demo-wl PROTO_SEED=7 PROTO_BENCH=6 LD_LIBRARY_PATH=$PANGO target/release/tiles-prototype
  kill %1'
```

A simulated low-end device (software rendering, half of one CPU core):

```bash
GSK_RENDERER=cairo systemd-run --user --scope -q -p CPUQuota=50% taskset -c 1 \
  env LD_LIBRARY_PATH=$PANGO target/release/tiles-prototype
```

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

## Status

A research prototype, not a library: `AnimatedLayout` doesn't yet have everything a stock
GTK container has (GObject properties for `.ui` files, accessibility roles and keyboard
reordering, scrolling the focused child into view, full size measurement), and there is
no removal animation yet. What's left is in [TODO.md](../TODO.md).

License: LGPL-2.1-or-later, like the rest of this repository.
