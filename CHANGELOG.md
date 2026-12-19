# Changelog

Versions of the `gtk-smth` library (`gtk-smth/`). Releases are git tags `vX.Y.Z`. While
the version is 0.x, a breaking change bumps the minor version (0.1 → 0.2); anything else
bumps the patch version.

## 0.5.13 — 2026-12-19

A sweep for bugs and 120 Hz frame times. It fixes a leak in a snapping `PaneLayout`, panics when a child calls into its `AnimatedContainer` or a `SharedTransition` from its own allocation or drawing, animations that never settled (a container unmapped mid-motion, a spring whose widget goes away, a NaN target, a precision of 0), a leaving picture left on screen at reduced motion, and two tab strip cases. `gtk-smth-agent` gets hidden sessions: `smth_launch` with `session: "hidden"` starts an app in a private headless GNOME session where real input never touches the owner's pointer or keyboard. The agent never reads out a password, replaces only a stale socket, can't hang on one, and caps waits and pictures. Three frame-time fixes were measured and dropped: their misses are GTK's, Pango's or the GPU's (see findings.md). Nothing breaks code written for 0.5.12.

### Added

- `gtk-smth-mcp`: hidden sessions. `smth_launch` with `session: "hidden"` starts the
  app in a private, invisible GNOME session of its own: its own D-Bus bus, a headless
  GNOME Shell with a virtual monitor (`size`, `scale`), its own configuration, data,
  cache, state and runtime directories, and the owner's look (their font, theme, color
  scheme, accent color, text scale and contrast settings, read only, in a settings file
  of the session's own). Real input there (`real: true`) goes through that shell's
  Mutter with no dialog and never reaches the owner's pointer, keyboard or focus. Each
  launch gets a session of its own, which ends with the app, with `smth_apps` `stop`,
  and when the server ends or is killed, leaving no process, file or mount behind.
  `view: true` shows the session in a window on the desktop with the Mutter development
  kit (`mutter-devkit`, where installed). `smth_apps` shows each app's session; the
  server's instructions prefer a hidden session for real input. `--hidden` goes with
  `--launch`; `--run-hidden` runs a program in a hidden session for scripts. Debug builds
  only, like the rest of the agent.
- `gtk-smth-agent`: `hello` names the private session the app runs in (`session`).
- `demos/scripts/smth_agent.py`: `launch(argv, session='hidden', size=…, scale=…,
  view=…)`, and `smth_agent.py hidden PROGRAM` from the command line.
- Tests: `demos/tests/agent_hidden.rs` (real input in hidden sessions at scales 1 and 2,
  left to right and right to left, two at once, every way a session ends, the owner's
  look, the viewer where it is installed, the Python client).

### Changed

- `demos/scripts/headless.sh` runs its session through the core it now shares with
  `gtk-smth-mcp` (`gtk-smth-agent/src/bin/gtk-smth-mcp/session.sh`); it works as before,
  and a second signal no longer stops its teardown half-way.

### Fixed

The bugs confirmed in the sweep of 2026-12-18 (`gtk-smth/tests/sweep_bugs.rs` tests each):

- `AnimatedContainer`: a container whose panes snap (a narrow `PaneLayout`) is freed with
  its window. It held its scrolled window strongly, which owns it, so the container, its
  children and the scrolled window leaked.
- `AnimatedContainer`: `AnimatedContainerItem::index` (and `layout_children_items`)
  called from a child's own measure, allocation or drawing no longer panics with a double
  borrow (which aborted the app).
- `AnimatedContainer`: a container unmapped mid-animation while it stays realized (a
  `GtkStack` page switched away) no longer ticks for ever: every motion ends where it is
  going and the tick stops, as a `GtkRevealer`'s does; shown again, it is at rest.
- `AnimatedContainer`: a child partly under a pinned tab that is taken out and put back in
  the same main loop turn can be targeted again once nothing covers it.
- `AnimatedContainer`, `TabStripLayout`: a group collapsed for its header's drag opens
  again when the header is removed or hidden mid-drag (the layout's drag end now runs
  then too).
- `SharedTransition::progress` called from a drawing inside a flight's target as it takes
  off no longer panics with a double borrow.
- `SharedBounds::key` no longer panics when its element's key was taken away; it gives
  the key the box was registered with.
- `SpringAnimation`, `TimedAnimation`: an animation whose widget is unmapped mid-flight
  (taken out of the window, hidden) ends at its target and emits `settled`, as
  `AdwAnimation` does; it stayed animating for good.
- `Spring`, `Timed`: a target that isn't a finite number is ignored; it left the value
  NaN through every later retarget, never settled. One made with such a value rests on
  the next finite target.
- `SpringValue`: a precision of 0 or less (or NaN), which never settled, is taken as the
  type's default.
- `ListAnimator`: at reduced motion the picture of an item that arrives from elsewhere
  into a row out of view fades out; it stayed on screen at full opacity.
- The scaled cache's zoom levels are made from their index, so a step to the next level
  finds a texture rendered for it (the two differed in the last bit, and a level could be
  rendered twice).
- `gtk-smth-mcp`: `smth_launch`'s `env` refuses, in a hidden session, the variables its
  isolation rests on (`SMTH_HEADLESS_*`, `XDG_*`, `DBUS_*`, `GSETTINGS_*`, `HOME`, the
  displays, `DCONF_PROFILE`, `AT_SPI_BUS_ADDRESS`, …). They were applied after the
  session's own and could point it at the owner's directories, bus and settings (and a
  directory of the caller's was deleted when the session ended). Names no variable can
  have are refused everywhere.
- `gtk-smth-agent`: only a socket nobody listens on is replaced at the `GTK_SMTH_AGENT`
  path; a file, a directory or a link there is left alone and the agent stays off (a
  regular file was deleted). The hidden session's clean-up removes only a socket too.
- `gtk-smth-agent`, `gtk-smth-mcp`: a socket whose process listens but doesn't accept (its
  backlog full) no longer hangs an app's start (the stale-socket sweep) or the server's
  discovery and attaching: the app tries without waiting, the server gives up after a
  short time.
- `gtk-smth-agent`: a password is never read out. Only a `GtkPasswordEntry` and an entry
  with `visibility` off were hidden; a bare `GtkText` in password mode, a password row (an
  editable delegating to such a text) and a text box whose purpose is a password or a PIN
  were read in clear in the tree, in names and in real typing's warning. They show
  `text=•••` and the new state `password`.
- `gtk-smth-agent`: a `wait` (and the waits after an `act`) stops when its client
  disconnects, and `timeout_ms` is at most 600000; it polled on until its timeout, with no
  limit. `gtk-smth-mcp`'s call timeouts no longer overflow on a huge `timeout_ms`.
- `gtk-smth-agent`: a picture is at most 8192 pixels a side and 32 Mpx; a larger `scale`
  is lowered to fit and the reply says `capped`.

Found while fixing those (`gtk-smth/tests/reentry.rs` tests each class of call):

- `AnimatedContainer`: every call from a child's own measure, allocation or drawing (or
  a handler of something these do) is safe. Reads (`item_for`, `child_at_index`,
  `child_at_pos`, `drawn_placement`, `position_of`, `final_rects`, …) panicked with a
  double borrow, which aborted the app; they answer with what is true at that point of
  the layout pass. Changes to the children (adding, removing, moving, `set_order`, the
  filter, the sort, a bound model's changes, spans, the layout and its settings, drops,
  pinning, overlays, `scroll_to`, scripted input) panicked too, or would have moved the
  children under the pass; they are made right after the pass or the drawing, in the
  order asked, before the next frame (as GTK does a resize queued from inside a size
  allocation). A child added then gets its item at once; `move_child_to` and
  `begin_drop` give `None` then, `reorder_step` and `request_reorder` `false`. A
  `can-target` change of a child covered by a sticky one is no longer made while the
  container holds its children.
- `SharedTransition::finish` and `skip` from a drawing inside a flight's target (or
  source) as the layer records it no longer panic with a double borrow; with `seek`, they
  take effect right after the drawing, and the transition ends where the same call made
  right after the frame ends it. `TransitionLayer::begin_transition` from there gives a
  transition that is over (as with animations off); `set_navigation_view`, `set_child`,
  `navigation_view`, a `SharedElement`'s key changed there and a `SharedBounds`
  registered or dropped there no longer panic (the changes are made right after).
- `gtk-smth-mcp`: sending a request to an app has a timeout (5 s). An app that stopped
  reading its socket (its main loop hangs) with the socket's buffer full blocked that
  call for ever, and every other call to the app behind it; the call fails with
  `not-reading`, and the connection is closed (the next call reconnects).

## 0.5.12 — 2026-12-18

`gtk-smth-agent` is complete up to real input: an AI agent or a script can picture a window with numbered marks, act on any widget by id and wait for the window to settle, through the `act` command, the new `gtk-smth-mcp` MCP server or the Python client. With `real: true` it uses the session's real pointer, keyboard and touchscreen (through the remote desktop portal, with the owner's one-time approval), so gestures, the app's own key handling and drags out of the window see real events. All of it is in debug builds only. In the library, a rubber band drawn with a mouse in an `AnimatedContainer` selects again. Nothing breaks code written for 0.5.11.

### Added

- `gtk-smth-agent`: real input (phase 5 of `docs/agent-design.md`). `real: true` on
  `act` does the action with the session's pointer, keyboard and touchscreen, so the
  app's gestures, its own key controllers, its input method and drags and drops out of
  a container or the window see real events: clicks of any button, double clicks, key
  sequences, typing (characters the keyboard layout lacks by their code), smooth and
  wheel scrolling, drags to any node or point (outside the window too, or cancelled
  with Escape), rubber bands, and the new `long_press`, `hover`, `tap` and `swipe`
  (touch, or a touchpad's two fingers). Each moves to the node's centre (or `at`),
  scrolls a node out of view into view, refuses a covered point (`covered`), checks
  that the app got each press, and answers with the diff once settled. It goes through
  the remote desktop portal, with the owner's approval in the portal's dialog kept by a
  restore token (in `$XDG_STATE_HOME/gtk-smth-agent/`, user-only), or in the test
  session through Mutter's remote desktop on the app's own window streams. The `real`
  command and `hello` say whether it works and why not; the switch's `real=` option
  picks the way or turns it off. In `gtk-smth-mcp`: `real` and the real arguments on
  `smth_act`, and `smth_apps` `real` (`check`, `start`). Debug builds only, like the rest
  of the agent.
- `gtk-smth-agent`: a rubber band in the app, `select` with `from` and `to` on an
  `AnimatedContainer` in multiple selection (through its scripted band).
- `gtk-smth-agent`: `gtk-smth-mcp`, an MCP server over stdio for AI agents (phase 4 of
  `docs/agent-design.md`). It passes tool calls on to an app's agent socket:
  `smth_apps` lists the apps running with the switch and attaches one, `smth_launch`
  starts exactly the program given with the switch on and attaches, and `smth_tree`,
  `smth_find`, `smth_node`, `smth_wait`, `smth_picture` (MCP image content, with the
  marks as text) and `smth_act` (every action, answered with the diff) work on the
  current app or the one named by `app`, so several apps can be driven at once. It
  speaks MCP 2026-07-28 and, after `initialize`, 2025-11-25, 2025-06-18 and 2025-03-26.
  An app that quits or crashes is a tool error, not the server's end; the next call
  reconnects. Launched apps stop with the server. A plain client of the socket with
  `serde_json` and std only: it reaches only debug builds started with
  `GTK_SMTH_AGENT`. An example configuration for Claude Code is in `demos/testing.md`.
- `gtk-smth-agent`: actions by id, the `act` command (phase 3 of
  `docs/agent-design.md`). `click`, `activate`, `focus`, `type`, `key`, `toggle`,
  `check`, `uncheck`, `expand`, `collapse`, `select`, `unselect`, `set_value`,
  `scroll_to`, `scroll`, `drag` (a reorder inside an `AnimatedContainer`, through its
  scripted drag) and `action` (a `GAction` by name), done in the app's process through
  the entry points the widgets' own handlers and GTK's accessibility use: activate
  signals, the list rows' class actions, `GtkEditable`, and keys through the shortcut
  controllers on the focus chain and the window's managed and global ones, in GTK's
  order. Each action waits until the window has settled and answers with a diff of its
  tree (or the whole tree, a picture, or nothing). Disabled targets are refused, and so
  is what only a real pointer or keyboard can do (`needs-real-input`: a canvas's own
  gesture or key handler, a drag out of its container). `node` lists a node's actions,
  its class's actions and its shortcuts; a query part can be an id
  (`[22] > button "Open"`). A stdlib-only Python client, `demos/scripts/smth_agent.py`,
  with two scripts on it, and a `controls` demo of stock widgets. Debug builds only,
  like the rest of the agent.
- `gtk-smth-agent`: the `picture` command (phase 2 of `docs/agent-design.md`). The app
  renders its own window, with no screen capture: the window's last frame and each
  popover or popup it has open where it is, rendered by the window's own renderer (GPU
  or Cairo). At the screen's scale it is the same bytes as the screen, at scale 1 and 2
  with either renderer. Numbered boxes ("set of marks") over what can be acted on, their
  numbers the tree's ids, listed as text beside the image, with the marked nodes' tree
  lines on request; a node's crop (`clip`), `scale` (1 by default, or the screen's),
  `max_side`, a PNG inline (base64) or written to a `path`. While the window animates
  the picture is of the frame on screen, and its work is split between the moments right
  after two frames, with the PNG made on a worker thread, so the app's frames keep their
  pace (on a scale 2 screen, pictures taken every 100 ms still drop a frame now and
  then). Debug builds only, like the rest of the agent.
- `gtk-smth-agent`: `until`, `until_target` and `until_value` on `act` (and
  `smth_act`): after the action, wait for one of `wait`'s conditions before settling
  and taking the diff, for an effect that comes later than the frames the action draws
  (a reply, a timer); the reply says `until_met`. The tree's `inert` option, `motion`'s
  `blinking` and `caret_frame_ms`, and an `agent-cases` demo with the cases a test with
  a real app found.

### Fixed

- `AnimatedContainer`: a rubber band drawn with a mouse now selects what it covers. It
  was dropped when the button was let go (only a touch's band was applied), since the
  drag gesture's end took a mouse's empty event sequence for one it didn't handle.
- `gtk-smth-agent`: frames that only blink a text cursor no longer keep a window from
  settling, so acts on a focused text box don't wait out their timeout. Each frame's
  render node is diffed against the last, and a frame counts as a caret frame only if
  all that changed lies inside a blinking caret; any other change still counts.
- `gtk-smth-agent`: a modal window, an `AdwDialog` or an open popover now blocks what is
  behind it: those nodes are inert, left out of the tree (counted in its header; the
  `inert` option keeps them, marked), of `find` and of the picture's marks, and `act`
  refuses them with the new `inert` error.
- `gtk-smth-agent`: a name made from a widget's content no longer takes in a popover
  inside it or children that aren't drawn (a menu button with its popover open was named
  after the popover's text too). AT-SPI keeps GTK's name; the difference is documented.
- `gtk-smth-agent`: a `key` that a key controller of the app's own would meet first
  (an entry that sends on Enter) now answers with a `warning` saying so: the agent can't
  hand keys to key controllers and ran the shortcut instead.
- `gtk-smth-agent`: `wait` on an id whose widget was destroyed or rebuilt answers `gone`
  at once instead of at its timeout; `node` finds nodes the pruned tree leaves out;
  `node` lists only the actions that apply (a dialog no longer lists `type` or
  `set_value` for an entry inside it); a bare `GtkText` (a custom search field) is
  shown as a `text-box` with `role-none`.
- `gtk-smth-agent`: picture tags go outside their boxes where there is room, avoid
  covering text and shrink at small scales, so at `max_side` 800 they no longer hide
  the labels they number.
- `gtk-smth-mcp`: the `instructions` say that settled can't see the app's own work (wait
  for the result with `until` or `smth_wait until=present`) and how modal dialogs and
  popovers block what is behind them.
- `gtk-smth-mcp`: a launched app that was killed is now reported with its signal also
  when the call comes right after; its socket closes before its last threads end and
  it can be waited for, and the server said only that it was gone.
- `gtk-smth-agent`: boxes of nodes inside a popover were off by the popover's surface
  transform (6 px too high for a drop-down's list in Adwaita): GTK's
  `gtk_widget_compute_bounds` against the window leaves it out. They are now placed by
  the popup surface's position.
- `gtk-smth-agent`: a client sending request after request no longer holds back the
  app's frames. Requests were read and run at GLib's default priority, above GTK's
  layout and redraw; they now run below them.

## 0.5.11 — 2026-12-17

Flights into and out of an `AdwDialog` can run on a curve of the app's own (`TransitionLayer::set_dialog_curve`), so a container transform out of a small block into a dialog grows on that curve instead of jumping with the sheet's spring, and the sheet is hidden under the box until it lands. A shared element leaving a row that a `ListAnimator` glides no longer starts 2 px off. This release also has the first phase of `gtk-smth-agent`: the opt-in `introspect` feature and a new crate that serves an app's widget tree and motion state over a socket in debug builds. Nothing breaks code written for 0.5.10.

### Added

- `TransitionLayer::set_dialog_curve`, `clear_dialog_curve` and `dialog_curve`: a flight into or out of an `AdwDialog` can run on a curve of the app's own (for example `motion::Preset::ExpressiveSpatialDefault`) instead of the sheet's progress. libadwaita's spring is made for a sheet that grows in place, so a box that travels across the window on it covered nearly all the way in the first two or three frames and faded at nearly full size on closing. With a curve, the flight starts with the sheet's opening or closing and runs on the curve. When the dialog's element covers its whole sheet (a container transform into the dialog), the layer hides the sheet while the box flies: the dialog shows only where the box lands, once the sheet is still, and on closing it is hidden under the box from the first frame while the box flies back into its source. Turns both ways keep the speed the flight has where it is drawn, a swipe on a bottom sheet still follows the fingers, and reduced motion and animations off fly nothing. Without a curve set, nothing changes. The gallery demo flies its dialog on a curve with `SMTH_DIALOG_CURVE` (`expressive`, `expressive-slow`, `material`) and as a container transform with `SMTH_DIALOG_CONTAINER=1`.
- The `introspect` cargo feature: a `#[doc(hidden)]`, read-only module for
  `gtk-smth-agent` that says what gtk-smth is moving in a window (`motions`), whether
  anything of it still ticks or waits (`is_idle`), and what it knows of a widget that GTK
  can't say (`widget_facts`: selection in a container, the model item a list row shows,
  shared element keys, canvas boxes). Off by default; without it nothing is compiled in
  and nothing public changes.
- `gtk-smth-agent`, a new crate in the workspace (not published yet): an app that calls
  `gtk_smth_agent::start()` and is started with `GTK_SMTH_AGENT=1` (or a socket path) in
  a debug build serves its windows over a Unix socket, one JSON request and reply per
  line. Commands: `hello`, `windows`, `tree` (compact text or JSON: roles, GTK's own
  accessible names and states, boxes in window coordinates, values, what moves and where
  it lands), `node`, `find`, `motion` and `wait` (until settled, or until a node is
  present, enabled, focused, selected, checked or shows a text). Ids stay with a widget
  while it moves, and follow the model item for rows under a `ListAnimator`. Release
  builds and an unset switch open nothing. Every demo calls `start()`. Actions, the
  annotated picture and the MCP server follow (see `docs/agent-design.md`).

### Fixed

- `ListAnimator`: a shared element that leaves a row while the row glides (making room, closing a gap) no longer starts its flight a few pixels off. GTK puts a row's origin (its content box) its CSS margin, border and padding away from where the animator places it (2 px each way in the tests' theme), and the row's motion left that out, so the flight's first frame jumped 2 px up and to the side.

## 0.5.10 — 2026-12-16

A child moved into a container that is hidden at the moment of the move and shown in the same main-loop turn no longer leaves a fading copy at its old place while it flies, and moved back before that flight ends it flies back from where it is drawn instead of growing in at its old place. This holds for children from another `AnimatedContainer` and from a `ListAnimator` list. Nothing breaks code written for 0.5.9.

### Fixed

- `AnimatedContainer`: a child moved into a container that is hidden at the moment of the move and shown in the same main-loop turn no longer leaves a fading picture where it was. The container it left (or the `ListAnimator` list it left) stopped drawing it only when the receiver was shown at the moment of the move, so its picture stayed on screen at the old place while the child flew. Moved back there before that flight ended, the child took up the fading picture and grew in at its old place instead of flying back from where it was drawn. The place it left now stops drawing it when the receiver starts the flight, once. A child from a list's row also crossfades from the row's look on the way (`content-fade`), as it does into a container that was shown.

## 0.5.9 — 2026-12-14

The tab strip drags and moves tabs like Chrome. A single tab joins and leaves groups
where it is dropped, a group's header drags the whole group, and the keys move only the
active tab, joining or leaving a group at its edge. A selection of pinned and other tabs
is shown where it would land while held, and every drag waits for 16 px of movement
before it changes the strip again. A tab dragged back past a group right after the
pinned tabs now lands before the group. Text flown back to a row that never flew lands
at the row's size. Nothing breaks code written for 0.5.8; apps that relied on a tab
staying inside its group when dragged or moved by the keys see Chrome's behaviour now.

### Changed

- `TabStripLayout`: a single dragged tab joins and leaves groups as in Chrome, as a
  dragged selection already did. Dropped between two tabs of a group it joins that group;
  dragged out past the group's header or end it leaves. At a group's edge it joins by
  leaning in by a quarter of a tab and stays in its own group a little longer. A pinned
  tab never joins a group, and a collapsed group is passed whole. Before, a tab in a
  group was dragged only inside it, and a tab outside one passed every group whole.
  Dragging a group's header now drags the whole group (it couldn't be dragged before).
  The group collapses while dragged, passes other groups whole, and opens again where it
  is dropped (or where it was, with Escape), as in Chrome. The active tab stays active.
  A tab dropped in from another strip follows the same rules. `tab-group-changed` is
  emitted for each tab whose group changed.
- `TabStripLayout`: keyboard moves follow Chrome (`TabStripModel::MoveTabRelative`).
  Ctrl+Shift+Page Up/Down, and Shift+arrows in the strip, move only the active (or
  focused) tab with its joined tabs, even with several selected. Before, the selected
  tabs of its section and group moved together. At a group's edge one press joins the
  open group the tab meets, or leaves its own, without moving; the next press moves it
  on. Before, a tab in a group stayed inside it. A collapsed group is passed whole.
  Home/End (Ctrl+Shift+Home/End, Shift+Home/End) take the tab to its section's start
  or end, out of its group. Shift+arrows on a group's header move the whole group past
  the next tab or group; before, a header didn't move. A tab that joins or leaves a
  group this way gets `tab-group-changed`, and screen readers hear "Tab moved into group
  Work" or "Tab removed from group Work".
- `TabStripLayout`: a dragged selection with pinned and other tabs is shown where it
  would land while it is held, as Chrome moves it live. The pinned tabs leave a gap at
  the end of the pinned tabs (or where the run is among them), and the others leave a
  gap where the run is among the other tabs. The whole run stays drawn together at the
  pointer, and when dropped each tab glides into its gap. Before, the run was one block
  with one gap, and the pinned tabs went back among the pinned only on the drop. Its
  place is the one where the run would start nearest to where it is drawn (Chrome's
  `CalculateInsertionIndex`), not the middle rule.
- `TabStripLayout`: every drag changes the strip again only once the pointer moved 16 px
  from where it last changed it (scaled by the width of the tab at the new place against
  `max-tab-width`), as Chrome's `DraggingTabsSession::MoveAttachedImpl` does against
  jitter. This applies to the place and to the group it would join. Before, a tab that
  took another's place gave it back as soon as the pointer moved back past that tab's
  middle.
- `AnimatedContainer`: a child of a dragged run that the layout hides while the drag goes
  on (`hides_child`) stays in the run and isn't drawn. Before, it left the run. A child
  that is removed or filtered out still leaves it.

### Fixed

- `TabStripLayout`: a tab dragged back past the header of a group that comes right after
  the pinned tabs now lands between the pinned tabs and the header, out of the group, as
  in Chrome. Before, it always joined the group and landed after its header, and so did
  a tab of the group and several selected tabs. A dragged
  tab is held out from under the pinned tabs, so it could never lean out of the group
  by the quarter of a tab it stays in its group for. That allowance now stops where the
  dragged tab can be drawn first (the end of the pinned tabs), as Chrome stops it at the
  strip's start. Keyboard moves and a collapsed group already reached that place.
- `TabStripLayout`: a drag held still no longer swaps a tab back and forth with its
  neighbour. The dragged box took a place once it covered a neighbour's middle, widened
  by a whole spacing on each side, which is more than the room a passed tab moves by.
  It is now widened by half the spacing, the room the dragged tab's place takes. This
  showed with a narrow collapsed header over a wide tab: the drag gets the same pointer
  position again after each layout, so the swap repeated in every frame.

- Text flown by its glyphs back over a list's edge to a row that isn't built and never
  flew (the page went on to another item, then back) lands at the row's size: its
  number was scaled by the place's box, about 3 times the row's number. The layer builds
  that row off the screen, once, as the way back begins: the list's own factory makes
  and binds a row for the item in a hidden `GtkListView` or `GtkGridView` of the same
  kind, classes, direction and width (not drawn, not under the pointer, hidden from
  screen readers, no element of the layer's and no row of a `ListAnimator`), measures
  where its text is, and drops it (about 1.2–1.5 ms in pascal's headless session).
  Used only when that row's element is as large as the place and shows only text;
  anything else is scaled by its box as before. The factory's `bind` and `unbind` run
  for that row as for any row the list builds and drops

## 0.5.8 — 2026-12-14

A list beside a detail pane can leave a gap where the open row was (`leave-gap`), and an
empty pane stays under the box that opens into it. Shared elements fly text by its
glyphs, hide popups that are open or appear during a flight, lay a source out before
recording it, and take a late frame after a turn where frames on time would be. With a
navigation view, `resolve` is asked again when the way back begins, so an answer that
changed while the page rested is followed (a regression since 0.5.4). With Cairo, more
of what a container transform covers is left out, scaled children get their textures
inside a frame after waiting too long, and less work is done in every frame, all
drawing the same bytes as before. Nothing breaks code written for 0.5.7; `resolve` may
now be called twice for a key (at rest and when the way back begins).

### Added

- `SharedElement`'s `leave-gap` property (`set_leave_gap`, `is_gap`): while another
  element in the layer has its key, the element draws nothing in place, an empty gap of
  its size, and stays in the widget tree (focus, input, accessibility). For a list beside
  a detail pane: the open item's row is a gap while the pane has its key, the pane
  closes back into the gap and the row is drawn when it lands, and switching items moves
  the gap (also mid-way). Elements without it draw the same bytes as before. The `split`
  demo's rows have it

### Changed

- With the Cairo renderer, a scaled child (`SizeMode::Scale`) that waited 8 late frames
  for its texture, with no time between them to render it, is rendered into a texture
  inside a frame, as with a GPU renderer: one longer frame, and the frames after it are
  drawn from the texture. Until now Cairo rendered textures only between frames, so
  where the frames come late (every core busy) a scaled child was drawn live in every
  frame. As on the GPU, not in a frame of a layout change, and within the frame's
  budget; only a drawing that held still since the last frame. Frames on time don't
  count (a render there made them late). The texture is drawn as between frames (in
  one band it has the same bytes as GSK's drawing of the child at that zoom)
- Under a whole-page container transform, the page drawn under the scrim in every frame
  leaves out what the opening or closing box covers whole with opaque pixels: its
  opaque `container-color`, and with the Cairo renderer also an end's content drawn at
  full opacity where GSK says its drawing is opaque (GTK 4.16 or later). Nodes wholly
  under the box are left out; with Cairo, large colours, borders, text and Cairo
  drawings mostly under it are drawn only around it, under clips of whole device
  pixels. Every frame is the same bytes as before (checked at scales 1 and 2, Cairo and
  GPU, right to left). With Cairo it takes about half of the page's drawing away over
  a transition; on the GPU only a box with its own colour leaves anything out
- Less work in every frame, the drawing the same bytes as before (from an outside
  review): with the Cairo renderer a scaled child's texture drawn in one band (a
  render inside a frame, a small texture) is GSK's drawing as it is, without culling
  it to the band or copying rows (text 24–36 % less, shadows from images 3–22 %); the
  container transform's kept shadow is put together without allocating per frame;
  `AnimatedContainer` works out its visible part, its scale and what scaled children
  need of the renderer once a frame instead of once per child, looks for the layer
  above only when a child is lifted or flying, and keeps a moving child's drawing
  without taking it out twice; a `ListAnimator` drop no longer copies the model's
  items on every pointer motion; the page under a container transform's scrim and the
  shadows put on the device grid allocate only where something changed, and the
  layer's flights work out where the layer is on the device pixels once a frame
- With the Cairo renderer, a container transform's box leaves out its own colour and
  its lower end where its upper end covers them whole with opaque pixels (drawn at
  full opacity where GSK says its drawing is opaque), as the page under the scrim
  already did: what is wholly under it is left out, large colours are drawn only
  around it, under clips of whole device pixels. Every frame is the same bytes as
  before (checked at scales 1 and 2, right to left, and with `SMTH_OCCLUSION_CHECK=1`
  in `mail`, `long-list` and `springs`). Nothing changes on the GPU, where GSK leaves
  out what is under an opaque node itself

### Fixed

- Following a navigation view, an answer of `resolve` that changed while the page
  rested is the one that counts: `resolve` is asked again when the way back begins (a
  pop, or the start of a swipe), outside any frame, about each key it was asked about
  ahead of the way back. With the same answer nothing more is done; with another, that
  is what happens: a list the first answer scrolled while hidden is scrolled back where
  it was (unless the app scrolled it since) and the element leaves over its edge or
  stays with its page, and a `Reveal` or `ScrollTo` said now scrolls the list as when
  nothing was asked ahead (before a pop starts, between two frames of a swipe). Since
  0.5.4 the first answer was kept for the way back, so `long-list`'s **Back: scroll to
  the row** set after **+1000** went over the list's edge (and the other way round
  scrolled anyway). `resolve` is now called twice for such a key: at rest, and when the
  way back begins
- A navigation turned around (a pop in the middle of a push, a push again) whose next
  frame came late no longer throws its shared elements past their ends: each went on
  at its full speed for all of the late frame before it started to turn, so a frame 66
  ms late took a row's box to a height below zero (16 px in a container transform)
  where frames on time take it no lower than about 40. A late frame of the turn now
  shows the elements where frames on time have them by then (within 3 % of the way):
  on at their speed for a refresh interval, then turning, with the page where
  libadwaita's spring had it then. Frames on time are drawn as before
- `begin_transition` called right after a change that queues a layout inside a source
  (a popover popped up in it, a label's text set, in the same turn of the main loop)
  no longer makes GTK warn `Trying to snapshot … without a current allocation`, and
  the source no longer flies empty: GTK draws nothing of a widget that waits for its
  layout. Each element is laid out at its size before it is recorded (its children
  measured and its layout manager's allocate, as GTK's next layout does; nothing for
  content that is laid out), so what flies is what that frame would draw of it (the
  texts where GTK puts them, within 1 px)
- Text flown by its glyphs also lands right at a place without an element: a row's
  number going back from a page to a row that isn't built any more (the list was
  scrolled while the page showed: over the list's edge, or a `Resolve` box) ended as
  the page's number scaled by the place's box, about 3 times the row's number. The
  layer now keeps where an element's text was in its box when a flight of its key
  lands (the last 64), and a place of that key as large as the element was takes those
  glyphs: the number flies to where the row had it, at its size (within 0.1 px in
  height), list and grid, right to left, live and from a picture, scales 1 and 2. A
  place with no such glyphs (a row that never flew, another size) is scaled by its box
  as before
- A popup made or shown inside a shared element while it flies (a touch caret from a
  tap during the flight, a popover popped up on the way) is see-through from its first
  frame, as the element's popups already were when its flight began, and is put back
  as it was when the element lands. It is caught as it is mapped, by a hook on every widget's
  `map` from the first flight on (a type check per widget mapped; walking the
  element's widgets in every frame took about 1 ms for 2400 widgets). A popup inside
  two elements that draw nothing in place (one nested in the other) stays
  see-through until both have landed
- A detail pane that shows an empty page while nothing is open (an unkeyed `Bounds`
  element, the `split` demo's "Nothing open") no longer goes blank the moment a row is
  clicked. The pane takes the row's key and is built again for the item at once, and as
  the target of the row's container transform it draws nothing in place until the box
  lands, so the empty page vanished, leaving the bare background, while the box grew.
  What an element without a key in `Bounds` mode shows when a transition begins is now
  kept, and if it becomes the target of a key in it (and that content isn't the source
  of a flight), it is drawn where it was, whole, under every flight until the box lands
  over it: the box grows over the empty page, as Material's container transform grows
  over the screen behind it. With reduced motion the item's pane fades in over it. It
  stays under the boxes when another item is clicked before the first has opened, and
  when a closing pane is opened again. Closing to the empty page was already right (the
  pane, without a key again, draws its empty page under the box that shrinks) and is
  now checked too
- A shared element whose content is only text at both ends (a label: no background,
  border or icon; the same glyphs in as many lines) now flies by its glyphs, not by its
  box: where the glyphs are in each end's box goes from the source's to the target's,
  and the content's glyphs are scaled into that by its `scale-fit`. Scaled from box to
  box, a list row's number (a label with a minimum width, as tall as the row) going
  back to `long-list`'s row stayed 3.2 times the size of the row's number to the end,
  and opening it jumped to 3.3 times the row's size in the first frame; right to left it
  landed at the box's left edge, not where the row's right-aligned number is. Now its
  glyphs start and end as the ends' glyphs (within 1 px wide; the page's bolder weight
  is 2–3 % taller for its width), in a list and a grid, left to right and right to left,
  at scales 1 and 2, live and from a picture. Content that draws anything else, text
  that differs at its two ends, and a container transform are scaled by their boxes as
  before
- A popup anchored inside a shared element no longer stays where the element rests
  while the layer draws the element moved and scaled: the touch caret of a text view
  (GTK's text handle, seen over the Subject field when a swipe back shrank `mail`'s
  editor into its button), an open popover, the emoji chooser, the magnifier. Each is a
  surface of its own that GTK places from the allocation, which a flight doesn't
  change. While the element draws nothing in place they are see-through (1/255: GTK
  doesn't draw a surface again at opacity 0); when it lands, or its page is taken away,
  they are as they were. Nothing else changes: still shown and open, the text's focus,
  cursor and selection as they were
- With the Cairo renderer, a scaled child's texture rendered between frames in several
  bands of rows is now the same bytes as one drawn in one band, which is GSK's drawing
  of the child at that zoom. It wasn't: blurred shadows differed by up to 76 of 255
  near the bands' edges, a level on clipped edges, and text, shadows drawn from images
  and drawing areas crossing a band's edge were drawn otherwise. GSK draws a blurred
  shadow from the extents of the clip it is given, cairo replays a Cairo drawing into
  an image the size of the clip and draws glyphs through a clip otherwise, and cairo
  draws the first thing on a new surface as a copy. A band now clips only colours and
  outset shadows, and never ends inside the rows where a shadow is blurred from the
  clip or rounded; everything else that crosses its edges is drawn whole on a second
  surface and only the band's rows are copied. Textures with blurred shadows drawn
  from images now cost more over all their bands (each band crossing a side draws it
  whole), still only a part of a whole render per band. Checked byte for byte in bands
  of 1 to 37 rows, at scales 1 and 2, and for a render begun between frames and
  finished inside a frame
- With the Cairo renderer, the list of scaled children kept for the layout-change check
  no longer grows with every move: a child that settled and moved again was listed
  again, and the entries of children gone were only dropped on the GPU path, so with
  Cairo the list (looked through once a frame) grew for as long as the window lived.
  Children gone are now let go of when one is listed and when the list is looked
  through

## 0.5.7 — 2026-12-11

A fix for 0.5.6's change to scaled children with a GPU renderer: in a window opened after another one closed, new content in a frame of a layout change could still be rendered into a texture inside that frame. The guide builds the Pango fork from its new tag `shape-cache-3`, which also keeps the glyph extents a re-layout needs (about 1 µs less per re-layout, exactly the same results). Nothing breaks code written for 0.5.6.

### Changed

- The guide's Pango fork snippets (the clone and the Flatpak module) use tag
  `shape-cache-3` (commit `bb1ac70c`) instead of `shape-cache-2`

### Fixed

- With a GPU renderer, the 0.5.6 change that draws a scaled child's new content live in
  a frame of a layout change didn't always hold: whether a frame is a layout change is
  asked once a frame and kept by the frame clock's address and the frame's number, and
  a window opened after another one closed may get its frame clock at the same address,
  counting from 0 again. Such a frame could take the answer kept for the closed window's
  frame of that number: no layout change, and the new content was rendered into a
  texture inside that frame. The frame clock is now held weakly with its frame, as it
  is for a frame's render budget and for the frames children waited for a texture in
  (those were told apart only by the frame's number, whatever the clock)

## 0.5.6 — 2026-12-10

Cheaper frames: with the Cairo renderer a container transform's own shadow is no longer blurred again in every frame of its flight, and with a GPU renderer a scaled child is no longer rendered into a texture inside a frame of a layout change or from another child's stale drawing. Nothing breaks code written for 0.5.5.

### Changed

- With the Cairo renderer, a container transform's own shadow in the full look is no
  longer blurred again in every frame of its flight: it is mixed from GSK's own drawings
  of the shadow, rendered between frames for each corner radius and a few places between
  device pixels and kept (32 MB at most). Against GSK's live drawing it is up to 6–8 of
  255 off at the edge of a rounded corner's mask, 0.01 on average, the same on whole
  units. Until a flight's drawings are there (its first frames), it is drawn as before.
  `SMTH_KEPT_SHADOWS=0` (and `SMTH_SCALED_SHADOWS=0`) in the demos draws it as before
- With a GPU renderer, a child scaled while it moves (`SizeMode::Scale`) that is drawn
  anew at its own size in a frame where another scaled child is laid out at a new size
  (a layout change) is drawn live in that frame and its texture rendered after it, as
  the resized child is, instead of rendered into a texture inside that frame. It is so
  whichever of the two is drawn first (the sizes are known after the frame's layout).
  The new content still shows in the frame it comes

### Fixed

- With a GPU renderer, a texture rendered inside a frame for a scaled child could take
  another scaled child not drawn yet in that frame from its last frame's drawing, though
  it had drawn anew (a layout change, new content): a render for nothing, dropped unused.
  Such a child is now left out of that render (its parent's `snapshot_child` tells
  whether its drawing is still GTK's node, 1–2 µs). Nothing looked different

## 0.5.5 — 2026-12-10

Shared elements between a list and a detail pane: the parts of a container transform
(a title, a picture inside a row that opens) are drawn above its box, and an element
that leaves one key and takes another in the same transition (a pane that goes on to
another item) closes with what it showed and opens with what it shows. Nothing breaks
code written for 0.5.4. A new demo, `split`.

### Changed

- Flights are drawn in the order their keys were named in `begin_transition_for` (it was
  the registry's, which changed from run to run), but a flight whose two ends lie in a
  container transform's two ends is drawn right after that transform, above its box and
  cut off by its rounded outline (as Compose's `ParentClip`), and a container transform
  that opens is drawn above one that closes. The layer pairs the parts by their boxes,
  so it works for ends that are gone by then

### Fixed

- The parts of a container transform could be drawn under its box: in about half the
  runs a row's title and picture were hidden for the whole flight and their places in
  both ends were holes. Now always above it
- An element rekeyed between `begin_transition_for` and the next frame (a detail pane
  that shows another item) flew its old key with what it shows *now* when it had no
  picture of itself at the click (`picture` `never`, or `auto` before one was taken):
  the pane closing into the old row showed the new item. Now it is what was captured
  at the click, and the element is the target of its new key, drawn live, in the same
  transition
- A source that is gone (or has another key) by the time the transition starts was
  drawn from what it showed at the click, its parts included, while those parts flew
  on their own: they were drawn twice. It is now captured a second time at the click
  with holes where its captured parts are, used when they all fly

## 0.5.4 — 2026-12-10

Cheaper frames: scaled children and the page under a container transform draw their
blurred shadows from images with Cairo, and on the GPU a child whose content changes size
is drawn live in that frame. A way back to a list with `Resolve::Reveal` lays the list out
ahead of time, so swipes and pops no longer wait for it. Escape ends a drag to reorder
wherever the focus is. Nothing breaks code written for 0.5.3; `resolve` may now be asked
before the way back starts (see Changed).

### Changed

- Following a navigation view, `resolve` is asked ahead of the way back: once the view
  has come to rest on a page (and again when the page goes on to another item), about a
  key with an item that the page has alone and whose item a list view on the hidden
  page under it has with no row built. A list that the answer scrolls (`Reveal`,
  `ScrollTo`, or the app's own scroll with `Wait`) is scrolled and laid out then, while
  its page is hidden, so the way back finds the row built. A swipe back no longer lays
  out rows in one of its frames, and shows the list at the row from its first frame
  instead of jumping there a few frames in: `long-list`'s grid on a slow machine went
  from a 52–62 ms frame (4–5 late frames a swipe) to none (2–3 late frames, libadwaita's
  own); the list from 16–18 ms to none. A pop starts at once instead of after the
  list's layout: `pop()` 51–71 → 1.1–1.3 ms in the grid, 20–22 → 0.6–0.9 in the list.
  The answer is kept for the first way back from the page, which doesn't ask again
  (`Wait` is asked again then). Your code sees the list scrolled from the moment it is
  asked. A way back that comes before the page has rested (a pop in the same turn of
  the main loop) works as before

### Fixed

- Escape cancels a drag to reorder (`reorderable`: a board's card in its own column, a
  tab in its strip) and ends a rubber band wherever the keyboard focus is in the window,
  as a stock drag's Escape does, without moving the focus. It only worked while the
  focus was inside the container, and a click on a child doesn't put it there when
  nothing is selected, so on the board Escape did nothing until the card left its column.
  While a drag or band is on, a key controller in the capture phase on the window takes
  Escape; otherwise Escape goes on to the app as before

- With the Cairo renderer, a whole-page container transform (the page it opens from
  drawn whole under the scrim in every frame) draws that page's blurred shadows (its
  cards' `box-shadow`) from images of GSK's own drawing of them, rendered once and kept,
  wherever they fall on whole device pixels, instead of GSK drawing each of them in
  nine parts through a clip of its rounded outline in every frame. The same bytes on
  screen (checked opening and closing). `mail`: the flight's cost over the plain slide
  +0.9–2.8 → −0.2–+1.2 ms a frame idle (1.0–1.4 ms less, median), and with every core
  busy 31.6 → 36.6 frames a second (40.9 without the transform)

- With the Cairo renderer, children scaled while they move (`SizeMode::Scale`) that are
  drawn live (no time between frames to render their texture, content that changes in
  every frame, a child settling near its size or only moved) draw their blurred shadows
  (a card's `box-shadow`) from images rendered once and shared by children of the same
  size and style, instead of blurring them again off the pixel grid in every frame,
  which pixman does at a cost of about each side's length times its area. They look the
  same (as close to the exact shadow as GSK's own drawing). `tiles-prototype` in
  `scale`: CPU 15.8 → 10.3 ms a frame, frames dropped 75–96 → 10–17, 95th percentile
  37–42 → 18–21 ms; `expensive`: 20.2 → 13.4 ms a frame, dropped 76–89 → 17–28

- With a GPU renderer, a child scaled while it moves (`SizeMode::Scale`) whose new
  content comes with a new size (laid out anew at another size, as in a layout change
  while it moves) is drawn live in that frame and its texture rendered after it, instead
  of rendered into a texture inside that frame: that frame is one where the children
  that start moving are drawn live anyway, and the render (2–9 ms) only made it longer.
  The new content still shows in the frame it comes. `tiles-prototype` in `scale`: 99th
  percentile 31–37 → 26–35 ms (drawn live 29–33), longest frame 41–52 → 36–37 (live
  33–43), the frames after a layout change 29.0 → 25.7 ms (median)

## 0.5.3 — 2026-12-10

With a GPU renderer, children scaled while they move no longer make a long frame when
many need a texture at once. Nothing breaks code written for 0.5.2.

### Fixed

- With a GPU renderer, children scaled while they move (`SizeMode::Scale`) no longer make
  a long frame when many need a texture at once (cards starting to move together, or
  crossing a zoom step together): each texture was rendered in the frame that needed
  it, and a GPU render costs a few ms whatever its size. The textures are now rendered
  between frames, as many as fit before the next one, all in one render; a child waits
  drawn from its texture at the zoom next to its own, or live. New content still shows
  in the frame it comes. `tiles-prototype` in `scale`: 99th percentile 44–54 → 37–41
  ms, longest frame 66–85 → 50–62, at the same CPU a frame; `expensive` 69–73 → 59–63

## 0.5.2 — 2026-12-10

A list's drop gap can follow the pointer over a list the app sorts and pass or open
sections; children scaled while they move are drawn from textures, without the glyph cost
of every new scale; shared elements leave moving sources with their speed, and a list
scrolled by `Resolve::Reveal` is laid out before the pop. Nothing breaks code written for
0.5.1.

### Added

- `ListAnimator::set_drop_order` (`drop-order`, `DropOrder`): over a list sorted by the
  app's own rule (a position it keeps for each item), `DropOrder::Pointer` lets a
  drop's gap follow the pointer instead of opening where the sorter puts the item; on
  the drop the app gives the item the sort key for the position it gets. The default,
  `DropOrder::Sorter`, is as before. `drop_section` (`DropSection`) says which section
  the gap is in (the one before, the one after, its own), also while the app puts the
  item in; `drop_position` answers then too
- `ListAnimator::set_drop_sections` (`drop-sections`, `DropSections`): where the pointer
  places a drop's gap in a list view with section headers, `Headers` passes a header
  like a row (the end of the section above or the start of the header's section), and
  `Open` also lets the gap open a section of its own with its header, before the first
  header and between two sections. The default, `Join`, joins the section before as
  before

### Changed

- A child scaled while it moves (`SizeMode::Scale`, in an `AnimatedContainer` or a row
  flying into a `ListAnimator`'s list) is drawn from a texture of its drawing instead of
  live: GTK's renderers rasterized every glyph again at each new scale. The texture is
  rendered at a few fixed zooms and again in the frame the child draws anew (with the
  Cairo renderer, drawn live then and rendered between frames), so what changes inside
  shows at once; settled, the child is drawn live and as sharp as before. On the way its
  text is a little softer than drawn at that scale, as a layer scaled on other platforms.
  CPU a frame on the GPU: the board's backlog in `scale` 4.2 → 2.7 ms (`clip` 2.4),
  `expensive` 16.0 → 6.1, `tiles-prototype` 9.3 → 4.7. `move-as-picture` is for
  content that may be frozen on the way

### Fixed

- Shared element transitions: `Resolve::Reveal` (and `ScrollTo`) made a frame of the pop
  late: the list view bound and laid out the rows of its new place (about two hundred)
  in the pop's second frame, 22–26 ms on a slow machine, 45–62 in a grid. Following a
  navigation view, the layer now asks about such keys when the pop begins (the leaving
  page's `hiding`, before libadwaita starts its animation) and lays the scrolled list
  out there, so the pop starts a little later and its frames keep the refresh; the
  element flies from the first frame. Elsewhere (a swipe, an app's own transition) the
  scroll is done between two frames, after one that left time for it
- Shared element transitions: a source that an `AnimatedContainer` is moving when the
  transition starts (a reorder, a resize, a child flying in from another container, the
  gap of a child hidden or shown) left from its drawn place at rest, so the motion had
  a kink. The flight now leaves with the source's speed (position and size), on springs
  and timed curves, also for a source deeper inside a moving child or in a container
  inside one, and goes on with it when the source goes away mid-flight while it moves.
  Reduced motion still crossfades in place
- Moving children: a child sent on with its speed between two places drawn at different
  scales (`AnimatedContainer`s or `ListAnimator` lists under a scale transform, in a
  `Scale` size-mode card, in a zoomed view) went on at the wrong pace on screen: its
  speed was carried in the sender's units. `Departure::velocity` is now the window's as
  documented, and the receiver takes it into its own units, the layout transform's
  shift too; both ways between containers and lists, sent on mid-flight, right to left
  and scrolled. A child still flying into a container from outside its view gave no
  departure (it started at rest when sent on); it does now
- Shared element transitions: a source in a row that a `ListAnimator` moves (gliding
  apart, closing a gap) left at rest, and one in a row flying into the list left from
  where the row is laid out out of sight. Both leave from where the row is drawn now,
  with its speed, as a source an `AnimatedContainer` moves does
- Shared element transitions: a container transform turned around before its open end
  was seen carried the wrong content for that end on the way back: the closed end's,
  when it was still held at its source (a postponed target), or the content as it was
  when the flight took off, when the fade starts late in the way (`fade-range-start`)
  and the open end changed meanwhile. A way back held near its start (a gesture) showed
  it in the open box. It now carries what was drawn of that end, or its content as it
  is when the way back begins
- `ListAnimator` with sections: the header of a section that a drop's stand-in started
  kept the stand-in as its item after it left (the app's header without a stand-in
  header factory; with one, until the header factory was set again on idle), and the
  headers after the gap kept an old start and end while it was open and after. The
  animator's model now tells the list view that the sections from the gap's on changed
  when the stand-ins go in or out, which binds only those headers again, at once; the
  idle reset of the header factory is gone

## 0.5.1 — 2026-12-09

A factory of its own for a drop's stand-in rows and per-item options for rows flying
into a list, plus fixes: screen readers' set size after a list change, a multi-tab drag
return at reduced motion, and the tab strip's scrolls right to left. Nothing breaks code
written for 0.5.0.

### Added

- `ListAnimator`: a factory of the animator's own for a drop's stand-in rows,
  `set_stand_in_factory` / `stand_in_factory` (the `stand-in-factory` property), and for
  the header of a section a stand-in starts, `set_stand_in_header_factory` /
  `stand_in_header_factory` (`stand-in-header-factory`). A `GtkSignalListItemFactory` or
  a `GtkBuilderListItemFactory` (a `.ui` template). With one set, the list's own factory
  never sees a stand-in, so a stand-in can be any object (in relm4's typed views too):
  the list view's `factory` (and `header-factory`) is then a factory of the animator's
  that hands every other row to the app's; a row widget recycled between the gap and an
  item gets the app's widget and list item settings back; a factory the app sets later
  is wrapped too; `None` gives the list view the app's factory back. Nothing changes for
  apps that don't set one
- `ListAnimator`: each item flying in can have options of its own, as a container's
  item can: `ArrivalOptions` (size mode, scale fit and alignment, `move-as-picture`,
  `content-fade`; each one not set is the animator's), from
  `set_arrival_options_func` / `unset_arrival_options_func` (asked once per item that
  flies in, from a container, another list or a drop, `begin_drop_many` included) and
  from the departure (`Departure::with_arrival_options`, `arrival_options`), the
  function's first. An item keeps them until it lands, sent on mid-flight or
  mid-crossfade included (the departure taken from it carries them); a drop's icon
  fades in the dropped item's own `content-fade`. The animator's properties stay the
  default; nothing changes for apps that don't set any

### Fixed

- `TabStripLayout`, right to left: a tab dragged out scrolled the view by half the tab
  towards the strip's end instead of back towards its start, and the scroll by half of
  the tabs dragged in (so their room opens around the pointer) went the wrong way and
  stopped at once (see the next fix). Both now go as left to right, mirrored
- `AnimatedContainer`: a smooth scroll (a tab strip scrolling to a tab, or around a tab
  dragged in or out) in a right-to-left scrolled window stopped as soon as the content's
  width changed. Such a view keeps its distance from the right edge then, and the
  scroll took that for the user scrolling; it now counts from that edge too
- `DragReturn::departure_part`: at reduced motion each of several children a cancelled
  drag carried (joined or selected tabs) crossfades from its part of the drag icon, as
  one child does from the whole icon: the part is cut from the icon's picture where it
  was drawn and fades out there while the child fades in at its place. Before, each
  only faded in, and the icon was gone at once
- `ListAnimator`: after a change to the list's model (an insert, a removal, a drop),
  screen readers heard the old set size from the rows already shown (`1/60` next to
  the new `3/61`). `ListAnimatorModel` now has a read-only `n-items` property and
  notifies it, as GTK's list models do, so the list view gives every row the new set
  size. A drop's stand-ins don't count: while a drop hovers, the rows keep the app's
  count. The rows after a change keep their old position in the set, as in a stock
  `GtkListView` (GTK sets it only when it binds a row)

## 0.5.0 — 2026-12-09

Items fly into and out of stock list and grid views, with a live drop gap and the size
modes a container has; children an app hides fade out; a child's content can crossfade
while it moves; a drag of a tab selection takes all of it, as Chrome's does. Nothing
breaks code written for 0.4; the minor version marks the size of the new features.

### Added

- `ListAnimator`: a row flying into the list (from a container, another list, a drop)
  is sized and drawn as a child moving between containers can be. New properties
  `size-mode` (`clip`, the default and the behaviour so far: the row at its own size cut
  to the box from where it left; `reflow-all` and `reflow-width`: the row laid out at
  the box's size in every frame, which works because the row is put aside while it
  flies; `scale`: laid out once and fitted into the box), `scale-fit`, `scale-xalign`,
  `scale-yalign`, `move-as-picture` (a texture of the row taken once; new content
  crossfades with `content-fade`, or shows when it lands) and `content-fade` (the look
  the item had where it left fades into the row's on the way; a drop's icon fades with
  this mode; a row sent on mid-crossfade carries it on). Setters and getters
  `set_size_mode` / `size_mode`, `set_scale_fit` / `scale_fit`, `set_scale_xalign` /
  `scale_xalign`, `set_scale_yalign` / `scale_yalign`, `set_move_as_picture` /
  `moves_as_picture`, `set_content_fade` / `content_fade`. An `AnimatedContainer` with
  `content-fade` crossfades from a list row's look into the child that flies in from
  it. The `board` demo's backlog has a menu for the mode and a **Fade** toggle
  (`SMTH_BACKLOG_MODE`, `SMTH_BACKLOG_FADE`, `SMTH_BACKLOG_BENCH`), and its tour checks
  every frame of each.
- `ListAnimator`: drag and drop with a live gap over a stock `GtkListView` /
  `GtkGridView`, as `begin_drop` makes room in a container. While a drag hovers, the rows
  part where the item would land (gliding with the animator's spring), the gap follows the
  pointer and closes on leave or cancel; dropped, the item flies from the box under the
  pointer into the gap, drawn once, while the rows around stay put. The stand-in is an item
  the list's factory binds, put into the animator's pass-through model only (selection,
  sections and the wrapped model's changes are mapped around it); its row is kept empty
  (not drawn, not targeted, hidden from screen readers, not focusable, selectable or
  activatable). Grids, sections, GTK's own autoscroll near the edges and the model
  changing during the hover work; over a sorted model the gap opens where the sorter puts
  the item, and a filter that refuses the stand-in means no gap. New:
  `ListAnimator::begin_drop`, `begin_drop_many`, `drop_motion`, `drop_position`,
  `drop_stand_ins`, `set_drop_icon` (a drag icon unlike the row: the gap opens at its
  middle and it crossfades into the row as it lands), `finish_drop_with`,
  `finish_drop_many_with`, `cancel_drop`. Works with relm4's `TypedListView` /
  `TypedGridView` (a `glib::BoxedAnyObject` stand-in). Reduced motion crossfades,
  animations off jump. The `board` demo's backlog takes cards dropped on it; its tour and
  `drive-board.py` (a real pointer) check it.
- Items fly into and out of a stock `GtkListView` / `GtkGridView` run by a
  `ListAnimator`: an item removed from one model and inserted into another in the same
  main loop turn (a bound `AnimatedContainer`'s, another animated list's, or back) flies
  from where it was drawn to where it lands, above both through the `TransitionLayer`,
  keeping its speed when sent on mid-flight, while the list's other rows glide apart or
  close the gap. The departure comes from the animator (the row widget is recycled):
  `ListAnimator::departure`, and one is left for every item the list loses whose row is
  drawn. Into a list the item's own row is drawn in flight (put aside in the list
  meanwhile); a row that isn't laid out, or is scrolled away or recycled mid-flight, is
  flown to over the list's edge. New: `ListAnimator::departure`, `arrive_with`, the
  `accept-arrivals` property (`set_accept_arrivals`, `accepts_arrivals`); `Departure::expect`
  and `Departure::forget` take a list item too. Reduced motion crossfades, animations off
  jump, as between containers.
- `AnimatedContainer`: a child the app hides (`visible` false on the child or its item)
  fades and shrinks out where it was drawn, like a removed child, while the others close
  the gap; shown again mid-fade it turns around from its picture with its speed. It leaves
  the layout, keyboard navigation and the accessibility tree at once as before; only its
  picture animates, made from the child's last drawing, which the container now keeps
  (GTK unmaps a hidden child at once). Mid-flight it goes on from where it was drawn;
  hidden and removed, the picture fades all the same; hidden while dragged to a new
  place, the drag ends with it, as on removal; reduced motion only fades, animations off
  hide at once. New property `animate-hiding` (default true) to turn it
  off (then no drawings are kept).
- `AnimatedContainer`: a child whose content changes while it moves can crossfade from its
  old look to its new one instead of jumping (`content-fade` on the container and on
  each item, with `content-fade-set`; off by default). New enum `ContentFade` (`None`,
  `In`, `Out`, `Cross`, `Through`: the container transform's fade modes). A move that
  changes a child's size crossfades from its last drawing, fitted into the moving box
  like the child, to how its size mode draws it now (`clip` then lays a shrinking child
  out at its final size from the start instead of jumping to it on settling); moving as
  a picture, new content fades into a new picture (changed again mid-crossfade: into the
  live child); `crossfade_content(child)` asks for one at any moment, also from the
  child's own `size_allocate`. A change in the middle of a crossfade starts from the two
  looks as drawn. Reduced motion still crossfades (`crossfade_content`; a move is a place
  crossfade there), animations off show the new look at once. `tiles-prototype` has it in
  its ⋮ menu (and Scale and Picture in its size mode drop-down) and a scripted tour,
  `SMTH_FADE_TOUR`, that checks every frame.

- `TabStripLayout`: signal `tab-group-changed` (`connect_tab_group_changed`), emitted for
  every tab whose group changed: `set_tab_group`, pinning a grouped tab, joining a tab
  to tabs of another group, or a selection dragged into or out of a group.

### Changed

- `TabStripLayout`, multiple selection: a drag of a selected tab takes every selected
  tab, as Chrome's strip does: pinned and not, from any group, and a group whose tabs
  are all selected whole, with its header (before, only the selected tabs of the held
  tab's section and group). They gather beside it and move as one past single tabs
  (into groups too), and land as Chrome's `MoveSelectedTabsTo` puts them: pinned tabs
  stay pinned, at the end of the pinned tabs (or where dropped among them), the others
  where dropped; the tabs not in a group taken whole join the group they are dropped
  into or leave theirs, by Chrome's rule (the group on both sides, else the one they
  lean towards by a quarter of a tab, never a collapsed one), drawn with that group's
  line while dragged. Escape puts everything back; a drag out with a tab that isn't
  pinned carries all of them. A single tab (or unit of joined tabs) drags as before.
  Keyboard moves are unchanged.
- `AnimatedContainer`: focus in a child that hides moves to the next shown child (the
  one before it when going backwards), as `GtkFlowBox` moves it from a cell that hides;
  it went to the first child before.

### Fixed

- `ListAnimator`: a row flying into the list is drawn as its whole allocation (margins
  included), the box the list view gives it, so it lands where the row is drawn instead
  of a row margin off (2 px with GTK's default theme) and jumping there.
- `content-fade`: a child hidden, removed or sent to another container or into a list
  view in the middle of a content crossfade no longer drops the old look's part of the
  mix in one frame. The picture that fades out of the container, and the flight to the
  other container or list, carry both looks and the crossfade goes on from where it
  was drawn with its speed (as Compose and Android go on running a leaving item's
  content animation); a hidden child shown again mid-fade picks it back up.
- Joined tabs are never drawn apart, not even for one frame: a change that would split a
  unit (the app's moves and inserts, a bound model's `items-changed`, the keyboard, a drag,
  joining, pinning, groups) is put right before the strip is laid out, in the model too,
  and the tabs glide to their places in one movement. New layout hook
  `AnimatedLayoutManagerImpl::settle_order` (default: keep the order).
- Following a navigation view: a frame that came late just before the view was turned
  around (a pop in the middle of a push) made the element jump with libadwaita's page
  instead of going on from where it was drawn. The element's speed is now measured on
  the view's own time (plain frame time, slow frames and all) rather than the layer's
  paced clock, which counts a slow frame after a start as one refresh: measured that
  way, the step after a late frame looked twice as fast and the page's jump looked like
  the element going on.
- A container transform that is the whole page: in a frame where the upper page was
  still all out at the edge (the first frame of a push, here after a turn), the layer
  stopped taking the place of the slide, and the view's shade came back for that frame
  at the opacity it had when it was left out.
- Following a navigation view: a turn (a pop in the middle of a push, or a push again)
  was told from a swipe let go by how far libadwaita's page moved in that frame, and
  the two overlap: at a turn the page goes about one and a half steps on, and after a
  swipe let go it stands still or speeds up as much. So the element now and then jumped
  with the page at a turn (one run in five of a test), or left the page for its own way
  after a swipe let go just past half way (the photo off the straight path by up to
  5 px). Which page the view shows tells them apart: a swipe let go shows the page it
  heads for for the first time, any other change is a turn, and every element then
  goes on from where it was drawn with its speed.

## 0.4.0 — 2026-12-08

Joined tabs and a browser's multiple selection in the tab strip, on children that move
together as one run in `AnimatedContainer`. Nothing breaks code written for 0.3; the minor
version marks the size of the new feature.

### Added

- `TabLink` joins two or more tabs into one unit (`TabStripLayout::link_tabs`,
  `set_tab_link`, `unlink_tabs`, `tab_link`, `linked_tabs`, signal `tab-link-changed`):
  drawn 1px apart with rounded outer ends, a shared tint and underline (the link's
  `color`, or the accent) and no separators inside; style classes `linked`,
  `linked-start`, `linked-end`, `linked-selected`. The unit drags, moves with the
  keyboard, pins, joins groups and leaves the strip as one; after any reorder that splits
  it, it gathers again beside the tab that moved, and a tab landing inside goes after it.
  Closing tabs until one is left takes the unit apart. Works with bound models.
- Multiple selection in the tab strip, as a browser has it: `selection-mode = multiple`
  gives an active tab (read-only `active-tab`, `set_active_tab`), a selected set
  (`selected_tabs`) and an anchor; a click selects only that tab, Ctrl+click toggles,
  Shift+click selects the range from the anchor, Ctrl+Shift+click adds it. Style classes
  `tab-active` and `tab-selected`. Dragging a selected tab takes all selected tabs (and
  their units): they gather, move and land together, Escape puts each back. `browse`
  works as before.
- Runs in `AnimatedContainer`: `AnimatedLayoutManagerImpl::drag_companions` lets a layout
  move children together with the dragged or keyboard-moved one;
  `dragged_children`, `drag_out_children` (in `drag-out`), `begin_drop_many`,
  `finish_drop_many`, `finish_drop_many_with`, `drop_children`, and the same on
  `TabStripLayout`.
- `DragReturn::departure_part`: where one of several dragged children flies back from.
- The `tabs` demo: **Join** / **Unjoin** (Ctrl+J, Ctrl+Shift+J), **Select several**,
  several tabs dragged out, between windows and torn off together; the tour checks them.

### Changed

- `AnimatedContainer::drop_child` is the held child of a drop of several.

## 0.3.0 — 2026-12-07

Fixes from a full code review (drags, layout, light shadows, list animation, shared
elements, snapping, dialogs), fewer per-frame costs, single tab-strip shortcuts that can be
turned off, and a hang with list sections fixed. One change breaks code written for 0.2
(marked **Breaking** under Changed), hence 0.3.0.

### Changed

- **Breaking:** `motion::connect_level_changed` returns a `LevelChangedHandler` instead
  of `()`, so a listener can be taken off the display's settings (it leaked its closure
  for as long as the display was open). Like glib's `SignalHandlerId`, dropping the
  handle leaves it connected; a guard that disconnected on drop would make an ignored
  return value a listener that never fires. Migration: keep the handle and call
  `handler.disconnect()` where the listening page or window goes away; code that
  listens for the app's whole life compiles unchanged.

### Added

- `TabStripShortcuts` and `TabStripLayout:enabled-shortcuts`: the strip's window-wide
  shortcuts one flag each, as `AdwTabViewShortcuts` (`CONTROL_TAB`, `CONTROL_SHIFT_TAB`,
  `CONTROL_PAGE_UP`, `CONTROL_PAGE_DOWN`, `CONTROL_HOME`, `CONTROL_END`,
  `CONTROL_SHIFT_PAGE_UP`, `CONTROL_SHIFT_PAGE_DOWN`, `CONTROL_SHIFT_HOME`,
  `CONTROL_SHIFT_END`, `ALT_DIGITS`, `ALT_ZERO`; `NONE`, `ALL_SHORTCUTS`), with
  `TabStripLayout::add_shortcuts` and `remove_shortcuts`. All are on by default, as
  before. A shortcut that is off lets its key through, so an editor can keep
  Ctrl+Home/End for its text: `remove_shortcuts(TabStripShortcuts::CONTROL_HOME |
  TabStripShortcuts::CONTROL_END)`. The boolean `shortcuts` property stays and is kept
  in step: false turns them all off, true turns them all on if none was, and it reads
  true while any is on.
- `SmthWindowExt::is_adwaita` and `SmthApplicationWindowExt::is_adwaita`: an app's
  subclass (a composite template) asks whether its window is libadwaita's without
  upcasting first.

### Fixed

- `ListAnimator`: setting a header factory (or a factory) on the list view it animates
  could hang the app: the animator had the list view bind its rows again by setting the
  factory again from inside the factory's own notification, which can make GTK's list
  view loop forever (it did with a header factory over a section model). It now does
  that once the setter has returned, before the next frame. The `long-list` demo's
  `SMTH_DEMO` tour, which turns sections on after a shuffle, no longer hangs there.
- `SharedElement::set_shared_key` changing both the name and the item registers the
  element under the new key once; it went through the new name with the old item, a
  key that could be another element's.
- `TabStripLayout` lets go of a `TabGroup` once no tab or header in the strip is in it
  (taken off, or its tabs closed and freed); it kept a reference and two handlers on
  every group it was ever given until it was disposed. A tab put back as the same item
  follows its group again.
- Demos: the frame stats no longer count the pause between two animations as refreshes
  without a new frame. The gallery's 37-39 frames a second on screen with shared
  elements were this counting error; it presents 60.
- `DragReturn`: a cancel with no target over the window the drag started in is no longer
  taken for a drop on nothing (it compared with the drag's origin surface, not its
  icon).
- `FlowLayout`: measuring the width for a height below one line, or near `i32::MAX`,
  no longer overflows (a panic in debug builds, an endless loop in release); line
  lengths are counted in 64 bits.
- With GTK's Cairo renderer, the lighter shadow (`SharedEffects::Light`) sits on the
  pixel grid when the layer is at a non-integer device offset.
- `SmthWindow::is_adwaita` and `SmthApplicationWindow::is_adwaita` are true on an app's
  subclass (a composite template) under libadwaita.
- `ListAnimator`: a `<child>` in a `.ui` file is its child (it was parented without
  being set); with the `relm4` feature it is a container of one child in `view!`.
- `ListAnimator` disconnects its handlers on the list view's adjustments when the list
  or the adjustments change and when it is disposed, and a second animator on the same
  list gets its own; headers bound before it watched the list are bound again, as the
  rows are; a removed row's picture is never taken over by a new item made at the
  freed item's address.
- `AnimatedContainer`: `spring-damping-ratio` and `reorder-spring-damping-ratio` are at
  least 0.01 (a spring without damping never settles); `SpringParams::new` keeps mass
  and stiffness positive and finite, and `SpringParams::with_duration` and
  `stiffness_for` take a duration of 0 or less as the shortest spring, instead of
  giving NaN or infinite values.
- `AnimatedContainer` with software rendering: a moving child at the container's origin
  drawn from an image keeps its own transform (a CSS transform, say).
- `AnimatedContainer`: with a height-for-width layout, a content change in the same
  layout pass as a width change (a scrollbar showing up because of it) animates; a
  resize alone no longer cuts the fading of removed children short.
- `AnimatedContainer`: removing the child being dragged to a new place ends the drag (no
  more autoscroll under the pointer, no `dragging` style left on it); dispose lets a
  drag or a rubber band go without laying out or signalling, and lands flying children.
- `AnimatedContainer` snap scrolling: stops waiting to snap and settling (and a smooth
  scroll stops) while unmapped, and settles once shown again; a press whose release
  never came (a broken grab) no longer stops snapping for good; the settle animation
  runs on the animation clock, and an adjustment that clamps it no longer cancels it.
- `TransitionLayer`: unmapped during a dialog's transition, the rest of the dialog's
  opening or closing is a transition of its own (it went on with the one that had
  ended); disposed, it disconnects its handlers on the dialogs it watched. At reduced
  motion, or in a window without the hook, a dialog that moves no longer keeps the
  layer drawing and ticking.
- Shared elements: an element whose target went away just before the transition comes to
  rest fades out all the way; the `postpone-timeout` counts from when a flight began to
  wait, not from the transition's start (a flight paired late in a long swipe or a
  seek gave up at once); an item without a row goes over the edge of the list whose
  rows have the shared elements, not of another list on the same model.

### Faster

- Shared elements: a content with a CSS `filter` (a color matrix node) or a scaled texture (a texture scale node) is compared by value, so its picture is kept when the widget is styled again instead of being taken anew.
- `AnimatedContainer`: `set_order` and a bound model's splice that moves children (a shuffle or a sort) reorder in one pass instead of one move per child: 2000 children in about 2-3 ms instead of 52-54 ms, 500 in 0.3-0.4 ms instead of 2.8-3.0 ms.
- `FlowLayout` (not homogeneous): no extra pass that measures every child once `max-children-per-line` is reached.
- `SpringValue` and `TimedValue`: `value` and `velocity` don't allocate (up to 16 channels). With software rendering, a picture's smaller copies and a flight's full-look shadow are made without copying their pixels once more (a 1024×768 picture's first copy about 0.5 ms instead of 1.7-2.1 ms; a shadow about 102 µs a frame instead of 125-138).
- `ListAnimator`: a change to the model no longer copies every item or indexes the whole model; it keeps the items each change took out and put in, and finds where a row was and goes from those. A single insert or remove in a list of 5000 rows costs about 0.16 ms of the animator's time instead of about 0.55-0.64 ms.
- `AnimatedContainer`: while only removed children's pictures fade and every child is at rest, a frame redraws them without laying the container out again (a container of 200 children: about 0.45 ms of CPU a frame instead of 0.55-0.65; of 1000: 1.3 ms instead of 2.2-2.6).

## 0.2.0 — 2026-12-06

Shared element transitions (between screens, with libadwaita's navigation view and
dialogs, container transforms, in lists and on canvases, from `.ui` files and relm4),
`ListAnimator` for stock list views, a tab strip layout, timed curves, children moving
between containers, drag out and drop in. Three changes break code written for 0.1
(marked **Breaking** under Changed), hence 0.2.0.

### Added

- A user guide for shared element transitions,
  [docs/shared-elements.md](docs/shared-elements.md): the concepts, a how-to for each
  case with Rust and relm4 examples (and `.ui` briefly), the motion levels, software
  rendering, the performance budget with the numbers on real hardware, and the known
  limits. The crate docs start shared elements with a quick start.

- `demos/scripts/bench-all.py`: every shared-element benchmark in one command (the
  gallery, its dialog, `mail`, `long-list`, `columns`, `springs`, `declarative`; GPU and
  Cairo; interleaved rounds without and with shared elements; `--busy` for every core
  busy), run in a headless GNOME Shell, printing one table with the verdicts against the
  budget, the frames a second on screen and the renderer and GPU in use.

- Shared elements from `.ui` files and relm4 as from code. Every part of the container
  transform is a property of `SharedElement` now, its progress ranges included
  (`fade-range-start`, `fade-range-end`, `scale-range-start`, `scale-range-end`,
  `scale-mask-range-start`, `scale-mask-range-end`, `shape-mask-range-start`,
  `shape-mask-range-end`), so a `.ui` file (or Blueprint) declares the whole look; a
  scrim or container colour with no alpha (`rgba(0,0,0,0)`) is none, since a `.ui` file
  can't unset a colour. `SharedElement::bind_list_item` keys a row's element to its list
  item's item from code (a signal factory's `setup`, relm4's `RelmListItem::setup`), as
  a list item template's `<binding name="key-item">` does. `SmthWindow` and
  `SmthApplicationWindow` can be subclassed (the parent of an app's composite
  template), with `prelude::SmthWindowExt` and `SmthApplicationWindowExt` for their
  `set_content` and `content`; `SmthApplicationWindow` has a `Default`. With the `relm4`
  feature, `SharedElement`, `TransitionLayer` and the two windows are containers of one
  child for `view!` (a nested widget is their child, the windows' content). The
  `declarative` demo builds one app from a `.ui` file, with relm4 and in Rust.

- Shared elements into and out of libadwaita's dialogs (`AdwDialog`, `AdwAlertDialog`,
  floating or as a bottom sheet): an element in a dialog with the key of one on the page
  flies between them as the dialog opens and closes (its close button, Escape, a swipe
  down, `close()`), in step with the dialog's own animation, drawn above the dialog.
  This needs the window hook: `SmthWindow` and `SmthApplicationWindow` (libadwaita's
  windows with it, or GTK's without libadwaita), or
  `TransitionLayer::snapshot_window` called from an app's own window subclass.
  `SharedTransition::follows_dialog` tells those transitions apart. The `gallery`
  demo opens a photo's details in a dialog.

- Accessible boxes on a canvas: each `SharedBounds` has an accessible object of its
  own (`accessible()`, a child of the canvas through a group the library adds and
  never shows), with a role (`set_accessible_role`, a button by default), its box as
  its bounds, and whatever the app sets with GTK's accessible API (a label). The box a
  flight starts from or goes to becomes the canvas's current one (`set_current`,
  `is_current`): while the canvas has the keyboard focus, a screen reader is on that
  box, so it announces the box the page closed into, as it does a row. The focus is
  announced with GTK 4.18 or later.

- `TransitionLayer:software-effects` (`SharedEffects`, `Full` by default, or `Light`):
  with GTK's Cairo renderer, `Light` keeps a container transform's shadow from frame
  to frame (blurred once per corner radius, on whole device pixels) instead of
  blurring it again in every frame; with a GPU renderer nothing changes. And with
  software rendering the scrim isn't drawn under an opaque box (the same pixels).
  The demos take `SMTH_SOFTWARE_EFFECTS=light`; `mail` and `springs` take
  `SMTH_RENDER_PROFILE=1`, `springs` `SMTH_OPEN_BENCH_AB=1` (both ways in one run).

- Shared elements on a canvas: `TransitionLayer::register_bounds(key, widget, rect,
  drawing)` makes a box a widget draws itself (an item on a canvas, a bar of a chart)
  one end of a key and gives a `SharedBounds` handle (`update` when the item moves or
  changes, `rect`, `is_hidden`, `key`, `element` for its look; dropping it takes the box
  away). The drawing is a render node drawn by the layer while the box flies; without
  one the box is a place the other end's content flies into. The layer's new
  `element-hidden` signal (`connect_element_hidden`) tells the widget to leave the item
  out while the layer draws it, in the same frame. A box is measured in every frame, so
  the flight follows it as it moves. The `springs` demo: a box opens into its page.

- Shared elements in the cells of a `GtkColumnView` (made by a column's factory): the
  column view is a list for the layer like a list or grid view (`Resolve::Reveal`, and
  `Resolve::ScrollTo` with the column view), a place over the edge is at the edge of its
  rows below the header, and a cell's flight is cut off by what shows of the rows
  (below the header, at the columns scrolled past). A whole row can't be an element (a
  `GtkColumnViewRow` has no child). The `columns` demo.

- Shared element transitions (phases 1 and 2 of [the design](shared-element-design.md)): a
  `SharedElement` wraps one end (a thumbnail, a title) and has a key (`key`, a name, or
  `key-item`, a model item, or both: `SharedKey`); two elements with the same key under
  one `TransitionLayer` are the two ends. `TransitionLayer::begin_transition()` (every
  key shown) or `begin_transition_for(keys)` remembers where they are; the app then
  changes what is shown (a `GtkStack` page, a revealer, anything), and in the next frame
  each element flies from where its key was to where it is now, drawn above everything
  by the layer, on one progress (`SharedTransition`, by default the new
  `Preset::Navigation` spring). Laid out once and scaled into the moving box
  (`SharedResize::Scale` with `scale-fit`, `scale-xalign`, `scale-yalign`) or clipped
  (`Clip`); live, or as a picture (`picture`, see below). A transition begun in the middle of
  another turns the elements around from where they are drawn, with their speed.
  `SharedTransition::seek` puts the progress in the app's hands (its own gesture),
  `finish(commit, velocity)` lets it run on or back, `skip` ends it; `finished`, and the
  layer's `transition-started` / `transition-finished`, say how it ended. A target that
  isn't there yet, has no size yet or is `postponed` (a picture still loading) is waited
  for, up to the layer's `postpone-timeout` (300 ms), with the element held at its
  source. The source leaves a hole while it flies (`keep-source-visible` to keep it).
  Reduced motion crossfades in place (a sought transition still moves: it follows the
  fingers); animations off: nothing in between.
- Shared elements follow libadwaita's `AdwNavigationView`:
  `TransitionLayer::set_navigation_view` (the `navigation-view` property; an
  `AdwNavigationSplitView` works too, its collapsed pages are found). Nothing else is
  needed: on a push, a pop or a swipe back, every key with an element on both pages
  flies between them on the view's own progress, read each frame from how far the
  upper page is slid: in step with the page, under the fingers of a swipe, back to the
  source when a swipe is let go early (`finished` with `committed` false). When the view
  turns a transition around libadwaita's page jumps; the element goes on from where it
  was drawn, with its speed. A `postponed` target is waited for at the source and
  caught up with. `SharedElement:ride-page` flies to where the element is on its
  sliding page instead of its resting place. `SharedTransition::follows_navigation`.
  The library still doesn't link libadwaita (the view is found by its type name), and
  a view whose pages don't slide is noticed (the elements then run on their own curve).
  With reduced motion libadwaita crossfades its pages and the elements fade with them.
- `SharedElement:picture` (`SharedPicture`): `auto` (the default) flies live, and draws
  content with text from a picture whenever the layer has one of the content exactly as
  it is drawn now; `always` flies a picture from the start; `never` is always live. A
  picture is kept for as long as the element's content isn't drawn again (any change of
  the content, its size, the scale or the theme makes a new drawing, and the picture is
  out of date at once), so the way back after a flight renders nothing; at most 64 MiB
  of them per layer, the ones used longest ago dropped first. Pictures are taken where
  they can't make a frame late: after a flight has landed, or on the way for 1.5 ms per
  frame at most (the rest fly live until their turn), and the first one a renderer
  makes (tens of milliseconds) while nothing moves.
- The container transform (phase 3 of the design): `SharedElement:mode` (`SharedMode`:
  `element`, the default, or `bounds`). Between two ends of which at least one is in
  `bounds` mode (a list row and the page it opens, a button and the editor it becomes),
  one rounded box goes from the smaller end's box to the larger end's with both contents
  in it, each scaled to the box (`FitMode`: by `width`, by `height`, or `auto`) and cut
  off by it, the one fading into the other (`FadeMode`: `in`, `out`, `cross`,
  `through`), above a scrim that darkens everything else and with a shadow around it,
  on a colour of its own if it is given one. The look is a `ContainerTransform`
  (`SharedElement:container`, the boxed type `SmthContainerTransform`, Material's
  defaults; its parts are properties as well: `fade-mode`, `fit-mode`, `scrim`,
  `elevation`, `container-color`), with `ProgressRanges` for the part of the way the
  fade, the size and the corners take; the corners go from the one element's `radius`
  to the other's. All of it is a function of how far open the box is, so closing is
  opening in reverse, a swipe scrubs it, and a transition turned around in the middle
  goes on from the look it has. For an app's own transitions
  `ContainerTransform::material_curve()` is Material's motion (300 ms, emphasized) for
  `SharedTransition::set_curve`, next to the default navigation spring. Following a
  navigation view, a transform that is the whole page takes the place of the view's
  slide: the page it opens from stays whole under the scrim (the view's own shade and
  edge shadow are left out meanwhile), on a push, a pop and a swipe. Text in either
  content is drawn from a picture from the first frame on (`picture` `auto`). Reduced
  motion crossfades the two ends in place.
- The `mail` demo: a list whose rows open into the message's page and a Compose button
  that opens into the editor, both container transforms, on an `AdwNavigationView` or
  (`SMTH_MAIL_EXPLICIT`) above the list with the app's own transitions on Material's
  motion; with a scripted tour (`SMTH_MAIL`), a benchmark (`SMTH_BENCH`) and
  `demos/scripts/drive-mail.py`, which swipes a message back with the headless shell's
  remote desktop.
- Shared elements in lists (phase 4 of the design): an element in a row of a
  `GtkListView` or `GtkGridView` (its `key-item` set in the factory's `bind`, cleared
  in `unbind`) or in an `AnimatedContainer` flies back to wherever its key's element
  is now. When the row has no widget, the layer's new `resolve` signal
  (`TransitionLayer::connect_resolve`) is asked and answers with a `Resolve`: `Auto`
  (the default: over the edge of the list the row is beyond, cut off by it, nothing
  scrolled), `Reveal` and `ScrollTo { list, position }` (scroll the list to the row),
  `Wait`, `Widget`, `Bounds`, `Lost`. `TransitionLayer:fallback` (`SharedFallback`:
  `RiseAndFade`, `Fade`) is how an element that has nothing to fly to fades out. A row
  widget that is given another item leaves its flight at once, and a flight that loses
  its target looks for the key's new element. A flight to or from an element that a
  scrolled window cuts off is clipped by it. `SharedKey` is a boxed type
  (`SmthSharedKey`).
- `SharedElement::clear_scrim()`, `clear_container_color()`, `clear_shared_key()` and
  `TransitionLayer::clear_navigation_view()`: the setters that take an `Option` of
  something generic, without the `None::<T>`.
- `long-list`: rows open into a page (the number flies, or the row opens as a
  container) and fly back to where their row is now; a tour (`SMTH_LIST_TOUR`), a
  benchmark (`SMTH_OPEN_BENCH`) and `demos/scripts/drive-long-list.py` for a real
  swipe. `demos/scripts/headless.sh` runs a command in a headless GNOME Shell of its
  own (its own bus, display and in-memory settings); the `drive-*.py` scripts refuse to
  run anywhere else.
- `Preset::Navigation`: libadwaita's page transition spring (damping 1, stiffness 1000).
- The `gallery` demo: a photo grid whose tiles open into a detail page and back, five
  shared elements each, on an `AdwNavigationView` (or, `SMTH_GALLERY_STACK`, a
  `GtkStack` with the app's own transitions and a drag that closes the photo, `seek`),
  with a scripted tour (`SMTH_GALLERY`), a benchmark (`SMTH_BENCH`) and
  `demos/scripts/drive-gallery.py`, which swipes back with the headless shell's remote
  desktop.
- `ListAnimator`: animates a stock `GtkListView` or `GtkGridView` from outside, the way
  Android's `ItemAnimator` animates a `RecyclerView`. GTK keeps the virtualization,
  recycling, scrolling, selection, keyboard navigation, sections and accessibility; after
  a model change rows glide from their old place to the new one, new rows fade in, removed
  rows fade out as pictures above the list, rows coming from out of view slide in from the
  edge and rows going out of view slide out. Rows the list view creates mid-flight
  (scrolling, a gap filling) start mid-flight; a grid view that changes its column count on
  resize reflows. Follows `motion::level` (reduced motion: fades only; animations off:
  nothing). Needs `GtkSignalListItemFactory`s; works with relm4's `TypedListView` /
  `TypedGridView`.
- `TabStripLayout`: a row of tabs, like libadwaita's `AdwTabBar` or a browser's tab
  strip, on the public layout interface. Tabs share the width between `min-tab-width` and
  `max-tab-width` (or by their natural widths, `homogeneous` off), then the strip scrolls;
  a tab closed with the pointer over the strip leaves the others' widths (and the strip's)
  until the pointer leaves (`resize-frozen`); pinned tabs sit narrow at the start
  (`set_tab_pinned`); groups (`TabGroup`: title, colour, `collapsed`) with a header
  (`set_group_header`), a line in the group's colour and collapse (the tabs narrow away and
  leave the keyboard order and the accessibility tree); tabs open and close sideways; a
  drag stays on the row inside its section, takes a place once it covers a neighbour's
  middle and passes a group as a whole, and with the container's `can-drag-out` a drag well off the strip
  ends in `drag-out`; libadwaita's shortcuts (Ctrl+Page Up/Down, Ctrl+Tab, Ctrl+Home/End,
  Alt+1…0, Ctrl+Shift+Page Up/Down/Home/End; Shift+arrows in the strip); the selection
  passes on when the selected tab closes or its group collapses and is scrolled into view
  smoothly; a vertical mouse wheel scrolls sideways; a middle click emits `close-request`;
  roles `tab-list`, `tab` and `button` (headers, with `expanded`).
- Layout interface (`AnimatedLayoutManagerImpl`), each with a default that keeps the old
  behaviour: `attached` / `detached` (the layout installs controllers and handlers on its
  container), `hides_child` (a child the layout hides is treated like a filtered-out one),
  `child_accessible_role_for` (a role per child), `enter_rect` / `exit_rect` (where new
  children start and removed ones' pictures go), `reorder_target` and `drag_position`
  with `ReorderContext`, `ReorderKind`, `DragPosition` and `default_reorder_target` (where
  a dragged or keyboard-moved child goes, keeping a drag on the row, dragging out),
  `snapshot_below` with `DecorationContext` (decorations at the children's drawn places),
  `scroll_animated` (smooth scrolling to a child).
- `AnimatedContainer`: the `drag-out` signal (`connect_drag_out`), `reorder_step` (a
  keyboard move of any child, for a layout's or app's own keys).
- `AnimatedContainerItem`: `selectable` (like `GtkListBoxRow:selectable`: focused and
  activated, never selected) and `is_hidden_by_layout`.
- The `tabs` demo, with a scripted tour (`SMTH_TABS`) and drag and drop between windows.
- `ListAnimatorModel`: the pass-through list, selection and section model `ListAnimator`
  puts between the list view and its model, so it hears of each change first.
- The `long-list` demo: 5000 rows in a list or grid view with filter, sort, shuffle, live
  changes while scrolling, sections, and a benchmark against the stock list view.
- `gtk_smth::timed`: timed animations next to the springs. `Easing` (cubic Béziers and
  multi-piece paths, solved exactly) with Material 3's curves (standard, standard
  accelerate / decelerate, emphasized as Android's two-piece path, emphasized accelerate /
  decelerate; values checked against AndroidX, the Android framework and material-web),
  Material's legacy curves and CSS's; `TimedParams`, `Timed` (one number), `TimedValue<T>`
  (stepped by hand) and `TimedAnimation<T>` (on a frame clock), for any `Animatable`.
  Retargeting mid-flight is additive: the running curve finishes and a new one adds the
  difference, so neither position nor speed jumps, and it arrives one duration after the
  last retarget.
- `motion`: `EasingPreset` (a GObject enum, `SmthEasingPreset`), `DurationToken`
  (Material 3's 50–1000 ms), `Curve` (a spring or a timed curve), `MotionKind` (an
  `Effect` such as a fade still runs at reduced motion) and `AnimationClock`, the
  animation time from a frame clock for values stepped by hand.
- Frame pacing: time starts with the first frame that shows a change. A slow first frame
  (building many widgets, decoding a picture) no longer makes an animation skip its start,
  in `SpringAnimation`, `TimedAnimation`, `AnimatedContainer` and `ListAnimator` (and in an
  app's own drawing on `AnimationClock`).
- `AnimatedContainer` and `ListAnimator` can run on a timed curve instead of their springs:
  `set_timed`, `timed`, and the `timed-duration` (ms) and `timed-easing` properties;
  `AnimatedContainer::curve`. A retarget from a spring onto a timed curve or back keeps the
  position and speed.
- `SpringAnimation::set_kind` / `kind` and the same on `TimedAnimation`.
- `Spring::moving` is public (a spring at a value with a speed, heading for a target), like
  `Timed::moving`.
- The `springs` demo has a Curves page (every easing preset plotted and played, sent back
  mid-flight with a click) and, on both pages, a slow first frame on purpose and a switch
  for the frame-pacing guard. The tile demos and `long-list` take `SMTH_TIMED`,
  `SMTH_SLOW_FIRST_FRAME` and `SMTH_REDUCED_MOTION`.
- `TabStripLayout`, round two: pinned tabs stay at the start while the others scroll;
  screen readers count tabs only (a group header has no position: "tab 3 of 12");
  `AdwTabBox`'s edge fades at the scrolled edges; needs-attention marks under tabs and an
  indicator at the edge a marked tab is scrolled past; `begin_drop` / `finish_drop` /
  `cancel_drop` for a tab dragged in from another strip (a live placeholder, and the view
  scrolls by half a tab as in libadwaita); libadwaita's timing (200 ms of `ease`, 250 ms
  for reorders and drags, verified from `adw-tab-box.c`).
- Layout interface, each with a default that keeps the old behaviour:
  `accessible_positions(items)` and `default_accessible_positions` (positions in the set
  per child); `motion()` with `LayoutMotion` (a layout's own curves for changes, reorders
  and scrolling); `children_mask(cx)` (a mask over the scrolling children);
  `ChildPlacement::sticky` with `Sticky` (`start`, `end`, `within`, `covering`: CSS
  `position: sticky` for a child, which doesn't animate on scroll and hides what scrolls
  under it), `Arrangement::follows_scroll`, `ReorderContext::scroll_area`,
  `DecorationContext::visible`, `scroll_area` and `scrolled_out`.
- `AnimatedContainer`: `layout-motion` (use the layout's own timing; on by default, off
  once the app sets a spring or timed curve); overlays (`add_overlay`, `remove_overlay`)
  drawn above the children and placed over the uncovered visible area; `visible_area`;
  a child dragged in from outside (`begin_drop`, `drop_motion`, `finish_drop`,
  `cancel_drop`, `drop_child`).
- `AnimatedContainerItem:needs-attention` (style class `needs-attention`).
- The `tabs` demo: tabs dragged between windows open a live placeholder, a Ping button
  marks a tab as needing attention, and the tour checks both and the pinned tab.
- `AnimatedContainer::finish_drop_with(insert)` and `TabStripLayout::finish_drop_with`: a
  child dragged in from outside also works with a bound model (and a relm4 factory):
  `begin_drop` makes room with a stand-in the model doesn't count (it keeps its neighbours
  while the model changes), and on the drop the app inserts the item at the position the
  drop made; the new child takes over the stand-in's place and motion, so it settles from
  where the pointer let it go.
- `TabStripLayout`, round three: `set_tab_content` / `tab_content` (the attention mark is
  60 % of the tab's content as `AdwTab` measures its icon and title: natural width, no
  more than the tab gives it; the old estimate stays without one); the source side of a
  drag out (the strip scrolls back by half the tab and holds the widths, as `AdwTabBox`
  does when the drag and drop starts); a tab that opens is scrolled into view, as in
  `AdwTabBox` (which also brings back a tab put back after a cancelled drag out).
- The `tabs` demo: `SMTH_TABS_MODEL=1` binds every strip to a `GListStore` (tabs dragged
  between windows go through the models); tabs name their content; the tour drags a tab
  out and cancels. A test of a drop into a strip driven by a relm4 `FactoryVecDeque`
  (`demos/tests/relm4_tabs.rs`).
- `SizeMode::Scale`: a moving child is laid out once at its final size and scaled into
  its animated box (Compose's `sharedBounds` resize mode `ScaleToBounds`), so it is never
  measured or laid out again mid-flight and its text doesn't re-wrap; `ScaleFit` (`fill`,
  `fill-width` (default), `fill-height`, `contain`, `cover`) and `scale-xalign` /
  `scale-yalign` (start, top by default) say how, and what sticks out is clipped. The
  scale is in the allocation transform: the child stays live for input, focus and
  accessibility.
- `move-as-picture` (`AnimatedContainer` and `AnimatedContainerItem`): a child moving in
  the `scale` or `clip` mode is drawn as a texture rendered once, from this frame's
  drawing and only the part that can be seen on the way.
- Per-child motion: `AnimatedContainerItem:size-mode`, `:scale-fit` and
  `:move-as-picture` (each with a `*-set` flag) override the container's for one child.
- Children that move between containers: `Departure` (where a widget was drawn, in its
  window, with its speed and the layout's transform; `capture`, `from_bounds` for a
  rectangle drawn by a custom widget, `remember` for a widget leaving a plain GTK
  container, `expect` to key it by a widget or a model item), `AnimatedContainer::
  move_child_to`, `insert_from` and `arrive_with` (the first child the app or a relm4
  factory adds meanwhile takes it). A child removed from one `AnimatedContainer` and added
  to another in the same main loop turn, or a model item moved from one bound model to
  another, flies there by itself, keeping its speed. Reduced motion crossfades, animations
  off jump, another window or a receiver that shows only later fades in.
- `TransitionLayer`: a wrapper (CSS node `transitionlayer`) that draws children in flight
  above everything inside it, outside the clips of scrolled windows and pages; the
  container hands it the flying child's drawing, the child stays in the tree.
- `Rect::union`.
- Demos: `board` (cards flying between three columns by button, keyboard and drag and
  drop, with and without list models, and a scripted tour) and `expensive` (long
  documents of hundreds of labels with a mode drop-down and a benchmark); tests
  `gtk-smth/tests/moves.rs` and `demos/tests/relm4_moves.rs`.
- `AnimatedContainer:accept-arrivals` (on by default): off, a child that comes from
  another container in the same main loop turn grows in like a new one while the old
  container's picture of it fades out there; explicit `insert_from` / `arrive_with`
  still fly. `Departure::forget(key)` opts one move out (call it between the removal and
  the insertion).
- `AnimatedContainer:can-drag-out` (off by default; like `reorderable` it stays when the
  layout is swapped), `ReorderContext::is_dragged_out` (the pointer more than four drag
  thresholds past the visible part; false while the switch is off) and
  `ReorderContext::can_drag_out`: the default `drag_position` ends such a drag in the
  container's `drag-out` signal, for every built-in layout (Grid, Flow, List, Masonry,
  Featured, Panes) and an app's own; the layout decides where "out" is and may refuse a
  child (`TabStripLayout`: never a pinned tab). The container ignores a layout's
  `DragPosition::Out` while the switch is off.
- `DragReturn`: a cancelled drag and drop (Escape, dropped where nothing takes it, a
  refused drop) flies the child back into its place from where the pointer let it go,
  instead of growing in there: it follows the drag's pointer over every window of the
  app and gives a `Departure` at the drag icon's last box for `insert_from` /
  `arrive_with`. Let go over another window of the app, the child flies back from there,
  mapped into its own window (where the other window sits is worked out as the pointer
  crosses into it; over a gap, the place where the pointer left is kept). It ends a
  cancelled drag as done, so GTK's own cancel animation (on X11 the icon slides back to
  where the drag started) doesn't run while the child flies; at reduced motion the child
  fades in at its place while a picture of the drag icon fades out, with animations off
  it is just back.
  `with_drop_on_nothing` and `dropped_on_nothing`: tell a drop on no window at all from
  Escape and a refused drop on GNOME's Wayland, where every cancel is `Error` (the
  compositor takes a drag offering `application/x-rootwindow-drop` that is let go over
  no window, as `GtkNotebook` uses it).
- `AnimatedContainer::drag_out_hotspot`: in a `drag-out` handler, where the pointer held
  the child (for the drag icon's hotspot; a layout may have kept the drawn box on a row,
  as the tab strip does).
- `AnimatedContainer::drag_out_device`: in a `drag-out` handler, the device that drags
  the child, for `gdk::Drag::begin` (as `GtkDragSource` uses its gesture's device). A
  touch drag on Wayland has to start from the touch: begun with the seat's pointer, the
  compositor ignores it (no drag icon, no drop, no cancel).
- The `board` demo drags with the container's own drag: within a column, out of it (the
  column closes the gap) into another column or a second window (**New window**), where
  the cards glide apart for it; Escape or a drop elsewhere flies it back. Buttons and
  Ctrl+←/→ still move cards. `SMTH_BOARD_PROBE` prints where the cards are and what a
  drag and drop does, for driving the board with real (simulated) input.
- `gtk_smth_demos::tour`: the demos' scripted runs run their steps in order and each check
  waits for its condition (up to 15 s) instead of looking at a fixed time, so slow frames
  (a recording, a busy machine) make a tour longer instead of failing it; tours print
  `checks: N ok, M failed` and exit with status 1 if one failed (`board`, `tabs`,
  `tiles-model`; `long-list` looks at a change once two frames have shown it).
- Demo benches (`SMTH_BENCH`) print the CPU time per frame clock phase (update, layout,
  paint; the tile demos also split paint into snapshot and rendering) and the frames the
  display presented: how many, the rate on screen and the refreshes without a new frame.
  `SMTH_RENDER_PROFILE=1` (tile demos) prints where Cairo rendering time goes by render
  node type; `SMTH_RASTER_CACHE=0` turns the image cache below off for comparison.

### Changed

- A picture kept for a shared element whose content draws the same again is compared
  by its nodes from then on, not by value in every frame (54–106 node comparisons a
  frame in `long-list` with the row as the container → 15; −0.08 ms a frame).

- A shared element's picture is kept while its content draws the same, not only while
  it is the same render node: a widget drawn anew to the same values (styled again,
  shown again) keeps it, and so does an element that is unrealized (a page a
  navigation view pops) as long as its window's renderer is the one that made it. In
  `mail` a run takes 3 pictures instead of 9.

- Shared element flights with GTK's Cairo renderer cost less, with the same look: the
  container transform's shadow is the renderer's own pixels without blurring in every
  frame, a picture drawn smaller comes from a smaller copy of it, and content drawn at
  its size is drawn live on whole pixels. A row opening into a page: +1.2–2.4 ms a
  frame → +0.2–0.6 (see the design's as built).

- A navigation the layer follows is one transition from its first frame to the frame
  the view is on one page again: `transition-finished` (and `SharedTransition::finished`)
  now come then, also when nothing flies. Before, a navigation without shared elements
  was reported finished in its second frame.
- `AnimatedContainer` with software rendering (GTK's Cairo renderer): a child that only
  moves is drawn from an image of its drawing, on whole device pixels, while its render
  node stays the same; any change inside it shows at once (a new node), and GPU renderers
  draw as before. On the low-end bench (Cairo, 50% of one core) CPU per frame goes from
  15.3 to 13.8 ms in Exact mode and from 8.8 to 7.5 ms in Clip mode.
- The demos' CPU time per frame comes from the thread's CPU clock
  (`CLOCK_THREAD_CPUTIME_ID`) instead of `/proc`, which only advanced at scheduler ticks.

- `demos/scripts/drive-board.py` checks each drag (it started, and ended in the right
  column or back in its place) and ends with `checks: N ok, M failed`; it runs on X11
  (Xwayland) too. It moves like a hand: keys are held for a moment and the pointer keeps
  moving a little before it lets go (on X11 a drag let go without a motion since it began
  is `NoTarget`, and mutter loses the release of a key let go within a few ms of the
  press that ends an X11 drag, so Xwayland repeats it).
- **Breaking:** `TabStripLayout`'s own `can-drag-out` property moved to the container
  (`AnimatedContainer:can-drag-out`, same behaviour): `strip.set_can_drag_out(true)`
  becomes `container.set_can_drag_out(true)`, and a `.ui` file sets it on the container.
  (For a while after 0.1 it was a property of the layout base class; that was never
  released and is gone.) `ReorderContext` has a new public field `can_drag_out`.
- A drop's stand-in (the child that holds the gap during `begin_drop`) is hidden from
  screen readers: never mapped, out of the accessibility tree and not counted in the
  positions in the set, so the others keep "n of 3" while a drag hovers; the child that
  takes over joins with its own position.
- A child taken away by the container's `drag-out` handler leaves no fading picture (the
  drag icon carries it on), as when `AdwTabBox` detaches a dragged tab; a tab dragged out
  of a `TabStripLayout` no longer narrows away as a picture.

- **Breaking:** `ChildPlacement` has a new public field `sticky` (a struct literal needs
  `sticky: None`; `ChildPlacement::new(rect).with_…` is unaffected), and `ReorderContext`
  one named `scroll_area` (built by the container; only code that builds one, such as a
  test, needs it).
- While a layout with its own timing is in use (`layout-motion`), drags follow its reorder
  curve instead of the reorder spring; `TabStripLayout` does that like libadwaita. With a
  timed curve set by the app, drags keep the reorder spring as before.
- The container's smooth scroll runs on the frame-paced `AnimationClock`, so a slow first
  frame doesn't make it jump.
- **Breaking:** `SizeMode` has a new variant, `Scale` (an exhaustive `match` needs an
  arm for it).
- A child removed from one `AnimatedContainer` and added to another in the same main loop
  turn flies from its old place (the old container's fading picture of it goes) instead
  of fading out there and growing in here; a child scrolled out of sight where it was
  still grows in.
- `AnimatedContainer::drop_child` is the child making room for a drop from the moment it
  joins (a layout asked from inside `begin_drop` already sees it); `finish_drop` on a
  bound container is refused with a critical (use `finish_drop_with`).

### Fixed

- With GTK's Cairo renderer and the lighter shadow (`SharedEffects::Light`), a box
  narrower than the shadow's corners no longer overflows working out the size of a
  piece it then leaves out (a panic in debug builds).

- With GTK's Cairo renderer, what the layer draws for a container's flying children is
  drawn through a 2D transform: a transform from a 3D matrix is one the Cairo renderer
  can't draw.

- A shared element flight that takes up a new target between two frames (a list
  scrolled away under the way back) no longer stands still for a frame and then
  rushes on: it goes on from where its way puts it then, with its speed there. A
  closing container's box no longer overshoots to a height below zero.

- The `board` demo's drag picture is the card as it was on screen (its size, line breaks
  and buttons) instead of a new card that the drag icon sized to its natural width (its
  text on one line), and its margin leaves room for the whole shadow (it was cut off
  below). The `tabs` demo's drag picture no longer grows past the tab's width for a long
  title.
- The `board` and `tabs` demos: a card or tab dropped on another app that took the drop
  and then failed it (on X11 that ends in `dnd-finished`, not `cancel`) was gone for
  good; now it flies back. The `tabs` demo opens a tab dropped on no window in a window
  of its own on GNOME's Wayland too (before, only X11 could tell that from Escape). A `cancel` GDK
  reports after the drag ended (on Wayland it follows `dnd-finished`) no longer puts a
  dropped tab back a second time. A touch drag starts from the touch
  (`drag_out_device`), so on Wayland it is a real drag and drop with its icon under the
  finger instead of a card or tab that disappears.
- `DragReturn::track`: Escape cancels the drag on X11 too. GTK's X11 drag grabs only the
  pointer and handles no keys (4.22), so Escape did nothing until the button was let go.
  A drop another app took and then failed on X11 (`dnd-finished` without a `cancel`) no
  longer slides GTK's icon back while the app puts the child back.
- `DragReturn::dropped_on_nothing` answers in a `cancel` with `NoTarget` (X11) too: true
  only when the pointer is over none of the app's windows. GDK's X11 drag looks for the
  window under the pointer only when the pointer moves, and says `NoTarget` for a
  release that comes before that window answered, wherever it is; so the `tabs` demo
  opened yet another window for a tab let go over one of its own windows (seen when the
  app was busy as the drag began, the drag's start and the release reaching it
  together). Now that tab flies back.
- A child dragged within its `AnimatedContainer` is drawn through the `TransitionLayer`
  above it from the moment it is picked up until it settled back into its place: before,
  it was drawn under the containers next to its own (columns of a board) and cut off by
  its scrolled window, until it was dragged out.
- A child's accessible role changed by the layout (a tab strip's group header becoming a
  `button`) read back as the old role (`gtk_accessible_get_accessible_role`) when no
  assistive technology had looked at the widget, as in a headless session: GTK answers
  from the widget's `accessible-role` property while its accessible object is unrealized,
  and the replacement object made for the change wasn't realized. Now the property is set
  too while GTK's own object is unrealized (no replacement needed then), and a
  replacement for an object GTK had realized is realized as well. Over AT-SPI it was
  already right.

- The demos' environment variables (scripted runs, benchmarks, captures) are named
  `SMTH_*` instead of `PROTO_*` (`SMTH_BENCH`, `SMTH_SEED`, `SMTH_CAPTURE`, `SMTH_TIMED`,
  `SMTH_REDUCED_MOTION`, ...); the old names are no longer read. The library reads no
  environment variables.

- At reduced motion `AnimatedContainer` crossfades instead of jumping: a child that changes
  place or size leaves a picture of where it was that fades out while it fades in at the
  new place; insertions fade in, removals and filtered-out children fade out (none of them
  grow or shrink). `ListAnimator` does the same for rows that move (it already only faded
  insertions and removals). With animations off both still change at once.
- At reduced motion a re-layout caused only by a resize (`PaneLayout` becoming a row, a
  new arrangement key) changes at once in `AnimatedContainer` instead of crossfading every
  visible child; changes of the content (children, order, filter, sort, spans, the
  layout's settings, a layout swap) still crossfade. `ListAnimator` already switched a grid
  view's column change on resize at once at reduced motion; now documented and tested.
- The pictures of removed children in `AnimatedContainer` are textures rendered once, as in
  `ListAnimator`, instead of render nodes replayed every frame; only children that can be
  seen get one.
- `AnimatedContainer` and `ListAnimator` start their clock at the frame that first shows a
  change; the next frame is one frame further instead of showing the start again.
- The docs of `motion::Preset`: Material 3's expressive scheme has effects springs of its
  own, with the same values as the standard ones (checked against AndroidX); the values
  themselves were right.

## 0.1.0 — 2026-12-02

The first version as a library. Until now everything lived in one research crate,
`gtk-smth-prototype` (`prototype/`), with the demos mixed in.

### Added

- The library crate `gtk-smth` and a separate demo crate, `gtk-smth-demos` (`demos/`), in
  one Cargo workspace.
- `AnimatedContainer`: a container that animates its children to wherever its layout puts
  them, with the stock-container behaviour of `GtkFlowBox` (selection, rubber band,
  keyboard, list models, filter and sort functions, drag to reorder, accessibility), and
  its child wrapper `AnimatedContainerItem`.
- Pluggable layouts: `AnimatedLayoutManager` (subclass it through
  `gtk_smth::subclass::prelude`) and the built-in `GridLayout`, `FlowLayout`,
  `ListLayout`, `MasonryLayout`, `FeaturedLayout` (the `TileLayout` family) and
  `PaneLayout`.
- `gtk_smth::spring`: the closed-form springs on their own. `Spring`, `SpringValue<T>`
  (stepped by time, for custom-drawn canvases), `SpringAnimation<T>` (driven by a
  widget's frame clock, with value-changed and settled callbacks), the `Animatable` trait
  with implementations for numbers, points, sizes, rects, `gdk::RGBA` and
  `ChildTransform`. Retargeting keeps position and velocity.
- `gtk_smth::motion`: spring presets (`Preset`: the container's springs, a smooth one,
  Material 3's standard and expressive springs) and `motion::level()`, one switch that
  follows `gtk-enable-animations` and `gtk-interface-reduced-motion`.
- `AnimatedContainer::set_reorder_spring` / `reorder_spring`.
- relm4 support (`AnimatedContainer` as a factory view) behind the `relm4` cargo feature,
  off by default.
- `gtk_smth::init()` registers every GObject type for `GtkBuilder`.
- Rustdoc for every public item, with a crate overview and examples.
- The `springs` demo: boxes on a `DrawingArea` spring to clicked points, the zoom springs
  with Ctrl+scroll or a pinch.

### Changed (from the prototype)

- `AnimatedLayout` is now `AnimatedContainer`, `AnimatedLayoutItem` is now
  `AnimatedContainerItem`: the widget is a container that takes a layout, not a layout.
  `AnimatedLayoutManager` and the layout classes keep their names.
- Everything is re-exported at the crate root (`gtk_smth::GridLayout`, ...); the
  extension traits are in `gtk_smth::prelude`; the modules are private.
- GObject type names: `Proto*` → `Smth*`. In `.ui` files: `SmthAnimatedContainer`,
  `SmthAnimatedContainerItem`, `SmthAnimatedLayoutManager`, `SmthTileLayout`,
  `SmthGridLayout`, `SmthListLayout`, `SmthMasonryLayout`, `SmthFeaturedLayout`,
  `SmthFlowLayout`, `SmthPaneLayout`, `SmthFastLabel`; enums and flags
  `SmthAnimatedContainerSizeMode`, `SmthTileLayoutKind`, `SmthLayoutFeatures`.
- CSS nodes: `animatedlayout` → `animatedcontainer`, `animatedlayoutitem` →
  `animatedcontaineritem`. Log domain `AnimatedLayout` → `AnimatedContainer`.
- `LayoutKind` → `TileLayoutKind`; `ChildLayout` is a struct of its own (it was an alias
  of `layouts::Item`).
- The container treats reduced motion like disabled animations: children go straight to
  their places.

### Removed from the public API

- The tile, flow and pane arithmetic (`layouts::compute`, `flow::*`,
  `pane_layout::share_width`, ...), `TileLayoutImpl` (`TileLayout` can't be subclassed
  outside the crate), `AnimatedContainer::scroll_extent`, and the class-struct helpers
  of the layout traits.
- The scripting hooks (`script_*`, `child_at_slot`, `n_fading`, `avg_snapshot_ms`) are
  hidden from the docs and not covered by versioning; they stay for the demos and tests.

The full old → new table is in [docs/migrating-from-the-prototype.md](docs/migrating-from-the-prototype.md#from-the-prototype-to-the-library-010).
