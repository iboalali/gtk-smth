# gtk-smth

Smooth GTK: animation and performance work for GTK4 / libadwaita / relm4 apps. A Cargo
workspace: the library in `gtk-smth/` (crate `gtk-smth`), the demo apps, Pango benchmarks
and scripted runs in `demos/` (crate `gtk-smth-demos`). How to use it is in `README.md`, the
research and prototype measurements in `research.md`, the guides in `docs/`
(container and layouts, drag and drop, moving code from the prototype), the Pango shaping cache in `shaping-cache.md` and `pango-patches/`, what's left in `TODO.md` (open items only; finished items and findings go to `findings.md`),
changes per version in `CHANGELOG.md`, the shared-element user guide in
`docs/shared-elements.md` (keep it in step with the API).

## Rules

- **Match stock widgets.** This is meant to become the base of real desktop apps, so
  anything built here (e.g. `AnimatedContainer`) must match the stock GTK widgets in
  functionality. No shortcuts that drop features; tools like `FastLabel` are measuring
  sticks only.
- **The Pango fork** is [iboalali/pango](https://github.com/iboalali/pango), branch
  `shape-cache` (working copy `~/Documents/projects/pango`, remote `fork`). New Pango
  benchmark numbers go into its README's "Numbers" section as well as `shaping-cache.md`.
- **No merge request to GNOME/pango.** Once the open items are done, the maintainer posts
  a short hand-written note upstream pointing to the fork, disclosing AI assistance.
  Collect facts for it if asked; don't draft it as a finished comment.
- **Commit identity:** `Ibrahim Al-Alali <iboalali@gmail.com>` (set in this repo's local
  git config), here and in the Pango fork.
- **Screenshots and recordings** go to `captures/` (ignored by git), never committed.

## Working on the code

- Rust lives in `~/.cargo/bin`; add it to `PATH` if `cargo` isn't found. Run cargo from the
  repository root; binaries land in `target/release/` there.
- `cargo clippy --workspace --all-targets` and the same with `--features gtk-smth/relm4`
  stay at zero warnings; `RUSTDOCFLAGS="-D warnings" cargo doc -p gtk-smth --no-deps
  --features relm4` stays clean (every public item documented, no broken links).
- `cargo test --workspace` covers the springs, the timed curves and the animation clock,
  the layouts, the motion presets, the `AnimatedContainer` widget, springs and timed curves
  on a frame clock, reduced motion and slow first frames (`gtk-smth/tests/widget.rs`),
  `ListAnimator` on real list and grid views (`gtk-smth/tests/list_animator.rs`), items
  flying into and out of them (to and from an `AnimatedContainer` and another list, sent
  on mid-flight, into a container shown in the same turn and back, to rows not built or scrolled away, the opt-outs, a drop, reduced motion
  and off, drawn once in every frame; `gtk-smth/tests/list_moves.rs`), drops with a live
  gap over them, and the gap's row from a stand-in factory of the animator's own
  (`gtk-smth/tests/list_drop.rs`), how a row flying in is sized and drawn
  (each size mode, a picture, `content-fade`, each item's own options, every frame;
  `gtk-smth/tests/list_sizes.rs`),
  `TabStripLayout` in a real container (joined tabs, never drawn apart in any frame, with and without a bound model, multiple selection, a selection dragged across pinned tabs and groups as in Chrome, every frame, a tab dragged before a group right after the pinned tabs, several tabs dropped in), its window-wide shortcuts one by one with real keys from the headless shell, and Escape ending its drag, a column's and a rubber band with the focus outside them (`gtk-smth/tests/tab_strip.rs`), the scale size
  mode, pictures while moving, children flying between containers and the receiver's
  opt-out (`accept-arrivals`, `Departure::forget`), into a container shown in the same turn and back mid-flight, drag out of every built-in layout
  (the container's `can-drag-out`, left to right and right to left, kept across layout
  swaps) and drop in with a live placeholder hidden from screen readers, with and without
  a bound model, and a cancelled drag flying back (`DragReturn`, reduced motion and off,
  over another window, a drop on nothing) (`gtk-smth/tests/moves.rs`), the speed kept
  on screen when a child is sent between places drawn at different scales (containers
  and lists, mid-flight, a resize, right to left, scrolled;
  `gtk-smth/tests/scaled_moves.rs`), children scaled while they move drawn from a
  texture of their drawing, close to the live drawing, new content in the frame it comes
  (live there in a layout change: it comes with a new size, or another child's does; a
  render inside a frame never from a child's stale drawing), live at rest, with the GPU
  and the Cairo renderer (with Cairo rendered between frames when there is time, inside a frame only after
  waiting and not in a layout change, a texture rendered in several bands the same
  bytes as one drawn in one, and
  drawn live a card's blurred shadows come from images, as close as drawn live;
  `gtk-smth/tests/scaled_text.rs`),
  a child's
  content crossfading while it moves (`content-fade` in each size and fade mode, new
  content twice while it moves as a picture, a resize mid-crossfade, `crossfade_content`
  at rest and from the child's own allocation, reduced motion and off, a child hidden,
  removed, shown again, sent to another container or into a list mid-crossfade, a hidden
  child shown again never leaving a blank frame, in every frame; read from
  the opacities, the render nodes and the pixels; `gtk-smth/tests/content_fade.rs`), the
  demo's ring layout (`demos/tests/ring.rs`), `ListAnimator` on relm4's
  `TypedListView`, with a drop's live gap (`demos/tests/relm4_list.rs`) and a drop into a tab strip driven by a
  relm4 factory (`demos/tests/relm4_tabs.rs`) and a card moved between two relm4 factories
  (`demos/tests/relm4_moves.rs`), the agent's socket, tree, ids and `wait` on the demos, its pictures against the screen cast with the GPU and Cairo renderers, their marks, crops, popovers, pictures during flights and the frame pacing with them, and its actions on stock widgets, tab strips and board columns, left to right and right to left, mid-animation, through the Python client and against real keys, and the cases from a real-app test on the `agent-cases` demo (a blinking caret settling, modal dialogs, windows and popovers making what's behind them inert, names next to open popovers, key controllers, rebuilt widgets, a bare `GtkText`, picture tags, `act` with `until`), and its real input (clicks of every button, double clicks, long presses, taps, touch and touchpad swipes, scrolling, drags out of columns and windows, rubber bands, keys to an app's key controller, typing through the input method) against the same actions done in the app, and through the portal up to the owner's dialog
  (`demos/tests/agent.rs`, `demos/tests/agent/picture.rs`, `demos/tests/agent/act.rs`, `demos/tests/agent/cases.rs`, `demos/tests/agent/real.rs`; scale 2 only in a `headless.sh -s 2560x1600` session), the MCP server `gtk-smth-mcp` over its stdio, its protocol alone (`gtk-smth-agent/tests/mcp_protocol.rs`) and against the demos: every tool, apps that quit mid-call, launch and attach, several apps at once (`demos/tests/agent_mcp.rs`), and its hidden sessions (real input at scales 1 and 2, left to right and right to left, two at once, how they end and leave nothing, the owner's look, the viewer where `mutter-devkit` is installed, the Python client; `demos/tests/agent_hidden.rs`), and moving children drawn from cached images with the
  Cairo renderer, live again when they change, and shared element flights drawn the
  cheaper way with it, their shadow mixed from the renderer's drawings kept from frame
  to frame (`gtk-smth/tests/raster_cache.rs`; against GSK's live drawing at scales 1 and
  2, many sizes, radii and places between pixels, in `gtk-smth/src/software.rs`), and
  shared element transitions across a `GtkStack` and a `GtkRevealer` (drawn in the
  source's box in the first frame, the hole at the source, no layout on the way,
  interruption with speed, seeking and cancelling, targets that are late, sizeless or
  postponed, pictures kept while the content is the same and text flown from a warm
  picture only, keys, reduced motion and off, and the container transform, read from
  the render nodes the layer draws: the scrim, the shadow, the rounded box, both
  contents with their scale and opacity for every fade and fit mode, the way back, a
  turn in the middle and one before the open end showed, Material's curve, its
  properties and `.ui`;
  `gtk-smth/tests/shared.rs`; its maths by value in
  `gtk-smth/src/container_transform.rs`), popups inside a flying element (a text
  view's touch caret from a real click with `GTK_DEBUG=touch-ui`, an open popover)
  see-through on the way, also those made or shown on the way (a popover, a tap's
  caret), and as they were after, and a source recorded right after a change that
  queued its layout, in the same turn (`gtk-smth/tests/shared_popups.rs`) and
  following a real `AdwNavigationView` (the progress is the page's in every frame, a
  turn, a postponed target, a third page mid-flight, right to left, a collapsed split
  view, the self-check, a container transform that opens with the page and, when it is
  the whole page, takes the place of the slide, and what the follower assumes about
  libadwaita; `demos/tests/shared_nav.rs`; with the Cairo renderer, the page under a
  whole-page transform's scrim drawn with its cards' blurred shadows from images, the
  same bytes as GSK's own drawing, opening and closing, and the transform's own shadow
  mixed from kept drawings within 8 of 255 of it;
  `demos/tests/shared_nav_cairo.rs`; the page under the scrim drawn without what the
  box covers whole, and with Cairo the box's own colour without what its opaque page
  covers, the same bytes in every frame, GPU and Cairo, right to left, at
  scale 2 with a 2560 × 1600 headless monitor; `demos/tests/shared_nav_occlusion.rs`),
  and shared elements in the rows of a
  stock list view and grid view and in an `AnimatedContainer` (back to a row that was
  scrolled, isn't built, was removed or sorted away, or whose widget got another item
  mid-flight, every answer of `resolve`, a `Reveal` scroll done between two frames;
  `gtk-smth/tests/shared_lists.rs`), between a list and a detail pane in a
  `GtkPaned` (parts drawn above the container transform they are inside and cut off
  by its box, whatever order they began in; an opening box above a closing one; the
  pane the source of its old key and the target of its new one in one transition,
  nothing held back, the closing pane drawn from what it showed at the click with
  holes where its parts flew from; the empty pane drawn under the box that opens from
  it and the one that closes to it, every frame, right to left, reduced motion, another
  item clicked mid-way and a pane opened again while it closes; a title flown as a container transform of its
  own at a legible scale; the open item's row a gap of its size with `leave-gap`, drawn
  again when the pane has closed into it, switching and switching again mid-way, right
  to left, the rest the same bytes; `gtk-smth/tests/shared_split.rs`; the `split`
  demo's own window opened, switched and opened again with real keys and a real click
  from the headless shell, holding only a weak reference to its state as the demo's
  `main` does: Enter from the window's first focus, the close button clicked, Tab to a
  row, Enter, keypad Enter and Space, Enter on the open row doing nothing, the flight
  and gap as a click's, the focus and its ring after, left to right and right to left; `demos/tests/split_keys.rs`), out of a
  source an `AnimatedContainer` or a `ListAnimator` is moving (with its speed: a
  reorder, a resize, a hide or show, a child flying in, rows gliding or flying in,
  nested, right to left, scrolled, gone mid-flight, reduced motion and off; `gtk-smth/tests/shared_moving.rs`), in the
  cells of a stock column view (over the edge below the header, sorted by a header,
  cut off by the header and the columns; `gtk-smth/tests/shared_columns.rs`), the same
  following a navigation view, with the interruptions, `Reveal` asked and laid out
  ahead of the way back while the page rests, or before the pop starts, an answer that changed while the page rested, a frame that comes late just before a turn, what is under the scrim after a turn and the focus after the return
  compared with stock
  (`demos/tests/shared_nav_lists.rs`; the `long-list` demo's own window driven with
  real clicks, keys and a touchpad swipe from the headless shell: its **Back** drop-down
  set before and after **+1000**, back by Escape, the back button and a swipe, list and
  grid, scale 2 where the monitor can be set to it; `demos/tests/long_list_input.rs`), text flown by its glyphs between a row's number
  and a page's large one (every frame, list and grid, right to left, live and from a
  picture, scales 1 and 2, back over the list's edge to a row not built, the one that
  opened the page or one the page went on to (built off the screen); a boxed
  number still by its box;
  `demos/tests/shared_nav_text.rs`), and boxes of a canvas (`register_bounds`,
  `element-hidden`: source and target, moved mid-flight, a place without a drawing,
  cut off and dropped, interrupted, the boxes' accessible objects;
  `gtk-smth/tests/shared_canvas.rs`; on a real
  navigation view, checked on the pixels, turned around, taken away;
  `demos/tests/shared_canvas_nav.rs`), and into and out of libadwaita's dialogs (a
  floating dialog, a bottom sheet, an alert dialog, a container transform, drawn above
  the dialog on the pixels, turned around, without the window hook, right to left, the
  focus after closing, reduced motion and off; `demos/tests/shared_dialog.rs`; on a
  curve of the app's own, the sheet hidden under a container transform, turned around
  both ways, without the curve; `demos/tests/shared_dialog_curve.rs`; the
  windows with the hook without libadwaita in `gtk-smth/tests/shared.rs`), and from `GtkBuilder`: every property of the element and the layer from a `.ui`
  file, a composite template on `SmthWindow`, a `.ui`-only list going back to its rows
  and over the edge, `bind_list_item` (`gtk-smth/tests/shared_builder.rs`), and in relm4
  (`view!`, factory components, a `TypedListView`, a transition through messages;
  `demos/tests/relm4_shared.rs`). The widget tests need a display (they
  skip themselves without one) and fail on any GTK warning or critical.
- Tests, tours, benchmarks and the `drive-*.py` scripts run through
  `demos/scripts/headless.sh <command>`: a headless GNOME Shell of its own with its
  own bus, its own Wayland display and settings in memory, so no window opens on the
  desktop, the scripts' pointer is that shell's, and no setting is written. The
  `drive-*.py` scripts refuse to run anywhere else (`SMTH_TEST_SESSION`); keep that
  guard. Never `gsettings set` or `dconf write` for a test run, not even under
  `dbus-run-session`: use the demos' `SMTH_*` variables (`SMTH_REDUCED_MOTION=1`,
  `SMTH_ANIMATIONS=0` in `long-list`).
- The public API is what `gtk-smth/src/lib.rs` re-exports. GObject type names use the
  `Smth` prefix. Demo-only hooks are `#[doc(hidden)]` or in `gtk_smth::__private`.
- Releases: bump the version in `gtk-smth/Cargo.toml`, add a `CHANGELOG.md` entry, tag
  `vX.Y.Z` once tests, clippy, docs, the scripted runs and the benchmark check out. 0.x: a
  breaking change bumps the minor version.
- MSRV: Rust 1.92 (gtk4-rs 0.11), 1.93 with the `relm4` feature (relm4 0.11).
- A locked screen stops frame callbacks: run benchmarks and recordings in a headless GNOME
  Shell (see `demos/testing.md`).
- `demos/scripts/bench-all.py` runs every shared-element benchmark (GPU and Cairo,
  interleaved rounds without and with shared elements, `--busy` for every core busy) in
  the headless shell (it runs itself through `headless.sh`) and prints one table with the
  verdicts against the budget and the renderer in use; `--quick` for a smoke test,
  `--list` for the cases. New shared-element benchmarks go into its `RUNS` and `CASES`.
  This machine's headless session renders on the Intel GPU (Vulkan) and reads 3–4× the
  CPU per frame of the ThinkPad: compare within one table, take verdicts from real
  hardware.
- The display is 60 Hz. The frame stats count frames drawn and, separately, frames
  presented (the rate on screen and the refreshes without a new frame); the CPU time per
  frame is split by phase. `SMTH_RENDER_PROFILE=1` splits Cairo rendering by node type.
  `tiles-prototype`'s `SMTH_FRAME_LOG=1` prints the long frames and those after each change
  of its benchmark by phase, with the CPU's clock at the change (a light run lets the clock
  drop, and the next heavy frame then costs 2.5 times as much: hold it up with a busy loop
  on one core to compare the library alone).
- Scripted tours (`SMTH_BOARD`, `SMTH_TABS`, `SMTH_GALLERY`, `SMTH_MAIL`, `SMTH_SPLIT`, `SMTH_FEATURES`, `SMTH_DEMO`, `SMTH_LIST_TOUR`, `SMTH_COLUMNS_TOUR`, `SMTH_SPRINGS_TOUR`, `SMTH_GALLERY_DIALOG`, `declarative`'s `SMTH_TOUR`, `tiles-prototype`'s `SMTH_HIDE_TOUR` and `SMTH_FADE_TOUR`) use
  `gtk_smth_demos::tour`: a check waits for its condition, never a fixed time. Keep new
  checks that way. They end with `checks: N ok, M failed`; `board`, `tabs`, `gallery`, `mail`, `split`, `columns`, `springs`' `SMTH_SPRINGS_TOUR`, `declarative`'s `SMTH_TOUR`, `long-list`'s `SMTH_LIST_TOUR` and `tiles-prototype`'s `SMTH_HIDE_TOUR` and `SMTH_FADE_TOUR` exit with 1
  on a failure. The tours have no real pointer; `demos/scripts/drive-board.py` drives the
  board with the headless shell's remote desktop pointer (a real `gdk::Drag`, see
  `demos/testing.md`), and `demos/scripts/drive-gallery.py` swipes the gallery's
  navigation view back with it (a real swipe gesture: let go early, and all the way);
  `demos/scripts/drive-mail.py` does the same to a container transform in `mail`, and
  `demos/scripts/drive-long-list.py` to a row's page in `long-list` (back into a row,
  or over the list's edge), and `demos/scripts/drive-springs.py` to a box's page in
  `springs` (back into a box of the canvas), and `demos/scripts/check-springs-a11y.py`
  checks the canvas's boxes over AT-SPI (as the demo starts, and the focus on the box
  after the return), and
  `demos/scripts/drive-dialog.py` closes the gallery's details dialog with Escape, its
  close button and (`SMTH_DIALOG=sheet`) a swipe down.
- The library doesn't link libadwaita: `TransitionLayer` follows an `AdwNavigationView`
  and a dialog's sheet by type name and properties (and leaves out the view's shade and
  edge shadow, found by their CSS names, while a container transform takes the place of
  a slide), looks up libadwaita's public functions in the process where it needs one
  (`adw_swipeable_get_progress`), and `SmthWindow` / `SmthApplicationWindow` subclass
  libadwaita's windows at run time. Keep it that way; tests that need libadwaita live in
  `demos/tests/`.
