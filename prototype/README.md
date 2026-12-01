# Layout animation prototype

A tile grid demo in Rust (gtk4-rs 0.11 + libadwaita-rs 0.9), built twice from the same code:

| Binary | How layout changes animate |
|---|---|
| `tiles-libadwaita` | Stock libadwaita, the way an app can do it today: tiles in a `gtk::Fixed`, one `AdwSpringAnimation` per tile edge (x, y, width, height). A retarget starts a new spring from the current value with the old spring's velocity. Size changes are real (`set_size_request`), so each frame re-lays out every moving tile. |
| `tiles-prototype` | `AnimatedGrid` ([src/animated_grid.rs](src/animated_grid.rs)): one tick callback for the whole grid, four closed-form springs per tile ([src/spring.rs](src/spring.rs)), position through the allocation transform. Size mode, default **Reflow text**: the real width changes every 12 px so text re-wraps while the height stays on a rounded clip; **Clip** draws the size as a clip only; **Reflow all** resizes for real every frame. |

Tiles, controls, packing, spring settings (damping 0.75, mass 1, stiffness 300) and frame
stats are identical in both ([src/demo.rs](src/demo.rs)).

## Run

```bash
cargo run --release --bin tiles-libadwaita
cargo run --release --bin tiles-prototype
```

- Header: column count, shuffle, add a tile, add 20 tiles, **Slow** (20% speed), and in the
  prototype the size mode (Reflow text / Clip / Reflow all).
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
  frame from the start of the update phase to the end of painting, wall clock).

## Benchmark

`PROTO_BENCH=<seconds>` adds 20 tiles (34 in total), then every 120 ms shuffles, resizes a
random tile or changes the column count, so most changes land mid-animation. It prints the
stats and quits. `PROTO_CAPTURE=<dir>` also saves four mid-animation frames as PNGs, and
`PROTO_SIZE_MODE=clip` or `all` starts the prototype in that size mode (default: reflow text).
The prototype's bench output also shows the time spent snapshotting the tiles per frame.

`PROTO_DRAG=1` instead drags the first tile along a path across the grid for 2.4 s, drops
it, prints the stats and quits (with `PROTO_CAPTURE`, it saves frames during the drag).

`PROTO_SHOWCASE=<file.mp4>` records a scripted ~11 s run into a video (shuffle, resize,
two shuffles 150 ms apart, column changes, drag and drop) and quits. Every painted frame is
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
