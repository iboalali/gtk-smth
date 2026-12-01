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

[prototype/examples/pango_breakdown.rs](prototype/examples/pango_breakdown.rs), the demo's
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
- (A first version of the benchmark also switched Pango's glyph reuse off through the
  `pango-no-reuse` object data. That switch only exists in builds with
  `PANGO_LAYOUT_VERIFY_REUSE` defined, so it did nothing here; the row was removed.)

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
- [prototype/examples/pango_cache_check.rs](prototype/examples/pango_cache_check.rs) re-uses
  one layout across 95 width steps per text, mixed with wrap, ellipsize (end, middle,
  start), height, indent and justify changes, and every few steps a text or font change.
  At every step it compares lines, runs, fonts, positions and every glyph with a fresh
  layout. 12 texts: Latin with ligatures, long words, Arabic, Hebrew mixed with Latin,
  Devanagari, CJK, emoji sequences, tabs, several paragraphs, markup with letter
  spacing and fonts, soft hyphens. 1140 of 1140 layouts match, with both parts on, each
  alone, on unmodified main and on 1.57.
- Negative control: a build that never drops the cache fails the check (169 of 1140 differ),
  so the check does catch stale shaping.
- Not covered yet: vertical text (gravity), `pango_layout_copy`, fonts changing under a
  layout without a context change, threads.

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

The low-end run (Cairo, 50% of one core) was too noisy today to compare whole frames: even
`FastLabel` varied between 29 and 36 fps, against 58 fps this morning. Its snapshot column
still shows the same: about 8 ms per frame with 1.57, 4.5 ms with the patch, 1–2 ms with
`FastLabel`.

Found on the way: on Pango main, `pango_layout_serialize` checksums each run's font file,
which takes seconds for big CJK fonts; the first version of the check used it and looked
like a hang.

Next:

1. Close the gaps in the correctness check (vertical text, copies, font changes).
2. Remove the switches and open an issue on GNOME/pango with these numbers; offer the
   patch as a merge request.
3. Look at the remaining line breaking cost (17–22 µs against a few µs in `FastLabel`).

## Reproduce

```bash
git clone https://gitlab.gnome.org/GNOME/pango.git && cd pango
meson setup build --buildtype=release -Dintrospection=disabled -Ddocumentation=false \
  -Dbuild-testsuite=false -Dbuild-examples=false
ninja -C build
cd …/gtk-animation/prototype
cargo build --release --example pango_breakdown
LD_LIBRARY_PATH=…/pango/build/pango target/release/examples/pango_breakdown
```

The example prints the Pango version it loaded, so a wrong library path shows up.
