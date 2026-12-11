# Shaping cache: where GTK's text re-layout time goes

Started 2026-12-01. Question: during a layout animation every resizing `GtkLabel` gets a new
width every frame, and that dominates frame time on slow machines. Android keeps a shared
cache of shaped words, so a new width only re-runs line breaking. What does Pango do, and
what is already being worked on upstream?

## What Pango caches today

| | Cached? |
|---|---|
| Glyph images (GSK glyph atlas) | yes |
| A widget's render nodes while it doesn't change | yes |
| A layout's lines while its width doesn't change | yes (~0.1 µs) |
| Line-break opportunities (`log_attrs`) across width changes | yes, kept in the layout |
| Items and shaped glyphs across width changes | **no**: `pango_layout_set_width` → `layout_changed` → `pango_layout_clear_lines`, and the next query re-itemizes and re-shapes the paragraph |
| Shaped text across layouts | no, nothing outlives a layout |

## Measurements

[demos/examples/pango_breakdown.rs](demos/examples/pango_breakdown.rs), the demo's
150-character tile text, average of 4000 runs, two runs per build. The two upstream builds
are local release builds; 1.57 is the distribution's.

| µs per re-layout | 1.57 (installed) | main before the speed-up (68e981d) | main (9902da6, 1.59 dev) |
|---|---|---|---|
| New width, wrapped | 114–126 | 102–117 | **60–67** |
| New width, ellipsized after 2 lines (like the tiles) | 96–99 | 92–99 | 91–105 |
| No width (one line: itemize + shape, no breaking) | 46–60 | 47–48 | 44–45 |
| `pango_itemize` alone | 15–22 | 15–16 | 13–16 |
| Shaping the whole text (HarfBuzz) alone | ~24 | | |

For comparison, `FastLabel` (shape once, re-break with arithmetic) re-wraps in a few µs.

- Even on Pango main, ~45 µs of every re-layout is itemizing and shaping text that didn't
  change. A cache across width changes would remove it.
- Ellipsized layouts get nothing from the upstream work. `can_reuse_glyphs` returns FALSE
  whenever `layout->ellipsize != PANGO_ELLIPSIZE_NONE`, and `ellipsize.c` lays out the
  rest of the paragraph as one long last line, then calls `pango_itemize` and
  `pango_shape_with_flags` for "…" in `shape_ellipsis` as it trims. Most real labels that
  wrap in a fixed space are ellipsized.
- In the demo itself (headless, Cairo, 50% of one core, Exact mode, `GtkLabel`), Pango main
  was 27–34 fps vs 30–31 fps: within the noise, as expected since the tiles are ellipsized.
- Pango's `pango-no-reuse` object data (switching glyph reuse off) only exists in builds
  with `PANGO_LAYOUT_VERIFY_REUSE` defined; in a normal build it has no effect.

## Upstream

No issue about a shaping cache across width changes or across layouts was found on
GNOME/pango. Related work, all on `main`, not in a release yet (last release 1.58.2,
2026-08-05):

- [MR !933](https://gitlab.gnome.org/GNOME/pango/-/merge_requests/933)
  `wip/chergert/layout-speedup`, Christian Hergert, merged 2026-10-28: "avoid repeated
  work when wrapping large layouts" (keep the unconsumed width while an item is split).
- `wip/chergert/large-layouts`, Christian Hergert, merged 2026-11-07:
  - shape once per item and reuse the glyphs for each line fragment when HarfBuzz says
    both ends are safe to break (`HB_GLYPH_FLAG_UNSAFE_TO_BREAK` / `UNSAFE_TO_CONCAT`)
  - reshape only the ends of a fragment at unsafe breaks
  - batch glyph lookups and advances
  - keep reuse off for Arabic and syllabic scripts
  - commit message: 43–84% faster on long-paragraph and fallback benchmarks; direct shaping
    9–23% slower because of the concat flags
- GTK: `GtkLabel` caches a few measured sizes since 2020 (`label-cache-extents`), which avoids
  repeated `set_width` calls while measuring, but every new width still re-lays out.
- GtkSourceView (also Hergert) caches glyph strings itself and builds text nodes directly,
  because Pango layout was too slow for it.

That upstream work is within one layout pass: it shapes each item once instead of once per
line. What's missing for animation is keeping that shaped result *between* passes.

## Where a cache could live

1. **In `PangoLayout`, across width changes.** Keep the items and their full glyph strings
   when only the width (or height / ellipsize) changes; invalidate on text, attributes,
   font, context or tab changes. Line breaking already slices fragments out of a full
   glyph string on main, so the next step is to not throw that string away. Smallest
   change, helps every toolkit on Pango, and it's exactly the animation case.
2. **Ellipsizing.** Let glyph reuse work while ellipsizing, and shape "…" once per layout
   instead of on every trim step.
3. **A process-wide cache of shaped runs** (Android/Minikin style), keyed by text, font,
   features and script/language. Helps lists of many similar labels too, but needs
   eviction, thread safety and careful keys; much bigger.
4. **In `GtkLabel`.** It could keep one unwrapped layout and its own line breaker like
   `FastLabel`, but then it would duplicate Pango's line breaking (Unicode rules,
   hyphenation, RTL), which the parity rule rules out. Better done in Pango.

## Local fix (1 and 2), 2026-12-01

Patch on Pango main (9902da6):
[pango-patches/0001-layout-keep-itemized-and-shaped-text-across-width-ch.patch](pango-patches/0001-layout-keep-itemized-and-shaped-text-across-width-ch.patch),
181 lines added, 35 removed, in `pango-layout.c` and `pango-layout-private.h`.

- **Cache across width changes.** `PangoLayout` keeps each paragraph's items (after
  post-processing) and the glyphs of each whole item. The setters that only affect line
  breaking (`width`, `height`, `wrap`, `indent`, `justify`, `justify_last_line`,
  `alignment`, `ellipsize`) now clear the lines but keep the cache; every other change
  (text, attributes, font, tabs, context, …) still goes through `layout_changed` and drops
  it. Not cached: tabs and line fragments, whose glyphs depend on their place in the
  line, and items that need a hyphen.
- **Glyph reuse when ellipsizing.** `can_reuse_glyphs` no longer refuses ellipsized
  layouts, so the long last line of an ellipsized paragraph is cut from the already
  shaped item instead of being shaped again.
- `PANGO_SHAPE_CACHE=0` and `PANGO_ELLIPSIZE_REUSE=0` switch the two parts off, for
  measuring only.

**Correctness.**

- Pango's test suite gives the same result as unmodified main: 25 pass, `test-font` fails
  on both (font description round trips, unrelated), 3 skipped.
- [demos/examples/pango_cache_check.rs](demos/examples/pango_cache_check.rs) re-uses
  one layout across 95 width steps per text, mixed with wrap, ellipsize (end, middle,
  start), height, indent and justify changes, and every few steps a text or font change.
  At every step it compares lines, runs, fonts, positions and every glyph with a fresh
  layout. 12 texts: Latin with ligatures, long words, Arabic, Hebrew mixed with Latin,
  Devanagari, CJK, emoji sequences, tabs, several paragraphs, markup with letter
  spacing and fonts, soft hyphens. 1140 of 1140 layouts match, with both parts on, each
  alone, on unmodified main and on 1.57.
- Negative control: a build that never drops the cache fails the check (169 of 1140 differ),
  so the check does catch stale shaping.
- Extended the same day, five scenarios on top of the sweep, all 0 differences on the
  patched build and on 1.57:

  | Scenario | What changes between steps | Layouts |
  |---|---|---|
  | layout | text, markup, font, tabs, auto-dir, single-paragraph mode, each setter called on its own | 1140 |
  | vertical | the same, with the context's base gravity east (vertical text) | 1140 |
  | context | font, language, scale matrix, base direction and glyph rounding on the *context*, without telling the layout | 1140 |
  | copy | `pango_layout_copy` of the re-used layout, and the sweep continuing on the copy | 2280 |
  | fontmap | `pango_font_map_changed` (as when fonts are installed) | 1140 |

  Negative controls, each a build where one setter keeps the cache when it must not:

  | Broken on purpose | Caught |
  |---|---|
  | `pango_layout_context_changed` | 522 differ (context) |
  | `set_font_description` | 156 differ |
  | `set_auto_dir` | 6 differ |
  | `set_single_paragraph_mode` | 3 differ |
  | `set_tabs` | 0, and correctly so: tabs don't change the items, and tab glyphs are never cached, so `set_tabs` could keep the cache too |

  The check calls only the setter that changed: re-setting the text drops the cache by
  itself and would hide the last three controls.
- `pango_font_map_changed` makes the context serial change, which goes through
  `pango_layout_context_changed` and drops the cache. Fonts installed while an app runs
  reach Pango through that path (fontconfig rescan), but the check can only call it, not
  install a real font.
- Not covered: threads (a `PangoLayout` isn't thread-safe anyway), Cairo font options and
  resolution on the context (need pangocairo bindings), real font installs.

**Speed.** `pango_breakdown` and `pango_cost`, two runs each, µs per call:

| | main | cache only | ellipsize reuse only | both |
|---|---|---|---|---|
| New width, wrapped | 56–58 | 17–23 | 58–59 | **17–21** |
| New width, ellipsized after 2 lines (the tiles) | 86–88 | 50–51 | 60–61 | **22** |
| `GtkLabel` measure + allocate at a new width | 14.6 | 10.7 | 14.4 | 11 |

The demo (headless, GPU, full CPU, Exact mode, `GtkLabel`, three runs each):

| ms per frame | 1.57 (installed) | main | main + patch | `FastLabel` |
|---|---|---|---|---|
| Whole frame | 6.5–7.6 | 5.3–7.3 | **4.3–4.9** | 2.9–3.0 |
| Snapshotting the tiles | 4.2–4.9 | 3.4–4.7 | **2.3–2.6** | 0.9 |
| Dropped frames | 7–10 | 0–12 | 0–2 | 0–1 |

The patch halves the text cost and closes about 60% of the gap to `FastLabel`, without
dropping any `GtkLabel` features. The rest is line breaking itself (`process_item` walks
every break opportunity and measures fragments) and `GtkLabel`'s own work per new width.

**Low-end setup** (Cairo, 50% of one core). The machine wasn't idle (another session ran
a Gradle build and an Android emulator, load 5–17), so wall-clock frame times swung by
2×. The bench now also counts the CPU time the GTK thread spends inside frames, which
other programs barely affect. Five interleaved rounds on core 6, median (range):

| | fps | CPU ms per frame | of which snapshot |
|---|---|---|---|
| Prototype, 1.57 | 26 (24–28) | 20.5 (17.8–23.9) | 6.9 |
| Prototype, patched Pango | 32 (30–33) | **17.8** (15.7–22.9) | **4.2** |
| Prototype, `FastLabel` | 33 (22–35) | 18.9 (17.2–29.4) | 1.7 |
| Stock libadwaita, 1.57 | 29 (15–30) | 21.7 (18.5–33.5) | |
| Stock libadwaita, patched Pango | 28 (27–33) | 19.8 (16.5–30.1) | |

- The patch saves about 3 ms of CPU per frame here (13%), and stock libadwaita apps get
  about 2 ms of it too.
- Text is no longer what limits the low-end case: even `FastLabel` doesn't go below ~18
  ms. The remaining ~13 ms per frame is layout plus rendering. Measured on 2026-12-04
  ([findings](findings.md#findings-from-the-software-rendering-split)): rendering is ~80%
  of the CPU per frame, the cards' blurred shadows ~75% of that; moving cards are now
  drawn from cached images.
- Earlier the same day, on an idle machine, the same setup got 41 fps (1.57) and 58 fps
  (`FastLabel`); fps here is not comparable with that, CPU per frame is the number to use.

Found on the way: on Pango main, `pango_layout_serialize` checksums each run's font file,
which takes seconds for big CJK fonts; the first version of the check used it and looked
like a hang.

Next:

1. Upstream: no merge request (decided 2026-12-01; the author can't explain every line in
   review as GTK's AI rules require). Once the open items are done, a hand-written note on
   GNOME/pango points to the fork, with these numbers and an AI-assistance disclosure.
2. Look at the remaining line breaking cost (17–22 µs against a few µs in `FastLabel`).

## Idle-machine benchmark, 2026-12-09

The fork, upstream `main` and Ubuntu's Pango side by side on the reference laptop, with the frame rate on the low-end setup that the 2026-12-01 runs couldn't give.

**Machine.** AMD Ryzen AI 7 PRO 350 (16 threads) with Radeon 860M, kernel 7.0.0-48-generic, governor and power profile `performance`; Ubuntu 26.04, GTK 4.22.4, libadwaita 1.9.1, HarfBuzz 12.3.2; gtk-smth at bd34caa.

**Method.**

- Three release builds, none installed, each picked with `LD_LIBRARY_PATH` (checked with `ldd`): the fork at tag `shape-cache-1`, upstream `main` at 9902da6 (a worktree of the same clone), and Ubuntu's 1.57.0. Meson options as in "Local clone" below.
- Every program in its own `demos/scripts/headless.sh` session, one session at a time. Five interleaved rounds: in each round every setup runs the three builds, in an order rotated each round.
- `tiles-prototype` with `SMTH_SEED=7 SMTH_BENCH=10` (34 cards, Exact size mode, `GtkLabel`): CPU time per frame of the GTK thread, by phase, and frames a second on screen.
  - GPU: GTK's choice, the Vulkan renderer on the Radeon 860M (RADV).
  - Low-end, as in [demos/testing.md](demos/testing.md): `GSK_RENDERER=cairo systemd-run --user --scope -p CPUQuota=50% taskset -c 6` (half of core 6, a 5.1 GHz core).
  - A quarter core: the same with `CPUQuota=25%`, run as a second batch right after the first, because on half a core every build holds 60 fps.
- `pango_breakdown` and `pango_cost`, in the same rounds.
- Load: the script waited 30 minutes for the machine to go idle, then measured anyway. Another session's Android emulator and its screen recording kept running throughout (about 0.5-0.9 of one core together). The 1-minute load was 0.58 at the start (13:00), 0.71-1.98 during the runs and 1.27 at the end (13:10), on 16 threads, so below the limit of one per four threads (4). Nothing else heavy ran.
- Raw output: `captures/bench/2026-12-09-pango-idle/` (not committed).

**Results**, min-max (median) of five rounds. µs per call:

| | 1.57 (Ubuntu) | main (9902da6) | fork |
|---|---|---|---|
| New width, wrapped | 34.6-35.5 (35.2) | 17.7-18.7 (18.0) | **5.8-6.3 (5.9)** |
| New width, ellipsized after 2 lines (the tiles) | 28.9-30.8 (29.3) | 26.8-29.4 (27.5) | **6.6-7.1 (6.8)** |
| No width (one line: itemize + shape) | 14.4-15.0 (14.5) | 13.6-17.0 (13.8) | 13.5-14.5 (13.6) |
| `pango_itemize` alone | 5.3-5.4 (5.4) | 5.3-5.4 (5.3) | 5.3-5.5 (5.4) |
| Shaping the whole text (HarfBuzz) alone | 7.2-8.2 (7.4) | 6.6-7.3 (6.8) | 6.6-7.4 (6.8) |
| `GtkLabel` measure + allocate at a new width | 7.9-8.1 (8.0) | 4.4-5.0 (4.6) | **3.2-3.5 (3.4)** |

The demo:

| | 1.57 (Ubuntu) | main (9902da6) | fork |
|---|---|---|---|
| GPU: CPU ms per frame | 2.17-2.20 (2.19) | 2.07-2.14 (2.12) | **1.77-1.88 (1.82)** |
| GPU: of which snapshotting the tiles | 1.12-1.16 (1.14) | 1.06-1.09 (1.08) | **0.74-0.78 (0.76)** |
| GPU: fps on screen | 59.5 | 59.4-59.5 (59.5) | 59.5-59.6 (59.5) |
| Half a core: CPU ms per frame | 5.93-6.18 (6.07) | 5.89-6.31 (6.02) | **5.60-5.93 (5.75)** |
| Half a core: of which snapshotting the tiles | 1.32-1.38 (1.35) | 1.21-1.44 (1.24) | **0.90-0.93 (0.91)** |
| Half a core: fps on screen | 58.6-59.0 (58.9) | 58.1-59.3 (59.1) | 59.1-59.7 (59.2) |
| Half a core: dropped frames in 10 s | 10-16 (13) | 8-20 (11) | 4-11 (8) |
| A quarter core: CPU ms per frame | 6.17-6.61 (6.32) | 6.26-6.44 (6.40) | **5.72-6.03 (5.79)** |
| A quarter core: fps on screen | 35.9-38.2 (37.6) | 36.7-37.8 (37.2) | **39.1-41.0 (40.5)** |

`pango_cache_check` against the fork, in the same session: 6840 of 6840 layouts match (layout, vertical, context and font map 1140 each, copy 2280), exit status 0.

What it says:

- The fork re-lays out the card text at a new width in a third of the time of upstream `main` and a sixth of 1.57, wrapped; ellipsized (where `main` gains nothing over 1.57) in a quarter.
- With the GPU the fork saves 0.37 ms of CPU per frame (-17%; `main` -3%), all of it in snapshotting the tiles. Every build holds 60 fps.
- On half a core the frame costs about 6 ms of CPU against a quota of 8.3 ms a frame, so every build holds 59 fps; the fork saves 0.3 ms (-5%) and drops fewer frames. About 70% of that frame is Cairo rendering (4.0-4.4 ms in every build), which the fork doesn't touch.
- On a quarter core the quota limits the frame rate, and the fork's saving shows on screen: 40.5 fps against 37.6 (1.57) and 37.2 (`main`), +8%.
- The 2026-12-01 tables above are about three times slower in every column (1.57 wrapped 114-126 µs here 35; the demo with the GPU 6.5-7.6 ms here 2.2), with the same ratios between the builds. Most likely they came from the 2017 development machine, which reads 3-4 times the CPU per frame of this one ([demos/benchmarks.md](demos/benchmarks.md)), and the demo has got cheaper since (moving cards drawn from cached images with software rendering). Compare builds within one table.

## Line breaking and GtkLabel, 2026-12-10

The two open items: where the fork's remaining re-layout time goes, and what `GtkLabel`
does per new width. Measured on the 2017 development machine (Intel Core i7-7700HQ, 4
cores / 8 threads, governor `powersave`; Ubuntu 26.04, GTK 4.22.4, HarfBuzz
12.3.2), so compare with the 2026-12-01 tables, not the 2026-12-09 ones.

**Profile.** `perf` isn't allowed on this machine and valgrind isn't installed, so a
scratch C program sampled itself: a CPU-time timer (about 1000 samples a second),
`backtrace()` in the signal handler, symbols from a release build of the fork with `-g
-fno-omit-frame-pointer`, the demo's 150-character text in Adwaita Sans 11, 5000 samples
per case (empty cells: not read out). Share of the fork's (`shape-cache-1`) re-layout at
a new width:

| | Wrapped (~15 µs) | Ellipsized after 2 lines (~22 µs) |
|---|---|---|
| Logical widths of the item (`compute_log_widths`), every new width | 20% | 13% |
| Extents of every run (`pango_layout_get_size` at the end of `check_lines`) | 22% | 11% |
| Character offset to byte offset, from the item start at every break candidate | 9% | 2% |
| Glyph boundaries of the item (`ensure_glyph_boundaries`), every new width | 7% | 5% |
| Itemizing and shaping "…" (`shape_ellipsis`), every new width | | 21% |
| Cutting glyph strings (`copy_glyph_range`, item split and copy) | 9% | |
| Baseline shift (HarfBuzz tags per run) | 5% | |
| `pango_find_paragraph_boundary`, every new width | 4% | 3% |
| Trimming the last line (`remove_one_span`, cluster walks in `ellipsize.c`) | | ~10% |

No HarfBuzz shaping of the text is left: the shaping cache works. What's left is work
that depends only on the shaped item, done again at every width, plus the line extents.

**What `GtkLabel` does per new width** (GTK 4.22.4, `gtklabel.c`, `gtksizerequestcache.c`,
`gtkwidget.c`):

- `gtk_widget_measure` goes through GTK's size request cache first. It keeps up to 64
  results per orientation, each for a range of `for_size`: a new width with the same
  result as a cached one widens that range. It's cleared only when the label itself (or
  something it contains) queues a resize, e.g. new text or new CSS. So once a label has
  seen a width range during an animation, `measure` there costs nothing in Pango.
- On a miss, a wrapped or ellipsized label that already has a width measures on a copy:
  `gtk_label_get_measuring_layout` calls `pango_layout_copy` and sets the copy's width,
  so its own layout keeps the allocated width. With stock Pango and with
  `shape-cache-1` the copy starts empty and itemizes, computes break attributes and
  shapes the whole text again, then is thrown away.
- `size_allocate` only calls `pango_layout_set_width` on the label's own layout; the lines
  are made at the next query (the snapshot's `gtk_label_get_layout_location` asks for
  the pixel extents and baseline). That re-break is the cached one.
- So a width the label hasn't seen costs one layout of a copy plus one re-break; a width
  it has seen costs one re-break.
- Found on the way: when a wrapped label's cache is cleared, measuring its width for
  height -1 lays the text out at width 0 (`MAX (minimum_default, 0)` without
  `width-chars`): one or two characters per line, about 1 ms for this text on any build.
  Not part of an animation (the horizontal result stays cached), but it's what every
  `queue_resize` of such a label costs.
- The 2026-12-01 "`GtkLabel` measure + allocate at a new width" (14.6 / 11 µs) and the
  2026-12-09 one (4.6 / 3.4 µs) come from `pango_cost`, which sweeps 200 widths ten
  times: after the first sweep the size request cache answers `measure`, and nothing
  asks for the layout, so the number is mostly the first sweep divided by ten.
  `pango_breakdown` now times both cases properly (below).

A GTK change isn't needed for the copy: Pango can give the copy the cache (below). GTK
could avoid the copy altogether by measuring on a second layout it keeps (one per label,
set to each measured width), but with the copy now cheap that would save only the copy
itself (a few hundred bytes of items and glyphs). No GTK patch.

**Change: branch `break-cache` of the fork**, on top of `shape-cache`
(`pango/pango-layout.c`, `pango/ellipsize.c`, `pango/pango-layout-private.h`; the same
change as [pango-patches/0002-…](pango-patches/), which applies after 0001):

- Each cached item also keeps its logical widths and its glyph boundaries, made the
  first time they're needed.
- The break candidate loop in `process_item` keeps the byte offset as it goes instead of
  calling `g_utf8_offset_to_pointer` from the item start at every candidate.
- The layout keeps the shaped ellipsis for each attribute range it's put in (key: the
  attribute iterator's range, CJK or not, shape flags), dropped with the rest of the
  cache.
- `pango_layout_copy` gives the copy the break attributes, items and glyphs, when they
  cover the whole text and the context hasn't changed since they were made (context
  serial, and break attributes made after the last context change).
- `PANGO_SHAPE_CACHE=0` switches it all off with the rest.

Not done: the run extents (~30% of what's left wrapped: one font lookup per glyph for the
logical rectangle), the baseline shift per run and the paragraph boundary scan. Each is
a small share; the extents would need per-glyph data kept per item and would touch
glyph-string code shared with every other caller.

**Correctness.**

- Pango's test suite: 25 pass, `test-font` fails (the same font description round trips
  as before, unrelated), 3 skipped: as on `shape-cache`.
- `pango_cache_check`: 6840 of 6840 in the five scenarios as before, and a new `copy+`
  scenario (layout and context changes together, a copy of the re-used layout checked at
  every step): 2280 of 2280. 9120 of 9120 also on upstream `main` and `shape-cache-1`.
- Negative controls:

  | Broken on purpose | Caught |
  |---|---|
  | The ellipsis cache ignores the attribute range | 21 differ (layout, vertical, copy, fontmap) |
  | A copy takes the cache and the context's current serial without checking | 182 differ (`copy+`) |
  | Logical widths taken from the first cached item | 4 differ |
  | A copy takes the cache without the serial check (but keeps the old serial) | 0, correctly: the copy notices the old serial itself and drops the items and glyphs; the check only keeps the break attributes of a copy like a fresh layout's |

**Benchmark.** Release builds, none installed, picked with `LD_LIBRARY_PATH`: upstream
`main` at 9902da6, the fork at `shape-cache-1` and at `break-cache` (each a worktree of
the clone). Five interleaved rounds (the order of the builds rotated each round), each
program in its own `demos/scripts/headless.sh` session, one at a time; load 0.83 at the
start, 1.51 at most before a round, 1.39 at the end (8 threads; nothing else ran).
Programs: `pango_breakdown`, and `tiles-prototype` with `SMTH_SEED=7 SMTH_BENCH=10` (34
cards, Exact, `GtkLabel`) on the GPU (GTK's choice, Vulkan) and with Cairo on half and a
quarter of core 6 (`systemd-run --user --scope -p CPUQuota=…% taskset -c 6`). Raw
output: `captures/bench/2026-12-10-pango-break-cache/` (not committed). Min-max (median).

µs per re-layout at a new width:

| | main (9902da6) | `shape-cache-1` | `break-cache` |
|---|---|---|---|
| Wrapped | 56.0-61.2 (57.1) | 16.7-17.7 (16.8) | **10.8-11.7 (11.2)** |
| Ellipsized after 2 lines (the tiles) | 87-104 (94) | 20.8-22.4 (21.8) | **10.5-12.1 (11.1)** |
| `GtkLabel` wrapped, a width seen before | 55.0-63.9 (60.4) | 15.7-16.7 (16.0) | **10.2-10.9 (10.6)** |
| `GtkLabel` wrapped, a new width | 137-159 (149) | 100-108 (104) | **23.1-26.9 (24.6)** |
| `GtkLabel` ellipsized, a width seen before | 88-102 (97) | 22.6-24.9 (23.9) | **11.7-12.6 (11.9)** |
| `GtkLabel` ellipsized, a new width | 207-237 (229) | 115-122 (117) | **34.3-36.0 (34.7)** |
| No width (one line: itemize + shape) | 42.7-51.3 (45.7) | 43.0-44.6 (43.8) | 43.2-47.8 (45.4) |

The `GtkLabel` lines are measure + allocate + the label's layout at that width; "seen
before": the size request cache answers `measure`; "new": the first sweep of a fresh
label, so `measure` lays out a copy.

The demo, CPU ms per frame of the GTK thread:

| | main (9902da6) | `shape-cache-1` | `break-cache` |
|---|---|---|---|
| GPU: whole frame | 6.36-6.78 (6.64) | 5.38-5.81 (5.58) | **5.21-5.61 (5.34)** |
| GPU: of which layout | 0.84-0.90 (0.88) | 0.88-0.94 (0.89) | **0.73-0.80 (0.76)** |
| GPU: of which snapshot | 4.12-4.37 (4.29) | 2.91-3.15 (2.99) | 2.79-3.06 (2.95) |
| GPU: fps on screen | 57.9-58.5 (58.2) | 58.8-58.9 (58.9) | 58.7-59.1 (59.0) |
| GPU: dropped frames in 10 s | 9-19 (14) | 3-5 (4) | 1-3 (2) |
| Half a core: whole frame | 20.7-22.0 (21.2) | 18.4-19.4 (18.8) | 17.4-20.6 (18.1) |
| Half a core: of which layout | 1.11-1.21 (1.16) | 1.00-1.12 (1.02) | **0.74-0.87 (0.77)** |
| Half a core: of which snapshot | 5.10-5.94 (5.79) | 3.29-3.56 (3.33) | 3.03-3.55 (3.20) |
| Half a core: fps on screen | 22.2-23.6 (23.2) | 25.3-26.5 (26.0) | 23.8-28.1 (26.8) |
| A quarter core: whole frame | 28.4-32.9 (31.8) | 24.5-28.6 (25.6) | 23.4-26.6 (24.7) |
| A quarter core: of which layout | 2.39-2.58 (2.51) | 1.93-2.16 (2.04) | **1.40-1.63 (1.44)** |
| A quarter core: fps on screen | 7.6-8.8 (7.8) | 8.7-10.0 (9.6) | 9.2-10.4 (10.0) |

What it says:

- Re-layout at a new width is a third faster wrapped (16.8 → 11.2 µs) and twice as fast
  ellipsized (21.8 → 11.1 µs); against upstream `main` 5× and 8.5×.
- `GtkLabel` at a width it hasn't measured yet: 104 → 25 µs wrapped, 117 → 35 µs
  ellipsized, because the measuring copy keeps the cache. At a width it has measured,
  the label costs what the re-layout costs.
- In the demo this shows up in the layout phase (where `GtkLabel` measures): -0.13 ms
  per frame on the GPU, -0.25 on half a core, -0.60 on a quarter core. The snapshot
  phase gains little (-0.04 to -0.5 ms, inside the spread). Whole frames: -0.24 ms on
  the GPU (-4%), -0.7 and -0.9 ms on the low-end setups, where the spread between rounds
  is as large; fps on screen moves within the noise.
- On a quarter core of this machine every build stays near 10 fps (the quota, not the
  text, sets it); the CPU per frame is higher than on half a core, most likely because
  the throttled thread loses its caches between slices. Compare builds within a row.

Next: the run extents (~30% of what's left), if line breaking needs to get cheaper
still; otherwise the text cost per frame is now small next to rendering.

## Glyph extents, 2026-12-11

The item left from 2026-12-10: the extents of every run, which `check_lines` computes at
the end of each re-layout (`pango_layout_get_size`). Measured on the 2017 development
machine again, so compare with the 2026-12-10 tables.

**Cost.** A scratch C program lays the demo's text out in Ubuntu Sans 11 (the desktop's
font; `pango_breakdown` uses GTK's context), 20000 re-layouts at widths 180-379 after a
warm-up, and times the extents of the runs on their own:

| | Wrapped | Ellipsized after 2 lines |
|---|---|---|
| Re-layout (`shape-cache-2`) | 8.1 µs | 9.0 µs |
| `pango_glyph_string_extents` of all runs | 2.2 µs (4.3 runs, 160 glyphs) | 1.2 µs (3 runs, 88 glyphs) |

Each glyph is a `pango_font_get_glyph_extents` call: through the font class to PangoCairo's
own 256-entry cache per font, then copying and switching on the gravity. HarfBuzz isn't
involved after the first time. The run extents also look up the item's attributes and
the font metrics (for the line height), about a fifth of their time.

**Change** (the fork's `shape-cache` branch, commit 1d6c13d0, tagged `shape-cache-3`;
[pango-patches/0003-…](pango-patches/), which applies after 0002): a layout that has been
laid out again from the shaping cache keeps a table per font of the glyph extents it
asked for: the ink rectangle and the logical rectangle's y and height, which is all
that `pango_glyph_string_extents_range` uses. The run, line and cluster extents are
computed from it with the same arithmetic in the same order.

- Keyed by font (a reference is held) and glyph. A font's glyph extents don't change, so
  an entry can't go stale, whatever happens to the context; the tables are dropped with
  the rest of the cache (every change but the line breaking setters) only to bound their
  memory, and given to copies like it.
- Open addressing, 64 entries to start, doubled at half full up to 1024 per font, at
  most 8 fonts; beyond that, and for glyphs with the unknown flag (hex boxes), the font
  is asked as before. 28 bytes an entry: the demo's text (25 different characters) fits in the first 64, 1.8 KB.
- Only layouts laid out again from the cache (or their copies) get tables, so a label
  laid out once costs no memory more.
- `PANGO_SHAPE_CACHE=0` switches it off with the rest.

With the tables the glyph loop takes 1.3 µs instead of 2.2 (the self-sampling profiler of
2026-12-10, final build); what's left is the arithmetic, which has to stay as it is for
the same results. A per-run cache wouldn't help further: at a new width every line
breaks elsewhere, so every run is new. Leaving out the ink rectangle in `check_lines`
wouldn't either: GTK's snapshot asks for the line extents through a `PangoLayoutIter`,
which needs it.

**Correctness.**

- A new Pango test, `tests/test-extents-cache.c`: per text (Latin with ligatures, Arabic
  mixed with Latin, CJK, emoji sequences, private-use and unassigned characters drawn as
  hex boxes, zero-width and control characters, soft hyphens, several paragraphs, tabs,
  markup with fonts, sizes, letter spacing, underlines of every kind, overline,
  strikethrough, rise and line height, shape attributes, and 1100 distinct CJK glyphs,
  more than a table keeps), horizontal and vertical, one layout re-used over 60 steps of
  width, wrap, ellipsize, height, justify, indent and alignment, a font change every 12
  steps and a `pango_layout_copy` every 7. At every step it writes down the extents of
  the layout (ink, logical, baseline), of each line (and its height), each run, each
  cluster and each character, and compares them with a new layout; then it runs the
  same sweep in a child process with `PANGO_SHAPE_CACHE=0` and compares the two
  outputs byte for byte.
- `pango_cache_check` now also compares the ink and logical extents of the layout and of
  every line, run and cluster (before, only the runs' logical position): 9120 of 9120 on
  the new build, and on `shape-cache-2` and Pango 1.57.
- Pango's test suite: 26 pass (the 25 as before and the new one), `test-font` fails as
  before, 3 skipped. AddressSanitizer build: the new test, `test-layout`, `testiter`
  and `test-ellipsize` clean.
- Negative controls:

  | Broken on purpose | Caught |
  |---|---|
  | One table for all fonts | the test (64 steps differ from a new layout); `pango_cache_check` 185 differ |
  | A table that doesn't check the glyph in a slot | the test (412 steps); `pango_cache_check` 638 differ |
  | The glyph's x offset left out of the ink | the test |
  | Logical height 0 for glyphs without ink | the test |
  | A wrong entry when a table is full | the test (the 1100-glyph text) |

**Benchmark.** `shape-cache-2` (a worktree at the tag) against the branch, release
builds, none installed; five interleaved rounds (the order of the builds alternating),
each program in its own `demos/scripts/headless.sh` session, one at a time; programs and
setups as on 2026-12-10. The machine wasn't idle: an Android emulator (about half a
core), a JVM (0.4) and clamd (0.2) ran throughout; load 0.9-2.0 on 8 threads. Raw
output: `captures/bench/2026-12-11-pango-extents/` (not committed; a first run with an
earlier build of the change, without the cap and the reflowed-only rule, gave the same
picture: `-first`). Min-max (median).

µs per re-layout at a new width:

| | `shape-cache-2` | with glyph extents |
|---|---|---|
| Wrapped | 11.4-12.2 (11.7) | **10.1-10.8 (10.3)** |
| Ellipsized after 2 lines (the tiles) | 10.9-11.9 (11.1) | 10.1-11.2 (10.4) |
| `GtkLabel` wrapped, a width seen before | 10.3-11.3 (11.1) | **9.3-10.5 (10.0)** |
| `GtkLabel` wrapped, a new width | 23.5-26.2 (25.7) | **21.9-23.8 (23.1)** |
| `GtkLabel` ellipsized, a width seen before | 11.5-12.9 (12.3) | 11.2-12.9 (11.3) |
| `GtkLabel` ellipsized, a new width | 34.9-40.6 (37.6) | 33.7-38.9 (36.0) |
| No width (one line: itemize + shape) | 46.0-49.8 (46.5) | 44.2-50.8 (47.6) |

The demo, CPU ms per frame of the GTK thread:

| | `shape-cache-2` | with glyph extents |
|---|---|---|
| GPU: whole frame | 5.22-5.39 (5.31) | 5.21-5.55 (5.33) |
| GPU: of which layout | 0.74-0.77 (0.75) | 0.74-0.79 (0.76) |
| GPU: of which snapshot | 2.84-2.94 (2.92) | 2.83-3.01 (2.90) |
| GPU: fps on screen | 58.7-59.1 (58.9) | 58.9-59.1 (58.9) |
| Half a core: whole frame | 16.3-17.7 (16.6) | 16.2-18.9 (17.0) |
| Half a core: of which layout | 0.72-0.79 (0.74) | 0.74-0.84 (0.77) |
| Half a core: fps on screen | 27.5-29.8 (29.2) | 25.6-29.6 (28.5) |
| A quarter core: whole frame | 31.0-35.8 (32.8) | 31.6-36.1 (32.8) |
| A quarter core: of which layout | 1.32-1.65 (1.46) | 1.36-1.54 (1.41) |
| A quarter core: fps on screen | 7.0-7.9 (7.5) | 7.0-7.9 (7.5) |

What it says:

- A wrapped re-layout at a new width is 12% cheaper (11.7 → 10.3 µs, the ranges don't
  overlap); ellipsized 6% (the ranges overlap), since ellipsizing does more work of its
  own. `GtkLabel` wrapped: 10% at a width it has seen, 2.6 µs less at a new width.
- In the demo it doesn't show: the frames differ by less than the spread between rounds
  in every setup. The saving is about 1 µs per label laid out at a new width, against
  frames of 5 ms (GPU) to 30 ms (a quarter core), most of it rendering; the low-end
  frames vary with the outside load more than with the build.
- The text reflow item is done: what's left of a re-layout is line breaking itself
  (`process_item`), ellipsizing, and work per run that is small next to it.

## Local clone

The patched Pango is published as a public fork,
[github.com/iboalali/pango](https://github.com/iboalali/pango) (default branch
`shape-cache`, tag `shape-cache-3` with the glyph extents above (2026-12-11); `shape-cache-2` is the version without them, `shape-cache-1` the first version; its README explains the fork). The working copy is
`~/Documents/projects/pango`, a full clone with remotes `origin` (GNOME's GitLab) and
`fork` (the GitHub fork):

- branch `shape-cache`: upstream `main` at 9902da6, the patch (the same change as
  [pango-patches/](pango-patches/)) and a README commit explaining the fork, since
  `shape-cache-2` the `break-cache` change, and since 2026-12-11 the glyph extents;
  tracks `fork/shape-cache`
- `.tools/`: meson and ninja (not installed system-wide), ignored through
  `.git/info/exclude` like the `build*/` folders
- branch `break-cache` (2026-12-10): the change above; merged into `shape-cache`,
  tagged `shape-cache-2` and deleted the same day
- 2026-12-11: the glyph extents change and its test committed straight onto `shape-cache`
  (1d6c13d0, README after it), no tag
- no build folders or worktrees are kept (disk space): make `build/` as below, and for
  side-by-side runs a worktree of the version to compare (`git worktree add --detach
  ../pango-wt-base shape-cache-2`) with its own `build/`; delete them afterwards

```bash
cd ~/Documents/projects/pango
export PATH=$PWD/.tools:$PATH
python3 .tools/meson/meson.py setup build --buildtype=release -Dintrospection=disabled \
  -Ddocumentation=false -Dbuild-testsuite=false -Dbuild-examples=false
ninja -C build
```

To rebuild the patch file after changing the branch:
`git format-patch -1 -o <gtk-smth>/pango-patches/`. To start again from a fresh clone:
`git am <gtk-smth>/pango-patches/*.patch` on `main`. Pango's tests need
`-Dbuild-testsuite=true` and `python3 .tools/meson/meson.py test -C <build dir>`.

## Run against the patched Pango

From this repository's root:

```bash
cargo build --release -p gtk-smth-demos --examples --bin tiles-prototype
LD_LIBRARY_PATH=~/Documents/projects/pango/build/pango target/release/examples/pango_cache_check
LD_LIBRARY_PATH=~/Documents/projects/pango/build/pango target/release/examples/pango_breakdown
LD_LIBRARY_PATH=~/Documents/projects/pango/build/pango target/release/tiles-prototype
```

The examples print the Pango version they loaded (1.59.0 for the patched build, 1.57.0 for
the system one), so a wrong library path shows up.
