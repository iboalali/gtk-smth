# gtk-animation — to do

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

- [ ] GObject properties (layout kind, columns, spring) usable from `.ui` files and bindings
- [ ] Accessibility: list/grid roles, item positions, keyboard reorder
- [ ] Scroll the focused tile into view
- [ ] Proper `measure` (min/natural for any width), so it works outside a scrolled window
- [ ] Test right-to-left and hidden children (handled in code, never tried)

## Animation features

- [ ] Animate removal (keep the widget drawn while it shrinks away)
- [ ] Per-tile size mode, and a crossfade option for content that changes

## Performance

- [ ] **Next for low end.** ~13 of ~18 ms of CPU per frame is now outside text: layout
      plus rendering, most likely Cairo rendering. Measure the split, then cache a moving
      tile as a texture while it animates and keep the damaged area small
- [ ] Count presented frames, not drawn frames (the display is 60 Hz)
- [ ] Retest on a real low-end device (Raspberry Pi or an old laptop)

## Housekeeping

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
      frame is usable from them)
- [ ] Upstream the Pango patch: remove the measuring switches, open an issue on
      GNOME/pango with the numbers, offer it as a merge request. Until then it stays a
      local branch (`wip/shape-cache` in `~/Documents/projects/pango`) and
      [pango-patches/](pango-patches/)

## Then

- [ ] Decide what goes into libadwaita (an animated layout container, a multi-value spring)
      and whether anything needs GTK itself
