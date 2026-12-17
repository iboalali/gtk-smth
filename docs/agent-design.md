# gtk-smth-agent: design

A way for an AI agent, a headless test or a person to read and act on an open window of
an app built with gtk-smth: structured state instead of guessing from screenshots, a
picture with numbered boxes when a picture helps, and actions by id instead of
coordinates. This is the design only; nothing is implemented yet. The item in
[TODO.md](../TODO.md) ("An agent interface") is the request.

## Goals

- **Read the window as text, in few tokens.** The widget tree with each widget's box in
  window coordinates, role, name, states (enabled, focused, selected, checked, pressed,
  expanded), value, text and scroll position, in a compact text form (JSON on request).
- **Say what only gtk-smth knows.** Which children are moving (an `AnimatedContainer`
  glide, a child flying between containers, rows of a `ListAnimator`, a shared element
  flight, a container transform), where each is drawn now and where it lands, and when
  the window has settled.
- **An annotated picture.** The app renders its own window in-process (no screen-capture
  portal on Wayland), with numbered boxes matching the ids of the tree ("set of marks").
- **Act by id.** Activate, focus, type, press keys, scroll to, select, toggle, set a
  value, choose an option, run an action, drag a child to a place. The app does it
  itself; real input through Mutter's remote desktop is an option.
- **Off unless switched on**, debug builds first, release builds later only behind a
  guard. Usable by agents (an MCP server) and by the headless tests.

## Non-goals

- Other apps, other toolkits, any window on the desktop. Only apps that link gtk-smth
  and opt in.
- Replacing AT-SPI. Screen readers keep using GTK's own accessibility; the agent reads
  some of the same facts in-process, and the a11y checks (`check-springs-a11y.py`) stay.
- Fake `GdkEvent`s. GTK 4 doesn't let apps construct events ([events]); in-process
  actions go through the same entry points the widgets' own handlers and AT-SPI use.
- Pixel comparisons, recordings, frame timing: the tests and tours already do that.
- A stable public API for apps. The protocol is versioned with the release tag, like
  the crate.
- Anything reachable over the network. Local socket only, never TCP.

## Prior art, and what is taken from it

- **Playwright's ARIA snapshots** ([playwright]): one line per node, `- role "name"
  [state] [ref=e12]`, YAML-like indentation, refs that later calls act on
  (`aria-ref=e12`); Playwright MCP's `browser_snapshot` returns it, optionally with
  `[box=x,y,w,h]`. The format below is the same idea, shorter, with the box always on.
- **Set-of-Mark prompting** ([som]): numbered marks drawn over regions of a screenshot
  ground a vision model's answers in the marks. Here the marks are exact (the app knows
  every box) and their numbers are the tree's ids.
- **Desktop agents on accessibility trees** ([osworld], [ufo]): OSWorld reads Ubuntu
  apps through AT-SPI and has to filter a tree of "millions of tokens" down to a table
  of tag, name, text, position and size; UFO and UFO2 read Windows UI Automation. Lesson:
  prune hard by default, keep boxes, keep the full tree one flag away.
- **GTK's inspector** ([inspector]): walks the tree with `gtk_widget_observe_children()`
  and `gtk_widget_observe_controllers()`, picks a widget with `gtk_widget_pick()` after
  taking off the surface transform, and records render nodes at `gtk_native_render()`.
  It has no PNG screenshot; `GTK_DEBUG=interactive` is the model for the switch.

## What GTK gives in-process

- **Accessibility, partly.** `GtkAccessible` has public getters for the role, the
  platform state (focusable, focused, active), the accessible parent and children,
  bounds and, from 4.22, `gtk_accessible_get_accessible_id()` (a widget's `.ui` id)
  ([a11y]). There is **no public getter for accessible properties, states or relations**:
  not the label, the description, checked, selected, expanded or labelled-by
  (`gtk_at_context_get_name()` is private). `a11y.rs` already notes this. So the agent
  takes the role from GTK and works the name and states out from the widgets, following
  GTK's own name rules (labelled-by, the label property, text of text boxes and values of
  ranges, the content, then the tooltip; [a11y] `gtkatcontext.c`). States come from the
  widget state flags (`SELECTED`, `CHECKED`, `ACTIVE`, `INSENSITIVE`, `FOCUSED`, which
  GTK sets on list rows and check buttons too) and from the widgets' own properties.
- **Boxes.** `gtk_widget_compute_bounds()` and `compute_point()` work in logical units,
  the same at any fractional scale; with a transform they give the axis-aligned bounds
  of the transformed box. They don't check that a widget is mapped, so the walk skips
  unmapped widgets itself. Popovers share their window's root, so their boxes come out in
  window coordinates too ([coords]). Device pixels: `(logical + surface transform) ×
  gdk_surface_get_scale()` (fractional since 4.12) ([coords], [scale]).
- **Pictures.** `GtkWidgetPaintable` paints the widget's last drawn render node (it
  doesn't snapshot again), clipped to its border box (no CSD shadow); popovers are other
  natives and not in it ([paintable]). `gsk_renderer_render_texture()` with the
  window's own realized renderer renders a node to a `GdkTexture`; with the GPU renderer
  it waits for the GPU on the main thread. `gdk_texture_save_to_png_bytes()` (4.6) makes
  the PNG.
- **Acting.** No event injection ([events]). What works: `gtk_widget_activate()` (what
  AT-SPI's `DoAction` "click" calls, refusing insensitive or hidden widgets; [a11y]
  `gtkatspiaction.c`), `gtk_widget_activate_action()`, `GActionGroup` actions,
  `gtk_widget_grab_focus()` and `child_focus()`, `GtkEditable` text calls,
  `gtk_shortcut_action_activate()` (needs no event, unlike
  `gtk_shortcut_trigger_trigger()`), `GtkViewport::scroll_to()` and
  `GtkListView::scroll_to()` (4.12). Handlers of `GtkEventControllerKey` and gestures
  can't be reached without a real event.

## Architecture

```
app process                                          outside
┌───────────────────────────────────────────┐
│ the app (calls gtk_smth_agent::start())   │
│ gtk-smth ── introspect (read-only, feature)│
│ gtk-smth-agent: tree, ids, settle,        │◄── Unix socket, JSON lines ──┬─ gtk-smth-mcp (stdio MCP) ◄─ agent
│   picture, actions, server (GLib loop)    │                              └─ demos/scripts/smth_agent.py ◄─ tests
└───────────────────────────────────────────┘
          Mutter RemoteDesktop (real input, optional) ◄── gtk-smth-mcp / the test
```

Everything in the app runs on the GTK main thread, in the GLib main loop: no threads,
no async runtime. Requests are read with `gio::SocketService`; each runs to completion in
one main-loop turn, except waits, which reply later.

### Crate layout

```
gtk-smth-agent/                 (workspace member; version and tag = gtk-smth's)
  Cargo.toml                    deps: gtk-smth (features = ["introspect"]), gtk4 (v4_14),
                                serde, serde_json; features: `release` (phase 6)
  src/lib.rs                    start(), the switch, gating
  src/server.rs                 socket, JSON lines, peer check, token
  src/ids.rs                    id registry
  src/tree.rs                   walk, roles, names, states, values, scroll
  src/name.rs                   GTK's name rules over widget properties
  src/format.rs                 compact text, JSON, diff
  src/settle.rs                 settled, waits
  src/picture.rs                rendering, marks
  src/act.rs, src/keys.rs       actions, key → shortcut/action/focus move
  src/bin/gtk-smth-mcp.rs       MCP server over stdio (talks to the socket only)
  tests/agent.rs                harness = false, through headless.sh
demos/scripts/smth_agent.py     stdlib-only Python client for the drive scripts
```

The demos depend on `gtk-smth-agent` and call `start()` from one helper in
`demos/src/lib.rs`. The library stays lean: without the `introspect` feature nothing
below is compiled into gtk-smth.

### The introspection API in gtk-smth

Read-only, behind a cargo feature, `#[doc(hidden)]` (only the agent uses it; it may
change in any release, like `__private`). Boxes are in the coordinates of the given
root (window logical pixels).

```rust
// gtk-smth/Cargo.toml: [features] introspect = []
#[cfg(feature = "introspect")]
#[doc(hidden)]
pub mod introspect {
    /// Something of gtk-smth that is moving in a window now.
    #[derive(Clone, Debug)]
    pub struct Motion {
        pub kind: MotionKind,
        /// What moves: a container's child, a list row, a shared element's end
        /// (`None` for a removed child's picture or a free spring).
        pub widget: Option<gtk::Widget>,
        /// What animates it: the `AnimatedContainer`, the list view of a
        /// `ListAnimator`, the `TransitionLayer`.
        pub owner: Option<gtk::Widget>,
        /// Where it was drawn in the last frame, transforms included.
        pub drawn: Option<graphene::Rect>,
        /// Where it lands, where that is known.
        pub target: Option<graphene::Rect>,
        /// 0 to 1 where the animation knows it (timed curves, flights; not springs).
        pub progress: Option<f64>,
        pub opacity: f64,
        /// A shared element's key, as text.
        pub key: Option<String>,
        /// A flight's or an arrival's two ends, while they are alive.
        pub from: Option<gtk::Widget>,
        pub to: Option<gtk::Widget>,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    #[non_exhaustive]
    pub enum MotionKind {
        Glide,       // AnimatedContainer: to its layout's place (reorder, resize, filter, swap)
        Enter,       // shown or added, growing or fading in
        Leave,       // a removed or hidden child's picture going away
        Arrive,      // flying in from another container or list (`Departure`)
        Dragged,     // under the pointer in a reorder drag, or a live drop gap
        DragReturn,  // a cancelled drag flying back
        Row,         // ListAnimator: a row gliding or fading
        RowArrive,   // ListAnimator: a row flying in
        Flight { stage: FlightStage, container_transform: bool, openness: f64 },
        ContentFade, // `content-fade` crossfade
        Free,        // a SpringAnimation / TimedAnimation the app drives itself: no box
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum FlightStage { Waiting, Flying, Fading }

    /// Everything of gtk-smth moving in `root`'s window, popovers included.
    pub fn motions(root: &gtk::Root) -> Vec<Motion>;

    /// Nothing of gtk-smth ticking, waiting (a flight waiting for a postponed or
    /// late target) or queued (a transition begun but not drawn yet) in `root`.
    pub fn is_idle(root: &gtk::Root) -> bool;

    /// What gtk-smth knows of one widget that GTK can't say (`None`: nothing).
    pub fn widget_facts(widget: &gtk::Widget) -> Option<WidgetFacts>;

    #[derive(Clone, Debug, Default)]
    pub struct WidgetFacts {
        /// A child of an `AnimatedContainer`: selected, position in set, set size.
        pub item: Option<(bool, i32, i32)>,
        /// The model item a row under a `ListAnimator` (or a bound container's child)
        /// shows, and its position: ids follow the item, not the recycled widget.
        pub model_item: Option<(glib::Object, u32)>,
        /// A `SharedElement`'s key.
        pub shared_key: Option<String>,
        /// Boxes of a canvas (`TransitionLayer::register_bounds`): children that
        /// aren't widgets, with their accessible object, key and box.
        pub bounds: Vec<(gtk::Accessible, String, graphene::Rect)>,
    }
}
```

Where the answers come from, all already in the crate: `AnimatedContainer`'s slots
(`drawn_placement`, `final_rects`, `is_flying`, `fading_pictures`, `content_fade_drawn`,
`dragged_children`), `ListAnimator` (`is_animating`, `row_rects`, `arrival_drawn`, and
its row ↔ item map), `TransitionLayer` (`shared_flights()`, i.e. `FlightInfo`, and
`shared_ticking`), and `driver.rs` for free springs and timed curves (a thread-local
count of ticking drivers per root, the one addition outside these widgets).
`motions()` and `is_idle()` walk the root's tree for these widget types; nothing is
added to a frame's work when the agent is off.

Actions need nothing new: they use the public API (`select_child`, `scroll_to`,
`ListAnimator::row_widget`) and the existing `#[doc(hidden)]` scripted paths
(`script_click`, `script_drag_*`, `script_rubberband_*`), which are the gestures' own
code without devices.

## The switch and gating

```rust
fn main() -> glib::ExitCode {
    gtk_smth_agent::start(); // nothing unless GTK_SMTH_AGENT is set (and a debug build)
    let app = adw::Application::builder().application_id("org.example.LongList").build();
    app.run()
}
```

- `GTK_SMTH_AGENT` unset, empty or `0`: off. `start()` reads one variable and returns.
- `GTK_SMTH_AGENT=1`: on, socket at
  `$XDG_RUNTIME_DIR/gtk-smth-agent/<app-id or binary>-<pid>.sock`.
  `GTK_SMTH_AGENT=/path/x.sock`: on, at that path (the launcher picks it: no discovery).
  Options after a comma: `GTK_SMTH_AGENT=1,quiet` turns the text cursor's blinking off
  in-process (`gtk-cursor-blink` on the process's `GtkSettings`; nothing is written to
  GSettings, [blink]) so "settled" comes sooner; for tests, never the default.
- **Debug builds only:** in a build without `debug_assertions`, `start()` is an empty
  function unless the app enables `gtk-smth-agent`'s `release` feature (phase 6), and
  then the guard below applies.
- `start()` may run before GTK is initialized: it defers to an idle callback, then
  follows `gtk::Window::toplevels()` for windows coming and going. It prints one line on
  stderr: `gtk-smth-agent: listening on <path>`.
- An app that doesn't want the dependency in release builds makes it optional behind a
  feature of its own.

## Transport

| | Unix socket, JSON lines | D-Bus, peer-to-peer (`GDBusServer`) | D-Bus, session bus |
|---|---|---|---|
| New crates | `serde_json` in the agent crate | none (gio) | none (gio) |
| Clients | any language: `socket` + `json` in Python, `socat` | gio/`gdbus`; Python needs `gi` | `gdbus call`, `busctl` |
| Payload | the tree is text or JSON either way | the tree is a string inside a variant | same |
| Discovery | a path (set by the launcher, or listed in a 0700 dir) | a path | bus names, easy |
| Who can connect | socket file permissions + `SO_PEERCRED` | same, plus `REQUIRE_SAME_USER` ([glib]) | anything on the user's bus |
| MCP relay | a pass-through: same JSON | translate variants to JSON | same |

**Recommended: a Unix socket with JSON lines.** One request per line, one reply per line,
matched by `id`. D-Bus's types buy nothing when the main payload is a text tree, the
Python clients stay stdlib-only, and the MCP server relays JSON unchanged. The session
bus is ruled out for anything beyond debug builds: every process of the user on that bus
could drive the app. The socket is served by `gio::SocketService` on the main loop, so it
costs no thread; the peer's uid comes from `gio::Socket::credentials()` (`SO_PEERCRED`,
[glib]). Never an abstract socket (no file permissions), never TCP.

```
→ {"id":1,"cmd":"tree"}
← {"id":1,"ok":true,"tree":"window [1] \"Long list\" 1280×800 · settled\n  [2] button …"}
→ {"id":2,"cmd":"act","action":"click","target":16}
← {"id":2,"ok":true,"settled":true,"ms":412,"diff":"- [13] list …\n+ [66] button \"Back\" …"}
```

### The MCP server

A separate binary, `gtk-smth-mcp`, speaking MCP over stdio (newline-delimited JSON-RPC
on stdin and stdout, logs on stderr; [mcp]). It holds no GTK state: it relays to the
app's socket, turns `picture` replies into MCP image content (base64 PNG) next to the
marks as text, and returns trees as text content (and `structuredContent` with the JSON
form when asked; [mcp]). An MCP endpoint inside the app is not recommended: it would put
an HTTP server and its auth into every app, while stdio needs a process the client
launches anyway.

- **Finding the app:** `--socket <path>`, `--pid <pid>`, `--app-id <id>`, or none: the
  live sockets in `$XDG_RUNTIME_DIR/gtk-smth-agent/` (dead ones are skipped); with one,
  it attaches; with several, the `smth_apps` tool lists them to choose.
- **Launching:** `--launch <command…>` starts the app with `GTK_SMTH_AGENT` set to a fresh
  path (and a token, phase 6), waits for the socket and stops the app on exit. Under
  `headless.sh` this gives an agent its own invisible session.
- **Tools (few, since every tool's schema costs tokens on every turn):** `smth_apps`,
  `smth_tree`, `smth_node`, `smth_picture`, `smth_wait`, `smth_act`.
- **Implementation:** hand-rolled JSON-RPC (a line reader, `tools/list`, `tools/call`,
  the handshake), with `serde_json`; `rmcp` ([mcp]) would bring an async runtime for
  little.

## Commands

Every command takes an optional `window` (a window id; default the active window, else
the newest). A `target` is an id (`17`) or a query: `button "Open"`, `"Open"`, a glob
(`list-item "17 *"`), `>` for "inside" (`list-item "17 *" > button "Open"`). A query
that matches more than one node is an error that lists them.

| Command | Input | Output |
|---|---|---|
| `hello` | `token` (phase 6) | protocol version, app id, pid, GTK and gtk-smth versions, windows |
| `windows` | – | one line per window: id, title, size, scale, active, modal |
| `tree` | `root`, `depth`, `all`, `offscreen`, `format: text\|json` | the tree |
| `node` | `target` | every fact of one node: type name, `.ui` id, CSS classes, role, name and where it came from, states, value, actions it can run (`gtk_widget_class_query_action` and its action groups), its shortcuts, gtk-smth facts |
| `find` | `query` | matching ids, one line each |
| `motion` | – | what moves (also in the tree) |
| `wait` | `until`, `target`, `value`, `quiet_ms`, `timeout_ms` | see Waiting |
| `picture` | `marks`, `ids`, `clip`, `scale`, `max_side` | PNG (base64) and the marks as text |
| `act` | `action`, `target`, arguments, `settle`, `result`, `input` | see Actions |

### The compact tree

One line per node:

```
[id] role "name" @x,y w×h  states  key=value …  ~motion
```

- Two spaces of indentation per level. Boxes are window logical pixels, rounded, after
  transforms (axis-aligned). The header gives the window's size, its scale and whether
  it has settled.
- Roles are GTK's accessible role nicks (`button`, `toggle-button`, `check-box`,
  `switch`, `search-box`, `text-box`, `combo-box`, `list`, `list-item`, `grid-cell`,
  `tab-list`, `tab`, `slider`, `label`, `heading`, `img`, `dialog`, …).
- **Pruned by default:** unmapped or child-invisible widgets; `generic`, `group` and
  `none` nodes without a name or an action (their children move up); labels whose text
  is already their parent's name. `all` keeps everything. Nodes outside the window or
  their scrolled window's viewport are left out, or marked `offscreen` with `offscreen`.
- States only when not the default: `focused disabled checked mixed pressed selected
  expanded collapsed default modal`. Values: `text="…"` (40 characters at most;
  `text=•••` for a hidden password), `placeholder=`, `value=0.4/0..1`, `scroll=y
  0/219956 page 724`, `icon=` for an icon-only control. `unlabeled` marks an interactive
  node with no name (a free accessibility check).
- Moving nodes end with `~kind progress → @x,y w×h`; flights, pictures of removed
  children and free springs are listed after the tree under `moving:`.

The `long-list` demo at rest, as it would come out (boxes and row texts illustrative):

```
window [1] "Long list" 1280×800 scale 1 · settled
  [2] button "Insert a row near the top" @6,7 34×34
  [3] button "Remove the selected rows" @44,7 34×34 disabled
  [4] button "Shuffle" @82,7 34×34
  [5] toggle-button "Live" @120,7 47×34
  [6] search-box "Filter" @524,7 232×34 text=""
  [7] combo-box "Store order" @786,7 128×34
  [8] combo-box "List" @918,7 70×34
  [9] toggle-button "Sections" @992,7 80×34
  [10] toggle-button "Animate" @1076,7 80×34 pressed
  [11] toggle-button "Slow" @1160,7 50×34
  [12] combo-box "Open: number" @1214,7 60×34
  [13] list @0,47 1280×724 scroll=y 0/219956 page 724 rows=5000
    [14] list-item "1 Amber falcon" @0,47 1280×44
      [15] button @1196,53 32×32 icon=window-close-symbolic unlabeled
      [16] button "Open" @1236,53 32×32
    [17] list-item "2 Quiet harbour" @0,91 1280×44 selected
      [18] button @1196,97 32×32 icon=window-close-symbolic unlabeled
      [19] button "Open" @1236,97 32×32
    … (one line per built row)
  [65] label "5000 rows · 1 selected" @12,775 160×19
```

About 30 lines, roughly 600 tokens, for the whole window; a screenshot of it costs more
and carries no ids. (The `unlabeled` ✕ is real: `long-list` gives only the open button
an accessible label.) Mid-shuffle, after **Open** on row 2:

```
window [1] "Long list" 1280×800 scale 1 · moving 18
  [13] list @0,47 1280×724 …
    [14] list-item "1 Amber falcon" @0,309 1280×44 ~row → @0,575 1280×44
    …
moving:
  flight "row:2" [17]→[70] flying 42% @402,160 88×52 → @560,140 160×96
```

## Ids

- An id is a number from one counter per process, given on first sight and never
  reused. It is kept on the object (qdata), so the same widget has the same id in every
  call, while it moves, flies to another container (the same widget object) or is
  re-parented.
- **Rows that recycle widgets:** under a `ListAnimator` the id is kept on the **model
  item** (`widget_facts().model_item`), so a row widget rebound to another item shows
  that item's id. A stock list view without the animator can't tell which item a row
  shows (GTK has no public way from the row widget to its `GtkListItem`); there the id
  follows the widget and the line says `recycled` (decision 6).
- Flights have no id of their own (nothing can be done to a flight); they name their
  ends by id. The picture of a removed child keeps the removed widget's id while it
  fades.
- Windows and canvas boxes (`register_bounds`) get ids from the same counter.
- An id whose object is gone answers `gone`; one never given answers `unknown`.

## The annotated picture

1. `gtk::WidgetPaintable::new(Some(&window))`: the last frame the window drew, mid-flight
   included (flights are drawn by the `TransitionLayer` inside the window, or above
   dialogs by the window hook: both are in the window's node).
2. Into a `gtk::Snapshot`, scaled by `scale` (default 1: one image pixel per logical
   pixel; `scale = "device"` for the surface's scale). Each visible popover's own
   paintable is drawn on top at its box ([paintable]: popovers are other natives).
3. Marks: for each node of the pruned tree that has a name or an action (or `ids`), a
   2 px outline and a small numbered tag (a filled box with a Pango layout), the tag
   placed at the first free corner; moving nodes get their drawn box solid and their
   landing box dotted with the same number.
4. `snapshot.to_node()`, `window.renderer().render_texture()`, `save_to_png_bytes()`.
   It runs from an idle callback right after a frame, never inside one. With the GPU
   renderer the render waits for the GPU on the main thread ([paintable]): the cost
   (and the frame it may delay) is measured in phase 2 and written to `findings.md`.
5. `clip: <id>` crops to a node; `max_side` scales the whole image down. The reply
   lists the marks (`[16] @1236,97 32×32`) so text and image agree.

## Actions

`act` with `action`, `target` and the action's arguments. Common options: `settle`
(default true: wait until settled, up to 5 s), `result` (`diff` by default, `tree`,
`none`), `input` (`app` by default, `real` from phase 5). Like AT-SPI's `DoAction`, an
action refuses a target that is disabled or hidden (decision 9).

| Action | Carried out in-process |
|---|---|
| `click` / `activate` | `gtk_widget_activate()` (what AT-SPI's click does); a list row: the list's `list.activate-item` action with its position; an `AnimatedContainer` child: `script_click` at its centre (twice unless `activate-on-single-click`); else `not-actionable` (a bare gesture needs real input) |
| `focus` | `grab_focus()`; fails if it didn't take it |
| `type` | focus, then `GtkEditable`: delete the selection and `insert_text` at the cursor (`replace: true`: `set_text`); `GtkTextView`: `insert_interactive_at_cursor`. Key controllers and input methods don't see it |
| `key` | `"Escape"`, `"ctrl+a"`, `"shift+Tab"` (parsed with `gtk::accelerator_parse`): 1. the shortcuts of the focus widget and its ancestors up to the window (their `GtkShortcutController`s, found with `observe_controllers`, include the widget classes' key bindings), matched on keyval and modifiers and run with `ShortcutAction::activate`; 2. the application's accelerators (`actions_for_accel`); 3. Tab and arrows: `child_focus` from the focus widget; Return and space: activate it; 4. else `needs-real-input` |
| `scroll_to` | `AnimatedContainer::scroll_to`; a list row: `ListView`/`GridView::scroll_to(position)`; else `GtkViewport::scroll_to(descendant)` |
| `scroll` | `dx`, `dy` (pixels) on the nearest scrollable's adjustments, clamped |
| `select` | container: `select_child` (`extend` keeps the others); list: the `SelectionModel`'s `select_item(position, !extend)`; tab: select it; `unselect` too |
| `toggle` | `set_active(!active)` on check, toggle and switch; `set_expanded` on expanders; `on: bool` to set rather than flip |
| `set_value` | `Range`, `SpinButton`, `Scale` |
| `choose` | `DropDown`: the item whose string matches, `set_selected` |
| `action` | `activate_action(name, param)` from the target (or the window): `win.…`, `app.…`, `list.…` |
| `drag` | see Drags |

### Drags

- **Within an `AnimatedContainer`** (reorder, a tab strip): `script_drag_begin` at the
  child's centre, `script_drag_to` once per frame (on the frame clock, `steps` default
  12) towards `to` (an id: that child's centre; or `{x, y}` in window coordinates), then
  `script_drag_end(drop)`. The gestures' own code runs: the live gap, springs, the
  layout's `reorder_target`. `drop: false` cancels like Escape.
- **Rubber band:** `select` with `from` and `to` points runs `script_rubberband_*`.
- **Out of the container, into another container, list or window:** these are real
  `gdk::Drag`s and need a real device on Wayland: `input: "real"` (phase 5) or
  `needs-real-input`.

### Real input (optional)

With `input: "real"` the outside side (`gtk-smth-mcp`, or the Python client) does the
input through Mutter's remote desktop, as the `drive-*.py` scripts do today: a
`RemoteDesktop` session, a `ScreenCast` session tied to it, a stream for the window or
the monitor, then `NotifyPointerMotionAbsolute(stream, x, y)`, `NotifyPointerButton`,
`NotifyPointerAxis`, `NotifyKeyboardKeysym` ([mutter]). The app supplies the
coordinates: the target's box from the tree plus the window's surface transform (reported
by `windows`). Only in the headless shell for now (`SMTH_TEST_SESSION`, the scripts'
guard); on the desktop it needs the owner's approval every session.

## Waiting

- **Settled** means, for the window and its popovers:
  1. `introspect::is_idle(root)`: nothing of gtk-smth ticking, waiting or queued;
  2. no stock transition running that properties can show: a `GtkStack` with
     `transition-running`, a `GtkRevealer` whose `child-revealed` differs from
     `reveal-child`;
  3. the window's frame clock has painted no frame for `quiet_ms` (default 64). This
     catches everything else that animates (libadwaita's navigation slides and dialogs,
     kinetic scrolling, a queued layout, since every one of them asks for frames). The
     agent watches `after-paint` on each window's frame clock.
- `wait {until: "settled"}` checks after every paint and on a 50 ms timer while nothing
  paints (a flight waiting for a postponed target paints nothing). No fixed sleeps, as in
  the tours.
- Something that animates forever (a spinner; a focused entry's caret, for the 10 s of
  `gtk-cursor-blink-timeout`, [blink]) keeps frames coming. Then `wait` ends at its
  timeout with `settled: false`, `smth_idle: true` and what is still asking for frames
  if it can tell; `until: "smth-idle"` waits for 1 and 2 only, and the `quiet` switch
  option stops the caret.
- **Until something:** `until` = `present`, `absent`, `visible`, `enabled`, `focused`,
  `selected`, `checked`, or `text` (with `value`) for a `target` query, evaluated the
  same way. The reply carries the node's line.
- Actions settle by default, so most calls need no separate wait.

## Errors

Every failure is `{"ok": false, "error": {"code", "message", "hint"}}`, the message
naming the node by its line:

| Code | When | Hint given |
|---|---|---|
| `bad-request` | malformed JSON, missing or wrong argument | the expected form |
| `unknown` / `gone` | an id never given / its object was destroyed | `find` again |
| `not-found` / `ambiguous` | a query matched nothing / several (listed) | – |
| `disabled` / `hidden` | the target is insensitive / not mapped | what disables it, if it is a bound action |
| `offscreen` | outside its viewport for an action that needs it seen | `scroll_to` |
| `not-actionable` | the action doesn't apply to this widget | the actions it has |
| `needs-real-input` | only a real device can do it (a key controller, a gesture, a drag out) | `input: "real"` |
| `timeout` | a wait or a settle ran out | what still moves or paints |
| `busy` | a picture or a drag is in progress on this window | – |
| `denied` | the peer or the token failed the guard | – |

## Security for later release builds

Debug builds: the socket in the per-user 0700 directory, the peer's uid checked. That
is the whole guard there. Release builds, only with the `release` feature, add:

1. **A per-launch token.** The launcher (the MCP server, the test) makes 128 random bits
   and passes them in `GTK_SMTH_AGENT_TOKEN`; without one the agent stays off. `start()`
   takes both variables out of the environment at once, before any thread starts, so
   child processes don't inherit them. The first message on a connection must be
   `hello` with the token, compared in constant time; a wrong one closes the
   connection, three stop the listener.
2. **Socket permissions.** Only a path in `$XDG_RUNTIME_DIR/gtk-smth-agent/`, the
   directory created 0700 and refused if another user owns it or its mode is looser;
   the socket 0600. No abstract sockets, no TCP, no session bus.
3. **Peer credentials.** `SO_PEERCRED`: the peer's uid must be the app's.
   The peer is not pinned to the launcher's pid (decision 10).
4. **Visible.** A warning on stderr when it starts.

What this stops: other users, and sandboxed apps (a Flatpak doesn't see the host's
`$XDG_RUNTIME_DIR` or `/proc`), and a stray process of the same user attaching to a
running app by accident. What it can't stop: an unsandboxed program of the same user,
which can ptrace the app or preload code into it anyway.

## Tests

The headless tests use the agent from outside, through `headless.sh`, with a stdlib-only
client (`demos/scripts/smth_agent.py`: launch with a socket path, `tree`, `find`, `act`,
`wait`, `picture`). The in-process tours and widget tests stay as they are: they check
frames and pixels from inside, which the agent doesn't replace.

```python
#!/usr/bin/env python3
# demos/scripts/agent-long-list.py: a row's page opened and closed by id.
#   demos/scripts/headless.sh demos/scripts/agent-long-list.py target/debug/long-list
import sys
from smth_agent import launch

with launch([sys.argv[1]], options='quiet') as app:
    app.wait('settled')
    open2 = app.find('list-item "2 *" > button "Open"')
    app.act('click', open2, settle=False)
    assert any(m.startswith('flight') for m in app.motion()), 'no flight'
    app.wait('settled')
    app.wait('present', 'button "Back"')
    app.act('key', 'Escape')                      # the navigation view's shortcut
    assert 'focused' in app.node('list-item "2 *"'), 'focus not back on the row'
    app.check()                                   # prints `checks: N ok, M failed`, exits 1 on a failure
```

- `drive-dialog.py` (Escape on the gallery's details dialog) becomes a few lines like
  this one, with `input: "real"` where the real key is the point.
- The swipe and pointer scripts (`drive-board`, `drive-gallery`, `drive-mail`,
  `drive-long-list`, `drive-springs`) keep their real gestures but take their
  coordinates from `tree` and their waits from `wait`, instead of the demos'
  `SMTH_*_PROBE` lines.
- The agent crate's own tests (`gtk-smth-agent/tests/agent.rs`, `harness = false`):
  the tree of a test window (roles, names, states, boxes against `compute_bounds`), ids
  stable across a shuffle, a flight and a row recycled under `ListAnimator`, settled
  after a glide, a flight and a navigation slide, every action on stock widgets, the
  picture's marks against the tree, and the error codes.

## Phases

1. **Read-only tree and settled.** `introspect` in gtk-smth; the agent crate with
   `start()`, the switch, the socket, `hello`, `windows`, `tree`, `node`, `find`,
   `motion`, `wait`; the compact format and JSON; ids; the Python client; the demos opt
   in. Measure a tree walk on `long-list` and `tabs`.
2. **Picture.** `picture` with marks, popovers, `scale`, `clip`, `max_side`; its cost
   with the GPU and the Cairo renderer.
3. **Actions.** Everything in the table except drags; settle and diff after actions;
   errors. `drive-dialog.py` and a new `agent-long-list.py` on top of it.
4. **MCP server.** `gtk-smth-mcp`: the six tools, attach and launch, images. A scripted
   stdio session in the tests, then a real agent session on the demos.
5. **Drags and real input.** Reorder drags and rubber bands through the scripted paths;
   `input: "real"` through Mutter in the headless shell; drags out of containers and
   swipes; the `drive-*.py` scripts take coordinates from the agent.
6. **Release-build guard.** The `release` feature, the token, the permission and peer
   checks, and tests that a missing or wrong token, a loose directory and a late
   connection are refused.

7. **Documentation and guidance.**
   - A chapter in [docs/guide.md](guide.md) on enabling it in an app: the dependency,
     `start()`, the switch and its options, keeping it out of release builds.
   - The command reference: every command, its arguments, its replies and errors.
   - The tree format: the compact text line by line, the JSON form, ids, pruning.
   - How an agent should use it, a short guide written for AI agents: the read, act,
     wait loop (read the tree, act by id, let the action settle and read the diff),
     when a picture is worth its tokens, and token tips (`depth`, `root`, the pruned
     tree, `find` before `tree`, diffs instead of new trees).
   - How the headless tests use it: `headless.sh`, launching with a socket path, the
     Python client, waits instead of sleeps.
   - Wiring the MCP server into Claude Code (`claude mcp add`) and other MCP clients
     (their JSON config for a stdio server), attach and launch.
   - A mention in the README, the crate docs, a `CHANGELOG.md` entry.

Each phase keeps the repo's rules: clippy at zero warnings for the new crate too, its
docs clean with `-D warnings`, a `CHANGELOG.md` entry, tests through `headless.sh`.

## Decisions (2026-12-17)

The design ended with twelve open questions; the owner accepted every recommendation:

1. **Transport:** a Unix socket with JSON lines (stdlib clients, the MCP server a
   pass-through; D-Bus types gain nothing for a text tree; the session bus is too open).
2. **The switch's name:** `GTK_SMTH_AGENT`: it is a library switch other people's apps
   carry; the `SMTH_*` variables are the demos'.
3. **The introspection API:** the cargo feature `introspect` with a `#[doc(hidden)]`
   module: nothing compiled into apps that don't use the agent, and free to change since
   both crates ship under one tag.
4. **Opting in:** an app calls `gtk_smth_agent::start()` (gtk-smth can't start the agent
   itself, it can't depend on it); the demos call it from one helper; apps keep it out of
   release builds with a feature of their own.
5. **Names:** worked out in-process by GTK's rules, with a test that compares them with
   AT-SPI's on the demos; the differences are collected in `findings.md`. Whether to ask
   GTK for getters is decided from those cases; any upstream note would be written by
   hand, as for Pango.
6. **Stock list views without `ListAnimator`:** their row ids follow recycled widgets,
   and such rows are marked `recycled`; every list in gtk-smth apps that animates has the
   animator anyway.
7. **Actions settle and answer with a diff by default:** the agent's next step usually
   needs both, and a diff is the cheapest answer.
8. **Caret blinking and endless animations:** `wait` reports them and times out; the
   `quiet` option turns blinking off for tests only, never by default, so an agent sees
   the app as a user does.
9. **Disabled targets:** refused with `disabled`, as AT-SPI does; a test that wants to
   prove a disabled control does nothing checks the state instead.
10. **Release guard:** no pinning of the peer to the launcher's pid; the token already
    ties the socket to the launcher, and pid pinning breaks a client that reconnects from
    a helper process.
11. **MCP library:** hand-written JSON-RPC over `serde_json`, no `rmcp` (no async
    runtime); switch only if keeping up with the protocol becomes work.
12. **Real input:** in the headless shell only for now; on the desktop each session
    would need the owner's approval.

## Sources

- [a11y] GTK accessibility: [gtkaccessible.h](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkaccessible.h),
  [gtkatcontext.h](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkatcontext.h),
  [gtkatcontext.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkatcontext.c) (name rules),
  [gtkatspiaction.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/a11y/gtkatspiaction.c),
  [gtkatspicache.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/a11y/gtkatspicache.c),
  [`get_accessible_id`](https://docs.gtk.org/gtk4/method.Accessible.get_accessible_id.html);
  the exported symbols of the installed GTK 4.22.4 (`nm -D libgtk-4.so.1`) agree.
- [coords] [`compute_bounds`](https://docs.gtk.org/gtk4/method.Widget.compute_bounds.html),
  [coordinates](https://docs.gtk.org/gtk4/coordinates.html),
  [gtkwidget.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkwidget.c),
  [gtknative.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtknative.c),
  [gtkpopover.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkpopover.c).
- [scale] [`gdk_surface_get_scale`](https://docs.gtk.org/gdk4/method.Surface.get_scale.html).
- [paintable] [gtkwidgetpaintable.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkwidgetpaintable.c),
  [gskrenderer.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gsk/gskrenderer.c),
  [gskgpurenderer.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gsk/gpu/gskgpurenderer.c),
  [`save_to_png_bytes`](https://docs.gtk.org/gdk4/method.Texture.save_to_png_bytes.html).
- [inspector] [object-tree.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/inspector/object-tree.c),
  [inspect-button.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/inspector/inspect-button.c),
  [recorder.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/inspector/recorder.c),
  [gtkinit.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkinit.c).
- [events] [Migrating from GTK 3](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/docs/reference/gtk/migrating-3to4.md)
  (events are read-only), [gdkeventsprivate.h](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gdk/gdkeventsprivate.h),
  [`activate_action`](https://docs.gtk.org/gtk4/method.Widget.activate_action.html),
  [`ShortcutAction.activate`](https://docs.gtk.org/gtk4/method.ShortcutAction.activate.html).
- [blink] [gtktext.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtktext.c),
  [gtksettings.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtksettings.c).
- [glib] [`GDBusServerFlags`](https://docs.gtk.org/gio/flags.DBusServerFlags.html) (`REQUIRE_SAME_USER`, 2.68),
  [gcredentials.c](https://gitlab.gnome.org/GNOME/glib/-/blob/main/gio/gcredentials.c),
  [gsocket.c](https://gitlab.gnome.org/GNOME/glib/-/blob/main/gio/gsocket.c) (`SO_PEERCRED`).
- [mutter] [org.gnome.Mutter.RemoteDesktop.xml](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/data/dbus-interfaces/org.gnome.Mutter.RemoteDesktop.xml),
  [org.gnome.Mutter.ScreenCast.xml](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/data/dbus-interfaces/org.gnome.Mutter.ScreenCast.xml).
- [mcp] [MCP specification](https://modelcontextprotocol.io/specification/latest) (stdio
  transport, tools, image content, structured content), [rmcp](https://crates.io/crates/rmcp).
- [playwright] [ARIA snapshots](https://playwright.dev/docs/aria-snapshots),
  [Playwright MCP](https://github.com/microsoft/playwright-mcp).
- [som] Yang et al., [Set-of-Mark Prompting](https://arxiv.org/abs/2310.11441), 2023.
- [osworld] Xie et al., [OSWorld](https://arxiv.org/abs/2404.07972), 2024.
- [ufo] Zhang et al., [UFO](https://arxiv.org/abs/2402.07939), 2024;
  [UFO2](https://arxiv.org/abs/2504.14603), 2025.
