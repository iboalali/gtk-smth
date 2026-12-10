# gtk-smth — to do

What's left before `AnimatedContainer` can be the base of real apps. The rule: it has to
match stock GTK widgets in functionality, so no shortcuts that drop features.

Open items only. Finished items and what each round of work found are in
[findings.md](findings.md).

## Text reflow cost (in progress)

Details and numbers: [shaping-cache.md](shaping-cache.md).

- [x] Merge the fork's `break-cache` branch into `shape-cache` (2026-12-10, tag
      `shape-cache-2`: re-layout 11 µs instead of 17–22 on the 2017 machine, `GtkLabel`
      at a new width 25 µs instead of 104)
- [ ] Optional: the extents of every run at the end of a re-layout (~30% of what's left,
      one font lookup per glyph); the text is now small next to rendering in the demo

## Match stock widgets

- [ ] Accessibility: GTK implements the AT-SPI `Selection` interface only for its own
      widget types (`gtkatspiselection.c`), so screen readers get per-item `selected`
      states but can't select through AT-SPI; needs a `GtkAccessible` hook upstream

## Architecture

- [ ] **A virtualized mode** for long lists. Decided 2026-12-03: no virtualized
      `AnimatedContainer` of our own for now; long lists and grids use a stock
      `GtkListView` / `GtkGridView` with `ListAnimator`. Revisit only if an app needs a
      virtualized custom layout, drag to reorder in a long list, or builder-factory rows
      ([findings](findings.md#findings-from-animating-a-stock-list-view-listanimator))
- [ ] Tab strip: dragging a group header moves the whole group; dragging a tab into or out
      of a group (today a grouped tab drags inside its group, and joins or leaves through
      the API). Not wanted for now (owner, 2026-12-03); left open. A dragged selection
      of several tabs does join and leave groups since 2026-12-09 (as in Chrome), so a
      single tab is now the odd one out
- [ ] Tab strip, multiple selection, keyboard: Ctrl+Shift+Page Up/Down (and Shift+arrows)
      move the selected tabs of the active tab's section and group together; Chrome's
      `TabStripModel::MoveTabRelative` moves only the active tab (with its split), and at
      a group's edge joins or leaves the group first (a TODO there says multiple selection
      is still to come). Decide whether to follow it (and whether single tabs join and
      leave groups with the keyboard, see above)
- [ ] Tab strip, a dragged selection with pinned and other tabs: while it is held it is
      one block at the pointer with one gap in the strip, and the pinned tabs go back to
      the pinned tabs when it is dropped; Chrome's model moves them live, so its strip
      shows a gap among the pinned tabs and one among the others while dragging. Also
      Chrome reorders only after the pointer moved 16 px since the last reorder; the strip
      reorders on the middle rule (as for single tabs)
- [ ] Tab strip, joined tabs: no context menu or "unjoin" gesture of its own (the app
      provides them, as the demo's buttons); a browser has a menu on the tab

## Moving children and drag and drop

From [moving children](findings.md#findings-from-moving-children):

- [ ] With the Cairo renderer, a child scaled while it moves (`scale`) whose frames
      leave no time to render its texture (`tiles-prototype`, `expensive`), or whose
      content changes in every frame (`expensive` with `SMTH_TICK=1`), is drawn live:
      its blurred shadows now come from images (CPU a frame in `tiles-prototype`
      15.8 → 10.3 ms, frames dropped 75–96 → 10–17; `expensive` 20.2 → 13.4 ms, dropped
      76–89 → 17–28; with `SMTH_TICK=1` 20.3 → 14.3 ms), but its text is still drawn
      at every new scale: about 60 % of what's left of `expensive`'s rendering (FreeType
      loading glyphs 15–17 %). An exact cache of that text can't be had from the library
      (2026-12-10): cairo's glyph rasters are the same for every CTM with the same 26.6
      font size, but cairo keys them by the exact CTM, which GSK builds from float
      transforms the library can't set, and redrawn text nodes or glyph images of its
      own don't land on the same pixels. The fix would be in cairo (rasters shared by
      26.6 size), worth at most about a quarter of the text's cost in `expensive`, all
      in the spring's settling tail; a note for the owner to write by hand if wanted
      ([findings](findings.md#findings-from-looking-for-an-exact-cache-of-scaled-text-with-cairo)).
      In `tiles-prototype` what's left is fills and compositing,
      text 11 %, and the unblurred 1 px outline shadow drawn live with its clip (15 %).
      The tail (99th percentile 29–35 ms, longest 44–59) is the frames of a layout
      change (GTK's layout and snapshot, every card's first frame). See
      [findings](findings.md#findings-from-drawing-scaled-childrens-shadows-from-images-with-cairo)

For the owner to check by hand, a real session and a real mouse
([findings](findings.md#findings-from-drag-cancel-the-containers-drag-out-and-the-stand-in)).
Checked by the owner on the ThinkPad on 2026-12-10 (built at `eeeaeb7`):

- [x] X11 (or Xwayland, `GDK_BACKEND=x11`): drag a card out of a column and press Escape,
      and drop one on the desktop; no icon should slide back, only the card flies.
      Passed 2026-12-10. (Escape during a drag inside the card's own column did nothing:
      the container took Escape only with the focus inside it. Fixed since: Escape ends
      a drag to reorder and a rubber band wherever the focus is in the window)
- [x] A touchscreen (board and tabs): drag a card or tab out with a finger; the drag icon
      should sit under the finger, a drop into another column or strip should take it, and
      lifting the finger elsewhere should fly it back. Passed 2026-12-10
- [x] GNOME Wayland, tabs: drop a tab on the top bar (a new window), on another app's
      window and with Escape (it flies back each time); cancel one over a second window
      of the app (it flies back from there, from outside its window). Passed 2026-12-10.
      A drop on the desktop flies back instead of opening a window: Ubuntu's Desktop
      Icons NG extension (`ding@rastersoft.com`) draws the desktop as a GTK window, so
      it is a drop on another app's GTK window (Wayland doesn't say which client took
      it); `GtkNotebook`'s detach does the same. A known limit, in the docs of
      `with_drop_on_nothing` and drag-and-drop.md; without such an extension the
      desktop drop opens a window
- [x] Tabs with `SMTH_RTL=1`: drag joined or selected tabs out and press Escape, at full
      and reduced motion: the drag icon shows them in the strip's order, each flies back
      (or crossfades) from its part of it. Passed 2026-12-10

## Animation features

### Shared element transitions

An element (a card, an image, a title) moves and morphs from one screen or container into
another. Phases 0–8 of [the design](shared-element-design.md) are built; the user guide is
[docs/shared-elements.md](docs/shared-elements.md), the steps and their findings are in
[findings.md](findings.md#done-animation-features).

By hand on the ThinkPad (the headless shell has no touchpad or touchscreen):

- [ ] `gallery`: the touchpad swipe back (slowly, half way and back, a flick), the
      touchscreen edge swipe, and the same right to left (`SMTH_RTL=1`). Deferred by the
      owner (2026-12-10). Noted then: on the ThinkPad the touchpad back swipe goes right
      to left, most likely because touchpad natural scrolling is off there (libadwaita's
      swipe follows the scroll direction); compare with a stock libadwaita app's back
      swipe when checking
- [ ] `mail`: touchpad swipe back slowly, half way and back, a flick; the touchscreen edge
      swipe; `SMTH_RTL=1`; opening and going back quickly in turn; `SMTH_MAIL_EXPLICIT=1`;
      and how the turn in the middle looks on Material's motion (it is fast at its start,
      so a turn early on goes on opening for a moment: about 0.4 of the way in the tour).
      Deferred by the owner (2026-12-10)
- [ ] `long-list`: open a row with its arrow, **+1000**, swipe back slowly, half way and
      back, a flick; **Back: scroll to the row**; **Open: row**; the grid; `SMTH_RTL=1`;
      Tab and Enter on a row, Escape back, and where the focus is; a screen reader on the
      row after the return. Deferred by the owner (2026-12-10)

- [ ] `split`: by eye on the ThinkPad: open, switch while one is open, switch again
      mid-way, close; with `SMTH_SPLIT_TITLE=scale` and `clip` to compare the titles.
      The app that reported the list and detail pane problems retried on v0.5.5
      (2026-12-10): parts above the box, no hold on switching items (its ~300 ms hold is
      gone, though it never reproduced here, see the
      [findings](findings.md#findings-from-a-list-and-a-detail-pane)), and the title
      recipe keeps its title legible

Cost and frames:

- [ ] A grid swipe back still has two late frames of libadwaita's/GTK's own (with or
      without shared elements, `SMTH_OPEN=off`): its first two frames (21–26 and ~20 ms
      on pascal with a core busy, mostly the update phase) and the frame it is let go in
      (22–26 ms, update phase). Not looked into; needs a profiler (`perf` is closed to
      users here). The `Reveal` frame is gone (see the findings of 2026-12-10, "ahead of
      the way back")
- [ ] `Resolve::Reveal` ahead of the way back: re-check on the ThinkPad (the pop's
      first frame after an idle moment is slower on a slow CPU clock, as stock's is)
- [ ] `long-list` with the whole row as the container: within the GPU budget on the
      ThinkPad (+0.16 ms median against 0.3, 2026-12-07), over it only in pascal's
      headless session (+0.45–0.59 ms, 2026-12-06; again 2026-12-10: −0.01–+0.92,
      median +0.51–0.56, four rounds), where about 0.3 ms is the renderer drawing the
      list page under the scrim. The Cairo change of 2026-12-10 (shadows under the scrim
      from images) doesn't apply to a GPU renderer. Next idea, if any: a
      `GskRenderNode` cache upstream. See the design's "after phase 5" and the
      [findings](findings.md#findings-from-the-frames-of-whole-page-container-transforms-with-cairo)
- [ ] With Cairo, a whole-page container transform (`mail`, `long-list`'s row, `springs`)
      is over the budget idle (about +1.0–1.8 ms on the ThinkPad, 2026-12-07) and a miss
      with every core busy, even with `TransitionLayer:software-effects`. 2026-12-10:
      the page under the scrim draws its cards' blurred shadows from images (the same
      bytes), the most of `mail`'s cost: on pascal `mail` +0.9–2.8 → −0.2–+1.2 ms
      (median +2.0 → +0.6) idle, busy 31.6 → 36.6 frames a second against 40.9 without.
      Left (pascal, Cairo, a frame): the two pictures drawn scaled, 0.4–1.0 ms (GSK
      copies a texture whole into a new Cairo surface in every frame it draws it:
      0.1–0.4 ms, then the scaled composite: 0.3–0.6), and in `springs` the canvas's
      Cairo drawing replayed under the scrim. The box's own shadow in the full look,
      blurred again in every frame (0.42 ms in `long-list`, 0.14 in `mail`), is mixed
      from GSK's drawings kept since 2026-12-10 (up to 6 of 255 off; the layer's
      snapshot in `long-list`'s row 0.83–0.99 → 0.31–0.46 ms a frame, the benches'
      spread larger than that; [findings](findings.md#findings-from-keeping-a-container-transforms-own-shadow-with-cairo)).
      Busy, `springs` 37–38 against 53–55, `long-list` 41–51 against 57: there the transform's frames cost twice their idle CPU, the slide's
      1.2 times. Next step if wanted: draw what is under the scrim from a picture (see
      Deferred). See the
      [findings](findings.md#findings-from-the-frames-of-whole-page-container-transforms-with-cairo)
- [ ] With Cairo and every core busy the row as a container is still below the frame rate
      without it (41–51 against 57, 2026-12-10): the scaled page picture (GSK's copy of
      the texture 0.38 ms a frame idle, its scaled composite 0.57); the box's shadow
      (0.42) is kept since 2026-12-10 (−0.5 ms of snapshot; busy 39.5 → 37.2 frames a
      second, within the spread of four rounds). Not the scrim (0.03 ms) nor the
      opacity groups (0.36 ms, as much as the slide's own). The copy is GSK's (`gdk_texture_download_surface` in every
      `gsk_texture_node_draw`); a Cairo node of a kept surface doesn't copy but isn't the
      same pixels scaled (it is replayed through an image of its own)
- [ ] With Cairo, libadwaita's floating dialog alone costs 31–43 ms a frame at 900 × 700
      while it opens or closes (22–29 frames a second; 6 with every core busy), with or
      without gtk-smth (measured 2026-12-10): about half is GSK's Cairo drawing of the
      sheet's two blurred box-shadows while libadwaita scales the sheet (their side
      strips are masked off whole pixels: 13 of 16 ms; 114 ms at scale 2), 13 ms the
      page under the dimming drawn again in full. Nothing for the library to do; left
      for the owner's hand-written note to GTK (below)
      ([findings](findings.md#findings-from-a-floating-libadwaita-dialogs-frames-with-cairo))

Behaviour:

- [ ] relm4: a `SharedTransition` can't travel in a message (relm4 wants messages that
      cross threads; GObjects of the main thread aren't `Send`); kept in the model, its end
      reported by `connect_finished`. A helper only if apps ask

## Performance

- [ ] Exact mode on the low end: the children that resize every frame redraw their blurred
      shadows every frame (~6 ms of ~10 ms of rendering with the cache on). The cost is in
      GSK's Cairo shadow drawing, so the fix belongs in GTK (a note, like the Pango one, if
      at all) ([findings](findings.md#findings-from-the-software-rendering-split))
- [ ] Damage: GSK's container diff gives up after 30 rectangles and damages the whole
      container, so with many moving tiles every frame redraws ~90% of the visible
      content. A smaller damage would need GTK to keep more rectangles. Not worth more here
      for now
- [ ] Retest on a real low-end device (Raspberry Pi or an old laptop)

## Housekeeping

- [ ] Re-record the showcase videos on an idle machine (the current ones still show the
      settle jump and the shadow pop)

## Deferred

- [ ] Draw what lies under a container transform's scrim from a picture while it doesn't
      change, so the renderer stops drawing the whole window again every frame. This is
      the one fix behind the remaining budget misses: whole-page transforms with Cairo
      (`mail`, `long-list`'s row, `springs`), and `long-list`'s row on GPU in pascal's
      headless session. On Cairo the scrim makes the page below redraw every frame
      (`mail`: OutsetShadowNode 1.18 ms, 2026-12-07; its blurred shadows come from images
      since 2026-12-10); drawing the pictures directly as Cairo surfaces was tried and
      is not faster. Deferred
      by the owner on 2026-12-06; measure on real hardware first (a picture taken once
      cost 2.8–10 ms in the headless session, more than it saved there)
- [ ] Let GTK know (a note, no merge request, written by hand like the Pango note): the
      stock 4.22 bug where splicing thousands of items so the anchored row moves far away
      leaves a `GtkListView` blank until it is scrolled 1 px (reproduces without
      gtk-smth; reproduction kept locally), and a request for an official hook for item
      animations in `GtkListView` / `GtkGridView`, so `ListAnimator` needn't allocate
      GTK's private row widgets from outside. Also, as facts with no patch: GSK's Cairo
      renderer draws a blurred outset shadow under a scale more than 20 times as slowly
      as unscaled (`gsk_cairo_shadow_draw_side` masks its blurred side strips with
      `CAIRO_EXTEND_REPEAT` off whole device pixels; a floating `AdwDialog` opening:
      the sheet's shadows 16 of 34 ms a frame at scale 1, 0.7 unscaled; 114 of 145 at
      scale 2; the frame drawn with the shadows in device space, emulated, 21 and 45;
      [findings](findings.md#findings-from-a-floating-libadwaita-dialogs-frames-with-cairo)); GSK's Cairo
      renderer draws a transform node hot pink when the transform came from a
      `graphene_matrix_t` (`gsk_transform_matrix`), even when the matrix is a plain 2D
      translation or scale, because such a transform is counted as 3D; with
      4.22 a `GtkColumnView` sorted while scrolled to the very top shows no rows; and
      `gtk_list_view_set_header_factory` loops forever when the list's `factory` is set to
      `None` and back from inside its `notify::header-factory` handler while a section
      model is shown (reproduces in plain GTK 4.22; `ListAnimator` now does that rebind on
      idle, 31cb20e); and after an insert or a removal in a 4.22 `GtkListView` the rows
      after it keep their old position in the set over AT-SPI (`Row 2 3/21` next to the
      new `3/21`) until they are bound again: `gtklistitemmanager.c` sets `POS_IN_SET`
      only when it binds a row, and on `notify::n-items` updates only `SET_SIZE`; and in
      a 4.22 `GtkListView` with a header factory, a `GtkListHeader` whose section loses
      its first item (the section stays) keeps the removed item as its `item` (the docs
      say "the item at the start of the section"), and the headers of later sections keep
      their old `start` / `end` / `n-items` after a change before them. Smallest steps,
      plain GTK: a `GListStore` of apple, avocado, banana, blueberry, cherry in a
      `GtkSortListModel` with a section sorter by first letter, shown; remove apple: the
      "a" header's `item` is still apple (`start` 0, `end` 1), the "b" header says
      `start` 2, `end` 4 for a section at 1–3. An inserted item that starts a section and
      is removed again (in the same or a later main loop turn) stays the header's `item`
      the same way. `ensure_items` in `gtklistitemmanager.c` keeps a matched header's
      item and shifts `start` / `end` only for the first header of each shown range (a
      later `GTK_LIST_TILE_HEADER` is skipped); `remove_items` drops a header only when
      its whole section goes. `sections-changed` over the section binds it again
      (`ListAnimator` emits it from the section of a drop's stand-ins on when they go in
      or out)
- [ ] Let libadwaita know (a note, no merge request, written by hand like the Pango
      note): a request for a public transition progress on `AdwNavigationView` (push, pop
      and the swipe; today a follower has to read the moving page's allocation offset) and
      a way to postpone a transition until the incoming page is ready (Android's
      `postponeEnterTransition`), for shared element transitions (see
      [shared-element-design.md](shared-element-design.md#binding-to-adwnavigationview)).
      Also, as a fact with no patch: with GTK's Cairo renderer a floating `AdwDialog`
      costs 31–43 ms a frame at 900 × 700 while it opens or closes, with or without
      gtk-smth; the cause is GSK's (the GTK note above), set off by
      `AdwFloatingSheet`'s scale (a fade without the scale under Cairo would work
      around it: 16 ms)
      ([findings](findings.md#findings-from-a-floating-libadwaita-dialogs-frames-with-cairo))
- [ ] Let cairo know (a note, no merge request, written by hand like the Pango note): its
      FreeType glyph rasters depend only on the 26.6 size, the 16.16 shape, the load
      flags and the quarter-pixel phase, but are cached per scaled font, keyed by the
      exact CTM, so text under an animated scale is rasterized again in every frame (in
      `expensive` 56 % of the frames come back to a 26.6 size seen before). Facts and
      numbers in the
      [findings](findings.md#findings-from-looking-for-an-exact-cache-of-scaled-text-with-cairo)
- [ ] Let upstream know: once the open items are done, post a short note on GNOME/pango
      (an issue or a comment) that the fork exists, what it changes and the numbers,
      disclosing AI assistance. No merge request (decided 2026-12-01): GTK's rules expect
      the author to explain every line and answer review personally. The user writes the
      note by hand (GTK's rules reject comments that read as AI-written); I can collect
      the facts. The change lives in the public fork
      [iboalali/pango](https://github.com/iboalali/pango) (branch `shape-cache`, working
      copy `~/Documents/projects/pango`) and [pango-patches/](pango-patches/)

## Then

- [ ] Decide what goes into libadwaita (an animated layout container, a multi-value spring)
      and whether anything needs GTK itself
