# gtk-smth — to do

What's left before `AnimatedContainer` can be the base of real apps. The rule: it has to
match stock GTK widgets in functionality, so no shortcuts that drop features.

Open items only. Finished items and what each round of work found are in
[findings.md](findings.md).

## Text reflow cost (in progress)

Details and numbers: [shaping-cache.md](shaping-cache.md).

- [ ] Remaining cost: line breaking itself (17–22 µs vs a few µs in `FastLabel`)
- [ ] Check GtkLabel's own work per new width (measure + allocate is still ~11 µs with the
      patch); see whether GTK needs a matching change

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

- [ ] A list view's drop gap (`ListAnimator::begin_drop`) over a sorted model opens where
      the sorter puts the item and doesn't follow the pointer (a drop can't change the
      order a sorter makes); a list sorted by the app's own rule could be asked where
      the pointer is
- [ ] A list view's drop gap at the very start of a sectioned list without a section
      sorter joins the first section; there's no way to open a section of its own
- [ ] A list view's drop under a real pointer is checked on Wayland only
      (`drive-board.py`); X11 needs a headless shell with Xwayland, which `headless.sh`
      doesn't start
- [ ] Velocities across a scale between the two containers (now carried unscaled)
- [ ] A live child scaled with much text costs rendering (the glyphs are drawn again at
      every scale); `move-as-picture` avoids it, but with `content-fade` content that
      keeps changing while it moves is drawn live from its second change on, with that
      cost (new content as a picture crossfades in since 2026-12-08). The same for a row
      flying into a list in `scale`: +80 % CPU a frame over `clip` in the board's backlog,
      +3 % as a picture

For the owner to check by hand, a real session and a real mouse
([findings](findings.md#findings-from-drag-cancel-the-containers-drag-out-and-the-stand-in)):

- [ ] X11 (or Xwayland, `GDK_BACKEND=x11`): drag a card out of a column and press Escape,
      and drop one on the desktop; no icon should slide back, only the card flies
- [ ] A touchscreen (board and tabs): drag a card or tab out with a finger; the drag icon
      should sit under the finger, a drop into another column or strip should take it, and
      lifting the finger elsewhere should fly it back
- [ ] GNOME Wayland, tabs: drop a tab on the desktop or the top bar (a new window), on
      another app's window and with Escape (it flies back each time); cancel one over a
      second window of the app (it flies back from there, from outside its window)
- [ ] Tabs with `SMTH_RTL=1`: drag joined or selected tabs out and press Escape, at full
      and reduced motion: the drag icon shows them in the strip's order, each flies back
      (or crossfades) from its part of it. The tour checks the picture's layout and the
      parts' offsets, not a real drag icon

## Animation features

### Shared element transitions

An element (a card, an image, a title) moves and morphs from one screen or container into
another. Phases 0–8 of [the design](shared-element-design.md) are built; the user guide is
[docs/shared-elements.md](docs/shared-elements.md), the steps and their findings are in
[findings.md](findings.md#done-animation-features).

By hand on the ThinkPad (the headless shell has no touchpad or touchscreen):

- [ ] `gallery`: the touchpad swipe back (slowly, half way and back, a flick), the
      touchscreen edge swipe, and the same right to left (`SMTH_RTL=1`)
- [ ] `mail`: touchpad swipe back slowly, half way and back, a flick; the touchscreen edge
      swipe; `SMTH_RTL=1`; opening and going back quickly in turn; `SMTH_MAIL_EXPLICIT=1`;
      and how the turn in the middle looks on Material's motion (it is fast at its start,
      so a turn early on goes on opening for a moment: about 0.4 of the way in the tour)
- [ ] `long-list`: open a row with its arrow, **+1000**, swipe back slowly, half way and
      back, a flick; **Back: scroll to the row**; **Open: row**; the grid; `SMTH_RTL=1`;
      Tab and Enter on a row, Escape back, and where the focus is; a screen reader on the
      row after the return

Cost and frames:

- [ ] `Resolve::Reveal` makes one long frame (the list view builds its rows). To look at:
      scroll a frame before the pop where the app knows it is coming, or have the layer
      hold the flight at the page until the rows are there
- [ ] `long-list` with the whole row as the container: within the GPU budget on the
      ThinkPad (+0.16 ms median against 0.3, 2026-12-07), over it only in pascal's
      headless session (+0.45–0.59 ms, 2026-12-06), where about 0.3 ms is the renderer
      drawing the list page under the scrim. Next idea, if any: a `GskRenderNode` cache
      upstream. See the design's "after phase 5"
- [ ] With Cairo, a whole-page container transform (`mail`, `long-list`'s row, `springs`)
      is over the budget idle (about +1.0–1.8 ms on the ThinkPad, 2026-12-07) and a miss with every core busy (33–40 frames a second against 45–52),
      even with `TransitionLayer:software-effects`. Next step if wanted: draw what is under
      the scrim from a picture (see Deferred)
- [ ] With Cairo and every core busy the row as a container is still below the frame rate
      without it (42–48 against 47–58): the scaled page picture, the scrim and the opacity
      group
- [ ] With Cairo, libadwaita's floating dialog alone costs ~43 ms a frame at 900 × 700 (22
      frames a second on screen; 6 with every core busy). The flight adds nothing there;
      look at where the dialog's frame goes and whether upstream wants to hear of it

Behaviour:

- [ ] A source inside an `AnimatedContainer` that is itself mid-animation gives its drawn
      place but not its speed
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

- [ ] Two findings of the review at `ce7f733` that a test couldn't show (2026-12-07),
      left as they are: a container transform interrupted before its open end's content
      was drawn (fade through, early) carries the source's content for that end
      (`Interrupted` falls back to `source.content`; the way back never shows it, and the
      turned-around flight still draws from pictures); and a canvas's boxes registered
      before the canvas is rooted are attached to their group (and so put on the bus) only
      on focus or another box (they answer for their parent and siblings themselves
      meanwhile). Look again with an AT-SPI check and a flight whose ends change mid-way
- [ ] Re-record the showcase videos on an idle machine (the current ones still show the
      settle jump and the shadow pop)

## Deferred

- [ ] Draw what lies under a container transform's scrim from a picture while it doesn't
      change, so the renderer stops drawing the whole window again every frame. This is
      the one fix behind the remaining budget misses: whole-page transforms with Cairo
      (`mail`, `long-list`'s row, `springs`), and `long-list`'s row on GPU in pascal's
      headless session. On Cairo the scrim makes the shadows below redraw every frame
      (`mail`: OutsetShadowNode 1.18 ms, 2026-12-07); drawing the pictures directly as
      Cairo surfaces was tried and is not faster. Deferred
      by the owner on 2026-12-06; measure on real hardware first (a picture taken once
      cost 2.8–10 ms in the headless session, more than it saved there)
- [ ] Re-check the possible ~2 % (~0.1 ms) `tiles-prototype` cost of the curve enum
      (b0763f0 against the timed-curves commit; see
      [findings](findings.md#findings-from-timed-curves-reduced-motion-and-frame-pacing))
      on an idle machine, and the
      possible ~1 % of the tab-strip interface hooks (aec4c82 against the tab-strip
      commits; see [findings](findings.md#findings-from-the-tab-strip))
- [ ] Let GTK know (a note, no merge request, written by hand like the Pango note): the
      stock 4.22 bug where splicing thousands of items so the anchored row moves far away
      leaves a `GtkListView` blank until it is scrolled 1 px (reproduces without
      gtk-smth; reproduction kept locally), and a request for an official hook for item
      animations in `GtkListView` / `GtkGridView`, so `ListAnimator` needn't allocate
      GTK's private row widgets from outside. Also, as facts with no patch: GSK's Cairo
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
      (`ListAnimator` sets the header factory again on idle after a drop, cb29582)
- [ ] Let libadwaita know (a note, no merge request, written by hand like the Pango
      note): a request for a public transition progress on `AdwNavigationView` (push, pop
      and the swipe; today a follower has to read the moving page's allocation offset) and
      a way to postpone a transition until the incoming page is ready (Android's
      `postponeEnterTransition`), for shared element transitions (see
      [shared-element-design.md](shared-element-design.md#binding-to-adwnavigationview)).
      Also, as a fact with no patch: with GTK's Cairo renderer a floating `AdwDialog`
      alone costs about 43 ms a frame at 900 × 700 (22 frames a second; 6 with every core
      busy), from scaling the sheet over the dimmed window, with or without gtk-smth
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
