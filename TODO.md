# gtk-smth — to do

What's left before `AnimatedContainer` can be the base of real apps. The rule: it has to
match stock GTK widgets in functionality, so no shortcuts that drop features.

Open items only. Finished items, hand checks already passed and what each round of work
found are in [findings.md](findings.md); numbers live there, not here.

## Open work

- [ ] `demos/tests/shared_nav_occlusion.rs` fails in the headless session's scale-2 run with the GPU renderer on 2026-12-17, on the v0.5.10 code as well: 32 bytes (8 pixels) differ, worst 170-173. Rendering the same frame twice with nothing left out already differs by those 32 bytes, so the renderer itself doesn't draw the same bytes twice there and the test can't tell leaving out from noise. Find what makes the GPU renderer differ between two renders of one node in that session, or compare against a second render of the same node ([findings](findings.md#findings-from-a-dialog-flight-on-a-curve-of-its-own-2026-12-17))

- [ ] `headless.sh` sessions use the owner's own directories: their bus starts Evolution's data server and gvfs's metadata daemon on the owner's files, their document portal mounts on the owner's `$XDG_RUNTIME_DIR/doc`, and the shell creates and removes its crash guard there. Give them private `XDG_*` directories as hidden sessions have (`gtk-smth-mcp`'s `hidden.rs`), and check the suite still passes ([findings](findings.md#findings-from-hidden-sessions-2026-12-18))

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

- [ ] Bugs from the 2026-12-18 sweep, each with an `#[ignore]`d test in `gtk-smth/tests/sweep_bugs.rs` to turn on with its fix ([findings](findings.md#findings-from-a-sweep-for-bugs-and-frame-times-2026-12-18)):
      a narrow `PaneLayout` container leaks through `SnapState.held` (a cycle with its scrolled window);
      a container unmapped mid-animation (a switched-away stack page) ticks for ever;
      `item.index()` from a child's allocation panics (`slots` borrowed in `layout_and_place`);
      a covered tab taken out and put back in the same turn can't be targeted;
      `SpringAnimation` never settles when its widget is unrealized mid-flight;
      a NaN target leaves a spring NaN for ever (`timed.rs` likely too);
      `SpringValue` with precision 0 never settles;
      `SharedTransition::progress()` panics from a draw inside the target;
      `SharedBounds::key()` panics after its element's key is set to `None`;
      with reduced motion, the leaving picture of a row arriving out of view never fades;
      a tab group stays collapsed when its header is removed mid-drag
- [ ] Agent bugs from the same sweep ([findings](findings.md#findings-from-a-sweep-for-bugs-and-frame-times-2026-12-18)): `smth_launch`'s `env` is applied after the hidden session's own variables and can point it at the owner's directories (and get a directory of the caller's deleted); refuse or apply first `SMTH_HEADLESS_*`, `XDG_*`, `DBUS_*`, `GSETTINGS_BACKEND`.
      The agent (and `session.sh`) delete a regular file at the `GTK_SMTH_AGENT` path; remove only sockets.
      The stale-socket sweep and `quick_hello` connect without a timeout and can hang the app's startup for ever
- [ ] The scaled cache's zoom levels: `zoom_for`'s `STEP.powf(k)` and the stepping's `zoom * STEP` differ in the last bit, so `==` between them fails and a level can render twice; compare level indices instead ([findings](findings.md#findings-from-a-sweep-for-bugs-and-frame-times-2026-12-18))
- [ ] At 120 Hz: the scaled cache's fixed 4 ms in-frame GPU budget is half the frame and the first render of a batch is unchecked (one batch took 33.7 ms); tie it to the refresh rate and check before the first render. `ListAnimator`'s per-row `render_texture` inside layout costs up to ~30 ms in the worst removal frames of `long-list`; batch them or keep a node. Shared warm-up pictures are taken inside the layer's snapshot during other animations ([findings](findings.md#findings-from-a-sweep-for-bugs-and-frame-times-2026-12-18))
- [ ] Suspected in the same sweep, to check: the rubber band starting in a non-multiple selection mode after a reorder drag; a shared element dropped from a flight while unmapped staying hidden; `finished` lost when the layer goes right after unmap; nested Scale-mode GPU batches; the agent's `wait` polling on after its client is gone; `GtkText` in password mode read in clear; no pixel cap on `smth_picture`; hidden sessions left behind by SIGKILL ([findings](findings.md#findings-from-a-sweep-for-bugs-and-frame-times-2026-12-18))

## Needs the owner

Hand checks on the ThinkPad (the headless shell has no touchpad or touchscreen), deferred
by the owner on 2026-12-10:

- [ ] `long-list`: a screen reader on the row after the return (the rest of this check
      passed on 2026-12-14; the ThinkPad's accessibility bus wasn't running then)
- [ ] `tabs` demo with Orca (the rest of these checks passed on 2026-12-14; the
      ThinkPad's accessibility bus wasn't running then): a dropped tab says its new
      position and "Part of group …" (or no group); Ctrl+Shift+Page Up/Down at a group's
      edge says "Tab moved into group …" / "Tab removed from group …", and the new
      position after a move

- [ ] A dialog flight on a curve of its own (`TransitionLayer::set_dialog_curve`, 2026-12-17), in a release build: `SMTH_DIALOG_CURVE=expressive SMTH_DIALOG_CONTAINER=1 target/release/gallery`, then the same with `SMTH_DIALOG=sheet`, each left to right and with `SMTH_RTL=1`. Open a photo and close it with the close button, Escape and a click on the dimming; close while it opens and open again while it closes; on the bottom sheet also a swipe down. The box grows out of the tile on the curve with no jump in the first frames, the dialog shows only where the box lands, closing shrinks the box back into its tile, turns keep their speed, and nothing is shown twice. Without `SMTH_DIALOG_CONTAINER` the photo flies on the curve while the dialog opens as libadwaita draws it. ([findings](findings.md#findings-from-a-dialog-flight-on-a-curve-of-its-own-2026-12-17))

- [ ] The agent's real input through the portal on the desktop (phase 5, 2026-12-18; the
      test session checks the portal only up to its dialog, and declines it there).
      The real pointer and keyboard move: leave the mouse alone while an action runs.
      1. `cargo build -p gtk-smth-demos --bin controls`, then
         `GTK_SMTH_AGENT=1 target/debug/controls` and note the socket it prints
         (`listening on …`).
      2. `python3 demos/scripts/smth_agent.py <socket> real`: `available: true`,
         `backend: portal`, `approved_before: false`.
      3. `python3 demos/scripts/smth_agent.py <socket> act '{"action":"click","target":"button \"Say hello\"","real":true}'`:
         the portal's dialog asks to share a window and allow input. Pick the Controls
         window and allow (within a minute). The pointer goes to "Say hello" and clicks:
         the reply's `via` ends in "through the remote desktop portal", its diff has
         `Last: hello`.
      4. `… act '{"action":"type","target":"text-box \"Name\"","text":"Zoë €","real":true}'`
         then `… act '{"action":"key","target":"text-box \"Name\"","key":"Return","real":true}'`:
         `Last: name Zoë €`, no `warning`. `… act '{"action":"scroll","target":"button \"Far 30\"","dy":-200,"real":true}'`
         scrolls the column.
      5. `ls -l ~/.local/state/gtk-smth-agent/`: `remote-desktop-org.example.Controls.token`,
         mode `-rw-------`, the directory `drwx------`.
      6. Quit the app, start it again (step 1) and repeat step 3: no dialog this time.
      7. With the display at a fractional scale (125 %) if the laptop has one, and with
         `SMTH_RTL=1`: step 3 lands on the button.
      8. Declined: remove the token file, start again, step 3, and cancel the dialog:
         `real-unavailable` "the owner declined real input"; `… real` says
         `state: declined`; no token file.

- [ ] A hidden session shown on the desktop (`view: true`, 2026-12-18; checked only inside
      the test session with an extracted `mutter-devkit`). Install `mutter-dev-bin`, then
      `cargo build -p gtk-smth-demos --bin controls -p gtk-smth-agent --bin gtk-smth-mcp` and
      `target/debug/gtk-smth-mcp --run-hidden --view target/debug/controls`: a window
      opens on the desktop showing a session with Controls in it, at the desktop's scale.
      Clicking "Say hello" in it with the mouse works there; the app's own window doesn't
      appear on the desktop. Close the viewer, then Ctrl+C: nothing of it is left
      (`ls $XDG_RUNTIME_DIR/gtk-smth-agent/` is empty)
- [ ] The desktop's document portal has no mount at `$XDG_RUNTIME_DIR/doc` (found on
      2026-12-18; its process still runs). `systemctl --user restart xdg-document-portal`
      brings it back; apps' file choosers and drag and drop of files need it
      ([findings](findings.md#findings-from-hidden-sessions-2026-12-18))

Decisions:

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

- [ ] Keeping `arrange`'s targets from frame to frame: dropped on 2026-12-14. At most
      about 1 % of a frame, and the public layouts' `allocate` may depend on more than
      the container can see. Revisit only if a profile shows `arrange` large
      ([findings](findings.md#findings-from-keeping-arranges-targets-from-frame-to-frame-2026-12-14))
- [ ] Drawing a shadow image's run of shadows once and cutting its strips from it:
      dropped on 2026-12-14, not the same bytes (GSK's drawing depends on the surface it
      draws into; up to 1 of 255 at zoom 3) and no faster for large blurs
      ([findings](findings.md#findings-from-drawing-a-shadow-image-once-and-cutting-its-strips-from-it-2026-12-14))

## Then

- [ ] **An agent interface** for apps built with gtk-smth (asked by the owner on
      2026-12-17), so an AI agent, a test or anybody else can read and act on an open
      window without guessing from a screenshot. Off unless the app is started with a
      switch (an environment variable, like GTK's `GTK_DEBUG=interactive`); debug builds
      first, release builds later only behind a guard so other programs on the machine
      can't drive the app. For gtk-smth apps only, not any window on the desktop.
      - Structured state without a screenshot: the widget tree with each widget's box in
        window coordinates, role, label, enabled/focused/selected, scroll position, and
        what only gtk-smth knows: what is mid-animation, where a flying element is drawn
        now and where it lands, and when everything has settled (so an agent knows when
        to wait).
      - An annotated picture: the app renders its own window (no screen-capture portal
        needed on Wayland) with numbered boxes matching the ids in the structured state.
      - Acting by id instead of coordinates: activate, focus, type, scroll to, select,
        drag a child to a place; the app does it itself (Wayland doesn't let apps inject
        input).
      - Real input as an option, through Mutter's remote desktop as the headless tests
        already do (on the desktop that needs the owner's approval each session).
      - Served over a local D-Bus or socket connection, with an MCP server on top for
        agents. It could replace some of the hand-written `drive-*.py` scripts in tests.
      - A separate `gtk-smth-agent` crate in this workspace, released with the same tag,
        over a small read-only introspection API in `gtk-smth` (decided by the owner on
        2026-12-17: keeps the library lean, the agent's dependencies its own).
      - Designed in [docs/agent-design.md](docs/agent-design.md) (2026-12-17); the owner
        accepted all twelve recommendations the same day (its "Decisions" section: a Unix
        socket with JSON lines, `GTK_SMTH_AGENT`, the `introspect` feature, opt-in with
        `gtk_smth_agent::start()`, names worked out in-process and compared with AT-SPI,
        a hand-written MCP layer, real input only in the headless shell for now).
      - Seven phases: 1. read-only tree and settled, 2. picture, 3. actions, 4. MCP
        server, 5. drags and real input, 6. release-build guard, 7. documentation and
        guidance (a guide chapter, the command reference, the tree format, a short guide
        for AI agents on the read, act, wait loop and saving tokens, the headless tests,
        wiring the MCP server into Claude Code and other clients, README, crate docs,
        CHANGELOG).
      - Phase 1 done (2026-12-17): the `introspect` feature, the `gtk-smth-agent` crate
        with the read-only commands and `wait`, the demos opted in, the tests in
        `demos/tests/agent.rs` and the AT-SPI comparison (findings in `findings.md`).
      - Phase 2 done (2026-12-17): `picture`, the window rendered in-process with its
        popovers, numbered marks matching the tree's ids, crops, scale and size caps;
        the same bytes as the screen at scale 1 and 2 with the GPU and the Cairo
        renderer; its cost and the frame pacing measured (findings in `findings.md`).
        Open: on a scale 2 screen, full-size pictures taken every 100 ms drop 0 to 5
        frames in 6 s that their turns of the main loop don't account for (16 px ones
        drop none); find what off the main loop does it (the read-back, the PNG).
      - Phase 3 done (2026-12-17): `act`, every action of the design's table, reorder
        drags included, settled and answered with a diff; `node`'s actions and
        shortcuts; the Python client `demos/scripts/smth_agent.py` with
        `agent-long-list.py` and `agent-dialog.py`; the `controls` demo; the tests in
        `demos/tests/agent/act.rs`, one against real keys through the shell (findings
        in `findings.md`). Next: phase 4, the MCP server.
      - Phase 4 done (2026-12-17): `gtk-smth-mcp`, an MCP server over stdio with eight
        tools (apps, launch, tree, find, node, wait, picture, act), several apps at
        once, MCP 2026-07-28 and the three revisions before it; the tests in
        `gtk-smth-agent/tests/mcp_protocol.rs` and `demos/tests/agent_mcp.rs` (findings
        in `findings.md`). Next: phase 5, real input.
      - A real agent session on a real app (2026-12-18) found eleven problems, all
        fixed: caret frames no longer keep a window from settling, modal dialogs,
        windows and popovers make what's behind them inert, names don't take in
        popovers, keys warn about the app's own key controllers, `wait` on a rebuilt
        widget is `gone` at once, `node` finds pruned nodes and lists only the actions
        that apply, bare `GtkText` fields show, tags keep off labels, `act` takes
        `until`. The `agent-cases` demo and `demos/tests/agent/cases.rs` hold the
        cases; the design doc's "Findings from a real-app test" and `findings.md` the
        details. Keys for the app's own key controllers came with phase 5's real input.
      - Phase 5 done (2026-12-18): real input (`real: true` on `act`, and `long_press`,
        `hover`, `tap`, `swipe`) from inside the app, debug builds only: through the
        remote desktop portal with the owner's approval kept by a restore token, or in
        the test session through Mutter on the app's own window streams; in-app rubber
        bands; the `real` command, the switch's `real=`, the MCP server's `real`
        options; tests in `demos/tests/agent/real.rs` against the in-app actions at
        scale 1 and 2, left to right and right to left (findings in `findings.md`).
        Found and fixed on the way: a rubber band drawn with a mouse never selected.
        Left: the owner's check of the portal on a desktop (Needs the owner). Next:
        phase 6, the release-build guard.

- [ ] `long-list` sorted by "Number ↓" shows a blank list until it is scrolled (also with
      `SMTH_ANIMATE=0`, a stock list view; found with the agent on 2026-12-17). Find
      whether it is the demo's sorter change or GTK's list view.

- [ ] Decide what goes into libadwaita (an animated layout container, a multi-value spring)
      and whether anything needs GTK itself
