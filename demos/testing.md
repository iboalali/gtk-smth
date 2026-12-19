# Scripted runs and tests

The environment variables that turn the demos into benchmarks, recorded tours and checks,
how they run in a headless GNOME Shell, the scripts that drive them with real input, and
what the test suites cover. How to build and start the demos: [README.md](README.md).

## Variables

| Variable | Effect |
|---|---|
| `SMTH_BENCH=<seconds>` | Adds 20 cards (34 in total), then every 120 ms shuffles, resizes a card, or changes the column count or layout, so most changes land mid-animation. Prints the frame stats, the CPU time per frame by phase (update, layout, paint, and paint split into snapshot and rendering) and the frames presented (how many, the rate on screen, the refreshes without a new frame), the tail of the frame times (median, 95th and 99th percentile, longest, how many longer than a refresh), and quits. `tiles-prototype` also prints the time spent snapshotting the cards per frame, how many moving cards were drawn from cached images (software rendering) and how many scaled cards from textures. |
| `SMTH_RENDER_PROFILE=1` | With `SMTH_BENCH` in the tile demos and `mail` (or `SMTH_OPEN_BENCH` in `long-list` and `springs`, a few frames of each opening while the page is on its way): keeps a few frames' render nodes and, at the end, draws them again with Cairo, printing the whole frame's time and what each render node type costs (the time saved when it is left out). |
| `SMTH_SOFTWARE_EFFECTS=light` | In the demos with shared elements: the layer draws the container transform's scrim and shadow the lighter way with software rendering (`TransitionLayer:software-effects`); `full`, the default, is the full look. `springs`' `SMTH_OPEN_BENCH_AB=1` measures both in turn in one run. |
| `SMTH_RASTER_CACHE=0` | With software rendering, draw moving children live instead of from cached images (`AnimatedContainer`), to compare. |
| `SMTH_SCALED_CACHE=0` | Draw children scaled while they move (`scale`, in an `AnimatedContainer` or flying into a `ListAnimator`'s list) live in every frame instead of from a texture of their drawing, to compare (the tile demos, `expensive`, `board`; the benches of `tiles-prototype`, `expensive` and `board` print how many frames were drawn from a texture kept, how many textures were rendered and how many drawn live, with Cairo how many were rendered between frames, the time that took and how often a render was put off for lack of time, and how many were rendered inside a frame after waiting and in what time, and with a GPU renderer how many textures were rendered in how many renders and how often a child was drawn another way while it waited for one). |
| `SMTH_SCALED_SHADOWS=0` | With the Cairo renderer, draw the blurred shadows of children scaled while they move (or settling, or only moved) live instead of from images of them, to compare (the benches of `tiles-prototype` and `expensive` print how many frames were drawn with shadows from images and how many images were rendered); in `mail`, `long-list` and `springs` also those of the page drawn under a whole-page container transform's scrim, and the container transform's own shadow (see `SMTH_KEPT_SHADOWS`). |
| `SMTH_KEPT_SHADOWS=0` | With the Cairo renderer, blur the full look's container transform shadow again in every frame (a small one of the same geometry, put together) instead of mixing it from the renderer's drawings kept from frame to frame, to compare. `SMTH_SCALED_SHADOWS=0` turns it off too. The benches of `mail`, `long-list` and `springs` print how many shadows were drawn from kept drawings, how many were blurred in their frame while the drawings were rendered, and how long rendering those between frames took. |
| `SMTH_ANIMATE_HIDING=0` | `tiles-prototype`: `animate-hiding` off (hidden cards go at once and the container keeps no drawings), to compare the cost with `SMTH_BENCH`. |
| `SMTH_DRAG=1` | Drags the first card along a path across the grid for 2.4 s, drops it, prints the stats and quits. |
| `SMTH_SHOWCASE=<file.mp4>` | Records a scripted ~13 s run (shuffle, resize, column changes, List, Masonry, Featured, back to Grid, drag and drop) into a video and quits; needs `ffmpeg`. Every painted frame is rendered inside the app onto a 60 fps timeline, so the video plays at real speed. Recording costs frame time: judge motion from the video and speed from `SMTH_BENCH`. |
| `SMTH_CAPTURE=<dir>` | With a bench or drag run, saves a few mid-animation frames as PNGs. |
| `SMTH_FEATURES=<file.mp4>` | `tiles-prototype`: records the container features (removal and Undo mid-fade, hiding and showing mid-animation, keyboard reordering, scrolling a focused card into view, right to left), then switches to the unscrolled window and prints the measured sizes. With `SMTH_CAPTURE`, saves PNGs of each step. The relm4 showcase also removes two cards and moves one with the keyboard at the end, then selects with a rubber band and Ctrl+click, shuffles and removes the selected. |
| `SMTH_SELECTION=<file.mp4>` | `tiles-prototype`: records selection (Ctrl and Shift clicks, rubber bands with and without Shift, the selection riding along through a shuffle, a drag and keyboard reordering, keyboard selection, Ctrl+A, removing a selected card and Undo, right to left, a rubber band that autoscrolls). With `SMTH_CAPTURE`, saves PNGs of each step. |
| `SMTH_FLOWBOX=<file.mp4>` | `tiles-prototype`: records what came from `GtkFlowBox`: filtering (and turning around mid-fade), sorting by number and size and back, homogeneous Masonry, spacing, children per line, a drag to reorder that autoscrolls and is cancelled with Escape. With `SMTH_CAPTURE`, saves PNGs of each step. The `tiles-model` and `tiles-relm4` scripted runs also filter, sort, and change homogeneous and spacing. |
| `SMTH_LAYOUTS=<file.mp4>` | `tiles-prototype`: swaps the container through every layout in the drop-down (Flow and the ring included), selecting three cards in turn on the ring so it turns (once mid-turn), and prints each layout's roles and features. With `SMTH_CAPTURE`, saves each swap mid-animation and settled. |
| `SMTH_HIDE_TOUR=<file.mp4>` | `tiles-prototype`: hidden cards fade out as pictures (`animate-hiding`). Hides every third card (each one in view leaves exactly one picture, drawn from the first frame where it was and fading all the way out, never the card live meanwhile; cards out of sight leave none), shows them again (drawn live, no picture), hides them and shows them again mid-fade (they turn around from the picture, no jump), hides them while the cards move after a shuffle (each picture starts on its card's way, between where it was drawn and where it was heading), and hides one card and removes it at once; every painted frame checked. `checks: N ok, M failed`, exit status 1 if one failed. `-` for no video. Works with `SMTH_REDUCED_MOTION=1`, `SMTH_RTL=1`, `SMTH_TIMED` and `GSK_RENDERER=cairo`. |
| `SMTH_FADE_TOUR=<file.mp4>` | `tiles-prototype`: a card's content crossfades while it moves (`content-fade`; a card shows its span and more lines when taller). Resizes a card with each size mode and fade mode (exact and crossfade, scale and fade in, clip and fade through, exact and fade out), moves it as a picture and changes its content twice on the way (a new picture, then live), resizes it and back mid-crossfade (from the mix), resizes it with the option off (no crossfade) and changes its content at rest with `crossfade_content`. Every painted frame checked: both looks drawn with the mode's opacities (crossfade summing to one, fade in with the old look whole, fade out with the new one whole, fade through one of them at nothing), each crossfade beginning on the old look as drawn, going one way without a jump, ending on the new look and then the live card. At reduced motion resizes don't crossfade content (the card crossfades from its old place) and `crossfade_content` still does. `checks: N ok, M failed`, exit status 1 if one failed. `-` for no video. Works with `SMTH_REDUCED_MOTION=1`, `SMTH_RTL=1`, `SMTH_TIMED` and `GSK_RENDERER=cairo`. |
| `SMTH_PANES=<file.mp4>` | `panes`: opens and closes panes, reorders one, squeezes the view into the row, scrolls to a focused pane, lets go between two (it snaps), swaps to Grid and back and widens again, printing the boxes and the scroll position after each step. With `SMTH_CAPTURE`, saves PNGs of each step. |
| `SMTH_SPRINGS=<file.mp4>` | `springs`: clicks (the second one mid-flight), zooms in and back out mid-flight, sends the boxes while zoomed out, printing box 1's position and velocity around each retarget, and quits. With `SMTH_CAPTURE`, saves PNGs. `SMTH_SPRINGS=-` runs it without a video: the recorder writes an idle stretch's frames in one go when drawing resumes, which stalls the frame clock for a moment, so take PNGs from a run without it. |
| `SMTH_CURVES=<file.mp4>` | `springs`: the curves page; plays every curve, sends the emphasized one back at about 40 % of its time, prints the linear curve's progress after the first frames (the time that counted) and value and speed around the retarget, and quits. `-` for no video; `SMTH_CAPTURE` saves PNGs. |
| `SMTH_REDUCED_MOTION=1` | Asks GTK for reduced motion first (GTK ≥ 4.20): in `springs` everything jumps; in the tile demos and `long-list` the container and the list animator crossfade instead of moving. |
| `SMTH_TIMED=<ms>[,<easing>]` | The tile demos (`AnimatedContainer`) and `long-list` (`ListAnimator`) run on a timed curve instead of their springs; the easing is a preset's label in lower case with dashes (`emphasized`, the default, `standard`, `standard-decelerate`, `ease-in-out`, ...). |
| `SMTH_SLOW_FIRST_FRAME=<ms>` | The first frame of each animation sleeps that long after painting (`springs`, the tile demos, `long-list`), like a frame that builds many widgets; `SMTH_PACING_GUARD=0` turns the frame-pacing guard off to see the jump it prevents. Not for benchmarks. |
| `SMTH_BOARD=<file.mp4>` | `board`: moves a card on by its button (checks that it flies, starts where it was, is drawn by the layer and lands), one with Ctrl+→ (focus follows), one on mid-flight into the next column (no jump), one out of a scrolled column, drags one down its column (the container's own drag), drags one out of Doing (`drag-out`: it leaves, no picture is left) into To do (`begin_drop`, `drop_motion`, `finish_drop`, as the drop target does; it settles from where it is let go and gets the right position in the set), drags one out and cancels (it flies back from where it was let go, and is back where it was), with Scale on moves one into the narrow column (laid out at its final width while it flies), and drags one into a second window, then moves a row out of the Backlog (a stock list view with a `ListAnimator`) into To do, a card from To do into the backlog's top, and one to a place far down the backlog that isn't shown, then drags one from Doing over the backlog (the rows part, the gap follows, closes when it leaves and on a cancel, every frame) and drops it there (it flies from the card's box into the gap, drawn once, the rows still), then flies a card into the backlog in each of its size modes (clip, reflow, scale, picture) with the card's look crossfading into the row's (the row laid out and drawn as the mode says, the opacities summing to one, the card's only falling) and one out into To do crossfading into the card, then a long and a short card at once in `per-card` (each with its own options: the long one re-flowed, the short one scaled from a picture), checking every painted frame of each (drawn once by the layer, the list's row put aside, no picture left where it was, from the first frame; lands in the row's box, or just over the list's edge), printing `check ...: ok` lines and `checks: N ok, M failed` (exit status 1 if one failed). `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs; works with `SMTH_BOARD_MODEL`, `SMTH_RTL`, `SMTH_REDUCED_MOTION` and `SMTH_TIMED`. |
| `SMTH_BACKLOG_MODE=clip\|reflow\|reflow-width\|scale\|picture`, `SMTH_BACKLOG_FADE=none\|in\|out\|cross\|through` | `board`: how a card flying into the backlog is sized (the `ListAnimator`'s `size-mode`; `picture` is `scale` with `move-as-picture`) and whether its look crossfades into the row's (`content-fade`, also the columns' for the way out), as the header's **Backlog** menu and **Fade** toggle set them. |
| `SMTH_BACKLOG_BENCH=<seconds>` (`board`) | Moves To do's first card into the backlog's top and back every 700 ms for that long and prints the CPU per frame (by phase) and the tail of the frame times of the frames in which a card flies into the backlog, in the mode `SMTH_BACKLOG_MODE` and `SMTH_BACKLOG_FADE` set; run the modes in interleaved rounds to compare. |
| `SMTH_GALLERY=<file.mp4>` | `gallery`: opens a photo (checks that every shared element flies, that the photo's progress is the page's and its box in step with the page in every frame, that it is drawn by the layer and not in place, grows all the way and ends in the large photo's box), goes back, turns around mid-flight (libadwaita's page jumps there, the photo doesn't), opens one that loads slowly (held at the tile, then catches up), and opens the last tile of the scrolled grid; for every step it checks on every painted frame that the photo was drawn exactly once (never missing, never twice). With `SMTH_GALLERY_STACK=1` it runs on the stack (the photo starts in its tile's box) and also drags the photo down and lets go early (it follows the drag, then runs back to the detail page), then drags it far (it closes). Prints `check ...: ok` lines and `checks: N ok, M failed` (exit status 1 if one failed). `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs; works with `SMTH_RTL` and `SMTH_REDUCED_MOTION` (the checks of the path are left out then; on the navigation view nothing flies then, the pages crossfade). |
| `SMTH_MAIL=<file.mp4>` | `mail`: opens a message (checks in every frame that one container transform is drawn by the layer, that it is as far open as the page is in, that neither end draws itself in place meanwhile, that it starts in the row's box and ends in the page's), goes back, turns around mid-way (the look goes on from where it was at its speed, no jump), opens the editor out of the Compose button and closes it, and opens a row far down the scrolled list. With `SMTH_MAIL_EXPLICIT=1` the same on the app's own transitions. Prints `check ...: ok` lines and `checks: N ok, M failed` (exit status 1 if one failed). `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs; works with `SMTH_RTL` and `SMTH_REDUCED_MOTION` (the checks of the way are left out then: on the navigation view nothing flies, the pages crossfade; the app's own transitions crossfade in place). |
| `SMTH_SPLIT=<file.mp4>` (`split`) | A list beside a detail pane in a `GtkPaned`, the setup of an app with a list and a detail pane: opens an item (its row grows into the pane, its number, title, status and type fly to the pane's header above the box), switches to another (the pane closes into the old row while the new row opens into it), switches again mid-way, and closes; for each, on every painted frame, that no flight is held at its source, that it takes its 300 ms, and when switching that both boxes are on their way at once; then that everything is drawn in place again (opening from the keyboard: `demos/tests/split_keys.rs`). `checks: N ok, M failed`, exit status 1 if one failed. `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs mid-way; `SMTH_SPLIT_TITLE=bounds\|scale\|clip` sets how the titles fly (default `bounds`, see [text](../docs/shared-elements.md#text-and-pictures)); works with `SMTH_RTL` and `SMTH_REDUCED_MOTION`. |
| `SMTH_MAIL_PROBE=1` | `mail`, for [scripts/drive-mail.py](scripts/drive-mail.py): maximized, opens a message, prints `probe: ready`, then checks every frame of each navigation transition it sees and prints how it ended. |
| `SMTH_BENCH=<seconds>` (`mail`) | Opens and closes a message every 700 ms for that long, prints the CPU time per frame (by phase) and how many pictures were taken and used, and quits. `SMTH_MAIL_SHARED=0` is the same navigation without shared elements, `SMTH_MAIL_FADE=in\|out\|cross\|through` sets the fade mode, `SMTH_MAIL_PICTURE=always\|never` the picture policy, `SMTH_MAIL_PLAIN=1` leaves out the scrim and the shadow (`scrim` or `shadow`: only that one). |
| `SMTH_GALLERY_DIALOG=<file.mp4>` (`gallery`) | The details dialog's tour (`-` for no video): a photo opens into the dialog from its tile and closes back into it, is closed while it opens (it turns around), and opens from the photo's page; every frame checked (drawn by the window's hook above the dialog, in step with the dialog's sheet, never missing, never twice), and the focus back where it was. `checks: N ok, M failed`, exit status 1 on a failure. Works with `SMTH_DIALOG=floating\|sheet\|alert`, `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` (nothing flies) and `GSK_RENDERER=cairo`. |
| `SMTH_DIALOG_CURVE=expressive\|expressive-slow\|material` (`gallery`) | Flies the details dialog's elements on that curve (`TransitionLayer::set_dialog_curve`) instead of the sheet's progress; the dialog tour then checks every frame against the curve. `SMTH_DIALOG_CONTAINER=1` wraps the whole dialog (not an alert) in a container transform from the photo's tile, which hides the sheet while it flies with a curve set. |
| `SMTH_GALLERY_DIALOG_PROBE=1` | `gallery`, for [scripts/drive-dialog.py](scripts/drive-dialog.py): maximized, opens photo 4's details from the grid and prints `probe: ready close=X,Y photo=X,Y` when the dialog is open (with a bottom sheet, its drag handle shown, so the mouse can swipe it), `probe: pointer X,Y` as the pointer moves, checks every frame of each opening and closing (`check dialog: ...`) and prints how it ended (`probe: finished committed=... open=...`); it opens the dialog again after it has closed. |
| `SMTH_DIALOG_BENCH=<seconds>` (`gallery`) | Opens photo 7's details from the grid and closes them every 700 ms, prints the CPU per frame of the frames in which the dialog moves. `SMTH_GALLERY_ELEMENTS=0`: the same dialog with nothing shared. `SMTH_DIALOG_METER=1` splits the window's content's snapshot from the rest. |
| `SMTH_GALLERY_PROBE=1` | `gallery`, for [scripts/drive-gallery.py](scripts/drive-gallery.py): maximized, opens a photo, prints `probe: ready`, then checks every frame of each navigation transition it sees (`check swipe: ...`) and prints how it ended (`probe: finished committed=... on_detail=...`). |
| `SMTH_BENCH=<seconds>` (`gallery`) | Opens and closes a photo every 700 ms for that long, prints the CPU time per frame (by phase) and the large photo's layouts per frame, and quits. `SMTH_GALLERY_ELEMENTS=<0..5>` sets how many of the five elements are shared (0: the same page switch without shared elements), `SMTH_GALLERY_PICTURE=always` flies them as pictures and `never` live (the default, `auto`: live, and text from a picture when one is there; the line printed says how many pictures were taken and how many frames drew from one that was there), `SMTH_GALLERY_RESIZE=clip` clips instead of scaling. The frames per second it prints count the pauses between two switches as dropped frames: compare the CPU time. |
| `SMTH_BOARD_MODEL=1` | `board`: each column bound to a `GListStore`. |
| `SMTH_BOARD_PROBE=1` | `board`: maximized, printing `probe:` lines with every card's place (window coordinates), the pointer, and the drag and drop's events (`drag-begin`, `drop-enter`, `drop column … taken`, `cancel`, `put-back … flying`), for driving it with real input from outside, such as a headless GNOME Shell's remote desktop pointer (see below); with `SMTH_CAPTURE` it saves frames after a cancel. |
| `SMTH_BENCH=<seconds>` (`expensive`) | Switches the columns every 700 ms for that long, prints the frame stats (with the CPU per phase, the frames presented and the tail of the frame times), the document layouts and measures per frame, and quits. `SMTH_SIZE_MODE=exact\|text\|clip\|scale\|picture\|documents` picks the mode (default exact), `SMTH_LABELS=<n>` the labels per document (default 150), `SMTH_TICK=<n>` a bar in each document drawn anew every `n` frames (content that keeps changing while it moves). |
| `SMTH_TABS_PROBE=1` | `tabs`: the first window maximized, printing `probe:` lines with its tabs' places (window coordinates), the pointer, every window's tab count and the drag and drop's start and end (`drag-out`, `drag-begin`, `cancel` with `on nothing`, `dnd-finished` with `not taken` and `on nothing`, `put-back` with the window coordinates it flies back from, `tear-off`), for driving it with real input from outside, as `SMTH_BOARD_PROBE` does for `board`. `SMTH_TABS_PROBE=2` also opens a second window over the first, which reports the pointer as `pointer2` (`drag-pointer2` during a drag and drop). |
| `SMTH_TABS_MODEL=1` | `tabs`: every window's strip is bound to a `GListStore`; with `SMTH_TABS` the tour runs on it (the group steps are skipped). |
| `SMTH_TABS_MULTIPLE=1` | `tabs`: the first window starts with multiple selection on (**Select several**). |
| `SMTH_TABS=<file.mp4>` | `tabs`: opens tabs until the strip scrolls, selects the last (it scrolls there), closes two with the pointer held over the strip (widths held) and lets go, pins one, groups two and collapses the group, drags a tab past the group and moves one with the keyboard, scrolls with the pinned tab staying put, marks a tab out of view as needing attention, opens a second window and drags a tab into it (live placeholder) and another one past it, drags a tab out of the first window (the strip scrolls back by half a tab and holds the widths) and cancels (it flies back from where it was let go, and is in view), then turns on multiple selection, selects two tabs with a click and a Ctrl+click, joins them, drags them with a third selected tab (they gather and move as one), drops all three on the second window (side by side, still joined, the held tab active), drags the joined pair out and cancels (each flies back from its part of the drag's picture, joined), unjoins them, and drags a pinned tab, a tab of the group and another selected together (the pinned one goes back to the pinned tabs, the grouped one leaves its group), and checks that the tabs of a drag out are measured from the run's left edge with the drag's picture laid out to match, printing the order, the widths and the scroll position after each step, `check ...: ok` lines and `checks: N ok, M failed` (exit status 1 if one failed). `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs of each step. Works with `SMTH_RTL=1` (the drags and scrolls mirrored), `SMTH_REDUCED_MOTION=1` and `SMTH_TABS_MODEL=1`. |
| `SMTH_A11Y_CYCLE=<seconds>` | `panes`: the next layout every few seconds (Panes, Grid, List, ...), for watching the roles change in an AT-SPI client. |
| `SMTH_SELECTION_MODE=none\|single\|browse\|multiple` | `tiles-prototype`: start in that selection mode (default multiple). |
| `SMTH_FEATURES=<file.mp4>` (`tiles-model`) | Selects three cards, then shuffles and sorts (one `splice`), moves the first card to the end (remove + insert), reorders with the keyboard and by dragging, inserts, removes the selected and widens a card through its object; after each step checks that the container matches the store (`check ...: ok`). |
| `SMTH_BENCH=<seconds>` (`long-list`) | Scrolls up and down continuously (10 px per frame over 6000 px) while inserting, removing, filtering, sorting and shuffling every 150 ms; prints the frame stats (with the CPU per phase and the frames presented) and quits. `SMTH_ANIMATE=0` runs it on the stock list view (no animator in the widget tree), `SMTH_GRID=1` on a grid view, `SMTH_ITEMS=<n>` with another size. |
| `SMTH_DEMO=<file.mp4>` (`long-list`) | Records a tour (insert, remove, move, filter, sort, shuffle, sections, live changes while scrolling, grid view, removal and reflow in the grid) and prints, two frames after each step, whether rows move and how many pictures of gone rows fade. `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs mid-animation. |
| `SMTH_COLUMNS_TOUR=<file.mp4>` (`columns`) | Opens a file and closes it into its cell, then with the view sorted by a header, scrolled away, scrolled away in the middle of the way back, the file removed, and `Resolve::Reveal`; every step checked on every painted frame (from and into the cell, or over the edge of the rows below the header and cut off there; drawn once; no jump), and the focus back in the view. `checks: N ok, M failed`, exit status 1 if any failed. Works with `GSK_RENDERER=cairo`, `SMTH_RTL=1`, `SMTH_COLUMNS_OPEN=bounds`, `SMTH_REDUCED_MOTION=1` and `SMTH_ANIMATIONS=0`. `SMTH_OPEN_BENCH=<seconds>` opens and closes a file every 700 ms and prints the CPU per frame while the page is on its way; `SMTH_COLUMNS_SHARED=0` is the same without shared elements. |
| `SMTH_LIST_TOUR=<file.mp4>` (`long-list`) | The tour of the rows that open into a page (shared elements in a list): opens a row and goes back into it, to the row the page went on to, over the list's bottom edge to a row that isn't built (nothing scrolled), with the list scrolled to the row (`Resolve::Reveal`), with `Resolve::Lost`, after the row was removed, after a sort, with the list scrolled away in the middle of the way back (over the top edge), open-back-open in quick turn, then the same in the grid and with rows that open as containers. Every step is checked on every painted frame (it flew from the row, it is drawn exactly once, where it went, no jump, nothing left hidden); ends with `checks: N ok, M failed`, exit status 1 if any failed. `-` for no video. Works with `GSK_RENDERER=cairo`, `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` and `SMTH_ANIMATIONS=0` (nothing flies then, and the checks say so), `SMTH_ANIMATE=0` (the stock list view), `SMTH_GRID=1`, `SMTH_OPEN=row`. |
| `SMTH_OPEN_BENCH=<seconds>` (`long-list`) | Opens a row and goes back every 700 ms for that long, prints the CPU time per frame (by phase) of the frames in which the page is on its way, and quits. `SMTH_OPEN=number\|row\|off` picks what is shared (`off`: the same navigation without shared elements), `SMTH_OPEN_FAR=1` has the page go on to the row 1000 further 350 ms before it goes back (`SMTH_STEP_GAP=<ms>`, `0`: in the same turn of the main loop) (over the edge, or with `SMTH_RETURN=reveal` to the row the list is scrolled to; `SMTH_RETURN=fade`: nothing flies), `SMTH_GRID=1` and `SMTH_ANIMATE=0` as above. `SMTH_FRAME_LOG=1` also prints every frame of each navigation (the time since the frame before, the CPU time by phase, the rows the factory bound since the frame before), the longest frame of each push and pop, and how long each `pop()` call took. |
| `SMTH_SPRINGS_TOUR=<file.mp4>` (`springs`) | Opens a box of the canvas into its page and closes the page into it: at rest, with the boxes sent elsewhere while the page is open, moving on the way back, opened while they move, zoomed in, and turned around mid-push; every step checked on every painted frame (the flight's closed end where the box is in that frame, its box the container transform's at its openness, the box drawn once: by the canvas or by the layer), and the focus back on the canvas. `-` for no video; `SMTH_CAPTURE=<dir>` saves PNGs of the first opening and closing. Works with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1`, `SMTH_ANIMATIONS=0` and `GSK_RENDERER=cairo`. |
| `SMTH_TOUR=<file.mp4>` (`declarative`) | The same tour for every `SMTH_BUILD`: the look each build declared (the album's container transform, the photos' fit, the layer following the view, every tile keyed), a photo opened and closed, closed after the grid was scrolled away (over the edge, nothing scrolled, the recycled tiles keyed with their new items), an album opened and closed as a container transform, the details dialog opened and closed (drawn by the window's hook), and the zoom in and out (an explicit transition, its end counted by the app: a template callback, a closure, or a relm4 message); every transition checked on every painted frame (flown, landed where its end is, never missing, never twice). `-` for no video. `checks: N ok, M failed`, exit status 1 on a failure. Works with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` (nothing flies on the navigation view or into the dialog; the zoom crossfades) and `GSK_RENDERER=cairo`. |
| `SMTH_BENCH=<seconds>` (`declarative`) | Opens and closes photo 8 every 700 ms (`SMTH_BENCH_CASE=album`: album 2, a container transform; `dialog`: photo 8's details dialog from its page), prints the frame stats of the frames that move (with the CPU per phase and the frames presented), and quits; with `SMTH_BUILD`, to compare the three builds. |
| `SMTH_IDLE_BENCH=<seconds>` (`declarative`) | With a photo's page open and nothing moving: the process's CPU time a second and the frames drawn, and quits. |
| `SMTH_SPRINGS_PROBE=1` (`springs`) | For [scripts/drive-springs.py](scripts/drive-springs.py) and [scripts/check-springs-a11y.py](scripts/check-springs-a11y.py): maximized, focuses the canvas and opens box 3, prints `probe: ready`, then checks every frame of each navigation transition it sees and prints how it ended. |
| `SMTH_OPEN_BENCH=<seconds>` (`springs`) | Opens a box and goes back every 700 ms, prints the CPU time per frame of the frames in which the page is on its way. `SMTH_CANVAS_BENCH=<seconds>` sends the boxes around every 700 ms instead, for the frames in which they move. `SMTH_SPRINGS_SHARED=0`: either without shared elements (nothing registered). |
| `SMTH_LIST_PROBE=1` (`long-list`) | For `scripts/drive-long-list.py`: opens a row (with `SMTH_OPEN_FAR=1` the page then goes on to a row that isn't built), prints `probe: ready`, and checks every frame of each navigation that follows. |
| `SMTH_ANIMATIONS=0` (`long-list`) | Turns GTK's animations off in this process (no setting is written). |
| `SMTH_RTL=1` | Starts right to left (`gtk::Widget::set_default_direction`); `SMTH_DRAG` mirrors its path. |
| `SMTH_SEED=<n>` | Fixes the random cards and choices, so different binaries and Pango builds run the same sequence. |
| `SMTH_SIZE_MODE=text`, `clip`, `scale` or `picture` | Starts `tiles-prototype` in that size mode (default: exact; `picture` is scale with `move-as-picture`). |
| `SMTH_CONTENT_FADE=in`, `out`, `cross` or `through` | Starts `tiles-prototype` with that `content-fade` (the ⋮ menu; default: none). With `SMTH_BENCH`, to measure its cost. |
| `SMTH_TEXT=fast` | Starts with `FastLabel` instead of `GtkLabel`. |

## Tours and the headless session

The scripted tours (`board`, `tabs`, `tiles-model`, `long-list`, `tiles-prototype`'s `SMTH_HIDE_TOUR` and `SMTH_FADE_TOUR`) run on
`gtk_smth_demos::tour` ([src/tour.rs](src/tour.rs)): steps keep their order and spacing, and
each check waits for its condition (an animation settled, a card landed; up to 15 s)
instead of looking at a fixed time, so a recording or a busy machine makes a tour longer
rather than failing it. The last line says how long the checks waited in all.

A locked screen stops frame callbacks, and a tour on the desktop opens windows there, so
tests, tours and benchmarks run in a headless GNOME Shell of their own.
[scripts/headless.sh](scripts/headless.sh) starts one (its own session bus, its own
Wayland display, `GSETTINGS_BACKEND=memory` and a throwaway `XDG_CONFIG_HOME`: nothing
shows on the desktop and no setting of it is read or written), runs a command in it and
stops it again; the exit status is the command's:

```bash
demos/scripts/headless.sh cargo test --workspace
demos/scripts/headless.sh env SMTH_SEED=7 SMTH_BENCH=6 target/release/tiles-prototype
demos/scripts/headless.sh env SMTH_LIST_TOUR=- target/release/long-list
demos/scripts/headless.sh env SMTH_COLUMNS_TOUR=- target/release/columns
demos/scripts/headless.sh env SMTH_SPRINGS_TOUR=- target/release/springs
demos/scripts/headless.sh env SMTH_BUILD=relm4 SMTH_TOUR=- target/release/declarative
demos/scripts/headless.sh -s 1920x1080 env SMTH_MAIL=- target/release/mail
```

Real input in the headless shell: its remote desktop interface
(`org.gnome.Mutter.RemoteDesktop`, on the session's bus) takes pointer motion, buttons and
keys, so GTK runs a real `gdk::Drag` (mutter's grab, its drag icon, Escape, drops on other
surfaces). [scripts/drive-board.py](scripts/drive-board.py) drives `board` that way with
`SMTH_BOARD_PROBE` (where the cards are, what the drag does): a drop into another column,
a cancel with Escape, a drop on the header bar and one outside the window, and a card held
over the backlog (the gap opens, follows, closes over the header bar, opens again) and
dropped there, each checked (`checks: N ok, M failed`, exit status 1 on a failure); with
`a11y` it prints a column's and the backlog's AT-SPI children while a drag hovers over
them. It also runs on X11: `headless.sh -x` runs Xwayland in the shell and starts the
command with its display and `GDK_BACKEND=x11`, so the board is an X11 client and the
pointer reaches it through Xwayland (an X11 drag, the drop into the backlog's list view
included). The scripts move the pointer of the session they run in, so they run in the
test session only and refuse to start anywhere else (they look for `SMTH_TEST_SESSION`,
which `headless.sh` sets to its own display):

```bash
demos/scripts/headless.sh demos/scripts/drive-board.py target/release/board captures/real
demos/scripts/headless.sh -x demos/scripts/drive-board.py target/release/board captures/x11
```

On X11 `drive-board.py` (with `a11y` too), `drive-dialog.py` (both kinds of dialog) and
`check-springs-a11y.py` pass. The swipe scripts (`drive-gallery.py`, `drive-mail.py`,
`drive-springs.py`, `drive-long-list.py`) can't run there: they swipe with a finger
scroll, which Xwayland hands on as a mouse wheel's scrolling (X11 has no scroll source),
and libadwaita takes a swipe from a touchpad only (every device Xwayland gives GTK is a
pointer).

[scripts/drive-dialog.py](scripts/drive-dialog.py) closes the gallery's details dialog
with real input through the headless shell's remote desktop: Escape, a click on its
close button, and on a bottom sheet (`SMTH_DIALOG=sheet`) a swipe down half way and
back (it opens again) and all the way. libadwaita takes a bottom sheet's swipe from a
finger on a touchscreen, or from the mouse when the sheet shows its drag handle (a
dialog hides it; the probe shows it); touchpad swipes don't move a bottom sheet. Works
with `SMTH_DIALOG=alert`, `SMTH_RTL=1` and `GSK_RENDERER=cairo`:

```sh
demos/scripts/headless.sh env SMTH_DIALOG=sheet demos/scripts/drive-dialog.py target/release/gallery
```

[scripts/drive-gallery.py](scripts/drive-gallery.py) swipes the gallery's detail page
back the same way (a touchpad scroll with a finger source, which libadwaita's navigation
view takes for its swipe gesture): half way and back and let go (the page and the shared
elements run back), then all the way (the photo lands in its tile), then, in a second
gallery, a little past half way and lets go (the page goes on by itself and pops; the
visible page changes then, which is no turn). The gallery checks every frame of each
(the photo's progress is the page's, it is on the straight line between its two places,
it is drawn exactly once); the script checks how each ended and exits with 1 if anything
failed. `SMTH_RTL=1` swipes the other way:

```bash
demos/scripts/headless.sh demos/scripts/drive-gallery.py target/release/gallery
```

[scripts/drive-mail.py](scripts/drive-mail.py) does the same to an open message in
`mail` (run it the same way, with `target/release/mail`): the container transform
closes with the swipe, opens again when it is let go early, and closes into the row
when it is swiped all the way. Works with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` and
`GSK_RENDERER=cairo`.

[scripts/drive-springs.py](scripts/drive-springs.py) does the same to a box's page in
`springs` (`target/release/springs`): the page closes into the box on the canvas (a
`register_bounds` box) with the fingers, opens again when let go early, and lands in
the box when swiped all the way; the canvas leaves the box out in every frame the
layer draws it. Works with `SMTH_RTL=1` and `GSK_RENDERER=cairo`.

[scripts/check-springs-a11y.py](scripts/check-springs-a11y.py) checks what a screen
reader sees of the boxes of `springs`' canvas, over AT-SPI: the canvas, a group under
it, six buttons "Box 1" to "Box 6" inside it, each shown and a child of the group at
its place; as the demo starts (the boxes were registered before the canvas was in a
window, and nothing has had the focus), and, after going back from box 3's page
with Alt+Left and with the back button pressed through AT-SPI, box 3 focused with the
canvas. Works with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1`, `SMTH_ANIMATIONS=0` and
`GSK_RENDERER=cairo`:

```sh
demos/scripts/headless.sh demos/scripts/check-springs-a11y.py target/release/springs
```

[scripts/check-agent-atspi.py](scripts/check-agent-atspi.py) compares what
`gtk-smth-agent` says of a demo with what AT-SPI says of it: it starts each demo given
with `GTK_SMTH_AGENT` set to a socket in a temporary directory, reads the agent's tree
and the window over AT-SPI, pairs the nodes by role and size, and prints the names that
differ, the box offsets, the nodes AT-SPI doesn't have and the objects only AT-SPI has
(`--strict` exits 1 on any of these). The agent runs only in debug builds, so it takes
`target/debug` binaries. Results are in `findings.md`. The agent's own
tests are `demos/tests/agent.rs` (and its pictures, `demos/tests/agent/picture.rs`),
part of `cargo test --workspace`; they compare the agent's pictures with one frame of
the headless shell's screen cast (`org.gnome.Mutter.ScreenCast` read with
`gst-launch-1.0 pipewiresrc`), and run once more at scale 2 in a
`headless.sh -s 2560x1600` session. `SMTH_AGENT_PICTURE_TO=<dir>` saves a marked picture
of `long-list` there. The actions' tests (`demos/tests/agent/act.rs`, names starting
with `act_`) drive the `controls`, `tabs`, `board`, `long-list` and `gallery` demos
through `act`, run the Python client's scripts, and do the same steps once with real
keys through the shell's remote desktop and once through the agent, comparing the trees
after. The cases a real-app test found (`demos/tests/agent/cases.rs`, names starting
with `cases_`) run on the `agent-cases` demo. The real input tests
(`demos/tests/agent/real.rs`, names starting with `real_`) do actions with the headless
shell's pointer, keyboard and touchscreen (`real: true`) and compare them with the same
actions done in the app; `real_portal_declined` opens the portal's dialog in the headless
shell and declines it. A filter after `--` picks tests by part of their names, with `|` between
alternatives; the scale 2 run needs `at_rest` among them:

```sh
demos/scripts/headless.sh demos/scripts/check-agent-atspi.py target/debug/long-list target/debug/tabs
demos/scripts/headless.sh -s 2560x1600 cargo test -p gtk-smth-demos --test agent -- 'at_rest|during_flight'
demos/scripts/headless.sh cargo test -p gtk-smth-demos --test agent -- act_
demos/scripts/headless.sh -s 2560x1600 cargo test -p gtk-smth-demos --test agent -- 'real_|at_rest'
```

[scripts/smth_agent.py](scripts/smth_agent.py) is a client for the agent in Python's
standard library: `launch` starts a demo with a socket of its own, and the methods are
the commands and actions (`tree`, `find`, `wait`, `picture`, `click`, `type`, `key`,
`select`, …), each raising `AgentError` on a refusal. The scripts on it,
[scripts/agent-long-list.py](scripts/agent-long-list.py) (filter, open a row, back,
clear) and [scripts/agent-dialog.py](scripts/agent-dialog.py) (the first part of
`drive-dialog.py`: the gallery's details dialog closed by Escape and its close button,
the demo checking every frame), need debug builds:

```sh
demos/scripts/headless.sh demos/scripts/agent-long-list.py target/debug/long-list
demos/scripts/headless.sh demos/scripts/agent-dialog.py target/debug/gallery
```

### The MCP server, for AI agents

`gtk-smth-mcp` (built with the workspace: `target/debug/gtk-smth-mcp`) is an MCP server
over stdio for the agent: an AI agent's client starts it, and it passes the tool calls
on to an app's socket (`smth_apps`, `smth_launch`, `smth_tree`, `smth_find`,
`smth_node`, `smth_wait`, `smth_picture`, `smth_act`; see the `gtk-smth-agent` crate
docs and `docs/agent-design.md`). It reaches only debug builds started with
`GTK_SMTH_AGENT`. Its tests run the demos through it:

```sh
cargo test -p gtk-smth-agent --test mcp_protocol         # the protocol, no display needed
demos/scripts/headless.sh cargo test -p gtk-smth-demos --test agent_mcp
```

A client's configuration, as an example only (the full chapter comes with phase 7).
For Claude Code, a command line, or the same as a project's `.mcp.json`:

```sh
claude mcp add gtk-smth -- /path/to/gtk-smth/target/debug/gtk-smth-mcp
# or attached to one app, or with an app of its own started and stopped with it:
claude mcp add gtk-smth -- /path/to/gtk-smth/target/debug/gtk-smth-mcp --app org.example.LongList
claude mcp add long-list -- /path/to/gtk-smth/target/debug/gtk-smth-mcp --launch /path/to/gtk-smth/target/debug/long-list
```

```json
{
  "mcpServers": {
    "gtk-smth": {
      "type": "stdio",
      "command": "/path/to/gtk-smth/target/debug/gtk-smth-mcp",
      "args": []
    }
  }
}
```

With no option it attaches to the one app running with `GTK_SMTH_AGENT=1`, or lets the
agent pick with `smth_apps` or start one with `smth_launch`. Apps it launches inherit
its environment: started from a shell inside `demos/scripts/headless.sh`, they open in
that headless session, not on the desktop.

#### Hidden sessions: real input without the owner's pointer

From Claude Code with the server added as above, ask for the app in a hidden session,
or call the tool so:

```json
{"name": "smth_launch", "arguments": {"command": ["/path/to/gtk-smth/target/debug/controls"],
 "session": "hidden", "scale": 2, "env": {"SMTH_RTL": "1"}}}
```

The app starts in a private, invisible GNOME session of its own: its own D-Bus bus, a
headless GNOME Shell with a virtual monitor (`size`, default `1280x800` logical pixels;
`scale`, default 1), and the owner's look (their fonts, theme, color scheme, accent
color, text scale and contrast, read only). `smth_act` with `real: true` then uses that
session's own pointer, keyboard and touchscreen through Mutter, with no dialog; the
owner's pointer, keyboard and focus are never touched. Everything else works there as
usual, pictures too (the app draws its own window). `smth_apps` marks each app's
session. The session ends with the app, with `smth_apps` `stop`, and when the server
ends or is killed, leaving no process, file or socket behind. Right to left goes
through `env` (`SMTH_RTL` for the demos, a locale for other apps); the variables the
session's isolation rests on (`SMTH_HEADLESS_*`, `XDG_*`, `DBUS_*`, `GSETTINGS_*`, `HOME`,
the displays) are refused there. Each launch gets a
session of its own (about 3 s to start). The server's instructions tell an agent to
prefer this for real input when the app needn't be the owner's own window.

To watch it, `"view": true` shows the session in a window on the desktop (the Mutter
development kit, `/usr/libexec/mutter-devkit`, package `mutter-dev-bin`; `GTK_SMTH_MDK`
names another path). The viewer's window sets the session's size and scale; the owner
keeps their own pointer (input made in the viewer goes to the session too).

The same without MCP:

```sh
claude mcp add controls -- /path/to/gtk-smth/target/debug/gtk-smth-mcp --hidden --scale 2 --launch /path/to/gtk-smth/target/debug/controls
GTK_SMTH_AGENT=/tmp/x.sock target/debug/gtk-smth-mcp --run-hidden --size 1280x800 target/debug/controls
python3 demos/scripts/smth_agent.py hidden --scale 2 target/debug/controls   # prints the socket
```

and in a script, `launch([...], session='hidden', scale=2)` from
`demos/scripts/smth_agent.py`. The tests, nested inside the test session:

```sh
demos/scripts/headless.sh cargo test -p gtk-smth-demos --test agent_hidden
```

[scripts/drive-long-list.py](scripts/drive-long-list.py) swipes back the page of a row
of `long-list` (`SMTH_LIST_PROBE`): half way and back (the element returns to the
page), then all the way: the row's number lands in its row, or, with `SMTH_OPEN_FAR=1`,
leaves over the edge of the list towards a row that isn't built, in step with the
fingers in every frame. `SMTH_RETURN=reveal` scrolls the list to the row instead,
`SMTH_OPEN=row` swipes a row that opened as a container, `SMTH_GRID=1` the grid; also
with `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` and `GSK_RENDERER=cairo`. As a swipe
benchmark: `SMTH_SWIPES=n` swipes all the way n times (the demo opens a row again after
each; with `SMTH_RETURN=reveal` the row the list was scrolled to, the page going back the
other way), and `SMTH_FRAME_LOG=1` has the demo print every frame of each swipe by
phase, with the rows bound since the frame before (`SMTH_OPEN=off`: the same swipes
without shared elements, for libadwaita's own cost):

```bash
demos/scripts/headless.sh env SMTH_OPEN_FAR=1 demos/scripts/drive-long-list.py target/release/long-list
```

What it can't show: the compositor's own drag icon (a window capture doesn't contain it),
so how GNOME Shell's cancel animation and the card flying back look together needs a real
session.

A simulated low-end device (software rendering, half of one CPU core):

```bash
GSK_RENDERER=cairo systemd-run --user --scope -q -p CPUQuota=50% taskset -c 1 \
  env LD_LIBRARY_PATH=$PANGO target/release/tiles-prototype
```

## Tests

`cargo test --workspace` (it needs a display and skips itself without one; run it through
`headless.sh` as above). Every widget test also fails on any GTK warning or critical.
Clicks and rubber bands go through the same code as the gestures (`script_click`,
`script_rubberband_*`; GTK 4 can't synthesize pointer events).

Checks that something moving doesn't jump judge each step per refresh interval of the
frame clock's time (`frame_time`), not per frame: after a frame that came late (a busy
machine, a slow first frame) an animation on frame time is as much further on as the
time that went by, which is no jump, while a step in a frame that came on time counts in
full. Waits for a change to be laid out or drawn count frames (`frames(widget, n)`),
not a fixed time, which can go by without a frame on a busy machine; a wait for
something to settle waits until it is unchanged for a few frames, and one for an input
event sent through the remote desktop until the window has seen it (`tab_strip.rs`'
`Keyboard`). A fixed time stays only where time is what is tested (a pause, an expiry,
a slow frame) and says so. A check that reads a drawing waits for one: an empty drawing
read as transparent makes a "not drawn" check pass on nothing. A check against a
jump compares a step with the steps just before it (as at a turn in
`shared_nav_lists`' `Scene::steps_at_turn`) rather than with a fixed share of the
widget's size, which a jump can stay under: make sure it fails with the code that
prevents the jump switched off. A jump and the way back from it can fall into one late
frame, where a step per refresh interval looks like going on: the frame of a turn is
also checked against where going on at its speed puts it at that frame's time
(`shared_nav`'s `a_late_frame_at_the_turn`). A check that needs some frames inside a short
stretch (the middle of a slide, the frames in which cards are scaled) repeats the
transition until it has seen them in all, checking every one it sees
(`shared_nav_cairo`, `scaled_text`' `drawn_from_textures_and_live_at_rest`): on a busy
machine one late frame can go past the whole stretch.

- **Unit tests**: the layouts, springs, motion, keyboard targets and rubber band; the
  default navigation, transforms (matrix round trip, pivots, mirroring), the `GtkFlowBox`
  port, the pane arithmetic, the easing curves (exact ends, monotonic, against a densely
  sampled Bézier, slopes), additive retargeting (no jump or jolt, on time, folding after
  eight curves), switching between a spring and a timed curve, Material 3's values and the
  animation clock with a simulated slow first frame.
- **[`gtk-smth/tests/widget.rs`](../gtk-smth/tests/widget.rs)** drives the real widget:
  measure in a box and a window, a `.ui` file, notify and bindings, keyboard reordering
  with and without a `reorder` handler, right to left, removal and re-adding, hidden
  children; selection in every mode with clicks, modifiers and keys, through moves,
  reordering, removal and right to left; the rubber band with each modifier, cancelled, in
  right to left; model binding with inserts, removals, splice moves, remove + insert
  moves, keyboard reordering into a `GListStore`, a handler taking over, another model
  type, unbinding; filter and sort functions with selection, keyboard, accessibility and
  the warnings with a model; `.ui` properties for homogeneous, spacing and children per
  line; spacing animating; drag to reorder with the threshold, Escape, a gap, right to
  left, a sort set and a bound store; swapping layouts animates, one layout per
  container; a test layout with transforms, opacity, drawing order, picking by the drawn
  shape and its own navigation; features turned off (selection, rubber band, reordering);
  roles changing while shown and after leaving the window; `FlowLayout` against a real
  `GtkFlowBox` at three widths, homogeneous or not; `PaneLayout` turning into a row,
  scrolling to focus sideways, snapping and back; a `SpringAnimation` on a real frame
  clock, retargeted, unmapped and dropped, and the same for a `TimedAnimation`; reduced
  motion making the container crossfade and springs jump, effects still run; the
  container on a linear timed curve, checked against the curve every frame; a 300 ms
  first frame for `SpringAnimation`, `TimedAnimation` and the container, each also run
  with the guard off to show the test would catch the jump.
- **[`gtk-smth/tests/list_animator.rs`](../gtk-smth/tests/list_animator.rs)**:
  `ListAnimator` with removal, insertion, moves by splice and by remove + insert, the
  selection and sections passing through, rows arriving from and leaving out of view,
  scrolling during a move, rows created mid-flight, filter and sort models, grid moves
  and reflow, keyboard focus on a moved row, reduced motion, and the 300 ms first frame.
- **[`gtk-smth/tests/list_moves.rs`](../gtk-smth/tests/list_moves.rs)**: items flying
  into and out of a list view and a grid view: to and from a bound `AnimatedContainer`,
  between two lists, sent on mid-flight, to a row far down (over the edge) and to one
  scrolled away mid-flight (its widget recycled), `accept-arrivals`, `Departure::forget`,
  `arrive_with` with a new object, a drop (`Departure::expect`), without a layer,
  reduced motion and off; every frame of a flight is drawn once and it lands in its
  row's box.
- **[`gtk-smth/tests/list_drop.rs`](../gtk-smth/tests/list_drop.rs)**: a drop with a live
  gap (`ListAnimator::begin_drop`): the gap opens, follows the pointer and closes, every
  frame (the stand-in's row empty, no row jumping); the drop lands in the gap from the
  pointer, drawn once, the rows still; a drag icon unlike the row (`set_drop_icon`); a
  grid view; sorted and filtered models; a list the app sorts with the gap following
  the pointer (`DropOrder::Pointer`); sections, and the gap passing headers and opening
  a section of its own (`DropSections`); the model changing and the list
  scrolling while it hovers; several items; reduced motion and off.
- **[`gtk-smth/tests/list_sizes.rs`](../gtk-smth/tests/list_sizes.rs)**: how a row flying
  in from a wider, taller card is sized and drawn, every frame read from what the
  animator drew (`arrival_drawn`), the row's allocation and the layer's render nodes:
  `clip` (the default), `reflow-all` and `reflow-width` (laid out at the box's size, put
  back at its own when recycled mid-flight), `scale` (fill width; contain at the start
  edge right to left), `move-as-picture` (one texture; new content frozen, or with
  `content-fade` a new texture, then live), each `content-fade` mode from the card's
  look, carried on into a container mid-crossfade, out into a container in its own size
  mode with a crossfade, a row not built, a drop, a grid view's cells, the properties
  from a `.ui` file, reduced motion and off; each lands in its row's box.
- **relm4**: [`tests/relm4_list.rs`](tests/relm4_list.rs) (`ListAnimator`, a row
  moved between two `TypedListView`s and into a `TypedGridView`, and a drop with a live
  gap into both);
  [`tests/relm4_tabs.rs`](tests/relm4_tabs.rs) drops a tab into a `TabStripLayout` driven
  by a relm4 `FactoryVecDeque` (`finish_drop_with`: the factory inserts the tab, which
  takes over the placeholder's place).
- **[`demos/tests/ring.rs`](tests/ring.rs)**: the ring layout of `tiles-prototype` in a
  real container.
