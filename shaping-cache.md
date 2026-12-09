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

## Local clone

The patched Pango is published as a public fork,
[github.com/iboalali/pango](https://github.com/iboalali/pango) (default branch
`shape-cache`, tag `shape-cache-1`; its README explains the fork). The working copy is
`~/Documents/projects/pango`, a full clone with remotes `origin` (GNOME's GitLab) and
`fork` (the GitHub fork):

- branch `shape-cache`: upstream `main` at 9902da6, the patch (the same change as
  [pango-patches/](pango-patches/)) and a README commit explaining the fork; tracks
  `fork/shape-cache`
- `.tools/`: meson and ninja (not installed system-wide), ignored through
  `.git/info/exclude` like the `build*/` folders
- `build/`: release build of the branch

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
