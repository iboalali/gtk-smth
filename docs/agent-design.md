# gtk-smth-agent: design

A way for an AI agent, a headless test or a person to read and act on an open window of
an app built with gtk-smth: structured state instead of guessing from screenshots, a
picture with numbered boxes when a picture helps, and actions by id instead of
coordinates. Phases 1 to 4, the read-only tree and settled, the annotated picture, the
actions and the MCP server, are built (2026-12-17); the rest is the design. Where they
went another way than first designed, the sections below say what was built, and
[What phase 1 changed](#what-phase-1-changed-2026-12-17),
[What phase 2 changed](#what-phase-2-changed-2026-12-17),
[What phase 3 changed](#what-phase-3-changed-2026-12-17) and
[What phase 4 changed](#what-phase-4-changed-2026-12-17) say why.
[Findings from a real-app test](#findings-from-a-real-app-test-2026-12-18) lists what
driving a real app with it found, and what changed for it.
The item in [TODO.md](../TODO.md) ("An agent interface") is the request.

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
  (`gtk_at_context_get_name()` is private). `a11y.rs` already notes this. **Built:** GTK's
  public test functions read them all the same: `gtk_test_accessible_has_property` (and
  `_state`, `_relation`) says whether one is set, and `gtk_test_accessible_check_property`
  (and `_state`, `_relation`) compares it with a value and returns the real value as text
  when they differ, so a value it can't have always returns the real one; a reference
  list comes back as `GtkLabel<0x…>`, matched against the window's widgets by address.
  The agent reads the real attributes this way and follows GTK's own name rules over them
  step by step (the role's naming table, the nested-button rule, hidden, labelled-by, the
  label property, text of text boxes and values of ranges, the content, then the tooltip;
  [a11y] `gtkatcontext.c`). States come from the same attributes, from the widget state
  flags and from the widgets' own properties.
- **Boxes.** `gtk_widget_compute_bounds()` and `compute_point()` work in logical units,
  the same at any fractional scale; with a transform they give the axis-aligned bounds
  of the transformed box. They don't check that a widget is mapped, so the walk skips
  unmapped widgets itself. Popovers share their window's root, but their boxes against
  the window come out off by the popover's surface transform (where its widget sits in
  its own surface; 6 px up for a drop-down's popover in Adwaita). **Built:** a widget in a
  popup is measured against its own native and placed by the popup surface's position
  (`gdk_popup_get_position_x`/`_y`, relative to its parent surface) and the surface
  transforms ([coords]). Device pixels: `(logical + surface transform) ×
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
│   real input (`real: true`) ──────────────┼──► the RemoteDesktop portal (the owner approves once)
└───────────────────────────────────────────┘    or Mutter's RemoteDesktop (test session only)
```

Everything in the app runs on the GTK main thread, in the GLib main loop: no threads,
no async runtime. Requests are read with `gio::SocketService`; each runs to completion in
one main-loop turn, except waits, which reply later.

### Crate layout

```
gtk-smth-agent/                 (workspace member; version and tag = gtk-smth's)
  Cargo.toml                    deps: gtk-smth (features = ["introspect"]), gtk4 (v4_14),
                                serde_json; features: `release` (phase 6)
  src/lib.rs                    start(), the crate docs (protocol, tree, ids, errors)
  src/server.rs                 the switch, socket, JSON lines, peer check (token: phase 6)
  src/commands.rs               hello, windows, tree, node, find, motion, wait; errors
  src/a11y.rs                   GTK's accessible attributes through its test functions
  src/ids.rs                    id registry
  src/tree.rs                   walk, roles, GTK's name rules, states, values, pruning
  src/query.rs                  targets: ids and `role "glob" > …` queries
  src/format.rs                 compact text, JSON (diff: phase 3)
  src/settle.rs                 settled: frame clocks, stock transitions, caret frames
  src/picture.rs                rendering, marks (phase 2)
  src/act.rs, src/keys.rs       actions, key → shortcut/action/focus move (phase 3)
  src/real/mod.rs               real input: each action as pointer, key and touch events (phase 5)
  src/real/session.rs           the remote desktop session (Mutter or the portal), window streams, the token
  src/real/events.rs            what events the app got (an emission hook on GdkSurface::event)
  src/bin/gtk-smth-mcp/         MCP server over stdio, talks to the socket only (phase 4):
    main.rs                     the JSON-RPC lines, both MCP lifecycles, the tool calls' threads
    apps.rs                     finding, attaching, launching; connections matched by id
    tools.rs                    the tools' schemas, requests to the socket, replies as content
  tests/mcp_protocol.rs         the MCP server's protocol, without an app (any machine)
demos/tests/agent.rs            harness = false, through headless.sh: launches the demos
demos/tests/agent/cases.rs      the real-app findings' cases, on the agent-cases demo
demos/tests/agent/real.rs       real input against the in-app actions (phase 5)
demos/tests/agent_mcp.rs        the MCP server against the demos, through headless.sh
demos/scripts/check-agent-atspi.py  the names and boxes compared with AT-SPI's
demos/scripts/smth_agent.py     stdlib-only Python client for the drive scripts (phase 3)
```

The tests live in the demos crate because they launch the demo binaries, which the
agent crate can't build.

The demos depend on `gtk-smth-agent` and call `start()` from one helper in
`demos/src/lib.rs`. The library stays lean: without the `introspect` feature nothing
below is compiled into gtk-smth.

### The introspection API in gtk-smth

Read-only, behind a cargo feature, `#[doc(hidden)]` (only the agent uses it; it may
change in any release, like `__private`). Boxes are in the coordinates of the given
root (window logical pixels). As built (`gtk-smth/src/introspect.rs`):

```rust
// gtk-smth/Cargo.toml: [features] introspect = []
#[cfg(feature = "introspect")]
#[doc(hidden)]
pub mod introspect {
    /// Something of gtk-smth that is moving in a window now.
    #[derive(Clone, Debug)]
    pub struct Motion {
        pub kind: MotionKind,
        /// What moves: a container's child (its `AnimatedContainerItem`), a list row, a
        /// shared element's source (`None` for a removed child's picture, a row not
        /// built, or a free spring's widget, which is in `owner`).
        pub widget: Option<gtk::Widget>,
        /// The model item a list row (or a bound container's child) shows.
        pub model_item: Option<glib::Object>,
        /// What animates it: the `AnimatedContainer`, the `ListAnimator`, the
        /// `TransitionLayer`, or the widget whose frame clock drives a free animation.
        pub owner: Option<gtk::Widget>,
        /// Where it was drawn in the last frame, transforms included.
        pub drawn: Option<graphene::Rect>,
        /// Where it lands, where that is known.
        pub target: Option<graphene::Rect>,
        /// 0 to 1 where the animation knows it (flights; not springs).
        pub progress: Option<f64>,
        pub opacity: f64,
        /// A shared element's key: its name, and its object (a model item) if it has one.
        pub key: Option<String>,
        pub key_item: Option<glib::Object>,
        /// A flight's two ends while they are alive: a widget, or a canvas box's
        /// accessible object (`TransitionLayer::register_bounds`).
        pub from: Option<glib::Object>,
        pub to: Option<glib::Object>,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    #[non_exhaustive]
    pub enum MotionKind {
        Glide,       // AnimatedContainer: to its layout's place (reorder, resize, filter, swap)
        Enter,       // shown or added, growing or fading in
        Leave,       // a removed or hidden child's (or row's) picture going away
        Arrive,      // flying in from another container or list (`Departure`), or a
                     // cancelled drag flying back (`DragReturn` hands over a `Departure`)
        Dragged,     // under the pointer in a reorder drag, following one, or a drop gap
        Row,         // ListAnimator: a row gliding or fading
        RowArrive,   // ListAnimator: a row flying in
        Flight { stage: FlightStage, container_transform: bool, openness: f64 },
        ContentFade, // `content-fade` crossfade, in place
        Free,        // a SpringAnimation / TimedAnimation on a frame clock: no box
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum FlightStage { Waiting, Flying, Fading }

    /// Everything of gtk-smth moving in `root`'s window, popovers included.
    pub fn motions(root: &impl IsA<gtk::Root>) -> Vec<Motion>;

    /// Nothing of gtk-smth ticking, waiting (a flight waiting for a postponed or
    /// late target) or queued (a transition begun but not drawn yet) in `root`.
    pub fn is_idle(root: &impl IsA<gtk::Root>) -> bool;

    /// What gtk-smth knows of one widget that GTK can't say (`None`: nothing).
    pub fn widget_facts(widget: &impl IsA<gtk::Widget>) -> Option<WidgetFacts>;

    #[derive(Clone, Debug, Default)]
    pub struct WidgetFacts {
        /// A child of an `AnimatedContainer`: selected, and position in set and set
        /// size where the layout has list semantics.
        pub item: Option<(bool, Option<(i32, i32)>)>,
        /// The model item a row under a `ListAnimator` (or a bound container's child)
        /// shows, and its position: ids follow the item, not the recycled widget.
        pub model_item: Option<(glib::Object, u32)>,
        /// A row of a stock list or grid view under no `ListAnimator` (decision 6).
        pub recycled: bool,
        /// A `SharedElement`'s key (its name, and its object).
        pub shared_key: Option<(Option<String>, Option<glib::Object>)>,
        /// Boxes of a canvas (`TransitionLayer::register_bounds`).
        pub bounds: Vec<CanvasBox>,
    }

    /// A canvas box: its accessible object, role, key, box, and whether the layer
    /// draws it elsewhere now (it flies).
    #[derive(Clone, Debug)]
    pub struct CanvasBox {
        pub accessible: gtk::Accessible,
        pub role: gtk::AccessibleRole,
        pub key: Option<String>,
        pub key_item: Option<glib::Object>,
        pub rect: graphene::Rect,
        pub hidden: bool,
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
added to a frame's work when the agent is off. Built: `driver.rs` keeps a thread-local
map of ticking drivers to their widgets, filled only with the feature (an empty inline
function without it); each widget type got a `#[cfg(feature = "introspect")]` impl block
that reads its own state.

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
  GSettings, [blink]), so no caret frames are drawn at all (they don't keep a window
  from settling anyway, see Waiting); for tests, never the default.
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

As built (phase 4): a separate binary, `gtk-smth-mcp`, speaking MCP over stdio
(newline-delimited JSON-RPC on stdin and stdout, logs on stderr; [mcp]). It holds no GTK
state and links no GTK: it relays to the app's socket, turns `picture` replies into MCP
image content (base64 PNG, `image/png`) next to the marks as text, and returns trees,
lines and diffs as text content. An MCP endpoint inside the app is not recommended: it
would put an HTTP server and its auth into every app, while stdio needs a process the
client launches anyway.

- **Protocol:** MCP 2026-07-28 ([mcp]), the current revision, and the three before it.
  2026-07-28 has no handshake: every request carries
  `_meta["io.modelcontextprotocol/protocolVersion"]` and `…/clientCapabilities`, and
  `server/discover` answers what `initialize` used to (versions, capabilities,
  `instructions`). A client of 2025-11-25, 2025-06-18 or 2025-03-26 sends `initialize`
  first; the server answers with the revision asked for, or 2025-11-25 for any other,
  and serves that client's later requests (without `_meta`) as that revision, with
  `ping` and, for 2025-03-26, JSON-RPC batches. Errors: -32700, -32600, -32601,
  -32602 (an unknown tool; a request with neither `_meta` nor `initialize` before it),
  -32022 (a version it doesn't serve, with the ones it does). Each tool call runs on a
  thread of its own, so a long `smth_wait` doesn't hold up the next call;
  `notifications/cancelled` drops a running call's answer.
- **Finding the app:** `--socket <path>`, `--app <app id | its last part | pid>`, or
  none: the live sockets in `$XDG_RUNTIME_DIR/gtk-smth-agent/` (dead ones are skipped),
  each asked `hello`; with one, it attaches; with several, a call without `app` lists
  them, and `smth_apps` picks one (`attach`). Every app tool takes `app` to go to
  another app for that call: several apps at once.
- **Launching:** `smth_launch` (or `--launch <command…>` at start) runs exactly the
  command given, without a shell, with `GTK_SMTH_AGENT` set to a fresh socket in the
  default directory, waits for the socket (30 s), attaches and makes it the current app.
  What the app prints goes to the server's stderr, never its stdout. A program that ends
  first, or never listens (a release build, an app without `start()`), is a tool error
  saying so. Launched apps are stopped when stdin closes, by `smth_apps` `stop`, and,
  through `PR_SET_PDEATHSIG`, when the server is killed. `session: "hidden"` starts it
  in a hidden session of its own (see Hidden sessions).
- **Tools (few, since every tool's schema costs tokens on every turn):** `smth_apps`,
  `smth_launch`, `smth_tree`, `smth_find`, `smth_node`, `smth_wait`, `smth_picture`,
  `smth_act`. The loop and the token tips are in the server's `instructions`, once,
  rather than in every description.
- **Failures:** an agent's `ok: false` is a tool result with `isError` and the text
  `code: message`, its `hint` and what else it said (a wait's `still`); wrong arguments
  too, so the model can correct them. An app that quits or crashes ends the call under
  way with `app-gone: …` (the exit status or signal if the server launched it); the next
  call reconnects if the app listens again (an app attached by its app id is found again
  under its new pid). The server never exits on an app's failure.
- **Implementation:** hand-rolled JSON-RPC (a line reader, the two lifecycles,
  `tools/list`, `tools/call`) with `serde_json` and std threads; `rmcp` ([mcp]) would
  bring an async runtime for little. A connection to an app has a reader thread that
  hands each reply to the call waiting for its id.

## Commands

Every command takes an optional `window` (a window id; default the active window, else
the newest). A `target` is an id (`17`) or a query: `button "Open"`, `"Open"`, a glob
(`list-item "17 *"`), `>` for "inside" (`list-item "17 *" > button "Open"`), an id as a
part (`[22] > button "Open"`). A query that matches more than one node is an error that
lists them.

| Command | Input | Output |
|---|---|---|
| `hello` | `token` (phase 6) | protocol version, app id, pid, GTK and gtk-smth versions, windows |
| `windows` | – | one line per window: id, title, size, scale, active, modal |
| `tree` | `root`, `depth`, `all`, `offscreen`, `inert`, `format: text\|json`, `quiet_ms` | the tree, `settled`, `ms` (the walk's time) |
| `node` | `target` | every fact of one node: type name, `.ui` id, CSS classes, role, name and where it came from, states, value, the raw accessible attributes (label, description, labelled-by, described-by), gtk-smth facts; from phase 3 also the actions it can run (`gtk_widget_class_query_action` and its action groups) and its shortcuts |
| `find` | `query` | matching ids, one line each |
| `motion` | – | what moves (also in the tree); the text boxes whose caret blinks (`blinking`) and the last caret frame (`caret_frame_ms`) |
| `wait` | `until`, `target`, `value`, `quiet_ms`, `timeout_ms` | see Waiting |
| `picture` | `marks`, `ids`, `tree`, `clip`, `scale`, `max_side`, `path` | PNG (base64, or written to `path`), its size and scale, the marks as text, the marked nodes' lines, what it cost |
| `act` | `action`, `target`, arguments, `settle`, `until`, `result`, `input` | see Actions |

### The compact tree

One line per node:

```
[id] role "name" @x,y w×h  states  key=value …  ~motion
```

- Two spaces of indentation per level. Boxes are window logical pixels, rounded, after
  transforms (axis-aligned). The header gives the window's size, its scale and whether
  it has settled.
- Roles are GTK's accessible role nicks (`button`, `toggle-button`, `checkbox`,
  `switch`, `search-box`, `text-box`, `combo-box`, `list`, `list-item`, `grid-cell`,
  `tab-list`, `tab`, `slider`, `label`, `heading`, `img`, `dialog`, …).
- **Pruned by default:** unmapped or child-invisible widgets; `generic`, `group` and
  `none` nodes without a name or an action (their children move up); labels whose text
  is already their parent's name (or placeholder); a node repeating its parent's name in
  the same box, or as a plain role (a menu button's inner toggle, a tab's content);
  images without a name (decoration). `all` keeps everything. Nodes outside the window
  or their scrolled window's viewport, and nodes of no size with nothing of size inside
  (a closed search bar), are left out, or marked `offscreen` with `offscreen`.
- States only when not the default: `focused disabled checked mixed pressed selected
  expanded collapsed busy invalid password default modal recycled inert role-none`. Values: `text="…"` (40 characters at most;
  `text=•••` for a password, whose text is never read out: a password entry or row, or
  any text box whose text is hidden or whose purpose is a password or a PIN, marked
  `password`), `placeholder=`, `value=0.4/0..1`, `scroll=y
  0/219956 page 724`, `icon=` for an icon-only control. `unlabeled` marks an interactive
  node with no name (a free accessibility check).
- Moving nodes end with `~kind progress → @x,y w×h`; flights, pictures of removed
  children and free springs are listed after the tree under `moving:`.
- **Inert nodes:** while a modal window, an `AdwDialog` or an autohide popover is open,
  what it blocks is left out (the header: `· 45 inert behind [85] dialog "Settings"`);
  `inert` (or `all`) keeps it, marked `inert`. A node is inert if a modal window is
  transient for its window; if an autohide popover is open and the node is neither in
  it nor one of its ancestors; or if it or an ancestor within its native is neither
  targetable nor focusable, which is how `AdwDialogHost` and `AdwDialog` block what is
  under a dialog. `act` refuses inert targets (`inert`), queries prefer the one match
  that isn't inert, the picture marks only what isn't.
- **Names from content** skip popovers and other natives inside the widget, and
  children that aren't drawn (unmapped, opacity 0, no size). GTK takes both in (step 2F
  of its name computation walks every child but the hidden ones): AT-SPI names a menu
  button with an open popover `Options Pick one Inside`, the agent `Options`.
- A bare `GtkText` (role `none`, not some editable's delegate: a custom search field) is
  a `text-box` with `role-none`, its text and placeholder. GTK leaves it out of AT-SPI,
  where only its placeholder label shows.

The `long-list` demo at rest, as it comes out (rows 5 to 13 cut here; the whole tree is 78
lines and takes 3.7 ms to walk):

```
window [1] "Long list" 1280×768 scale 1 · settled
  [12] list @0,46 1280×692 scroll=y 0/255000 page 692 rows=5000
    [13] list-item "Row 0: stone garden paper orbit" @0,46 1280×51
      [16] label "#0" @14,54 59×34
      [18] button "Open" @1192,54 34×34
      [20] button "Remove" @1238,54 34×34
    [22] list-item "Row 1: garden garden orbit garden" @0,97 1280×51
      [25] label "#1" @14,105 59×34
      [27] button "Open" @1192,105 34×34
      [29] button "Remove" @1238,105 34×34
    …
  [139] scrollbar @1269,46 11×692 value=0/0..255000 page 692
  [143] separator @0,738 1280×1
  [144] label "5000 items · 5000 shown · 0 selected · …" @12,745 1256×17
  [153] button "Insert a row near the top" @6,6 34×34
  [155] button "Remove the selected rows" @46,6 34×34
  [157] button "Shuffle" @86,6 34×34
  [159] toggle-button "Live" @126,6 63×34
  [162] search-box @329,6 212×34 unlabeled text="" placeholder="Filter"
  [168] combo-box "Store order" @547,6 122×34 collapsed
  [176] combo-box "List" @675,6 68×34 collapsed
  [184] combo-box "Open: number" @749,6 140×34 collapsed
  [192] toggle-button "Sections" @895,6 93×34
  [194] toggle-button "Animate" @994,6 93×34 pressed
  [196] toggle-button "Slow" @1093,6 67×34
  [199] button "Minimize" @1166,6 34×34
  [201] button "Maximize" @1203,6 34×34
  [203] button "Close" @1240,6 34×34
```

A screenshot of it costs more and carries no ids. (The `unlabeled` search box is real:
its placeholder is not a name, and AT-SPI reads it unnamed too.) A shared element flight
in `long-list`'s tour, and a card of the `board` demo flying to another column:

```
window [1] "Long list" 1280×768 scale 1 · moving 1
  …
moving:
  flight item[40] [40]→[210] flying 46% @19,144 74×58 → @24,70 91×87
```

In the board's tree the moving card's own line ends with its motion and where it lands
(`[92] … ~arrive → @607,246 331×120`), and keeps id 92 from the column it left to the
one it lands in.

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
- **A container's child:** an `AnimatedContainer` wraps each child in an
  `AnimatedContainerItem`; the item and the widget it wraps are one node with the
  widget's id, since the widget is what the app moves to another container, where a new
  item wraps it. (Built this way after the board test showed a card's id change on a
  move between columns.)
- Flights have no id of their own (nothing can be done to a flight); they name their
  ends by id. The picture of a removed child keeps the removed widget's id while it
  fades.
- Windows and canvas boxes (`register_bounds`) get ids from the same counter.
- An id whose object is gone answers `gone`; one never given answers `unknown`.

## The annotated picture

As built (`picture.rs`):

1. `gtk::WidgetPaintable::new(Some(&window))`: the last frame the window drew, mid-flight
   included (flights are drawn by the `TransitionLayer` inside the window, or above
   dialogs by the window hook: both are in the window's node). It paints the node the
   window drew last without drawing it again, clipped to the window's box (no CSD
   shadow).
2. Into a `gtk::Snapshot`, scaled by `scale` (default 1: one image pixel per logical
   pixel; `scale: "device"` for the surface's scale). Each popup that is shown (a
   popover, a drop-down's list, a menu: every mapped `GtkNative` under the window) is
   drawn from its own paintable at its box, measured through its surface's position (see
   "What GTK gives in-process"); the canvas grows to take in a popup that sticks out of
   the window, and `origin` then says where the image's corner is.
3. Marks, drawn in image pixels so they keep their size at any scale: on each node of
   the pruned tree that can be acted on (the interactive roles, rows, cells, options,
   tabs) or moves, or on the nodes `ids` names (inert nodes are left out, see the tree).
   A 2 px outline (1 px on a box with other marks inside), a 1 px white edge around it,
   and the number in a filled tag (Pango, bold, 11 px at scale 1, between 8 and 18 px,
   so they shrink with `max_side`). Moving nodes get their drawn box solid
   and their landing box dashed. Colour: magenta (`#d9008c`), which no Adwaita colour comes
   near, with white text and a white edge so it holds on light and dark themes alike.
   Placement: boxes with marks inside first, at their own inside corners (a number
   outside a row is read as the neighbouring row's), then the others smallest first,
   outside their box where there is room: above the top left corner, else left of it,
   right of it, below it, above the top right corner, left of the bottom; inside a
   corner last. At each place the cost is 100 × the area it covers of tags already
   placed, plus 40 × the area of drawn text it covers (labels' ink boxes, text boxes),
   plus the area of other marked boxes (those it is inside don't count; boxes with marks
   inside a tenth), plus its own box for a leaf (a button's icon), plus 10 per place
   further down the list; the cheapest wins. `tags: true` returns the tags' and the
   texts' boxes, for the tests.
4. `snapshot.to_node()`, then `window.renderer().render_texture()`, then
   `GdkTextureDownloader` and `gdk_texture_save_to_png_bytes()`. The render runs on the
   main loop (the renderer isn't thread-safe); the read-back and the PNG on a worker
   thread (`gio::spawn_blocking`; textures are thread-safe, and the Vulkan renderer hands
   back a dmabuf texture whose read-back waits for the GPU). At rest it all runs at once.
   While the window paints, the tree walk and the snapshot run in an idle callback right
   after a frame and the render right after the next one, so each turn of the main loop
   stays short; the node is that first frame's, so pixels and marks are of the same
   frame. The first picture a renderer makes costs far more than the next (shaders, the
   offscreen path): a 16 px picture is made at each window's first quiet moment after a
   client connects. The default scale is 1: on a scale 2 screen a picture at the
   screen's scale (`scale: "device"`) renders four times the pixels, 11 to 14 ms on the
   main loop for a 2560 × 1536 window, and can make the next frame late by one refresh.
   The costs are in `findings.md`.
5. `clip: <target>` crops to a node's box; `max_side` lowers the scale so the longer side
   fits. The reply lists the marks (`[16] @1236,97 32×32`, window pixels as in the tree)
   so text and image agree, with `tree: true` the marked nodes' lines, and the costs.

## Actions

`act` with `action`, `target` and the action's arguments. Common options: `settle`
(default true: wait until settled, up to `timeout_ms`, 5 s), `result` (`diff` by default,
`tree`, `picture` with `picture`'s options, `none`), `real` (or `input: "real"`: see
Real input). Like AT-SPI's `DoAction`, an action refuses a target
that is disabled or hidden (decision 9); `scroll_to` and `scroll` only read where a
node is, so they take disabled ones.

| Action | Carried out in-process |
|---|---|
| `click` | what a pointer click does without the pointer: the focus first if the widget takes it on a click (`focus-on-click`), then `activate` |
| `activate` | the widget's activate signal through `gtk_widget_activate()` (what Enter and AT-SPI's click do; a button shows pressed and emits `clicked` 250 ms later, which the action waits for); an `AnimatedContainer` child: its item's activation (`child-activated`); a node in a list or tree row (a `TreeExpander`), a list box or flow box row: the row's activation; else `needs-real-input` if it has a gesture of its own, `not-actionable` if not |
| `focus` | `grab_focus()`; refused if the focus didn't go there |
| `type` | the focus moved in as a click moves it (`gtk_text_grab_focus_without_selecting`), then `GtkEditable`: delete the selection and `insert_text` at the cursor (`replace: true`: `set_text`); `GtkTextView`: `insert_interactive_at_cursor` in a user action. A search box's `search-delay` is waited for. Key controllers and input methods don't see it |
| `key` | a sequence (`"Escape"`, `"ctrl+a Delete"`, `"<Control>s"`, `"shift+Tab"`), optionally after focusing `target` (the app's own key controllers: see below): 1. the `GtkShortcutController`s of the focus widget and its ancestors up to the window (the widget classes' key bindings among them; found with `observe_controllers`), capture phase from the window down, then bubble phase up, as GTK runs them; 2. the managed and global controllers (a window's application accelerators, a navigation view's Escape), at their manager. The first that matches runs with `ShortcutAction::activate`. Tab, the arrows, Return and space go through the same bindings (`move-focus`, `activate-default`, …). A key no shortcut takes: `needs-real-input` if a key controller on the way would have seen it (a text box's typing, a canvas's own keys), else nothing happens, as for a real key; `keys` says what each key ran |
| `toggle` / `check` / `uncheck` | check, toggle and switch buttons, expanders: their activation (the state's own handlers run); tree rows: `listitem.expand` and `listitem.collapse`; revealers: `reveal-child`; menu buttons and drop-downs: their popup (`popup`, `popdown`); an `expanded` property; `on: bool` sets rather than flips |
| `expand` / `collapse` | the same, for whatever opens and closes |
| `select` / `unselect` | a list or grid row: `listitem.select` (`extend`: add to it); an `AnimatedContainer` child (a tab): `select_child`, the others unselected in multiple mode unless `extend`; list box and flow box rows; a drop-down's option (`option`: its string, or `index`): the popup's row selected and activated through `list.activate-item`, as a click on it, else `selected` |
| `set_value` | `Range` (`Scale`): `change-value` with `GTK_SCROLL_JUMP`, as a key on it (the range's rounding and the app's handler apply); `SpinButton`: `set_value`; else a `value` property. Clamped by the widget |
| `scroll_to` | `AnimatedContainer::scroll_to`; a list row: `listitem.scroll-to`, else `ListView`/`GridView::scroll_to(position)`; else `GtkViewport::scroll_to(descendant)`, else the nearest scrollable's adjustments |
| `scroll` | `dx`, `dy` (pixels) on the target's nearest scrollable's adjustments, clamped |
| `action` | `activate_action(name, param)` from the target (or the window): `win.…`, `app.…`, `list.…`; the parameter converted to the action's type; a disabled action refused |
| `drag` | see Drags |

Every action answers with `via`, the entry point it used, and the action's own facts
(`value`, `selected`, `keys`, `scrolled`, `activated`, `focused`).

`until`, `until_target` (the action's target by default) and `until_value`: after the
action, wait for that condition as `wait` does, at most `timeout_ms`, then settle and
take the diff. The reply says `until_met`. It is for what comes later than the frames
the action draws: a reply from elsewhere, a timer (see Waiting).

**Keys and the app's key controllers.** A real key press runs every event controller
from the window down to the focus widget (capture) and back up (bubble), and an app's
`GtkEventControllerKey` on the way may take it and stop it (an entry that sends on
Enter). GTK 4 has no way to make a key event in-process: `gdk_event_key_new` and
`gtk_event_controller_handle_event` are private, and `GtkEventControllerKey::forward`
needs an event in flight. So the agent can't deliver a key to key controllers. It still
runs the shortcut the key reaches (Return in an entry: its `activate`), and when an
app's key controller was on the way it adds a `warning`: which controllers, at which
phase, that a real key meets them first and may do something else, and what ran
instead. GTK's and libadwaita's own key controllers (a text's, a window's focus
handling) are told apart by their names (`gtk-…`, `adw-…`) or by being among those a
stock instance of the nearest GTK or libadwaita type has; only the rest count.
`needs-real-input` stays for a key that no shortcut takes. A warning rather than an
error, because the shortcut is often what the app's controller also does, and the diff
shows whether it was; `real: true` presses it for real.

`node` lists only the actions that apply: `focus` and `key` for what can take focus,
`type` for an editable text widget, `set_value` for a range or spin button, `expand` and
`collapse` for what opens, `select` for rows and options, `action` always. The editable,
range or option list is looked for in the node itself and in its parts, not through
other interactive nodes inside it: a dialog's entry and spin button don't make the
dialog typable or settable.

### Drags

- **Within an `AnimatedContainer`** (reorder, a tab strip): `script_drag_begin` at the
  child's centre, `script_drag_to` once per frame (on the frame clock, `steps` default
  12) towards `to` (an id or query of a child of the same container: its centre; or
  `{x, y}` in window coordinates inside the container), then `script_drag_end(drop)`.
  The gestures' own code runs: the live gap, springs, the layout's `reorder_target`.
  `drop: false` cancels like Escape. A child out of view is refused (`offscreen`:
  `scroll_to` first), a second drag on the same window while one runs is `busy`.
- **Rubber band:** `select` with `from` and `to` points (window pixels) on an
  `AnimatedContainer` in multiple selection, through `script_rubberband_*`, one step a
  frame; `extend` adds to the selection (Control).
- **Out of the container, into another container, list or window:** these are real
  `gdk::Drag`s and need a real device on Wayland: `real: true`; in the app they are
  `needs-real-input`.

### Real input

`real: true` on `act` (or `input: "real"`) does the action with the session's pointer,
keyboard and touchscreen, so the app gets real events through the compositor and GTK's
whole event path: a canvas's gestures, an app's own key controllers, input methods,
drags and drops out of a container or the window, touch and touchpad gestures. It runs
inside the app (debug builds only, like the rest), through GNOME's remote desktop:

- **The portal** (`org.freedesktop.portal.RemoteDesktop`, with a window source of
  `org.freedesktop.portal.ScreenCast`) on a desktop: `CreateSession`, `SelectSources`
  (a window), `SelectDevices` (keyboard, pointer, touchscreen; `persist_mode` 2 and the
  restore token if there is one), `Start`. The owner picks the window and allows input
  in the portal's own dialog; the agent never answers it. The restore token is kept in
  `$XDG_STATE_HOME/gtk-smth-agent/remote-desktop-<app id>.token` (the directory 0700 and
  the user's, the file 0600; refused otherwise), so the dialog comes once per app until
  the owner revokes it. Declined, real actions are refused (`real-unavailable`) until
  `real` with `start: true` asks again.
- **Mutter directly** (`org.gnome.Mutter.RemoteDesktop` and `ScreenCast`) only in the
  test session (`SMTH_TEST_SESSION` naming the Wayland display, as `headless.sh` sets
  it): no dialog. The window's stream is `RecordWindow` with the window's id from
  `org.gnome.Shell.Introspect.GetWindows` (the headless shell runs in unsafe mode so it
  answers), else the focused window; each candidate is checked by moving the pointer
  there and seeing the app get it.

The switch's `real=auto|mutter|portal|off` picks (`auto`: Mutter in the test session,
else the portal). `real` says whether real input works and why not; `hello` has a line.

Every point goes on a stream of the app's own window, in the window's surface
coordinates: the node's box from the tree plus the window's surface transform (the
client-side shadow). Mutter maps it through the window's surface actor, so it needs no
knowledge of where the window is, and holds at any scale (see What phase 5 changed). A
point outside the window (a drag's drop) is reached by relative motion from the last
one.

Each action: the target picked as for any action (`disabled`, `inert` refused), scrolled
into view if it isn't, the point (`at`, else the centre of the part that shows) checked
against GTK's pick (`covered` if something else takes it), the pointer moved there and
the motion seen by the app, the presses, keys or touches, each checked against the
events the app gets (an emission hook on `GdkSurface::event`: `real-input-missed` when a
press doesn't arrive, `unseen` and a `warning` for other events that didn't), then
settled and answered with the diff. Nothing stays held after an action, a failed one
too. Keys go only to a window that has the keyboard (`no-keyboard`), never to another
program's.

| Action | Real arguments | Sent |
|---|---|---|
| `click` and the two-state actions (`toggle`, `check`, `uncheck`, `expand`, `collapse`, `select`, `unselect`: a click where the state isn't already so) | `button` (`left`, `right`, `middle`), `count` (2, 3), `at`; `select` `extend` and `unselect` hold Control | presses and releases, double-click time apart from an earlier click |
| `long_press` | `ms` (800), `source: "touch"` | a button or a finger held |
| `hover` | `ms` | a motion |
| `tap` | – | a finger down and up |
| `swipe` | `dx`, `dy`, `ms` (250), `release_ms`, `source` (`touch`, `touchpad`) | a touch drag, or touchpad scroll events with a finish (a navigation view's swipe back) |
| `scroll` | `dx`, `dy`; `wheel` | smooth touchpad scrolling by that many pixels (2.5 px per axis unit), the fingers lifted after a pause so nothing scrolls on; or wheel clicks |
| `drag` | `to` (any node, or a window point, also outside the window), `to_at`, `steps` (24), `hold_ms`, `drop` | the left button down, a few small moves, then a frame a step, a moment over the place, let go (`drop: false`: Escape first) |
| `select` with `from`, `to` | `extend` | a rubber band with the left button (Control held with `extend`) |
| `key` | `key`, `target` | each key with its modifiers held |
| `type` | `text`, `target`, `replace` | each character's key; one the layout lacks by its code (Ctrl+Shift+U, hex, space), each waited for |

### Hidden sessions

Real input on the owner's desktop moves the owner's pointer and keyboard and needs their
approval. Most of the time an agent only needs the app, not the owner's own window, so
`smth_launch` can start the app in a **hidden session** of its own instead
(`session: "hidden"`): a private, invisible GNOME session where real input goes through
Mutter with no dialog and never reaches the owner's pointer, keyboard or focus.

- **What it is:** `gtk-smth-agent/src/bin/gtk-smth-mcp/session.sh`, the core that
  `demos/scripts/headless.sh` runs too, with a D-Bus session bus of its own, a headless
  GNOME Shell (`--headless --unsafe-mode --virtual-monitor`) and the program, with the
  switch on. The app sees `SMTH_TEST_SESSION` naming its Wayland display, so real input
  takes the Mutter path (above) with no portal. `size` (logical pixels, default
  1280×800) and `scale` (default 1; written as the virtual monitor's configuration in
  the session's own `monitors.xml`) set the monitor.
- **One session per app.** Each launch gets its own session (about 3 s to start). Two
  apps in one session would share one pointer and one keyboard focus, and one could
  cover the other; the session's lifetime is the app's. Processes the app starts run in
  its session.
- **Its own directories.** Everything lives in
  `$XDG_RUNTIME_DIR/gtk-smth-agent/hidden-<server pid>-<n>/` (0700): the bus's socket,
  the logs, and the session's own `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`,
  `XDG_STATE_HOME` and `XDG_RUNTIME_DIR`. The services the bus starts (Evolution's data
  server, the keyring, gvfs's metadata, the document portal's file system, the shell's
  crash guard `gnome-shell-disable-extensions`) would otherwise work on the owner's own
  files and places. Only PipeWire is the owner's (`PIPEWIRE_RUNTIME_DIR`): Mutter's
  screen casts need it. The owner's fonts, icons and themes are linked in.
- **The owner's look.** The owner's values of the settings GTK and libadwaita draw with
  (`org.gnome.desktop.interface`: fonts, theme, icon theme, color scheme, accent color,
  text scale; `org.gnome.desktop.a11y.interface`: high contrast;
  `org.gnome.desktop.wm.preferences`: the title bar's buttons; `org.gtk.gtk4.settings`)
  are read with `dconf dump`, which only reads, into a settings file of the session's
  own (`GSETTINGS_BACKEND=keyfile` in its configuration directory). Every process of the
  session reads it, the settings portal too, so GTK and libadwaita get the owner's
  values; `~/.config/gtk-4.0/settings.ini`, `gtk.css` and the fontconfig directory are
  copied. Nothing is written to the owner's settings: the session's writes go to its own
  file, which goes with it. The memory backend the tests use can't carry the owner's
  values to the portal.
- **What may differ from the desktop:** the monitor (its size and scale are the
  session's, not the owner's); settings outside those read (the keyboard layout and input
  sources are the defaults, as are the mouse and touchpad settings, sounds, and the
  shell's own); the app's own files in the configuration and data directories (it starts
  with none, and what it writes goes with the session); no sound; services that need the
  owner's accounts (online accounts, the keyring, calendars) have none.
- **The end:** the session ends when the app ends (the core stops the shell and the bus
  at once), with `smth_apps` `stop`, when the server's standard input closes, and when
  the server is killed (`PR_SET_PDEATHSIG` sends the core SIGTERM; a process with many
  threads can send it more than once, so the core ignores signals once it is ending).
  The core stops the program, the shell and the bus, then every process of the user that
  still has the session's mark (`SMTH_HEADLESS_NAME`) in its environment, unmounts what
  is mounted inside its directory, and removes it and the app's socket. The server does
  the same if the core itself was killed.
- **Safety.** `--unsafe-mode` lets any client of the shell's own bus make its restricted
  calls (`Introspect`, `Eval`, screenshots): that bus is the session's, its socket in a
  0700 directory of the user's, so only the session's processes and the same user reach
  it, and nothing on the owner's bus changes. The agent's socket keeps its checks (0700
  directory, `SO_PEERCRED`). Like the rest of the agent it works only with debug builds:
  a release build never opens the socket, and the launch fails at its timeout.
- **A viewer, `view: true`:** the session shown in a window on the owner's desktop, with
  `mutter-devkit` (GNOME's Mutter development kit; package `mutter-dev-bin`). The session
  then starts with no virtual monitor; the viewer adds one (`RecordVirtual` with
  `is-platform`), sized by its window and scaled as the owner's monitor, shows it, and
  passes on input made in its own window through EIS virtual devices. The agent's real
  input still goes to the session's own virtual devices; the owner's pointer moves only
  when the owner uses the viewer. Closing the viewer leaves the app without a monitor.
- **Outside MCP:** `gtk-smth-mcp --hidden --launch PROGRAM` for a server with its app in
  a hidden session, `gtk-smth-mcp --run-hidden [--size] [--scale] [--view] PROGRAM`
  (replaced by the session's core, so SIGTERM ends it) for scripts, and the Python
  client's `launch(argv, session='hidden')`.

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
- `wait {until: "settled"}` checks after every paint and on a timer while nothing paints
  (a flight waiting for a postponed target paints nothing): built as the time left until
  the window has been quiet for `quiet_ms` (at most 50 ms), or 16 ms while something of
  gtk-smth moves. No fixed sleeps, as in the tours. The default timeout is 10 s.
- Something that animates forever (a spinner) keeps frames coming. Then `wait` ends at
  its timeout with `settled: false`, `smth_idle: true` and what is still asking for
  frames if it can tell; `until: "smth-idle"` waits for 1 and 2 only.
- **Caret frames don't count.** A focused entry's caret blinks for the 10 s of
  `gtk-cursor-blink-timeout` ([blink]). GTK's `GtkText` and `GtkTextView` blink from a
  tick callback and draw the caret under a `push_opacity`, queueing a draw only when its
  alpha changes. After every frame the agent takes the window's render node (and each
  popover's; `GtkWidgetPaintable` hands back the node GTK drew) and diffs it against the
  last: GTK reuses the render nodes of widgets that didn't draw again, so pointer
  equality stops the walk at everything unchanged. Containers pair their children,
  transforms, opacities and clips compare their parameters and then their child, other
  nodes their bounds and serialized form; whatever changed gives a box. If every box
  lies inside the caret of a text widget whose caret blinks now (mapped, focused,
  editable, no selection, in the active window, `gtk-cursor-blink` on; the caret's box
  from `compute_cursor_extents` or `cursor_locations`, widened by its stroke), the frame
  is a caret frame and doesn't reset the quiet time. Anything else, a pixel next to
  the caret or a spinner, does. `motion` reports `blinking` and `caret_frame_ms`. The
  `quiet` switch option still turns blinking off.
- **Settled can't see the app's own work.** A network reply, a thread, a timer that
  changes the window later draws nothing until it does. After an action whose result
  comes later, wait for the result: `until` on the action, or `wait` with `until:
  "present"` (`"text"`, …) for what it brings.
- **Until something:** `until` = `present`, `absent`, `visible`, `enabled`, `focused`,
  `selected`, `checked`, or `text` (with `value`) for a `target` query, evaluated the
  same way. The reply carries the node's line. A target given as an id whose widget is
  destroyed, or taken out of the window (rebuilt), answers `gone` at once; for `absent`
  that meets the wait.
- Actions settle by default, so most calls need no separate wait.

## Errors

Every failure is `{"ok": false, "error": {"code", "message", "hint"}}`, the message
naming the node by its line (phase 1 uses `bad-request`, `unknown`, `gone`, `not-found`,
`ambiguous` and `timeout`; a `timeout` of `wait` adds `settled`, `smth_idle` and `still`,
what still moves):

| Code | When | Hint given |
|---|---|---|
| `bad-request` | malformed JSON, missing or wrong argument | the expected form |
| `unknown` / `gone` | an id never given / its object was destroyed | `find` again |
| `not-found` / `ambiguous` | a query matched nothing / several (listed) | – |
| `disabled` / `hidden` | the target is insensitive / not mapped | what disables it, if it is a bound action |
| `inert` | the target is behind a modal window, dialog or open popover | act inside it, or close it |
| `offscreen` | outside its viewport for an action that needs it seen | `scroll_to` |
| `not-actionable` | the action doesn't apply to this widget | the actions it has |
| `needs-real-input` | only a real device can do it (a key controller, a gesture, a drag out) | `real: true` |
| `real-unavailable` | no real input here (not Wayland, `real=off`, no portal), or the owner declined | the reason |
| `real-input-failed` / `real-input-missed` | the compositor or portal refused a call / the app didn't get an event (another window over it?) | – |
| `covered` | real input: something else takes the pointer at that point | what covers it |
| `no-keyboard` | real keys, and the window doesn't have the keyboard | a real click in it first |
| `timeout` | a wait ran out (an action that doesn't settle in time answers `ok` with `settled: false` and `still`) | what still moves or paints |
| `busy` | a drag is in progress on this window, or a real action runs | – |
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

The headless tests use the agent from outside, through `headless.sh`: in phase 1 from
Rust (`demos/tests/agent.rs`), from phase 3 also with a stdlib-only client
(`demos/scripts/smth_agent.py`: launch with a socket path, `tree`, `find`, `act`, `wait`,
`picture`). The in-process tours and widget tests stay as they are: they check
frames and pixels from inside, which the agent doesn't replace.

```python
#!/usr/bin/env python3
# demos/scripts/agent-long-list.py (shortened): filter, open a row, back, clear.
#   demos/scripts/headless.sh demos/scripts/agent-long-list.py target/debug/long-list
import sys
from smth_agent import launch

with launch([sys.argv[1]], options='quiet') as app:
    app.wait()                                       # until settled
    app.type('search-box', 'garden')                 # waits for the search delay too
    rows = app.lines('list-item')
    app.check('the filter leaves rows with "garden"', rows and all('garden' in l for l in rows))
    first = app.find('list-item')[0]
    r = app.click(f'[{first}] > button "Open"')      # settled; r['diff'] says what changed
    app.check('Open: a page with a Back button', app.find('button "Back"'))
    app.key('Escape')                                # the navigation view's shortcut
    app.check('the focus back on Open', 'focused' in app.lines(f'[{first}] > button "Open"')[0])
    app.type('search-box', '', replace=True)
# prints `checks: N ok, M failed`, exits 1 on a failure
```

- `agent-dialog.py` does the first part of `drive-dialog.py` (the gallery's details
  dialog closed by Escape and by its close button, the demo checking every frame)
  through the agent in a few lines. `drive-dialog.py` stays: its real keys and pointer
  are the point there, and only real input swipes a bottom sheet down.
- The swipe and pointer scripts (`drive-board`, `drive-gallery`, `drive-mail`,
  `drive-long-list`, `drive-springs`) keep their real gestures; in phase 5 they take
  their coordinates from `tree` and their waits from `wait`, instead of the demos'
  `SMTH_*_PROBE` lines.
- The agent's tests (`demos/tests/agent.rs`, `harness = false`, built in phase 1):
  they launch the demos with a socket path in a temporary directory and check, over the
  socket, the tree of `long-list` and `tabs` at rest (roles, names, states, rows stacked
  in window coordinates, `find`, `node`, every error code), at scale 1 and, in a
  `headless.sh -s 2560x1600` session where the monitor can be set to scale 2, at scale 2
  (the test re-runs itself there); ids stable while rows glide and while a `board` card
  moves to another column; a flight listed under `moving:` while it runs, `wait`
  answering `settled` after it and not during it; and that an unset or `0` switch opens
  no socket while `1` opens one in a 0700 directory, mode 0600. Phase 2 added the
  picture's tests: against the screen (one frame of the headless shell's screen cast)
  at scale 1 and 2 with the GPU and the Cairo renderer, the marks against the tree, a
  node's crop, a drop-down's popover opened with a real click, pictures during flights
  (the tour's own checks still pass, `wait` still settles), the app's frame pacing with
  pictures taken every 100 ms against without, and the size caps. Phase 3 added the
  actions (`demos/tests/agent/act.rs`): every action on the stock widgets of a new
  `controls` demo, left to right and right to left, with its diff, its refusals and the
  keys' routes; select, click, keys and reorder drags in the `tabs` strip (both
  directions) and in a `board` column; `long-list` driven only through the agent;
  actions while rows glide, a page flies back and a tab strip moves; the Python client's
  scripts; and the same steps done with real keys through the shell's remote desktop
  against the agent's, compared node by node. At scale 1 and, for the controls, the tab
  strip and the real-input comparison, at scale 2. Phase 4 added the MCP server's:
  its protocol without an app (`gtk-smth-agent/tests/mcp_protocol.rs`, on any
  machine: both lifecycles, version negotiation, the JSON-RPC errors, batches,
  cancellation, tool errors, launches that never listen) and against the demos
  (`demos/tests/agent_mcp.rs`, through `headless.sh`: every tool, a PNG that decodes,
  large replies, calls under way at once, an app killed mid-call and between calls and
  started again, launch and attach, three apps at once, a launched app killed, `stop`,
  and the launched apps stopped with the server), every answer checked against the
  spec's shapes.
- `demos/scripts/check-agent-atspi.py <demo>…` (phase 1) starts each demo with the
  agent, reads the same window over AT-SPI and pairs the nodes by role and size: it
  prints the names that differ, nodes AT-SPI doesn't have and objects only AT-SPI has.
  Results in `findings.md`.

## Phases

1. **Read-only tree and settled.** Done (2026-12-17). `introspect` in gtk-smth; the
   agent crate with `start()`, the switch, the socket, `hello`, `windows`, `tree`,
   `node`, `find`, `motion`, `wait`; the compact format and JSON; ids; the demos opt in;
   the tests in `demos/tests/agent.rs` and the AT-SPI comparison. A tree walk takes
   about 3 ms on `long-list` and 2 ms on `tabs` and `board`.
2. **Picture.** Done (2026-12-17). `picture` with marks, popovers, `scale`, `clip`,
   `max_side`, `path`, `tree`; the same bytes as the screen at scale 1 and 2 with the
   GPU and the Cairo renderer; its cost in `findings.md`.
3. **Actions.** Done (2026-12-17). Everything in the table, reorder drags included;
   settle and diff after actions; the refusals; `node`'s actions and shortcuts. The
   Python client (`demos/scripts/smth_agent.py`) with `agent-long-list.py` and
   `agent-dialog.py` on top of it; the `controls` demo.
4. **MCP server.** Done (2026-12-17). `gtk-smth-mcp`: eight tools, attach and launch,
   several apps, images; MCP 2026-07-28 and the three revisions before it. Scripted
   stdio sessions in the tests (`gtk-smth-agent/tests/mcp_protocol.rs`,
   `demos/tests/agent_mcp.rs`).
5. **Real input.** Done (2026-12-18). Rubber bands through the scripted path; `real: true`
   on every action that has a real form, and `long_press`, `hover`, `tap`, `swipe`,
   through the portal (the owner approves once) or, in the test session, Mutter; drags
   out of containers and windows, touch and touchpad swipes; `real` and the MCP server's
   `real` options. (Reorder drags came in phase 3.)
5½. **Hidden sessions.** Done (2026-12-18), before phase 6 and the portal path's last
   fix. `smth_launch` `session: "hidden"`: the app in a private, invisible GNOME session
   of its own with the owner's look, real input there with no dialog; the session's core
   shared with `headless.sh`; a viewer where `mutter-devkit` is installed; the CLI and
   the Python client.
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

## What phase 1 changed (2026-12-17)

- **Names read through GTK's test functions.** The design had the agent work names and
  states out from widget properties. GTK's public `gtk_test_accessible_*` functions read
  the real accessible attributes in-process (see "What GTK gives in-process"), so the
  agent reads them and runs GTK's name steps over them, and labels an app set with
  `update_property` come out as GTK says them. The AT-SPI comparison agrees on 926 of 927
  names over the 15 demos (the one left is a live label that changed between reads).
- **GTK's naming table, not ARIA's in general.** GTK names `list-item`, `toggle-button`
  and others only from their author, not their content, and a menu button's or drop-down's
  inner toggle is named as its wrapper (`gtk_at_context_is_nested_button`); the agent
  follows the table in `gtkatcontext.c`.
- **The tests are Rust,** in `demos/tests/agent.rs`, next to the demos they launch; the
  Python client moved to phase 3, where the drive scripts start using it.
- **`node` lists no actions yet:** actions are phase 3, so the list of what a node can run
  comes with them.
- **The introspection types grew:** `Motion` has `model_item` and `key_item`, and its
  `from`/`to` are objects (a flight's end can be a canvas box's accessible object);
  `WidgetFacts` has `recycled` and `CanvasBox`es; `DragReturn` is folded into `Arrive`,
  since a cancelled drag hands the container a `Departure` like any arrival.
- **A container's child and its item are one node** with the widget's id (see Ids).
- **No cleanup on signals.** glib 0.22 moved `unix_signal_add_local` out of the crate, so
  a killed app leaves its socket file. The next agent removes dead `.sock` files in its
  default directory, and refuses a path where an app still listens; launchers use fresh
  paths.
- **`wait` times out after 10 s** by default (the design left it open).

## What phase 2 changed (2026-12-17)

- **The render waits for the next frame while the window animates.** The design had the
  whole picture run in one idle callback after a frame. During a flight that one turn of
  the main loop took 25 to 55 ms (the tree walk, the render, and the Vulkan renderer's
  dmabuf read back), and the app's next frame came that much later. Now the walk and the
  snapshot run right after a frame, the render right after the next, and the read-back
  and the PNG on a worker thread: each turn stays a few milliseconds, and the frame after
  it is on time. On a scale 2 screen this holds less well: full-size pictures taken
  every 100 ms drop 0 to 5 frames in 6 s that the turns of the main loop don't account
  for (tiny pictures with the same main-loop turns drop none; the read-back and the PNG
  off the main loop are the likely cause, not found yet), and at the screen's scale the
  render alone is 11 to 18 ms for a 2560 × 1536 window: one late frame at most for each
  picture. The test allows those there (`findings.md`).
- **Requests below layout and redraw.** Phase 1 read and ran requests at the default
  priority. A client sending request after request (a test polling `motion`) then held
  back the app's frames, since GLib runs only the highest priority that is ready: a
  flight's first frames came hundreds of milliseconds late. Requests are now read, run
  and answered at `G_PRIORITY_DEFAULT_IDLE`, below GTK's layout and redraw, so a frame
  always goes first (`findings.md`).
- **A warm-up.** The first picture of a renderer took 32 to 48 ms on the main loop
  (Vulkan), a dropped frame or two in a flight (it failed `long-list`'s "opened from its
  row, in every frame" check twice in three runs). A 16 px picture at each window's
  first quiet moment after a client connects takes that cost where it delays nothing.
- **Popover boxes through the popup surface.** `gtk_widget_compute_bounds()` against the
  window put a drop-down's popover 6 px too high (it leaves out the popover's surface
  transform), so its picture was drawn there and the tree's boxes inside popovers were 6
  px off too. Both now place a popup by its surface's position. (Phase 1's AT-SPI
  comparison paired nodes by size, which this offset doesn't change.)
- **Marked by default: what can be acted on,** not every node with a name: labels and
  headings are left out (their text is in the picture already); `ids` marks anything.
- **More options and fields:** `path` (write the PNG instead of returning it), `tree` (the
  marked nodes' lines), `popups`, `origin`, `unmarked`, and the costs (`walk_ms`,
  `snapshot_ms`, `render_ms`, `main_ms`, `encode_ms`, `frame_gaps_ms`,
  `typical_gap_ms`). New error codes: `hidden` (a window with no renderer) and
  `offscreen` (a crop outside the window).
- **The screen to compare with comes from the screen cast.** The shell's screenshot call
  (`org.gnome.Shell.Screenshot`) refuses other programs, so the tests take one frame of
  the headless monitor through `org.gnome.Mutter.ScreenCast` and PipeWire
  (`gst-launch-1.0 pipewiresrc`).

## What phase 3 changed (2026-12-17)

- **Reorder drags came in phase 3,** not 5: the scripted drag paths of `AnimatedContainer`
  were there already and need no real input, and `tabs` and `board` reorder through them.
  `to` is a child of the same container or a point; anything else is
  `needs-real-input`. Rubber bands stay in phase 5.
- **`click` and `activate` differ:** `activate` is AT-SPI's click (the activate signal);
  `click` first moves the focus where a pointer click would (`focus-on-click`), so the
  focus after an agent's click is the focus after a user's.
- **An `AnimatedContainer` child is activated through its item** (`child-activated`),
  not with `script_click` at its centre: the same handler runs, without a press and
  release that a moving child could miss. A node inside a list row with no activation of
  its own (a `TreeExpander`'s row) activates the row.
- **A drop-down's option through its popup:** `select` with `option` selects the popup's
  row and runs `list.activate-item`, as a click on it does, so the drop-down's own
  handler closes the popup and sets `selected`; there is no separate `choose`.
- **`set_value` on a slider emits `change-value`** (`GTK_SCROLL_JUMP`), what a key on it
  does, instead of `set_value`: the range's `round-digits` and an app's
  `change-value` handler apply, as for a user.
- **`type` doesn't select what it focuses.** `grab_focus()` on a text box selects all of
  it (`gtk-entry-select-on-focus`), so a `type` after a `focus` would have replaced the
  text instead of adding to it. The focus moves in as a click moves it.
- **`key` follows GTK's shortcut phases** (capture from the window down, then bubble
  up, then the managed and global controllers) instead of a fixed list (the
  application's accelerators, `child_focus` for Tab, activation for Return): the
  window's own bindings already do Tab, the arrows and Return, and the application's
  accelerators are one of the window's global controllers. A key nothing takes does
  nothing, as a real one; `needs-real-input` only when a key controller would have seen
  it. A small parser takes `ctrl+a` as well as GTK's `<Control>a`.
- **`focused` is the window's focus widget.** The headless shell gives a window the
  keyboard only after a real click, and GTK's `has-focus` and `is-active` stay false
  until then (`is-active` even after it, there). The tree marks the root's focus widget,
  and a text box whose inner text has it, as GTK tells AT-SPI.
- **A settle that runs out is not an error:** the action happened, so the reply is `ok`
  with `settled: false` and what is `still` moving; the client decides whether to wait.
- **Query parts by id:** `[22] > button "Open"` (an id inside a query), to name one row's
  button when rows share names.
- **`node` lists actions:** the `actions` the node takes, its class's `widget_actions`,
  an actionable's `action_name` and `action_target`, and its own shortcuts.
- **A `controls` demo** for the stock widgets the other demos don't have (switch,
  slider, spin button, entry, text view, expander, revealer, drop-down, menu, tree list,
  a canvas with its own gesture, a long scrolled column), left to right or right to left
  (`SMTH_RTL`).
- **`drive-dialog.py` stays;** `agent-dialog.py` beside it does its keyboard and button
  part through the agent (real input is that script's point).

## What phase 4 changed (2026-12-17)

- **Two MCP lifecycles, not one.** The design (and the request) had the `initialize`
  handshake. The current revision, 2026-07-28 ([mcp]), removed it, along with `ping`:
  each request carries its version and the client's capabilities in `_meta`, the
  server must answer `server/discover`, and results carry `resultType` (and `tools/list`
  `ttlMs` and `cacheScope`). Clients in use today still send `initialize`, so the server
  serves both, as the revision allows a server to: a request with `_meta` statelessly,
  `initialize` and what follows it as 2025-11-25, 2025-06-18 or 2025-03-26.
- **Eight tools, not six.** Launching runs a program, so it is a tool of its own
  (`smth_launch`), never an argument of another; `smth_find` is apart from `smth_tree`
  because it is the cheap read the loop starts with. `motion` and `windows` have no
  tools: the tree lists what moves, and `smth_apps` lists each app's windows.
- **`--app` instead of `--pid` and `--app-id`:** one option takes an app id, its last
  part (`LongList`) or a pid, as the tools' `app` does.
- **No `structuredContent`.** The design had the JSON tree there "when asked". The
  spec asks a tool that returns it to return the same JSON as text too, and a client
  that shows the model both pays for the tree twice; `format: "json"` returns it as
  text only.
- **The timings are left out** of a picture's text (`walk_ms`, `render_ms`, …): they
  are for tuning the agent, not for an agent's next step. The socket still has them.
- **Launched apps' sockets go in the default directory** (`<program>-mcp<pid>-<n>.sock`),
  not a private one, so `smth_apps` of another server sees them too.

## Findings from a real-app test (2026-12-18)

Driving a real app built on gtk-smth through the MCP server found eleven
problems. What changed for each, with the case in the `agent-cases` demo that its test
(`demos/tests/agent/cases.rs`, each failing before the change) drives:

1. **A blinking caret kept a window from settling.** Every act on a focused text box
   waited out its 5 s, since the caret draws a frame every few hundred ms for 10 s.
   Frames that only blink a caret now don't count (see Waiting: the render nodes are
   diffed, and a frame counts as a caret frame only if all that changed lies inside a
   blinking caret). `quiet` is no longer needed for that. Test: a focused, blinking
   entry in an active window settles within 1.5 s, a typed character still shows, and a
   spinner still keeps the window from settling.
2. **A modal dialog, modal window or popover didn't hide what's behind it.** The tree
   listed the window under it, `find` matched there, `act` drove it and the picture
   marked it. Those nodes are now inert: left out of the tree (counted in the header,
   kept by `inert: true`, marked `inert`), not marked in pictures, refused by `act` with
   `inert`. Queries that match one node that isn't inert and others that are take that
   one (a dialog's "Close" over the window's). Test: an `AdwDialog`, a modal
   `GtkWindow` and an open menu button popover, each with acts behind and inside.
3. **A menu button was named after its popover too.** GTK's step 2F walks every child
   not marked hidden, an open popover included, so AT-SPI reads `Options Pick one
   Inside`; a label at opacity 0 is in the name too. Names from content now stop at
   natives and skip what isn't drawn. A deliberate difference from AT-SPI, which keeps
   the GTK name (findings.md has the comparison). Test: a menu button with an open
   popover holding an invisible label; a button with a label at opacity 0.
4. **Return in an entry didn't do what a real key does.** The app's entry sent on Enter
   from its own key controller; the agent ran the entry's `activate` and nothing was
   sent. Keys can't be delivered to key controllers (see Actions), so the reply now has
   a `warning` naming the controllers a real key would meet first. Test: an entry with
   a capture-phase key controller on Return.
5. **`wait` on a rebuilt widget ran to its timeout.** An id whose widget is destroyed or
   no longer in the window now answers `gone` at once (`absent` is met). Test: a label
   replaced 300 ms after a click, waited on by id.
6. **`node` missed a node that `tree all=true` showed.** `node` looked only in the
   pruned tree. It now falls back to the whole tree (all, offscreen and inert) for a
   live id in the window. Test: a pruned label read by `node`.
7. **`node` listed actions that didn't apply** (an `AdwDialog` had `focus`, `key`,
   `expand`, `collapse`, `set_value`, `action`): the editable, range or popup was found
   anywhere inside. It is now looked for only in the node's own parts. Test: the
   dialog's actions, and the spin button inside it.
8. **A custom entry was invisible.** A role-none box holding a `GtkText` showed nothing
   to type into. A bare `GtkText` is now a `text-box` with `role-none`, its text and
   its placeholder; GTK keeps it out of AT-SPI (only the placeholder label is there).
   Test: the custom search field found, typed into, its text read back.
9. **Settled was read as "the app is done".** It can't see a network reply or a timer;
   the MCP `instructions`, the crate docs and Waiting now say to wait for the result
   (`until` on `act`, `wait until=present`).
10. **Picture tags covered their labels at `max_side` 800.** Tags were placed just above
    the top left corner or inside it, at 10 px at the least. They now go outside the box
    where there is room, shrink to 8 px at small scales, and avoid the window's drawn
    text (labels' ink boxes, text boxes). Test: at `max_side` 800 no tag of a button or
    row covers any text; the old placement fails it on the rows of a boxed list.
11. **`act` had no way to wait for a later effect.** `until`, `until_target` and
    `until_value` (the conditions of `wait`) wait after the action, before the settle
    and the diff; the reply says `until_met`. Test: a label that changes 1.2 s after a
    click, met and not met.

The AT-SPI comparison over the 16 demos at rest (agent-cases included) pairs 1050
nodes: 1048 names the same; the two left are `long-list`'s live fps label and the
`Send` button whose opacity-0 label GTK includes; the custom `GtkText` is the one agent
node AT-SPI doesn't have.

## What phase 5 changed (2026-12-18)

- **Real input runs inside the app,** not in the MCP server or the Python client as the
  design had it. The app has what each step needs: the node's box and the window's
  surface transform at the moment of the press, GTK's pick to refuse a covered point,
  `scroll_to` for a node out of view, the events it gets (to check each press arrived),
  whether it has the keyboard. The portal's approval and restore token belong to the app
  too (the portal tells apps apart by their app id). It is `#[cfg(debug_assertions)]
  mod real`, the gate the rest of the agent has: a release build has none of it (the
  release demos contain no `RemoteDesktop` string), and clients need nothing but
  `real: true`.
- **Window streams, at any scale.** Mutter's `NotifyPointerMotionAbsolute` and
  `NotifyTouchDown`/`Motion` on a stream go through the stream's
  `transform_position` (`handle_notify_pointer_motion_absolute` in
  `src/backends/meta-remote-desktop-session.c`); a window stream's
  (`meta_screen_cast_window_stream_transform_position`,
  `src/backends/meta-screen-cast-window-stream.c`) calls
  `meta_window_actor_transform_relative_position` (`src/compositor/meta-window-actor.c`):
  the point is clamped to the surface's buffer bounds and mapped through the surface
  actor's transform. So a point on a window stream is in the surface's logical pixels from
  its corner, the client-side shadow included, wherever the window is and at any scale
  (the stream's EIS viewport reports scale 1.0 for the same reason). Read in Mutter 50.1
  and checked: clicks land on the node's centre at scale 1, 1.25, 1.67 and 2; the tests
  run at 1 and 2, left to right and right to left. A stream recorded after the session
  started takes input too, so one session serves every window of the app (a dialog
  gets its own stream when it is first used).
- **Finding the window's stream.** `RecordWindow` wants the shell's window id, and only
  `org.gnome.Shell.Introspect` gives it, which the shell answers only for its own
  portals unless it runs in unsafe mode: `headless.sh` starts the headless shell with
  `--unsafe-mode` (the test session only). Candidates are matched by app id (an
  application window's Wayland app id) or program name (a plain `GtkWindow`'s), title
  and size, then the focused window; each is checked by a motion the app must see at
  the right point. Through the portal the owner picks the window; the stream is checked
  the same way.
- **The portal path in the test session.** The headless session runs
  xdg-desktop-portal-gnome: the first real action opens its dialog there, the action
  waits, Escape declines it, the action and the next one are refused without asking
  again, and no token is stored (`real_portal_declined`). Approving is the owner's
  alone; the check on a desktop is in `TODO.md` under "Needs the owner".
- **What the events showed** (`findings.md` has the numbers): the first motions, the
  first touch and the first key of a session can be lost, so each is checked and sent
  again; Mutter ignores a press of a virtual button it thinks is held, so every action
  lets go of what it holds, a failed one too; separate clicks within the double-click
  time merge into one double click in GTK, so a click waits that long after the last
  release; GTK moves a scrolled window 2.5 px per unit of a finger axis event; IBus
  (which GNOME runs, in the headless shell too) takes Ctrl+Shift+U input in its own
  time, so each character typed by its code is waited for.
- **A rubber band with a mouse never selected.** `AnimatedContainer`'s drag gesture
  ended a band with `apply` only when the gesture's sequence was `Some`; a mouse's
  sequence is `None`, so every band drawn with a mouse was dropped at the release
  (touch worked). The scripted band skipped the gesture, so only real input showed it;
  fixed as GtkFlowBox does it (`handles_sequence` takes the `None` sequence).
- **The drive scripts stay** (they measure frames and print the demos' probes); their
  scenarios also run through the agent now, compared with the in-app actions where both
  exist (`demos/tests/agent/real.rs`): `drive-board.py`'s drags to another column, to the
  backlog, out of the window and cancelled with Escape; `drive-gallery.py`'s touchpad
  swipe back (on `long-list`'s row page, with a touch swipe too); `long_list_input.rs`'s
  real keys and clicks.
- **The MCP server:** `smth_act` takes `real` and the real arguments, `smth_apps` says
  how real input goes in each app and `real: "check"` (or `"start"`) asks the current
  one; a real act may wait four minutes for the owner's approval. The server's
  instructions say when real input is worth it.

## What the hidden sessions changed (2026-12-18)

- **`headless.sh`'s session moved into a core** (`session.sh`) that `gtk-smth-mcp` builds
  in (`include_str!`) and runs with `sh -c`; `headless.sh` runs it inside
  `dbus-run-session` as before. The hidden mode (a bus of its own, the command in the
  background so a signal ends the session at once, the sweep by the session's mark, the
  directory removed) is off for `headless.sh`: a command run in the background would
  ignore SIGINT, so Ctrl+C would no longer reach a test run.
- **`hello` has `session`,** the private session the app runs in, so `smth_apps` shows it
  for apps another server started.
- **`keyfile`, not `memory`, in hidden sessions:** the tests keep the memory backend;
  the hidden session needs the owner's values in every process, the settings portal
  included, which a per-process memory backend can't give.
- **The session's own `XDG_*` directories** came from what a session started: its bus
  activated Evolution's data server, gvfs's metadata daemon and the document portal,
  which mounted its file system on the owner's `$XDG_RUNTIME_DIR/doc`, and the shell
  created and removed the owner's crash guard. (`headless.sh` sessions still do; see
  `TODO.md`.)
- **The viewer:** the installed Mutter (50.1) has `--devkit`, which starts
  `/usr/libexec/mutter-devkit`; that program is a separate package (`mutter-dev-bin`),
  not installed here. Run from that package (extracted, not installed) in the test
  session, it showed a hidden session's app, a real click there worked, and the test
  session's pointer didn't move (`demos/tests/agent_hidden.rs`).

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
   the app as a user does. (Since 2026-12-18 frames that only blink a caret don't count
   against settled at all; see the findings above.)
9. **Disabled targets:** refused with `disabled`, as AT-SPI does; a test that wants to
   prove a disabled control does nothing checks the state instead.
10. **Release guard:** no pinning of the peer to the launcher's pid; the token already
    ties the socket to the launcher, and pid pinning breaks a client that reconnects from
    a helper process.
11. **MCP library:** hand-written JSON-RPC over `serde_json`, no `rmcp` (no async
    runtime); switch only if keeping up with the protocol becomes work.
12. **Real input:** in the headless shell only for now; on the desktop each session
    would need the owner's approval. (Phase 5 added the desktop through the portal, its
    approval kept with a restore token: see What phase 5 changed.)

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
- [mcp] The MCP specification, revision
  [2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28) (the
  [versioning and compatibility](https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle)
  page: `_meta` on every request, -32022, serving both eras;
  [`server/discover`](https://modelcontextprotocol.io/specification/2026-07-28/server/discover);
  the [stdio transport](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio);
  [tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools): names,
  `isError` for input errors, image content;
  the [changelog](https://modelcontextprotocol.io/specification/2026-07-28/changelog)),
  and the handshake of [2025-11-25](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
  and [2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle)
  (`initialize`, version negotiation, [`ping`](https://modelcontextprotocol.io/specification/2025-06-18/basic/utilities/ping));
  batches in [2025-03-26](https://modelcontextprotocol.io/specification/2025-03-26/basic/transports);
  [rmcp](https://crates.io/crates/rmcp).
- [playwright] [ARIA snapshots](https://playwright.dev/docs/aria-snapshots),
  [Playwright MCP](https://github.com/microsoft/playwright-mcp).
- [som] Yang et al., [Set-of-Mark Prompting](https://arxiv.org/abs/2310.11441), 2023.
- [osworld] Xie et al., [OSWorld](https://arxiv.org/abs/2404.07972), 2024.
- [ufo] Zhang et al., [UFO](https://arxiv.org/abs/2402.07939), 2024;
  [UFO2](https://arxiv.org/abs/2504.14603), 2025.
