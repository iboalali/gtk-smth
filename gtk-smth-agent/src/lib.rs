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
//! The design, the phases still to come (actions by id, an MCP server, a guard for
//! release builds) and the decisions behind it are in `docs/agent-design.md` in the
//! repository.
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
//! | `hello` | – | `protocol`, `app_id`, `pid`, `gtk`, `gtk_smth`, `windows` |
//! | `windows` | `format` | one line per window: id, title, size, scale, `active`, `modal` |
//! | `tree` | `root`, `depth`, `all`, `offscreen`, `format` (`text` or `json`) | `tree`, `settled`, `ms` (the walk's time) |
//! | `node` | `target` | every fact of one node: type, `.ui` id, CSS classes, role, name and where it came from, description, states, values, box, gtk-smth facts |
//! | `find` | `query` | `ids` and one `line` per match |
//! | `motion` | – | `moving`: what moves, one line each |
//! | `wait` | `until`, `target`, `value`, `quiet_ms`, `timeout_ms` | `ms`, and the node's `line` |
//! | `picture` | `marks`, `ids`, `tree`, `clip`, `scale`, `max_side`, `path` | `png` (base64) or `path`, `size`, `scale`, `marks`; see [The picture](#the-picture) |
//!
//! A `target` is an id (`17`) or a query: `button "Open"`, `"Open"`, a glob in the name
//! (`list-item "17 *"`), `>` for "inside" (`list-item "17 *" > button "Open"`). A query
//! that matches several nodes is an error that lists them.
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
//! One line per node: `[id] role "name" @x,y w×h  states  key=value …  ~motion`. Boxes are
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
//! everything.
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
//! animates for ever (a spinner, a focused text box's caret for its first 10 seconds)
//! keeps the window from settling: `wait` then answers `timeout` with what it found
//! still moving, and `until: "smth-idle"` waits for gtk-smth alone.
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
//!
//! The reply also has `popups` (the popups' boxes) and what the picture cost: `walk_ms`
//! (the tree), `snapshot_ms`, `render_ms`, `main_ms` (the main loop's time in all),
//! `encode_ms` (reading the texture back and the PNG, on a worker thread) and `ms`. While
//! the window animates, the snapshot is taken right after a frame and the render right
//! after the next, each in its own turn of the main loop; then `frame_gaps_ms` says how
//! long the frame after each took, against `typical_gap_ms`.
//!
//! # Errors
//!
//! `{"ok":false,"error":{"code":…,"message":…,"hint":…}}` with the codes `bad-request`,
//! `unknown`, `gone`, `not-found`, `ambiguous`, `timeout`, `hidden` (a window not shown)
//! and `offscreen` (a `clip` outside the window).

#![warn(missing_docs)]

#[cfg(debug_assertions)]
mod a11y;
#[cfg(debug_assertions)]
mod commands;
#[cfg(debug_assertions)]
mod format;
#[cfg(debug_assertions)]
mod ids;
#[cfg(debug_assertions)]
mod picture;
#[cfg(debug_assertions)]
mod query;
#[cfg(debug_assertions)]
mod server;
#[cfg(debug_assertions)]
mod settle;
#[cfg(debug_assertions)]
mod tree;

/// Starts the agent interface if the app was started with `GTK_SMTH_AGENT` set (see the
/// [crate docs](crate)); otherwise it reads that one variable and returns. Call it once,
/// early in `main` (before or after GTK is initialized: it waits for the main loop).
///
/// In a build without `debug_assertions` it does nothing at all.
pub fn start() {
    #[cfg(debug_assertions)]
    server::start();
}
