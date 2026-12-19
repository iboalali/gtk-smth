//! An agent interface for apps built with gtk-smth: an AI agent, a headless test or a
//! person reads an open window of the app over a local socket, as structured text
//! instead of a screenshot. The widget tree with each widget's box in window
//! coordinates, its role, name and states, what gtk-smth is moving and where it lands,
//! and whether the window has settled; and, when a picture helps, the window as the app
//! draws it, with numbered boxes matching the tree's ids.
//!
//! It is off unless the app calls [`start`] **and** is started with the
//! `GTK_SMTH_AGENT` environment variable set, and only in debug builds (in a build
//! without `debug_assertions`, [`start`] does nothing and the server isn't compiled in).
//! The design, the phase still to come (a guard for release builds) and the decisions
//! behind it are in `docs/agent-design.md` in the repository. A client in
//! Python (standard library only) is `demos/scripts/smth_agent.py`.
//!
//! # For AI agents: the MCP server
//!
//! The crate's binary, `gtk-smth-mcp`, is an MCP server over stdio that passes an AI
//! agent's tool calls on to an app's socket: `smth_apps` (the apps running with the
//! switch, attach one), `smth_launch` (start a program with the switch on), `smth_tree`,
//! `smth_find`, `smth_node`, `smth_wait`, `smth_picture` (an image, with the marks as
//! text) and `smth_act` (answered with the diff). It speaks MCP 2026-07-28 and, after
//! `initialize`, 2025-11-25, 2025-06-18 and 2025-03-26. Being a plain client of the
//! socket, it reaches only debug builds started with the switch. Its options and the
//! protocol are in its own docs (`src/bin/gtk-smth-mcp/main.rs`). `smth_launch` with
//! `session: "hidden"` starts the app in a private, invisible GNOME session of its own
//! (its own bus, a headless GNOME Shell, the owner's look), where real input needs no
//! dialog and never reaches the owner's pointer or keyboard; it ends with the app. A
//! client's configuration, as for Claude Code:
//!
//! ```text
//! claude mcp add gtk-smth -- /path/to/gtk-smth/target/debug/gtk-smth-mcp
//! ```
//!
//! ```no_run
//! use gtk::prelude::*;
//!
//! fn main() -> gtk::glib::ExitCode {
//!     gtk_smth_agent::start(); // nothing unless GTK_SMTH_AGENT is set (and a debug build)
//!     let app = gtk::Application::builder().application_id("org.example.App").build();
//!     app.run()
//! }
//! ```
//!
//! # The switch
//!
//! - `GTK_SMTH_AGENT` unset, empty or `0`: off.
//! - `GTK_SMTH_AGENT=1`: a socket at
//!   `$XDG_RUNTIME_DIR/gtk-smth-agent/<app id or program name>-<pid>.sock` (the directory
//!   is made with mode 0700).
//! - `GTK_SMTH_AGENT=/path/to/x.sock`: a socket at that path (the launcher picks it).
//! - Options after a comma: `quiet` (`GTK_SMTH_AGENT=1,quiet`) turns the text cursor's
//!   blinking off in this process (`gtk-cursor-blink` on its own `GtkSettings`; nothing is
//!   written to the user's settings), so a window with a focused text box settles. For
//!   tests; an agent should see the app as a user does.
//! - `real=auto|mutter|portal|off`: how [real input](#real-input) reaches the app
//!   (`GTK_SMTH_AGENT=1,real=off`). `auto`, the default: the remote desktop portal, or in
//!   a private session of its own (the test session of `demos/scripts/headless.sh`, or a
//!   hidden session of `gtk-smth-mcp`) that session's own remote desktop.
//!
//! On start it prints one line on stderr: `gtk-smth-agent: listening on <path>`. Only
//! processes of the same user may connect (the peer's credentials are checked).
//!
//! # The protocol
//!
//! One JSON object per line each way, matched by `id`:
//!
//! ```text
//! → {"id":1,"cmd":"tree"}
//! ← {"id":1,"ok":true,"tree":"window [1] \"Long list\" 1280×800 scale 1 · settled\n  [2] button …"}
//! → {"id":2,"cmd":"wait","until":"present","target":"button \"Back\""}
//! ← {"id":2,"ok":true,"ms":412,"line":"[66] button \"Back\" @6,7 34×34"}
//! ```
//!
//! Every command takes an optional `window` (a window's id; by default the active window,
//! else the newest). Requests run on the app's main loop below GTK's layout and redraw,
//! so a client sending them one after another never holds back a frame.
//!
//! | Command | Arguments | Reply |
//! |---|---|---|
//! | `hello` | – | `protocol`, `app_id`, `pid`, `gtk`, `gtk_smth`, `windows`, `real` (how real input goes, or why there is none) |
//! | `windows` | `format` | one line per window: id, title, size, scale, `active`, `modal` |
//! | `tree` | `root`, `depth`, `all`, `offscreen`, `inert`, `format` (`text` or `json`) | `tree`, `settled`, `ms` (the walk's time) |
//! | `node` | `target` | every fact of one node: type, `.ui` id, CSS classes, role, name and where it came from, description, states, values, box, gtk-smth facts |
//! | `find` | `query` | `ids` and one `line` per match |
//! | `motion` | – | `moving`: what moves, one line each; `blinking`: the text boxes whose caret blinks, and `caret_frame_ms`, how long ago a frame last blinked one |
//! | `wait` | `until`, `target`, `value`, `quiet_ms`, `timeout_ms` | `ms`, and the node's `line`; `gone` at once if the target is an id whose widget was destroyed or taken out of the window (rebuilt), except for `until: "absent"`, which that meets; `timeout_ms` is at most 600000 (also `act`'s), and a wait stops when its client disconnects |
//! | `picture` | `marks`, `ids`, `tree`, `clip`, `scale`, `max_side`, `path` | `png` (base64) or `path`, `size`, `scale`, `marks`; at most 8192 pixels a side and 32 Mpx (a larger `scale` is lowered: `capped`); see [The picture](#the-picture) |
//! | `act` | `action`, `target`, the action's own arguments, `real`, `settle`, `until`, `until_target`, `until_value`, `result`, `picture`, `quiet_ms`, `timeout_ms` | `settled`, `ms`, the target's `line`, a `diff` of the tree; see [Actions](#actions) |
//! | `real` | `start` | `available`, and `reason` if not; `backend` (`mutter` or `portal`), `state`, `approved_before` (the portal); see [Real input](#real-input) |
//!
//! `node` also lists the `actions` a node takes (only those that apply to it: a dialog
//! lists none of `focus`, `type` or `set_value`), the `widget_actions` of its class (with
//! their parameter types), an actionable's `action_name` and `action_target`, and the
//! `shortcuts` its own shortcut controllers have.
//!
//! A `target` is an id (`17`) or a query: `button "Open"`, `"Open"`, a glob in the name
//! (`list-item "17 *"`), `>` for "inside" (`list-item "17 *" > button "Open"`), an id as
//! a part of one (`[22] > button "Open"`). A query that matches several nodes is an
//! error that lists them.
//!
//! # The compact tree
//!
//! ```text
//! window [1] "Long list" 1280×768 scale 1 · moving 1
//!   [12] list @0,46 1280×692 scroll=y 0/255000 page 692 rows=5000
//!     [13] list-item "Row 0: stone garden paper orbit" @0,46 1280×51
//!       [16] label "#0" @14,54 59×34
//!       [18] button "Open" @1192,54 34×34
//!       [20] button "Remove" @1238,54 34×34
//!   [153] button "Insert a row near the top" @6,6 34×34
//!   [162] search-box @329,6 212×34 unlabeled text="" placeholder="Filter"
//!   [168] combo-box "Store order" @547,6 122×34 collapsed
//! moving:
//!   flight item[40] [40]→[210] flying 46% @19,144 74×58 → @24,70 91×87
//! ```
//!
//! One line per node: `[id] role "name" @x,y w×h  states  key=value …  ~motion`.
//! `focused` is the window's focus widget (a text box whose inner text has it), also
//! while the window isn't the active one: where the keys an agent sends go. Boxes are
//! window logical pixels after transforms (the same at any scale). Roles are GTK's
//! accessible roles. Names and states are GTK's own accessible attributes (read through
//! GTK's public test functions, `gtk_test_accessible_check_property` and its siblings),
//! put together by GTK's own naming steps (`gtk_at_context_get_name`): the role's naming
//! table, a wrapper's name for a menu button's or drop-down's inner button, labelled-by,
//! the label, a text box's text or a range's value inside a name, the content, the
//! tooltip. By default nodes without a role of their own, a name or a motion are left out
//! (their children move up), as are labels whose text their parent's name already says,
//! nodes repeating their parent, images without a name, and nodes outside the window or
//! their scrolled view or of no size (`offscreen` keeps them, marked); `all` keeps
//! everything. `node` finds any node of the window, pruned or not.
//!
//! Naming from the content differs from GTK's in one way: it doesn't take in a popover
//! or other popup inside the widget, nor children that aren't drawn (unmapped, of opacity
//! 0, of no size). GTK names a menu button whose popover is open by its label and the
//! popover's text together, and a button with a label of opacity 0 by that label too;
//! the agent names them as they look. A bare `GtkText` (role none, not inside an entry,
//! as in a custom search field) is shown as a `text-box` with the state `role-none`, its
//! text and its placeholder; GTK leaves it out of AT-SPI, which shows only its
//! placeholder label.
//!
//! # Modal dialogs and popovers
//!
//! While a modal window, a libadwaita dialog or a popover that closes on a click outside
//! it is open, what it covers gets no input. Those nodes are *inert*: left out of the
//! tree (the header says how many, and behind what: `· 45 inert behind [85] dialog
//! "Settings"`), of `find` and of the picture's marks, and refused by `act` (`inert`).
//! `inert: true` keeps them in the tree, marked `inert`; `all` keeps them too. Inert is
//! what GTK and libadwaita do: a modal window takes its parent's input, a dialog makes
//! what is under it neither targetable nor focusable, an autohide popover takes the
//! clicks outside it. AT-SPI marks none of this.
//!
//! # Ids
//!
//! A node's id is given on first sight and kept on the object, so it stays while the
//! widget moves, flies to another container or is re-parented. A row of a list view
//! under a `ListAnimator` takes the id of the model item it shows, so a row widget that
//! is rebound to another item shows that item's id; a row of a stock list view without
//! the animator keeps its widget's id and is marked `recycled`. An id whose object is
//! gone answers `gone`, one never given `unknown`.
//!
//! # Settled
//!
//! A window has settled when nothing of gtk-smth moves, waits or is queued in it, no
//! `GtkStack` or `GtkRevealer` transition runs, and its frame clocks (the window's and
//! its popovers') have painted nothing for `quiet_ms` (default 64). Something that
//! animates for ever (a spinner) keeps the window from settling: `wait` then answers
//! `timeout` with what it found still moving, and `until: "smth-idle"` waits for
//! gtk-smth alone.
//!
//! A frame that only blinks a text cursor doesn't count. After each frame the agent
//! compares the window's render node with the one before (GTK reuses the nodes of the
//! widgets that didn't draw again, so only what changed is looked at); if all that
//! changed lies inside the caret of a text box whose caret blinks (focused, editable, in
//! the active window, with `gtk-cursor-blink` on), the frame is a caret frame. Any other
//! change, even one pixel next to the caret, is a frame like any other.
//!
//! Settled sees what the window draws, not what the app does: a network request, a
//! thread or a timer that changes the window later. After an action whose effect comes
//! later, wait for that effect: `until` on the action, or `wait` with `until: "present"`
//! (or `"text"` with a `value`, …) on what it brings.
//!
//! # The picture
//!
//! ```text
//! → {"id":3,"cmd":"picture","max_side":800,"tree":true}
//! ← {"id":3,"ok":true,"png":"iVBORw0KGgo…","size":[800,480],"scale":0.625,
//!    "marks":"[13] @0,46 1280×51\n[18] @1192,54 34×34\n…",
//!    "tree":"[13] list-item \"Row 0: …\" @0,46 1280×51\n[18] button \"Open\" @1192,54 34×34\n…",
//!    "frame":412,"renderer":"GskVulkanRenderer","walk_ms":3.1,"snapshot_ms":3.9,
//!    "render_ms":4.4,"main_ms":8.3,"encode_ms":31.0,"ms":41.2}
//! ```
//!
//! The app draws the picture itself, with no screen capture: the window's last frame
//! (its render node, through `GtkWidgetPaintable`; without the client-side shadow), each
//! popover or other popup it has open drawn where it is, rendered by the window's own
//! renderer (GPU or Cairo). At the screen's scale it is the same bytes as the screen
//! (see `findings.md`). Mid-animation it is the frame on screen then.
//!
//! - `scale`: image pixels per window pixel, 1 by default; `"device"` for the screen's.
//! - `max_side`: the longer side at most this many pixels (16 or more): the scale is
//!   lowered to fit, to save tokens.
//! - `clip`: a target: only that node's box (`origin` then says where it is in the window).
//! - `marks` (true by default): numbered boxes over what can be acted on (buttons,
//!   toggles, text and search boxes, drop-downs, sliders, rows, tabs, …, and whatever
//!   moves), their numbers the tree's ids, listed in `marks` as `[id] @x,y w×h` (window
//!   pixels, as in the tree; `→ @…` where a moving node lands, drawn dashed). `ids`: mark
//!   these instead (`unmarked` lists those not shown). `tree`: the tree's line of each
//!   marked node, in the same order. The marks are drawn in image pixels, magenta with a
//!   white edge, each number in a tag at the first free place around its box.
//! - `path`: an absolute path to write the PNG to, instead of returning it inline.
//! - `tags` (for tests): the tags' boxes as `[id, x, y, w, h]` in window pixels, and the
//!   boxes of the text drawn in the window (`texts`).
//!
//! Each number goes outside its box where there is room (above, left, right, below),
//! at the first place that covers no other tag, no text and no other box; tags shrink at
//! small scales (8 px at the smallest).
//!
//! The reply also has `popups` (the popups' boxes) and what the picture cost: `walk_ms`
//! (the tree), `snapshot_ms`, `render_ms`, `main_ms` (the main loop's time in all),
//! `encode_ms` (reading the texture back and the PNG, on a worker thread) and `ms`. While
//! the window animates, the snapshot is taken right after a frame and the render right
//! after the next, each in its own turn of the main loop; then `frame_gaps_ms` says how
//! long the frame after each took, against `typical_gap_ms`.
//!
//! # Actions
//!
//! ```text
//! → {"id":4,"cmd":"act","action":"set_value","target":"slider \"Volume\"","value":55}
//! ← {"id":4,"ok":true,"action":"set_value","target":28,"value":55.0,
//!    "via":"GtkRange::change-value (jump)","settled":true,"ms":65,
//!    "line":"[28] slider \"Volume\" @104,142 444×34 value=55/0..100",
//!    "diff":"~     [28] slider \"Volume\" @104,142 444×34 value=55/0..100\n~   [152] label \"Last: volume 55\" @12,696 548×18\n"}
//! ```
//!
//! `act` does what a user would, in the app's own process, through the same entry points
//! the widgets' handlers and GTK's accessibility use (GTK 4 has no way to inject events;
//! see the design): a widget's activate signal (what Enter or AT-SPI's `DoAction` runs),
//! the class actions list rows answer to (`listitem.select`, `listitem.expand`, …),
//! `GtkEditable`, the shortcut controllers. `via` says which.
//!
//! | Action | Arguments | What it does |
//! |---|---|---|
//! | `click` | `target` | focuses the target if a click would (`focus-on-click`), then activates it as `activate` does |
//! | `activate` | `target` | the widget's activate signal (a button's `clicked` follows 250 ms later, as GTK's own); an item of an `AnimatedContainer` (`child-activated`), a list or tree row, a list box or flow box row |
//! | `focus` | `target` | `gtk_widget_grab_focus` |
//! | `type` | `target`, `text`, `replace` | into a text box or text view: at the cursor (a selection replaced), or the whole text with `replace` |
//! | `key` | `key` (a sequence: `"ctrl+a Delete"`, `"<Control>s"`, `"shift+Tab"`), `target` (focused first) | the shortcuts on the focus widget and up to the window, the window's managed and global shortcuts, as GTK runs them for a key press; see below for the app's own key controllers |
//! | `toggle`, `check`, `uncheck` | `target`, `on` | toggle buttons, check buttons, switches, expanders, tree rows, revealers, menu buttons and drop-downs (their popup) |
//! | `expand`, `collapse` | `target` | expanders, tree rows, menu buttons and drop-downs |
//! | `select`, `unselect` | `target`, `option` or `index` (a drop-down), `extend` | a list or grid row, an `AnimatedContainer` item (a tab), a drop-down's or combo's option; with `from` and `to` (window points) on an `AnimatedContainer` in multiple selection, a rubber band (its scripted band, one step a frame) |
//! | `set_value` | `target`, `value` | sliders (`change-value`, as a key on one), spin buttons |
//! | `scroll_to` | `target` | its scrollable brings the node into view (`listitem.scroll-to`, `gtk_list_view_scroll_to`, `AnimatedContainer::scroll_to`, the adjustments) |
//! | `scroll` | `target`, `dx`, `dy` | the target's scrollable by that many pixels, clamped |
//! | `drag` | `target`, `to` (a node of the same container, or `{"x":…,"y":…}` in the window), `steps`, `drop` | a reorder in an `AnimatedContainer`, through its scripted drag (`script_drag_begin`, `_to`, `_end`), one step a frame |
//! | `action` | `name` (`win.save`), `param`, `target` | a `GAction` the target or its parents (or the window, without a target) can run |
//!
//! Options for every action:
//!
//! - `settle` (true by default): wait until the window has settled (see
//!   [Settled](#settled)), at most `timeout_ms` (5000), before answering. A window still
//!   moving then answers `ok` all the same, with `settled: false` and what is `still`
//!   moving. `false` answers right away.
//! - `until`, `until_target`, `until_value`: after the action, first wait for this, as
//!   `wait`'s `until`, `target` and `value` (`until_target` defaults to the action's
//!   target), at most `timeout_ms`; then settle. The reply says `until_met` (`true` or
//!   `false`); the diff is taken after. For an effect that comes later than the frames
//!   the action draws (see [Settled](#settled)).
//! - `result`: `diff` (the default: the tree's lines gone `-`, new `+` and changed `~`,
//!   a subtree gone in one line), `tree` (the whole tree), `picture` (with the `picture`
//!   command's options as `picture`: `{"max_side":800}`) or `none`.
//!
//! The reply has `line` (the target after the action; `target_gone` if it went),
//! `opened` and `closed` (windows), and what the action reports (`value`, `selected`,
//! `keys`: what each key ran, `scrolled`, …).
//!
//! **Keys and the app's own key controllers.** A real key press goes, capture phase,
//! from the window down to the focus widget and bubbles back up, through every event
//! controller on the way; an app's own `GtkEventControllerKey` (an entry that sends on
//! Enter) may take it before any shortcut runs. GTK has no way to make a key event in
//! the app, so the agent can't hand a key to those controllers. It runs the shortcut a
//! key would reach (Return: the entry's `activate`) and, when an app's key controller
//! was on the way, answers with a `warning` naming the controllers and what it ran
//! instead: check the diff, and use the app's button or action if nothing happened.
//! GTK's and libadwaita's own controllers don't count (a stock widget is made once to
//! count them); with `real: true` the key is pressed for real (see [Real input](#real-input)).
//!
//! Refused: a disabled target (`disabled`, naming the disabled action if there is one),
//! one behind a modal dialog, window or popover (`inert`, naming what it is behind),
//! one that does nothing of the kind (`not-actionable`, with what it does take), and what
//! only a real pointer or keyboard reaches (`needs-real-input`): a canvas's own gesture
//! or key handler, a drag out of its container (another column, another app). Those take
//! `real: true`.
//!
//! # Real input
//!
//! `real: true` on `act` (or `input: "real"`) does the action with the system's pointer,
//! keyboard and touchscreen, as a user's hand would: the events go through the
//! compositor and GTK's whole event path, so a canvas's gestures, an app's own key
//! controllers, drag and drop out of a container and touch gestures see them. The
//! pointer moves to the target's centre (or `at`, a point in its box from its top left),
//! which must show: a node out of view is scrolled into view first, one covered by
//! something else is refused (`covered`, naming what covers it). Then the action, then
//! the wait until settled and the diff as for any action. `via` says what was sent.
//!
//! | Action | Real arguments | What is sent |
//! |---|---|---|
//! | `click` (and `activate`, `toggle`, `check`, `uncheck`, `expand`, `collapse`, `select`, `unselect`: a click where the state isn't already so) | `button` (`left`, `right`, `middle`), `count` (2: a double click), `at`; `extend` (`select`) and `unselect` hold Control | presses and releases |
//! | `long_press` | `ms` (800), `source` (`touch`), `at` | a button, or a finger, held |
//! | `hover` | `ms`, `at` | the pointer moved there |
//! | `tap` | `at` | a finger down and up |
//! | `swipe` | `dx`, `dy` (pixels the fingers move), `ms` (250), `release_ms`, `source` (`touch` or `touchpad`), `at` | a touch drag, or a two-finger touchpad swipe (scroll events with a finish) |
//! | `scroll` | `dx`, `dy` (pixels), `wheel` (then `dx`, `dy` are wheel clicks) | smooth (touchpad) scrolling, the fingers lifted 200 ms after; or wheel clicks |
//! | `drag` | `to` (a node anywhere, or a window point, also outside the window), `to_at`, `steps` (24), `hold_ms`, `drop` (false: Escape before letting go) | the left button pressed, moved there a frame at a time, let go |
//! | `select` with `from`, `to` | `extend` (Control held) | a rubber band: the left button from `from` to `to` |
//! | `key` | `key`, `target` | each key pressed with its modifiers held, through the keyboard |
//! | `type` | `text`, `target`, `replace` | each character's key (the layout's level through Shift or AltGr); one the layout doesn't have by its code (Ctrl+Shift+U, the hex digits, space), which GTK's input method and IBus take |
//!
//! It goes one of two ways (the switch's `real=`):
//!
//! - **The remote desktop portal** (`org.freedesktop.portal.RemoteDesktop`), on a
//!   desktop. The first real action asks the owner, in the portal's own dialog, to share
//!   one window and allow input to it; nothing is approved by the agent. The portal's
//!   restore token is kept in `$XDG_STATE_HOME/gtk-smth-agent/` (mode 0700, the file
//!   0600), so later sessions of the app aren't asked again. Declined, real actions are
//!   refused until `real` with `start: true` asks again.
//! - **Mutter's own remote desktop** (`org.gnome.Mutter.RemoteDesktop`), in the test
//!   session only: the headless shell's, recording the app's window
//!   (`RecordWindow`), no dialog.
//!
//! Both send the pointer and touches as points on a stream of the app's own window, so
//! the window's place on the screen, the monitor's scale (fractional too) and the
//! client-side shadow don't matter. Every press is checked against the events the app
//! gets (`real-input-missed` if the app doesn't get it; `unseen` counts the events that
//! didn't arrive, with a `warning`). Keys need the window to have the keyboard
//! (`no-keyboard` otherwise: they would go to another window; a real click in it gives
//! it). Nothing stays held after an action, a failed one too. One real action runs at a
//! time (`busy`).
//!
//! # Errors
//!
//! `{"ok":false,"error":{"code":…,"message":…,"hint":…}}` with the codes `bad-request`,
//! `unknown`, `gone`, `not-found`, `ambiguous`, `timeout`, `hidden` (a window or node not
//! shown) and `offscreen` (a `clip` outside the window, a drag from a node out of view);
//! for `act` also `disabled`, `inert`, `not-actionable`, `needs-real-input` and `busy` (a drag
//! already runs on that window); with real input also `real-unavailable` (none here, or
//! declined: the reason says), `real-input-failed` (the compositor or portal refused a
//! call), `real-input-missed` (the app didn't get an event), `covered` and `no-keyboard`.

#![warn(missing_docs)]

#[cfg(debug_assertions)]
mod a11y;
#[cfg(debug_assertions)]
mod act;
#[cfg(debug_assertions)]
mod commands;
#[cfg(debug_assertions)]
mod format;
#[cfg(debug_assertions)]
mod ids;
#[cfg(debug_assertions)]
mod keys;
#[cfg(debug_assertions)]
mod picture;
#[cfg(debug_assertions)]
mod query;
#[cfg(debug_assertions)]
mod real;
#[cfg(debug_assertions)]
mod server;
#[cfg(debug_assertions)]
mod settle;
#[cfg(debug_assertions)]
mod tree;

/// The unit tests that need GTK run on one thread of its own (GTK stays on the thread
/// that started it; the test harness runs each test on a thread of its own).
#[cfg(all(test, debug_assertions))]
mod on_gtk {
    use std::sync::{Mutex, OnceLock, mpsc};

    type Job = Box<dyn FnOnce() + Send>;
    type Done = mpsc::Sender<std::thread::Result<()>>;

    /// Runs `f` on the GTK thread and passes its panic on; without a display, not at all.
    pub fn on_gtk(f: impl FnOnce() + Send + 'static) {
        static JOBS: OnceLock<Mutex<mpsc::Sender<(Job, Done)>>> = OnceLock::new();
        let jobs = JOBS.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<(Job, Done)>();
            std::thread::spawn(move || {
                // (No setting of the desktop is read or written.)
                // SAFETY: before GTK or anything else starts a thread that reads the
                // environment.
                unsafe { std::env::set_var("GSETTINGS_BACKEND", "memory") };
                let display = gtk::init().is_ok();
                for (job, done) in rx {
                    let result = if display {
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
                    } else {
                        Ok(())
                    };
                    let _ = done.send(result);
                }
            });
            Mutex::new(tx)
        });
        let (done, result) = mpsc::channel();
        jobs.lock().unwrap().send((Box::new(f), done)).unwrap();
        if let Err(panic) = result.recv().unwrap() {
            std::panic::resume_unwind(panic);
        }
    }
}

/// Starts the agent interface if the app was started with `GTK_SMTH_AGENT` set (see the
/// [crate docs](crate)); otherwise it reads that one variable and returns. Call it once,
/// early in `main` (before or after GTK is initialized: it waits for the main loop).
///
/// In a build without `debug_assertions` it does nothing at all.
pub fn start() {
    #[cfg(debug_assertions)]
    server::start();
}
