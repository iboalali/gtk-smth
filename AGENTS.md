# gtk-smth

Smooth GTK: animation and performance work for GTK4 / libadwaita / relm4 apps. The
research is in `README.md`, the Rust prototype and demo apps in `prototype/`, the Pango
shaping cache in `shaping-cache.md` and `pango-patches/`, and what's left in `TODO.md`.

## Rules

- **Match stock widgets.** This is meant to become the base of real desktop apps, so
  anything built here (e.g. `AnimatedLayout`) must match the stock GTK widgets in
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

## Working on the prototype

- Rust lives in `~/.cargo/bin`; add it to `PATH` if `cargo` isn't found.
- `cargo clippy --release --all-targets` should stay at zero warnings; `cargo test` covers
  the springs, the layouts and the `AnimatedLayout` widget (`tests/widget.rs`, needs a
  display; it skips itself without one).
- A locked screen stops frame callbacks: run benchmarks and recordings in a headless GNOME
  Shell (see `prototype/README.md`).
- The display is 60 Hz; the frame stats count frames drawn, not presented.
