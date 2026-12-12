# gtk-smth — to do

What's left before `AnimatedContainer` can be the base of real apps. The rule: it has to
match stock GTK widgets in functionality, so no shortcuts that drop features.

Open items only. Finished items, hand checks already passed and what each round of work
found are in [findings.md](findings.md); numbers live there, not here.

## Open work

- [ ] With Cairo, whole-page container transforms (`mail`, `long-list`'s row, `springs`)
      are still over the budget idle (about +1.0–1.8 ms on the ThinkPad, 2026-12-07;
      `mail` median +0.6 ms on pascal since its shadows come from images) and miss frames
      with every core busy (`springs` 37–38 against 53–55 frames a second, `long-list`'s
      row 41–51 against 57). Left: the scaled page pictures (GSK's copy of each in every
      frame can't be avoided exactly, and the closest way didn't save anything: see the
      [findings](findings.md#findings-from-drawing-a-container-transforms-pictures-without-gsks-copy-2026-12-11))
      and, in `springs`, the canvas's Cairo drawing replayed under the scrim. The box's own shadow is kept since
      2026-12-10. Since 2026-12-11 what the box covers of the page under the scrim is
      left out (the same bytes; about half the page's drawing over a transition, the
      most opening; idle −0.2 to −0.4 ms a frame), so what is left there is the page in
      the frames the box doesn't cover yet (the closing tail, the start of opening)
      ([findings](findings.md#findings-from-leaving-out-what-a-container-transforms-box-covers-2026-12-11)).
      The one bigger fix is drawing what is under the scrim from a picture
      (Needs the owner). See the
      [findings](findings.md#findings-from-the-frames-of-whole-page-container-transforms-with-cairo)
- [ ] `long-list` with the whole row as the container, GPU: within the budget on the
      ThinkPad (+0.16 ms median against 0.3), over it only in pascal's headless session
      (median +0.51–0.56 ms), where about 0.3 ms is the renderer drawing the list page
      under the scrim. Leaving out what the box covers doesn't reach it exactly: its box
      has no colour and its page flies as a picture, and a GPU's filtering of a picture
      isn't quite opaque (2026-12-11,
      [findings](findings.md#findings-from-leaving-out-what-a-container-transforms-box-covers-2026-12-11)).
      Next idea, if any: a `GskRenderNode` cache upstream, or the
      picture under the scrim (Needs the owner)
- [ ] `shared_nav_lists` `interrupted_once_and_twice` fails about 1 in 10 under heavy
      load: a late first frame lowers the speed measured before the turn
      ([findings](findings.md#findings-from-frame-checks-under-heavy-load-2026-12-11))

- [ ] A popup opened or shown for the first time while its shared element flies (a
      touch caret made by a tap during the flight) isn't turned see-through: the
      element's popups are looked for when it starts drawing nothing in place
      ([findings](findings.md#findings-from-popups-inside-a-flying-element-2026-12-11))
- [ ] Text flown by its glyphs needs both ends to be elements: back to a row that isn't
      built (over the list's edge, a `Resolve` place) the number is still scaled by its
      box, 3 times the row's number there. A place could take the glyphs of the other
      end's element as a row would have them (the source's own row's, before it was
      scrolled away)
      ([findings](findings.md#findings-from-text-that-flies-between-two-sizes-2026-12-11))
- [ ] `begin_transition` called right after a change that queues a layout inside a
      source (a popover popped up in it, in the same turn of the main loop) makes GTK
      warn `Trying to snapshot … without a current allocation`: the source's content is
      recorded then, before the layout. Found while testing popups (the test waits two
      frames); not in any demo
      ([findings](findings.md#findings-from-popups-inside-a-flying-element-2026-12-11))
- [ ] Keep `arrange`'s targets from frame to frame while nothing they depend on
      changed, instead of working them out again in every frame (deferred by the owner
      from an outside review, 2026-12-12;
      [findings](findings.md#findings-from-an-outside-reviews-bugs-and-quick-wins-2026-12-12))
- [ ] Draw a blurred shadow once and slice it for the pieces that need it, instead of
      drawing it for each (deferred by the owner from the same review;
      [findings](findings.md#findings-from-an-outside-reviews-bugs-and-quick-wins-2026-12-12))

## Needs the owner

Hand checks on the ThinkPad (the headless shell has no touchpad or touchscreen), deferred
by the owner on 2026-12-10:

- [ ] `gallery`: the touchpad swipe back (slowly, half way and back, a flick), the
      touchscreen edge swipe, and the same right to left (`SMTH_RTL=1`). On the ThinkPad
      the touchpad back swipe goes right to left, most likely because natural scrolling
      is off there (libadwaita's swipe follows the scroll direction); compare with a stock
      libadwaita app's back swipe
- [ ] `mail`: touchpad swipe back slowly, half way and back, a flick; the touchscreen edge
      swipe; `SMTH_RTL=1`; opening and going back quickly in turn; `SMTH_MAIL_EXPLICIT=1`;
      and how the turn in the middle looks on Material's motion (it is fast at its start,
      so a turn early on goes on opening for a moment: about 0.4 of the way in the tour)
- [ ] `mail` on the touchscreen: tap into the editor's body (the touch caret shows), swipe
      back half way and let go, then all the way, left to right and `SMTH_RTL=1`: the
      caret is gone while the editor shrinks and shows again where it was if the editor
      comes back (fixed 2026-12-11; the headless test emulates the touch with
      `GTK_DEBUG=touch-ui`)
- [ ] `long-list`, **Open: number**, list and grid, `SMTH_RTL=1`, by click, Escape and a
      swipe back: the number shrinks into the row's number and lands at its size and
      place (fixed 2026-12-11; checked from the render nodes in the headless shell)
- [ ] `long-list`: open a row with its arrow, **+1000**, swipe back slowly, half way and
      back, a flick; **Back: scroll to the row**; **Open: row**; the grid; `SMTH_RTL=1`;
      Tab and Enter on a row, Escape back, and where the focus is; a screen reader on the
      row after the return
- [ ] `split`, by eye: open from the empty pane (the "Nothing open" page stays under the
      box as it grows, fixed 2026-12-12) and close back to it, LTR and `SMTH_RTL=1`;
      open, switch while one is open, switch again mid-way, close (the titles were
      compared on 2026-12-12: the default and `SMTH_SPLIT_TITLE=scale` look right, `clip`
      the worst of the three; the default stays). The app that reported the
      list and detail pane problems confirmed the fixes on v0.5.5
      ([findings](findings.md#findings-from-a-list-and-a-detail-pane))
- [ ] `Resolve::Reveal` ahead of the way back: re-check on the ThinkPad (the pop's first
      frame after an idle moment is slower on a slow CPU clock, as stock's is)

Decisions:

- [ ] Tab strip, groups: dragging a group header moves the whole group; dragging a single
      tab into or out of a group (today it drags inside its group and joins or leaves
      through the API). Not wanted for now (2026-12-03), but a dragged selection of several
      tabs does join and leave groups since 2026-12-09 (as in Chrome), so a single tab is
      now the odd one out
- [ ] Tab strip, keyboard with several selected: Ctrl+Shift+Page Up/Down (and
      Shift+arrows) move the selected tabs of the active tab's section and group together;
      Chrome's `TabStripModel::MoveTabRelative` moves only the active tab (with its split)
      and at a group's edge joins or leaves the group first. Follow it or not, and whether
      single tabs join and leave groups with the keyboard
- [ ] Tab strip, a dragged selection with pinned and other tabs: it is one block at the
      pointer with one gap in the strip, and the pinned tabs go back among the pinned
      when dropped; Chrome moves them live (a gap among the pinned and one among the
      others) and reorders only after the pointer moved 16 px since the last reorder; the
      strip reorders on the middle rule
- [ ] Tab strip, joined tabs: no context menu or "unjoin" gesture of its own (the app
      provides them, as the demo's buttons); a browser has a menu on the tab
- [ ] Draw what lies under a container transform's scrim from a picture while it doesn't
      change, so the renderer stops drawing the whole window again every frame: the one
      fix behind the remaining budget misses above. Deferred by the owner on 2026-12-06;
      measure on real hardware first (a picture taken once cost 2.8–10 ms in the headless
      session, more than it saved there; drawing the pictures directly as Cairo surfaces
      was tried and is not faster)

Needs access or a machine:

- [ ] A grid swipe back has two late frames of libadwaita's/GTK's own (with or without
      shared elements, `SMTH_OPEN=off`): its first two frames (21–26 and ~20 ms on pascal
      with a core busy, mostly the update phase) and the frame it is let go in (22–26 ms).
      Needs a profiler: `perf` is closed to users here
- [ ] Retest on a real low-end device (Raspberry Pi or an old laptop)
- [ ] Re-record the showcase videos on an idle machine (the current ones still show the
      settle jump and the shadow pop)

## Fix upstream

Costs and limits whose fix is in GTK, libadwaita or cairo; nothing left for the library.

- [ ] Accessibility: GTK implements the AT-SPI `Selection` interface only for its own
      widget types (`gtkatspiselection.c`), so screen readers get per-item `selected`
      states but can't select through AT-SPI; needs a `GtkAccessible` hook
- [ ] With Cairo, text in a child scaled while it moves is rasterized again at every new
      scale (about 60% of what's left of `expensive`'s rendering; its shadows come from
      images). No exact cache can be had from the library: the fix is in cairo (see the
      cairo note)
      ([findings](findings.md#findings-from-looking-for-an-exact-cache-of-scaled-text-with-cairo)).
      In `tiles-prototype` what's left is fills and compositing, text 11% and the 1 px
      outline shadow 15%; its tail is the frames of a layout change
      ([findings](findings.md#findings-from-drawing-scaled-childrens-shadows-from-images-with-cairo))
- [ ] With Cairo, libadwaita's floating dialog costs 31–43 ms a frame at 900 × 700 while
      it opens or closes, with or without gtk-smth: GSK's drawing of blurred shadows under
      a scale (see the GTK note)
      ([findings](findings.md#findings-from-a-floating-libadwaita-dialogs-frames-with-cairo))
- [ ] Exact mode on the low end: children that resize every frame redraw their blurred
      shadows every frame (~6 ms of ~10 ms of rendering with the cache on), in GSK's Cairo
      shadow drawing ([findings](findings.md#findings-from-the-software-rendering-split))
- [ ] Damage: GSK's container diff gives up after 30 rectangles and damages the whole
      container, so with many moving tiles every frame redraws ~90% of the visible
      content. Would need GTK to keep more rectangles; not worth more here for now

Notes for the owner to write by hand (no merge requests; GTK's rules expect the author to
explain every line, and reject comments that read as AI-written; I can collect facts):

- [ ] **GTK**:
      - Request: an official hook for item animations in `GtkListView` / `GtkGridView`,
        so `ListAnimator` needn't allocate GTK's private row widgets from outside
      - 4.22 bug: splicing thousands of items so the anchored row moves far away leaves a
        `GtkListView` blank until it is scrolled 1 px (reproduces without gtk-smth;
        reproduction kept locally)
      - 4.22: a `GtkColumnView` sorted while scrolled to the very top shows no rows
      - 4.22: `gtk_list_view_set_header_factory` loops forever when the list's `factory`
        is set to `None` and back from inside its `notify::header-factory` handler while a
        section model is shown (plain GTK; `ListAnimator` does that rebind on idle,
        31cb20e)
      - 4.22: after an insert or a removal in a `GtkListView` the rows after it keep their
        old position in the set over AT-SPI (`Row 2 3/21` next to the new `3/21`) until
        bound again: `gtklistitemmanager.c` sets `POS_IN_SET` only when it binds a row,
        and on `notify::n-items` updates only `SET_SIZE`
      - 4.22, a `GtkListView` with a header factory: a `GtkListHeader` whose section loses
        its first item (the section stays) keeps the removed item as its `item` (the docs
        say "the item at the start of the section"), and later sections' headers keep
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
        (`ListAnimator` emits it from the section of a drop's stand-ins when they go in or
        out)
      - Fact: GSK's Cairo renderer draws a blurred outset shadow under a scale more than
        20 times as slowly as unscaled (`gsk_cairo_shadow_draw_side` masks its blurred side
        strips with `CAIRO_EXTEND_REPEAT` off whole device pixels). A floating `AdwDialog`
        opening: the sheet's shadows 16 of 34 ms a frame at scale 1 (0.7 unscaled), 114 of
        145 at scale 2; drawn in device space, emulated, 21 and 45
        ([findings](findings.md#findings-from-a-floating-libadwaita-dialogs-frames-with-cairo))
      - Fact: GSK's Cairo renderer copies a texture into a new Cairo surface in every
        `gsk_texture_node_draw` (`gdk_texture_download_surface`, 0.1–0.4 ms a frame for
        a page picture); it could keep the surface with the texture, as the GPU
        renderers keep render data. A Cairo node of a kept surface is no way around it:
        within 3 of 255 at best, and no faster in real frames
        ([findings](findings.md#findings-from-drawing-a-container-transforms-pictures-without-gsks-copy-2026-12-11))
      - Fact: a popup surface (`GtkNative` child: `GtkTextHandle`, `GtkPopover`) is
        placed from its parent's allocation (`gtk_widget_compute_point` to the native),
        never from how an ancestor draws it, and there is no public way to hide one for a
        while without changing its state: unmapping a text handle
        (`gtk_widget_set_child_visible`) makes it hide itself for good
        (`surface_mapped_changed` sets it invisible, and `GtkTextView` shows it again only
        on its next cursor, selection or scroll change), a popover's unmapping closes it.
        Opacity 0 isn't a way either: `gtk_widget_render` draws nothing when the root's
        node is `NULL` (`gtk_widget_create_render_node2` returns `NULL` at opacity 0), so
        the surface keeps showing its last frame; 1/255 works. A hook to hide a widget's
        popups while an ancestor draws it transformed (or opacity 0 drawing a clear
        surface) would do it
      - Fact: GSK's Cairo renderer draws a transform node hot pink when the transform came
        from a `graphene_matrix_t` (`gsk_transform_matrix`), even for a plain 2D
        translation or scale, because such a transform is counted as 3D
- [ ] **libadwaita**:
      - Request: a public transition progress on `AdwNavigationView` (push, pop and the
        swipe; today a follower reads the moving page's allocation offset)
      - Request: a way to postpone a transition until the incoming page is ready
        (Android's `postponeEnterTransition`), for shared element transitions (see
        [shared-element-design.md](shared-element-design.md#binding-to-adwnavigationview))
      - Fact: with GTK's Cairo renderer a floating `AdwDialog` costs 31–43 ms a frame at
        900 × 700 while it opens or closes, with or without gtk-smth; the cause is GSK's
        (the GTK note), set off by `AdwFloatingSheet`'s scale (a fade without the scale
        under Cairo would work around it: 16 ms)
- [ ] **cairo**, a second fact: a recording replayed under a scale has its paths scaled
      with the factor in 24.8 fixed point (`_cairo_path_fixed_transform` →
      `_cairo_path_fixed_offset_and_scale`): 0.8 becomes 205/256, so a recorded page's far
      edge moves by a quarter of a pixel
      ([findings](findings.md#findings-from-drawing-a-container-transforms-pictures-without-gsks-copy-2026-12-11))
- [ ] **cairo**: its FreeType glyph rasters depend only on the 26.6 size, the 16.16 shape,
      the load flags and the quarter-pixel phase, but are cached per scaled font, keyed by
      the exact CTM, so text under an animated scale is rasterized again in every frame (in
      `expensive` 56% of the frames come back to a 26.6 size seen before)
      ([findings](findings.md#findings-from-looking-for-an-exact-cache-of-scaled-text-with-cairo))
- [ ] **Pango**: once the open items are done, a short note on GNOME/pango (an issue or a
      comment) that the fork exists, what it changes and the numbers, disclosing AI
      assistance. No merge request (decided 2026-12-01). The change lives in the public
      fork [iboalali/pango](https://github.com/iboalali/pango) (branch `shape-cache`,
      working copy `~/Documents/projects/pango`) and [pango-patches/](pango-patches/)

## Not now

- [ ] **A virtualized mode** for long lists. Decided 2026-12-03: no virtualized
      `AnimatedContainer` of our own; long lists and grids use a stock `GtkListView` /
      `GtkGridView` with `ListAnimator`. Revisit only if an app needs a virtualized custom
      layout, drag to reorder in a long list, or builder-factory rows
      ([findings](findings.md#findings-from-animating-a-stock-list-view-listanimator))
- [ ] relm4: a `SharedTransition` can't travel in a message (relm4 wants messages that
      cross threads; GObjects of the main thread aren't `Send`); kept in the model, its end
      reported by `connect_finished`. A helper only if apps ask

## Then

- [ ] Decide what goes into libadwaita (an animated layout container, a multi-value spring)
      and whether anything needs GTK itself
