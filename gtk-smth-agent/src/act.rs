//! `act`: actions by id, carried out in-process through the entry points the widgets'
//! own handlers and GTK's accessibility use (no fake events: GTK 4 has none), then a
//! wait until the window has settled and a diff of its tree.

use std::cell::Cell;
use std::ffi::CStr;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{glib, graphene, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem};
use serde_json::{Map, Value, json};

use crate::commands::{
    Done, Error, QUIET_MS, Until, WaitEnd, arg_bool, arg_str, arg_target, arg_timeout, arg_u64,
    bad_request, client, error, for_client, full, obj, parse_until, resolve, snapshot_for,
    wait_until, window_of,
};
use crate::format;
use crate::ids::{self, Lookup, id_of};
use crate::keys::{self, Key, Pressed};
use crate::query::Target;
use crate::settle;
use crate::tree::{self, Options};

/// How long an action waits for the window to settle by default.
const SETTLE_TIMEOUT_MS: u64 = 5_000;

/// The actions, as `act` takes them.
pub const ACTIONS: &str = "click (activate), focus, type, key, toggle, check, uncheck, expand, collapse, select, unselect, set_value, scroll_to, scroll, drag, action; real input only: long_press, hover, tap, swipe";

const KNOWN: &[&str] = &[
    "click",
    "activate",
    "focus",
    "type",
    "key",
    "toggle",
    "check",
    "uncheck",
    "expand",
    "collapse",
    "select",
    "unselect",
    "set_value",
    "scroll_to",
    "scroll",
    "drag",
    "action",
    "long_press",
    "hover",
    "tap",
    "swipe",
];

thread_local! {
    /// A scripted drag runs on this window (by address) now.
    static DRAGGING: Cell<usize> = const { Cell::new(0) };
}

/// The node an action is aimed at, read once.
pub struct Picked {
    pub id: u64,
    pub widget: Option<gtk::Widget>,
    pub states: Vec<&'static str>,
    /// x, y, width, height in window logical pixels.
    pub rect: [f64; 4],
    pub line: String,
    /// What blocks input to it, if it is inert (`[77] dialog "Settings"`).
    pub blocker: Option<String>,
}

impl Picked {
    fn has(&self, state: &str) -> bool {
        self.states.contains(&state)
    }

    fn widget(&self) -> Result<&gtk::Widget, Error> {
        self.widget.as_ref().ok_or_else(|| {
            error(
                "needs-real-input",
                format!("{} is a box its canvas draws and handles itself", self.line),
            )
            .hint("only a real pointer reaches it: `real: true`")
        })
    }
}

/// The node `target` names in `window`: in the tree (an id or a query), or, for an id
/// the pruned tree leaves out (a plain box, a label its parent's name says), its widget.
pub fn pick(window: &gtk::Window, target: &Target) -> Result<Picked, Error> {
    let snap = snapshot_for(window, target);
    match resolve(&snap, target) {
        Ok(n) => Ok(Picked {
            id: n.id,
            widget: n.widget.clone(),
            states: n.states.clone(),
            rect: n.rect,
            line: format::line(&snap, n),
            blocker: snap.modality.blocker(&snap.shown),
        }),
        Err(e) => {
            let Target::Id(id) = target else {
                return Err(e);
            };
            let Lookup::Live(o) = ids::lookup(*id) else {
                return Err(e);
            };
            let Some(w) = o.downcast_ref::<gtk::Widget>() else {
                return Err(e);
            };
            if w.root().as_ref().map(|r| r.upcast_ref::<gtk::Widget>()) != Some(window.upcast_ref())
            {
                return Err(e);
            }
            if !w.is_mapped() {
                return Err(
                    error("hidden", format!("[{id}] {} isn't shown", w.type_().name()))
                        .hint("`find` or `tree` again"),
                );
            }
            let mut states = Vec::new();
            if !w.is_sensitive() {
                states.push("disabled");
            }
            if snap.modality.is_inert(w) {
                states.push("inert");
            }
            let rect = tree::bounds_in(w, window.upcast_ref()).map_or([0.0; 4], |b| {
                [
                    b.x() as f64,
                    b.y() as f64,
                    b.width() as f64,
                    b.height() as f64,
                ]
            });
            Ok(Picked {
                id: *id,
                widget: Some(w.clone()),
                states,
                rect,
                line: format!("[{id}] {}", w.type_().name()),
                blocker: snap.modality.blocker(&snap.shown),
            })
        }
    }
}

/// The name of the signal `gtk_widget_activate` emits on `w`, if its class has one.
fn activate_signal(w: &gtk::Widget) -> Option<String> {
    // SAFETY: `w` is a live widget; its instance's class is a `GtkWidgetClass`, and the
    // signal id it returns is valid for `g_signal_name`.
    unsafe {
        let instance = w.as_ptr() as *mut glib::gobject_ffi::GTypeInstance;
        let class = (*instance).g_class as *mut gtk::ffi::GtkWidgetClass;
        let id = gtk::ffi::gtk_widget_class_get_activate_signal(class);
        if id == 0 {
            return None;
        }
        let name = glib::gobject_ffi::g_signal_name(id);
        (!name.is_null()).then(|| CStr::from_ptr(name).to_string_lossy().into_owned())
    }
}

/// The actions `w`'s class installs (`gtk_widget_class_query_action`): name and
/// parameter type.
pub fn class_actions(w: &gtk::Widget) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    // SAFETY: as in `activate_signal`; `query_action` hands out pointers owned by the
    // class (not freed here), and the index is checked by GTK.
    unsafe {
        let instance = w.as_ptr() as *mut glib::gobject_ffi::GTypeInstance;
        let class = (*instance).g_class as *mut gtk::ffi::GtkWidgetClass;
        let mut k = 0;
        loop {
            let mut owner = 0;
            let mut name = std::ptr::null();
            let mut ptype = std::ptr::null();
            let mut property = std::ptr::null();
            if gtk::ffi::gtk_widget_class_query_action(
                class,
                k,
                &mut owner,
                &mut name,
                &mut ptype,
                &mut property,
            ) == 0
            {
                break;
            }
            if !name.is_null() {
                let ptype = (!ptype.is_null()).then(|| {
                    let bytes = std::slice::from_raw_parts(
                        glib::ffi::g_variant_type_peek_string(ptype) as *const u8,
                        glib::ffi::g_variant_type_get_string_length(ptype) as usize,
                    );
                    String::from_utf8_lossy(bytes).into_owned()
                });
                out.push((CStr::from_ptr(name).to_string_lossy().into_owned(), ptype));
            }
            k += 1;
        }
    }
    out
}

/// Whether `w` or an ancestor's class installs `action`.
fn has_class_action(w: &gtk::Widget, action: &str) -> bool {
    let mut c = Some(w.clone());
    while let Some(x) = c {
        if class_actions(&x).iter().any(|(n, _)| n == action) {
            return true;
        }
        c = x.parent();
    }
    false
}

/// An `AnimatedContainer`'s child: the item (the node's widget, or the widget it wraps)
/// and its container.
fn container_item(w: &gtk::Widget) -> Option<(AnimatedContainer, AnimatedContainerItem)> {
    let item = w
        .downcast_ref::<AnimatedContainerItem>()
        .cloned()
        .or_else(|| w.parent().and_downcast::<AnimatedContainerItem>())?;
    let container = item.parent().and_downcast::<AnimatedContainer>()?;
    Some((container, item))
}

/// A row of a stock list or grid view (a `GtkListItemWidget`, or a column view's row):
/// the widget with the `listitem.*` actions, the node itself or the row it is in.
fn list_row(w: &gtk::Widget) -> Option<gtk::Widget> {
    let mut c = Some(w.clone());
    while let Some(x) = c {
        if x.is::<gtk::ListView>() || x.is::<gtk::GridView>() || x.is::<gtk::ColumnView>() {
            return None;
        }
        if class_actions(&x)
            .iter()
            .any(|(n, _)| n == "listitem.select")
        {
            return Some(x);
        }
        c = x.parent();
    }
    None
}

/// The first widget under `w` (itself included) that `f` takes, not looking into
/// popovers (other natives: a menu button's menu is not the button).
fn find_in(w: &gtk::Widget, f: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if f(w) {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(child) = c {
        if !child.is::<gtk::Native>()
            && let Some(found) = find_in(&child, f)
        {
            return Some(found);
        }
        c = child.next_sibling();
    }
    None
}

/// The first widget `f` takes among `w` and, if `w` is a control made of parts (an
/// interactive role, such as a button, an entry, a spin button or a drop-down, or a
/// row), what is inside it. Never inside anything else (a dialog, a window, a box): what
/// is inside those are nodes of their own, and an action on the container isn't one on
/// them.
fn find_part(w: &gtk::Widget, f: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if f(w) {
        return Some(w.clone());
    }
    if !has_parts(w) {
        return None;
    }
    find_in(w, f)
}

/// Whether `w` is a control made of parts: an interactive role or a row's.
fn has_parts(w: &gtk::Widget) -> bool {
    if tree::bare_text(w).is_some() {
        return true;
    }
    let role = crate::a11y::role_nick(w.accessible_role());
    tree::is_interactive(&role)
        || matches!(
            role.as_str(),
            "list-item" | "row" | "tree-item" | "grid-cell" | "option" | "cell" | "tab"
        )
}

/// The popover a menu button or drop-down opens (a child of its own).
fn popover_of(w: &gtk::Widget) -> Option<gtk::Popover> {
    let mut c = w.first_child();
    while let Some(child) = c {
        if let Some(p) = child.downcast_ref::<gtk::Popover>() {
            return Some(p.clone());
        }
        c = child.next_sibling();
    }
    None
}

/// The row `w` is in that activates as a whole (a list or grid row, a list box row, a
/// flow box child), for a node inside it with no activation of its own (a tree row's
/// expander, a row's label).
fn activatable_row(w: &gtk::Widget) -> Option<gtk::Widget> {
    if let Some(row) = list_row(w) {
        return Some(row);
    }
    let mut c = w.parent();
    while let Some(x) = c {
        if x.is::<gtk::ListBoxRow>() || x.is::<gtk::FlowBoxChild>() {
            return Some(x);
        }
        if x.is::<gtk::ListBox>() || x.is::<gtk::FlowBox>() {
            return None;
        }
        c = x.parent();
    }
    None
}

/// What runs on after an action, still to happen: a button's activation (it shows
/// pressed and emits `clicked` 250 ms later, as GTK's `gtk_real_button_activate`
/// does), or something set off for later (a search box's delay).
#[derive(Default)]
pub struct Pending {
    pressed: Vec<glib::WeakRef<gtk::Widget>>,
    until: Option<Instant>,
}

impl Pending {
    /// Something set off for later, due at `until` (a search box's delay).
    pub(crate) fn later(until: Instant) -> Pending {
        Pending {
            pressed: Vec::new(),
            until: Some(until),
        }
    }

    fn press(w: &gtk::Widget) -> Pending {
        Pending {
            pressed: vec![w.downgrade()],
            until: None,
        }
    }

    fn busy(&self) -> bool {
        self.pressed.iter().any(|w| {
            w.upgrade()
                .is_some_and(|w| w.is_mapped() && w.state_flags().contains(gtk::StateFlags::ACTIVE))
        })
    }
}

/// What an action did: fields for the reply, and what still runs on.
pub(crate) type Did = Result<(Map<String, Value>, Pending), Error>;
pub(crate) type Then = Box<dyn FnOnce(Did)>;

struct Request {
    window: gtk::Window,
    action: String,
    /// Real input (`real: true`, `input: "real"`, or an action only real input has).
    real: bool,
    settle: bool,
    timeout: u64,
    quiet: u64,
    result: String,
    picture: Value,
    /// A condition to wait for after the action, before settling and the diff.
    until: Option<Until>,
}

/// `act`: parses, refuses what can't be done, does it, waits and answers.
pub fn act(r: &Value, done: Done) {
    let parsed = (|| -> Result<(Request, Option<Picked>), Error> {
        let window = window_of(r)?;
        let action = arg_str(r, "action")?
            .ok_or_else(|| {
                bad_request("`action` is missing")
                    .hint(r#"{"cmd":"act","action":"click","target":17}"#)
            })?
            .to_string();
        if !KNOWN.contains(&action.as_str()) {
            return Err(bad_request(format!("unknown action {action:?}")).hint(ACTIONS));
        }
        let real = crate::real::wanted(r, &action)?;
        let settle = match r.get("settle") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(bad_request("`settle` is true or false")),
        };
        let result = arg_str(r, "result")?.unwrap_or("diff").to_string();
        if !matches!(result.as_str(), "diff" | "tree" | "picture" | "none") {
            return Err(bad_request(format!("unknown `result` {result:?}"))
                .hint("diff (the default), tree, picture or none"));
        }
        let picture = match r.get("picture") {
            None | Some(Value::Null) => json!({}),
            Some(v @ Value::Object(_)) => v.clone(),
            Some(_) => {
                return Err(bad_request("`picture` is an object of `picture`'s options")
                    .hint(r#"{"max_side":800}"#));
            }
        };
        // `until` (with `until_target` and `until_value`): what `wait` takes as `until`,
        // `target` and `value`; the target is the action's unless another is given.
        let until = match arg_str(r, "until")? {
            None => None,
            Some(u) => Some(parse_until(
                u,
                match arg_target(r, "until_target")? {
                    Some(t) => Some(t),
                    None => arg_target(r, "target")?,
                },
                arg_str(r, "until_value")?.map(str::to_string),
                "until_target",
                "until_value",
            )?),
        };
        let target = arg_target(r, "target")?;
        let needs_target = !matches!(action.as_str(), "key" | "action");

        let picked = match target {
            Some(t) => Some(pick(&window, &t)?),
            None if needs_target => {
                return Err(bad_request(format!("`{action}` needs a `target`"))
                    .hint(r#"an id (17) or a query: button "Open""#));
            }
            None => None,
        };
        Ok((
            Request {
                window,
                action,
                real,
                settle,
                timeout: arg_timeout(r, SETTLE_TIMEOUT_MS)?,
                quiet: arg_u64(r, "quiet_ms")?.unwrap_or(QUIET_MS),
                result,
                picture,
                until,
            },
            picked,
        ))
    })();
    let (req, picked) = match parsed {
        Ok(p) => p,
        Err(e) => return done(Err(e)),
    };
    // Refused as AT-SPI's `DoAction` refuses (decision 9): a disabled target. (Scrolling
    // to a disabled node is reading it, not acting on it.)
    if let Some(p) = &picked
        && p.has("disabled")
        && !matches!(req.action.as_str(), "scroll_to" | "scroll")
    {
        return done(Err(disabled(p, &req.window)));
    }
    // Refused: what no input reaches now (behind a modal dialog, under a modal window,
    // outside an open popover), as a user's click there would do nothing.
    if let Some(p) = &picked
        && p.has("inert")
    {
        let behind = p.blocker.clone().unwrap_or_else(|| "what covers it".into());
        let hint = if behind.contains("] window") {
            format!(
                "a modal window is open over this one: act in it (`window`), or close it; {behind}"
            )
        } else {
            format!("act inside {behind}, or close it first (its close button, or `key` Escape)")
        };
        return done(Err(error(
            "inert",
            format!("{} is behind {behind}: no input reaches it", p.line),
        )
        .hint(hint)));
    }
    let before = (req.result == "diff").then(|| tree_text(&req.window));
    let windows_before = window_ids();
    let started = Instant::now();
    let window = req.window.clone();
    let action = req.action.clone();
    let real = req.real;
    let id = picked.as_ref().map(|p| p.id);
    // (The waits after the action stop if the client goes.)
    let client = client();
    let then: Then = Box::new(move |did| {
        for_client(client.as_ref(), || {
            after(req, id, before, windows_before, started, did, done)
        })
    });
    if real {
        return crate::real::act(action, id, window, r.clone(), then);
    }
    let Some(p) = picked.as_ref() else {
        // (Only `key` and `action` go without a target.)
        return match action.as_str() {
            "key" => key(None, &window, r, then),
            _ => then(named_action(None, &window, r)),
        };
    };
    match action.as_str() {
        "click" => then(click(p, true)),
        "activate" => then(click(p, false)),
        "focus" => then(focus(p, &window)),
        "type" => then(type_text(p, r)),
        "key" => key(Some(p), &window, r, then),
        "toggle" | "check" | "uncheck" => then(toggle(p, &action, r)),
        "expand" | "collapse" => then(expand(p, action == "expand")),
        "select" if r.get("from").is_some() || r.get("to").is_some() => {
            rubberband(p, &window, r, then)
        }
        "select" | "unselect" => then(select(p, action == "select", r)),
        "set_value" => then(set_value(p, r)),
        "scroll_to" => then(scroll_to(p)),
        "scroll" => then(scroll(p, r)),
        "drag" => drag(p, &window, r, then),
        "action" => then(named_action(Some(p), &window, r)),
        other => then(Err(
            bad_request(format!("unknown action {other:?}")).hint(ACTIONS)
        )),
    }
}

fn disabled(p: &Picked, window: &gtk::Window) -> Error {
    let mut e = error("disabled", format!("{} is disabled", p.line));
    // What disables it, if it is a bound action that is off.
    if let Some(a) = p
        .widget
        .as_ref()
        .and_then(|w| w.dynamic_cast_ref::<gtk::Actionable>())
        && let Some(name) = a.action_name()
    {
        let (prefix, short) = name.split_once('.').unwrap_or(("", name.as_str()));
        let group: Option<gtk::gio::ActionGroup> = match prefix {
            "win" => window.dynamic_cast_ref::<gtk::gio::ActionGroup>().cloned(),
            "app" => gtk::gio::Application::default().map(|a| a.upcast()),
            _ => None,
        };
        let off = group.is_some_and(|g| g.has_action(short) && !g.is_action_enabled(short));
        e = e.hint(if off {
            format!("its action `{name}` is disabled")
        } else {
            format!("it runs the action `{name}`; it or a parent is insensitive")
        });
    } else {
        e = e.hint("it or a parent is insensitive; `wait` with `until: \"enabled\"` waits for it");
    }
    e
}

/// The tree a diff compares: with what is inert, unmarked (a dialog opening changes the
/// header; what it covers stays as it was).
fn tree_text(window: &gtk::Window) -> String {
    let snap = tree::snapshot(
        window,
        Options {
            inert: true,
            ..Options::default()
        },
        QUIET_MS,
    );
    format::diff_text(&snap)
}

fn window_ids() -> Vec<(u64, glib::WeakRef<gtk::Window>)> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .filter(|w| w.is_mapped())
        .map(|w| (id_of(&w), w.downgrade()))
        .collect()
}

/// After the action: wait for what runs on, then until settled, and answer.
fn after(
    mut req: Request,
    target: Option<u64>,
    before: Option<String>,
    windows_before: Vec<(u64, glib::WeakRef<gtk::Window>)>,
    started: Instant,
    did: Did,
    done: Done,
) {
    let (mut o, pending) = match did {
        Ok(d) => d,
        Err(e) => return done(Err(e)),
    };
    o.insert("action".into(), json!(req.action));
    if let Some(id) = target {
        o.insert("target".into(), json!(id));
    }
    let window = req.window.downgrade();
    let (settle_on, timeout, quiet) = (req.settle, req.timeout, req.quiet);
    let until = req.until.take();
    let client = client();
    let weak = window.clone();
    let finish = move |o: Map<String, Value>, settled: Option<(bool, Vec<String>)>| {
        answer(
            req,
            weak,
            target,
            before,
            windows_before,
            started,
            o,
            settled,
            done,
        )
    };
    if !settle_on && until.is_none() {
        // (The action may still run on: a button's `clicked` comes 250 ms after its
        // activation. Then `wait` settles after it, even if nothing paints until then.)
        if let Some(w) = window.upgrade() {
            settle::touch(&w, Instant::now());
            if pending.busy() {
                settle::touch(&w, Instant::now() + Duration::from_millis(250));
            }
            if let Some(t) = pending.until {
                settle::touch(&w, t);
            }
        }
        return finish(o, None);
    }
    wait_pending(pending, started, timeout, move |pending_until| {
        // Then settled (unless `settle: false`), and the answer.
        let settle_client = client.clone();
        let settle_then = move |o: Map<String, Value>, w: Option<gtk::Window>| {
            let Some(w) = w else {
                return finish(o, Some((true, Vec::new())));
            };
            settle::touch(&w, Instant::now());
            if let Some(t) = pending_until {
                settle::touch(&w, t);
            }
            if !settle_on {
                return finish(o, None);
            }
            let left = timeout.saturating_sub(started.elapsed().as_millis() as u64);
            for_client(settle_client.as_ref(), || {
                wait_until(
                    &w,
                    Until::Settled,
                    quiet,
                    left,
                    Box::new(move |end| match end {
                        WaitEnd::Met(_) => finish(o, Some((true, Vec::new()))),
                        WaitEnd::Timeout(e) => {
                            let still = e
                                .extra
                                .get("still")
                                .and_then(Value::as_array)
                                .map(|a| {
                                    a.iter()
                                        .filter_map(|v| v.as_str().map(str::to_string))
                                        .collect()
                                })
                                .unwrap_or_default();
                            finish(o, Some((false, still)))
                        }
                        // (The window closed: answered below.)
                        WaitEnd::Failed(_) => finish(o, Some((true, Vec::new()))),
                    }),
                )
            });
        };
        let w = window.upgrade();
        // `until`: first the condition (a change that comes later than the window
        // settles: a reply, a timer), within the same `timeout_ms`.
        let (Some(until), Some(w)) = (until, w.clone()) else {
            return settle_then(o, w);
        };
        let left = timeout.saturating_sub(started.elapsed().as_millis() as u64);
        let weak = w.downgrade();
        for_client(client.as_ref(), || {
            wait_until(
                &w,
                until,
                quiet,
                left,
                Box::new(move |end| {
                    let mut o = o;
                    match end {
                        WaitEnd::Met(_) => {
                            o.insert("until_met".into(), json!(true));
                        }
                        WaitEnd::Timeout(_) => {
                            o.insert("until_met".into(), json!(false));
                        }
                        WaitEnd::Failed(e) => {
                            o.insert("until_met".into(), json!(false));
                            o.insert(
                                "until_error".into(),
                                json!(format!("{}: {}", e.code, e.message)),
                            );
                        }
                    }
                    settle_then(o, weak.upgrade())
                }),
            )
        });
    });
}

/// Calls `f` once nothing pending is busy any more (checked every 16 ms, up to the
/// timeout), with the time something set off for later comes.
fn wait_pending(
    pending: Pending,
    started: Instant,
    timeout: u64,
    f: impl FnOnce(Option<Instant>) + 'static,
) {
    if !pending.busy() || started.elapsed() >= Duration::from_millis(timeout) {
        return f(pending.until);
    }
    glib::timeout_add_local_once(Duration::from_millis(16), move || {
        wait_pending(pending, started, timeout, f)
    });
}

#[allow(clippy::too_many_arguments)]
fn answer(
    req: Request,
    window: glib::WeakRef<gtk::Window>,
    target: Option<u64>,
    before: Option<String>,
    windows_before: Vec<(u64, glib::WeakRef<gtk::Window>)>,
    started: Instant,
    mut o: Map<String, Value>,
    settled: Option<(bool, Vec<String>)>,
    done: Done,
) {
    if let Some((s, still)) = settled {
        o.insert("settled".into(), json!(s));
        if !still.is_empty() {
            o.insert("still".into(), json!(still));
        }
    }
    o.insert("ms".into(), json!(started.elapsed().as_millis() as u64));
    // Windows that opened or closed.
    let now = window_ids();
    let opened: Vec<String> = now
        .iter()
        .filter(|(id, _)| !windows_before.iter().any(|(b, _)| b == id))
        .filter_map(|(_, w)| w.upgrade())
        .map(|w| format_window(&w))
        .collect();
    let closed: Vec<u64> = windows_before
        .iter()
        .filter(|(id, _)| !now.iter().any(|(n, _)| n == id))
        .map(|(id, _)| *id)
        .collect();
    if !opened.is_empty() {
        o.insert("opened".into(), json!(opened));
    }
    if !closed.is_empty() {
        o.insert("closed".into(), json!(closed));
    }
    let Some(window) = window.upgrade().filter(|w| w.is_mapped()) else {
        o.insert("window_closed".into(), json!(true));
        return done(Ok(o));
    };
    // The target's line now.
    if let Some(id) = target {
        let snap = full(&window);
        match snap.find_id(id) {
            Some(n) => {
                o.insert("line".into(), json!(format::line(&snap, n)));
            }
            None => {
                o.insert("target_gone".into(), json!(true));
            }
        }
    }
    match req.result.as_str() {
        "diff" => {
            let after = tree_text(&window);
            o.insert(
                "diff".into(),
                json!(format::diff(before.as_deref().unwrap_or(""), &after)),
            );
        }
        "tree" => {
            o.insert("tree".into(), json!(tree_text(&window)));
        }
        "picture" => {
            let mut p = req.picture.clone();
            p["window"] = json!(id_of(&window));
            return crate::picture::picture(
                &p,
                Box::new(move |result| match result {
                    Ok(pic) => {
                        for (k, v) in pic {
                            o.entry(k).or_insert(v);
                        }
                        done(Ok(o))
                    }
                    Err(e) => done(Err(e)),
                }),
            );
        }
        _ => {}
    }
    done(Ok(o))
}

fn format_window(w: &gtk::Window) -> String {
    format!(
        "[{}] {} {}×{}",
        id_of(w),
        tree::quote(&w.title().map(|t| t.to_string()).unwrap_or_default()),
        w.width(),
        w.height()
    )
}

fn via(v: &str) -> Map<String, Value> {
    obj(json!({ "via": v }))
}

fn not_actionable(p: &Picked, what: &str) -> Error {
    let actions = p
        .widget
        .as_ref()
        .map(|w| available(w).join(", "))
        .unwrap_or_default();
    error("not-actionable", format!("{what}: {}", p.line)).hint(if actions.is_empty() {
        "`node` lists what it can do".to_string()
    } else {
        format!("it can: {actions}")
    })
}

// The actions.

/// `activate`: `gtk_widget_activate()`, what AT-SPI's click does (a button's `clicked`,
/// a list row's `list.activate-item`, a drop-down's popup, …); a child of an
/// `AnimatedContainer` that has no activation of its own: its item's (`child-activated`,
/// as Enter on it); a node inside a row: the row's. `click` does the same after moving
/// the focus as a pointer's click does: to the widget if it is focusable and takes the
/// focus on a click (`focus-on-click`, as GTK's buttons and rows do on a press).
fn click(p: &Picked, focus: bool) -> Did {
    let w = p.widget()?;
    let mut focused = false;
    if focus && w.is_focusable() && w.gets_focus_on_click() && w.is_sensitive() && !w.has_focus() {
        focused = w.grab_focus();
    }
    let did = activate(p, w);
    did.map(|(mut o, pending)| {
        if focused {
            o.insert("focused".into(), json!(true));
        }
        (o, pending)
    })
}

fn activate(p: &Picked, w: &gtk::Widget) -> Did {
    if let Some(signal) = activate_signal(w) {
        w.activate();
        let mut o = via(&format!("gtk_widget_activate ({})", signal));
        o.insert("activated".into(), json!(true));
        return Ok((o, Pending::press(w)));
    }
    if let Some((_, item)) = container_item(w) {
        item.activate();
        return Ok((
            via("gtk_widget_activate on its AnimatedContainerItem (child-activated)"),
            Pending::default(),
        ));
    }
    if let Some(row) = activatable_row(w)
        && let Some(signal) = activate_signal(&row)
    {
        row.activate();
        let mut o = via(&format!(
            "gtk_widget_activate ({signal}) on the row it is in, [{}]",
            id_of(&row)
        ));
        o.insert("activated".into(), json!(true));
        return Ok((o, Pending::press(&row)));
    }
    if keys::has_gesture(w) {
        return Err(error(
            "needs-real-input",
            format!("{} has no activation, only its own gestures", p.line),
        )
        .hint("only a real pointer reaches a gesture: `real: true`"));
    }
    Err(not_actionable(p, "nothing to activate"))
}

fn focus_within(window: &gtk::Window, w: &gtk::Widget) -> bool {
    gtk::prelude::RootExt::focus(window).is_some_and(|f| &f == w || f.is_ancestor(w))
}

/// `focus`: `gtk_widget_grab_focus()`; refused if the focus didn't go there.
fn focus(p: &Picked, window: &gtk::Window) -> Did {
    let w = p.widget()?;
    w.grab_focus();
    if !focus_within(window, w) {
        return Err(not_actionable(p, "it didn't take the focus")
            .hint("it isn't focusable (`focusable`, `can-focus`), nor anything inside it"));
    }
    Ok((via("gtk_widget_grab_focus"), Pending::default()))
}

/// `type`: the focus moved there as a click into it moves it (nothing selected), then
/// `GtkEditable`: the selection deleted and the text inserted at the cursor (`replace`:
/// `gtk_editable_set_text`), what AT-SPI's editable text does; `GtkTextView`: the
/// buffer's interactive insert at the cursor, as typing does.
fn type_text(p: &Picked, r: &Value) -> Did {
    let w = p.widget()?;
    let text = arg_str(r, "text")?
        .ok_or_else(|| bad_request("`type` needs a `text`").hint(r#""text":"hello""#))?
        .to_string();
    let replace = arg_bool(r, "replace")?;
    let editable = find_part(w, &|x| x.is::<gtk::Editable>() || x.is::<gtk::TextView>())
        .ok_or_else(|| not_actionable(p, "no text to type into"))?;
    if let Some(e) = editable.dynamic_cast_ref::<gtk::Editable>() {
        if !e.is_editable() {
            return Err(not_actionable(p, "its text can't be edited"));
        }
        // Focused as a click into it does: the cursor stays where it is, nothing is
        // selected (a focus grab selects it all, `gtk-entry-select-on-focus`).
        let inside = editable
            .root()
            .and_then(|r| gtk::prelude::RootExt::focus(&r))
            .is_some_and(|f| f == editable || f.is_ancestor(&editable));
        if !inside {
            match find_in(&editable, &|x| x.is::<gtk::Text>()).and_downcast::<gtk::Text>() {
                Some(t) => {
                    t.grab_focus_without_selecting();
                }
                None => {
                    editable.grab_focus();
                }
            }
        }
        if replace {
            e.set_text(&text);
            e.set_position(-1);
        } else {
            e.delete_selection();
            let mut pos = e.position();
            e.insert_text(&text, &mut pos);
            e.set_position(pos);
        }
    } else if let Some(t) = editable.downcast_ref::<gtk::TextView>() {
        if !t.is_editable() {
            return Err(not_actionable(p, "its text can't be edited"));
        }
        editable.grab_focus();
        let b = t.buffer();
        b.begin_user_action();
        if replace {
            let (mut s, mut e) = b.bounds();
            b.delete_interactive(&mut s, &mut e, true);
        } else {
            b.delete_selection(true, true);
        }
        b.insert_interactive_at_cursor(&text, true);
        b.end_user_action();
        t.scroll_mark_onscreen(&b.get_insert());
    }
    let mut pending = Pending::default();
    // A search box tells about a change after its delay.
    if let Some(s) = editable
        .downcast_ref::<gtk::SearchEntry>()
        .cloned()
        .or_else(|| {
            editable
                .ancestor(gtk::SearchEntry::static_type())
                .and_downcast()
        })
    {
        pending.until = Some(Instant::now() + Duration::from_millis(s.search_delay() as u64));
    }
    Ok((
        via(if editable.is::<gtk::TextView>() {
            "gtk_text_buffer_insert_interactive_at_cursor"
        } else if replace {
            "gtk_editable_set_text"
        } else {
            "gtk_editable_insert_text"
        }),
        pending,
    ))
}

/// `key`: one key or several (`"Tab Tab Return"`), each run by the shortcut it would
/// reach (see `keys.rs`), one after another, each after the last one's activation.
fn key(p: Option<&Picked>, window: &gtk::Window, r: &Value, then: Then) {
    let parsed = (|| -> Result<Vec<Key>, Error> {
        let text = arg_str(r, "key")?.or(arg_str(r, "keys")?).ok_or_else(|| {
            bad_request("`key` needs a `key`")
                .hint(r#""key":"ctrl+a", or several: "Tab Tab Return""#)
        })?;
        text.split_whitespace()
            .map(|k| {
                Key::parse(k).map_err(|e| {
                    bad_request(e).hint("\"Escape\", \"ctrl+a\", \"shift+Tab\", \"alt+Left\"")
                })
            })
            .collect()
    })();
    let keys = match parsed {
        Ok(k) if !k.is_empty() => k,
        Ok(_) => return then(Err(bad_request("no key in `key`"))),
        Err(e) => return then(Err(e)),
    };
    if let Some(p) = p {
        let w = match p.widget() {
            Ok(w) => w,
            Err(e) => return then(Err(e)),
        };
        w.grab_focus();
        if !focus_within(window, w) {
            return then(Err(not_actionable(
                p,
                "it didn't take the focus, so the keys can't go to it",
            )
            .hint("leave `target` out: the keys go to the window's focus")));
        }
    }
    struct Run {
        window: gtk::Window,
        keys: Vec<Key>,
        done: Vec<String>,
        /// What a real key might have done otherwise.
        warnings: Vec<String>,
        last: Pending,
        then: Option<Then>,
    }
    fn next(mut run: Run) {
        if run.last.busy() {
            glib::timeout_add_local_once(Duration::from_millis(16), move || next(run));
            return;
        }
        let Some(key) = (!run.keys.is_empty()).then(|| run.keys.remove(0)) else {
            let then = run.then.take().expect("once");
            let mut o =
                via("the shortcut controllers on the focus chain (gtk_shortcut_action_activate)");
            o.insert("keys".into(), json!(run.done));
            if !run.warnings.is_empty() {
                o.insert("warning".into(), json!(run.warnings.join("\n")));
            }
            return then(Ok((o, run.last)));
        };
        let root = run.window.upcast_ref::<gtk::Widget>().clone();
        let focus = gtk::prelude::RootExt::focus(&run.window).unwrap_or_else(|| root.clone());
        let focus_id = id_of(&focus);
        match keys::press(&key, &root, &focus) {
            Pressed::Shortcut {
                widget,
                trigger,
                action,
                passed,
            } => {
                let mut s = format!(
                    "{} → {action} on [{}] {} ({trigger})",
                    key.label(),
                    id_of(&widget),
                    widget.type_().name()
                );
                if !passed.is_empty() {
                    let on: Vec<String> = passed.iter().map(|p| p.describe()).collect();
                    s.push_str(&format!(
                        "; past the app's own key controller(s) on {}, which a real key meets first",
                        on.join(", ")
                    ));
                    run.warnings.push(format!(
                        "{}: a real key meets the app's own key controller(s) on {} first, which may take it and do something else. The agent can't reach key controllers (GTK has no way to make a key event), so it ran {action} on [{}] {} instead; if nothing changed, the app handles this key itself and only a real key does what a user's does: `real: true` sends one",
                        key.label(),
                        on.join(", "),
                        id_of(&widget),
                        widget.type_().name()
                    ));
                }
                run.done.push(s);
                run.last = Pending::press(&focus);
                run.last.pressed.push(widget.downgrade());
            }
            Pressed::KeyControllers(n) => {
                let then = run.then.take().expect("once");
                let mut e = error(
                    "needs-real-input",
                    format!(
                        "no shortcut takes {} from the focus [{focus_id}] {}; {n} key controller(s) on the way (a text box's typing, a widget's own key handling) take keys only from a real keyboard{}",
                        key.label(),
                        focus.type_().name(),
                        if run.done.is_empty() { String::new() } else { format!(" (after {})", run.done.join("; ")) }
                    ),
                )
                .hint("`type` for text; `real: true`");
                e.extra.insert("keys".into(), json!(run.done));
                return then(Err(e));
            }
            Pressed::Nothing => {
                run.done.push(format!(
                    "{}: nothing on the focus chain from [{focus_id}] {} takes it",
                    key.label(),
                    focus.type_().name()
                ));
            }
        }
        glib::idle_add_local_once(move || next(run));
    }
    next(Run {
        window: window.clone(),
        keys,
        done: Vec::new(),
        warnings: Vec::new(),
        last: Pending::default(),
        then: Some(then),
    });
}

/// A two-state control: its state, and how to change it.
enum Two {
    /// Changed by activating it (a toggle or check button, a switch, an expander, a row
    /// whose activation toggles it): `active` or `expanded`.
    Activate(gtk::Widget, &'static str),
    /// A tree row's expander: `listitem.expand` / `listitem.collapse`.
    TreeRow(gtk::TreeExpander),
    /// A revealer: `reveal-child`.
    Revealer(gtk::Revealer),
    /// A widget that opens a popover (a menu button, a drop-down): popup and popdown.
    Popup(gtk::Widget, gtk::Popover),
    /// A writable boolean property (`expanded` of a libadwaita expander row).
    Property(gtk::Widget, &'static str),
}

impl Two {
    fn get(&self) -> bool {
        match self {
            Two::Activate(w, p) | Two::Property(w, p) => w.property::<bool>(p),
            Two::TreeRow(t) => t.list_row().is_some_and(|r| r.is_expanded()),
            Two::Revealer(r) => r.reveals_child(),
            Two::Popup(_, p) => p.is_visible(),
        }
    }

    fn set(&self, on: bool) -> Result<(String, Pending), String> {
        Ok(match self {
            Two::Activate(w, _) => {
                w.activate();
                (
                    format!(
                        "gtk_widget_activate ({})",
                        activate_signal(w).unwrap_or_default()
                    ),
                    Pending::press(w),
                )
            }
            Two::TreeRow(t) => {
                let a = if on {
                    "listitem.expand"
                } else {
                    "listitem.collapse"
                };
                t.activate_action(a, None).map_err(|e| e.to_string())?;
                (a.to_string(), Pending::default())
            }
            Two::Revealer(r) => {
                r.set_reveal_child(on);
                ("gtk_revealer_set_reveal_child".into(), Pending::default())
            }
            Two::Popup(w, p) => {
                if let Some(m) = w.downcast_ref::<gtk::MenuButton>() {
                    if on {
                        m.popup()
                    } else {
                        m.popdown()
                    }
                    (
                        format!("gtk_menu_button_{}", if on { "popup" } else { "popdown" }),
                        Pending::default(),
                    )
                } else {
                    if on {
                        p.popup()
                    } else {
                        p.popdown()
                    }
                    (
                        format!(
                            "gtk_popover_{} on its popover",
                            if on { "popup" } else { "popdown" }
                        ),
                        Pending::default(),
                    )
                }
            }
            Two::Property(w, p) => {
                w.set_property(p, on);
                (format!("the `{p}` property"), Pending::default())
            }
        })
    }
}

fn bool_property(w: &gtk::Widget, name: &str) -> bool {
    w.find_property(name).is_some_and(|p| {
        p.value_type() == bool::static_type() && p.flags().contains(glib::ParamFlags::WRITABLE)
    })
}

/// A toggle (`expand`: false) or something that opens and closes (`expand`: true).
fn two_state(w: &gtk::Widget, expand: bool) -> Option<Two> {
    let activates = activate_signal(w).is_some();
    if !expand {
        if (w.is::<gtk::ToggleButton>() || w.is::<gtk::CheckButton>() || w.is::<gtk::Switch>())
            && activates
        {
            return Some(Two::Activate(w.clone(), "active"));
        }
        // (A libadwaita switch row: its activation toggles its switch.)
        if bool_property(w, "active") && activates {
            return Some(Two::Activate(w.clone(), "active"));
        }
    }
    if w.is::<gtk::Expander>() {
        return Some(Two::Activate(w.clone(), "expanded"));
    }
    if let Some(t) =
        find_part(w, &|x| x.is::<gtk::TreeExpander>()).and_downcast::<gtk::TreeExpander>()
        && t.list_row().is_some_and(|r| r.is_expandable())
    {
        return Some(Two::TreeRow(t));
    }
    if let Some(r) = w.downcast_ref::<gtk::Revealer>() {
        return Some(Two::Revealer(r.clone()));
    }
    if (w.is::<gtk::MenuButton>() || w.is::<gtk::DropDown>())
        && let Some(p) = popover_of(w)
    {
        return Some(Two::Popup(w.clone(), p));
    }
    if bool_property(w, "expanded") {
        return Some(Two::Property(w.clone(), "expanded"));
    }
    None
}

/// `toggle` (flip, or `on`), `check` (on), `uncheck` (off): a toggle or check button, a
/// switch, a switch row, by activating it as a click does; an expander, a tree row, a
/// revealer, a popover's button as `expand`.
fn toggle(p: &Picked, action: &str, r: &Value) -> Did {
    let w = p.widget()?;
    let two = two_state(w, false)
        .or_else(|| two_state(w, true))
        .ok_or_else(|| not_actionable(p, "nothing to toggle"))?;
    let now = two.get();
    let on = match action {
        "check" => true,
        "uncheck" => false,
        _ => match r.get("on") {
            None | Some(Value::Null) => !now,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(bad_request("`on` is true or false")),
        },
    };
    change(p, &two, now, on)
}

fn change(p: &Picked, two: &Two, now: bool, on: bool) -> Did {
    if now == on {
        let mut o = via("none: it was so already");
        o.insert("unchanged".into(), json!(true));
        return Ok((o, Pending::default()));
    }
    let (v, pending) = two.set(on).map_err(|e| not_actionable(p, &e))?;
    Ok((via(&v), pending))
}

/// `expand` / `collapse`: an expander (activated), a tree row (`listitem.expand`), a
/// revealer (`reveal-child`), a menu button or drop-down (its popover), a libadwaita
/// expander row (`expanded`).
fn expand(p: &Picked, on: bool) -> Did {
    let w = p.widget()?;
    let two =
        two_state(w, true).ok_or_else(|| not_actionable(p, "nothing to expand or collapse"))?;
    let now = two.get();
    change(p, &two, now, on)
}

/// The text a drop-down shows for `item`: its expression's, or a string object's.
fn item_text(expression: Option<&gtk::Expression>, item: &glib::Object) -> Option<String> {
    if let Some(e) = expression {
        return e.evaluate(Some(item)).and_then(|v| v.get::<String>().ok());
    }
    item.downcast_ref::<gtk::StringObject>()
        .map(|s| s.string().to_string())
}

/// `select` / `unselect`: an `AnimatedContainer`'s child (a tab of a tab strip too):
/// `select_child` (`extend: true` keeps the others in multiple selection); a list or
/// grid row: `listitem.select`, as a click (Ctrl+click with `extend`); a list box row,
/// a flow box child; an option of a drop-down by its text (`option`, a glob) or
/// position (`index`): `set_selected`, as its popup does.
fn select(p: &Picked, on: bool, r: &Value) -> Did {
    let w = p.widget()?;
    let extend = arg_bool(r, "extend")?;
    let option = arg_str(r, "option")?;
    let index = arg_u64(r, "index")?;
    if option.is_some() || index.is_some() {
        if !on {
            return Err(bad_request("`unselect` takes no `option`"));
        }
        // A drop-down, or anything with `model`, `selected` and `expression` (a
        // libadwaita combo row).
        let combo = find_part(w, &|x| {
            x.find_property("selected").is_some()
                && x.find_property("model").is_some()
                && x.find_property("expression").is_some()
        })
        .ok_or_else(|| not_actionable(p, "no options to choose from"))?;
        let model: Option<gtk::gio::ListModel> = combo.property("model");
        let model = model.ok_or_else(|| not_actionable(p, "it has no options"))?;
        let expression: Option<gtk::Expression> = combo.property("expression");
        let n = model.n_items();
        let pos = match (option, index) {
            (_, Some(i)) if i < n as u64 => i as u32,
            (_, Some(i)) => {
                return Err(bad_request(format!("`index` {i} is past its {n} options")));
            }
            (Some(text), None) => {
                let texts: Vec<(u32, String)> = (0..n)
                    .filter_map(|k| {
                        model
                            .item(k)
                            .and_then(|o| item_text(expression.as_ref(), &o))
                            .map(|t| (k, t))
                    })
                    .collect();
                let found: Vec<&(u32, String)> = texts
                    .iter()
                    .filter(|(_, t)| crate::query::glob(text, t))
                    .collect();
                match found.as_slice() {
                    [(k, _)] => *k,
                    [] => {
                        return Err(
                            error("not-found", format!("no option {}", tree::quote(text))).hint(
                                format!(
                                    "its options: {}",
                                    texts
                                        .iter()
                                        .map(|(_, t)| tree::quote(t))
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                ),
                            ),
                        );
                    }
                    many => {
                        return Err(error(
                            "ambiguous",
                            format!(
                                "{} options match: {}",
                                many.len(),
                                many.iter()
                                    .map(|(_, t)| tree::quote(t))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        ));
                    }
                }
            }
            (None, None) => unreachable!(),
        };
        let mut o = if combo.property::<u32>("selected") == pos {
            let mut o = via("none: it was selected already");
            o.insert("unchanged".into(), json!(true));
            o
        } else if let Some(list) = combo
            .downcast_ref::<gtk::DropDown>()
            .and_then(|d| popover_of(d.upcast_ref()))
            .and_then(|p| find_in(p.upcast_ref(), &|x| x.is::<gtk::ListView>()))
        {
            // As a click on the option in its popup: the popup list's row selected, then
            // activated (`list.activate-item`): the drop-down hides the popup and takes
            // the popup's selected row (`gtk_drop_down_set_selected`).
            if let Some(m) = list.downcast_ref::<gtk::ListView>().and_then(|l| l.model()) {
                m.select_item(pos, true);
            }
            list.activate_action("list.activate-item", Some(&pos.to_variant()))
                .map_err(|e| not_actionable(p, &e.to_string()))?;
            via("its popup's row selected and activated (list.activate-item), as a click on it")
        } else {
            combo.set_property("selected", pos);
            via("the `selected` property")
        };
        o.insert("selected".into(), json!(pos));
        return Ok((o, Pending::default()));
    }
    if let Some((container, item)) = container_item(w) {
        if container.selection_mode() == gtk::SelectionMode::None {
            return Err(not_actionable(p, "its container selects nothing"));
        }
        if item.is_selected() == on && (extend || !on || container.selected_children().len() == 1) {
            let mut o = via("none: it was so already");
            o.insert("unchanged".into(), json!(true));
            return Ok((o, Pending::default()));
        }
        if on {
            if !extend && container.selection_mode() == gtk::SelectionMode::Multiple {
                for other in container.selected_children() {
                    if other != item {
                        container.unselect_child(&other);
                    }
                }
            }
            container.select_child(&item);
            return Ok((via("AnimatedContainer::select_child"), Pending::default()));
        }
        container.unselect_child(&item);
        return Ok((via("AnimatedContainer::unselect_child"), Pending::default()));
    }
    if let Some(row) = list_row(w) {
        let selected = p.has("selected");
        if selected == on && (on && extend || !on) {
            let mut o = via("none: it was so already");
            o.insert("unchanged".into(), json!(true));
            return Ok((o, Pending::default()));
        }
        // (modify, extend): a click selects it alone; Ctrl+click toggles it.
        let modify = !on || extend;
        row.activate_action("listitem.select", Some(&(modify, false).to_variant()))
            .map_err(|e| not_actionable(p, &e.to_string()))?;
        return Ok((
            via(&format!("listitem.select ({modify}, false)")),
            Pending::default(),
        ));
    }
    if let Some(row) = w
        .downcast_ref::<gtk::ListBoxRow>()
        .cloned()
        .or_else(|| w.ancestor(gtk::ListBoxRow::static_type()).and_downcast())
        && let Some(list) = row.parent().and_downcast::<gtk::ListBox>()
    {
        if on {
            list.select_row(Some(&row));
        } else {
            list.unselect_row(&row);
        }
        return Ok((via("gtk_list_box_select_row"), Pending::default()));
    }
    if let Some(child) = w
        .downcast_ref::<gtk::FlowBoxChild>()
        .cloned()
        .or_else(|| w.ancestor(gtk::FlowBoxChild::static_type()).and_downcast())
        && let Some(flow) = child.parent().and_downcast::<gtk::FlowBox>()
    {
        if on {
            flow.select_child(&child);
        } else {
            flow.unselect_child(&child);
        }
        return Ok((via("gtk_flow_box_select_child"), Pending::default()));
    }
    Err(not_actionable(p, "nothing to select"))
}

/// `set_value`: a scale or other range through its `change-value` signal (what a drag
/// or a key on it emits; the range rounds and clamps it), a spin button
/// (`gtk_spin_button_set_value`, as GTK's accessible range does), or a `value`
/// property (a libadwaita spin row).
fn set_value(p: &Picked, r: &Value) -> Did {
    let w = p.widget()?;
    let value = r
        .get("value")
        .and_then(Value::as_f64)
        .ok_or_else(|| bad_request("`set_value` needs a number `value`"))?;
    if let Some(s) = find_part(w, &|x| x.is::<gtk::SpinButton>()).and_downcast::<gtk::SpinButton>()
    {
        s.set_value(value);
        let mut o = via("gtk_spin_button_set_value");
        o.insert("value".into(), json!(s.value()));
        return Ok((o, Pending::default()));
    }
    if let Some(range) = find_part(w, &|x| x.is::<gtk::Range>()).and_downcast::<gtk::Range>() {
        range.emit_by_name::<bool>("change-value", &[&gtk::ScrollType::Jump, &value]);
        let mut o = via("GtkRange::change-value (jump)");
        o.insert("value".into(), json!(range.value()));
        return Ok((o, Pending::default()));
    }
    if w.find_property("value").is_some_and(|p| {
        p.value_type() == f64::static_type() && p.flags().contains(glib::ParamFlags::WRITABLE)
    }) {
        w.set_property("value", value);
        let mut o = via("the `value` property");
        o.insert("value".into(), json!(w.property::<f64>("value")));
        return Ok((o, Pending::default()));
    }
    Err(not_actionable(p, "it has no value to set"))
}

/// The nearest scrollable around `w` (itself included): its adjustments.
fn adjustments(
    w: &gtk::Widget,
) -> Option<(
    gtk::Widget,
    Option<gtk::Adjustment>,
    Option<gtk::Adjustment>,
)> {
    let mut c = Some(w.clone());
    while let Some(x) = c {
        if let Some(s) = x.downcast_ref::<gtk::ScrolledWindow>() {
            return Some((x.clone(), Some(s.hadjustment()), Some(s.vadjustment())));
        }
        if let Some(s) = x.dynamic_cast_ref::<gtk::Scrollable>() {
            return Some((x.clone(), s.hadjustment(), s.vadjustment()));
        }
        c = x.parent();
    }
    None
}

/// The scrollable that scrolls `w` into view (its adjustments change at the next
/// layout: the diff shows where it went).
fn scrolled_to(w: &gtk::Widget) -> Map<String, Value> {
    let mut o = Map::new();
    if let Some((s, _, _)) = w.parent().and_then(|p| adjustments(&p)) {
        o.insert("scrolled".into(), json!(id_of(&s)));
    }
    o
}

/// `scroll_to`: an `AnimatedContainer`'s child: `AnimatedContainer::scroll_to`; a list
/// or grid row: `listitem.scroll-to`, else the list view's `scroll_to` by its model
/// position; anything else: `gtk_viewport_scroll_to` of the viewport around it, else
/// the nearest scrollable's adjustments set so its box is in view.
fn scroll_to(p: &Picked) -> Did {
    let w = p.widget()?;
    if let Some((container, item)) = container_item(w) {
        container.scroll_to(&item);
        let mut o = scrolled_to(container.upcast_ref());
        o.extend(via("AnimatedContainer::scroll_to"));
        return Ok((o, Pending::default()));
    }
    if let Some(row) = list_row(w) {
        if has_class_action(&row, "listitem.scroll-to") {
            row.activate_action("listitem.scroll-to", None)
                .map_err(|e| not_actionable(p, &e.to_string()))?;
            let mut o = scrolled_to(&row);
            o.extend(via("listitem.scroll-to"));
            return Ok((o, Pending::default()));
        }
        if let Some((_, position)) =
            gtk_smth::introspect::widget_facts(&row).and_then(|f| f.model_item)
        {
            let list = row.parent();
            if let Some(l) = list
                .as_ref()
                .and_then(|l| l.downcast_ref::<gtk::ListView>())
            {
                l.scroll_to(position, gtk::ListScrollFlags::NONE, None);
            } else if let Some(g) = list
                .as_ref()
                .and_then(|l| l.downcast_ref::<gtk::GridView>())
            {
                g.scroll_to(position, gtk::ListScrollFlags::NONE, None);
            }
            let mut o = scrolled_to(&row);
            o.extend(via("gtk_list_view_scroll_to"));
            return Ok((o, Pending::default()));
        }
    }
    if let Some(v) = w
        .ancestor(gtk::Viewport::static_type())
        .and_downcast::<gtk::Viewport>()
    {
        v.scroll_to(w, None);
        let mut o = scrolled_to(w);
        o.extend(via("gtk_viewport_scroll_to"));
        return Ok((o, Pending::default()));
    }
    // The nearest scrollable's adjustments: the box brought into view, the least way.
    let Some((s, h, v)) = w.parent().and_then(|p| adjustments(&p)) else {
        let mut o = via("none: nothing scrolls around it");
        o.insert("unchanged".into(), json!(true));
        return Ok((o, Pending::default()));
    };
    let b = w
        .compute_bounds(&s)
        .ok_or_else(|| not_actionable(p, "it has no box in its scrollable"))?;
    let bring = |a: Option<gtk::Adjustment>, start: f64, size: f64| {
        if let Some(a) = a {
            let page = a.page_size();
            let value = a.value();
            // (The box is in the scrollable's coordinates, which the scroll moves.)
            let target = if start < 0.0 {
                value + start
            } else if start + size > page {
                value + (start + size - page).min(start)
            } else {
                value
            };
            a.set_value(target.clamp(a.lower(), a.upper() - page));
        }
    };
    bring(h, b.x() as f64, b.width() as f64);
    bring(v, b.y() as f64, b.height() as f64);
    let mut o = scrolled_to(w);
    o.extend(via("the scrollable's adjustments"));
    Ok((o, Pending::default()))
}

/// `scroll`: `dx`, `dy` in pixels on the nearest scrollable's adjustments (the target's
/// own, or around it), clamped, as a scroll wheel sets them.
fn scroll(p: &Picked, r: &Value) -> Did {
    let w = p.widget()?;
    let num = |k: &str| -> Result<f64, Error> {
        match r.get(k) {
            None | Some(Value::Null) => Ok(0.0),
            Some(v) => v
                .as_f64()
                .ok_or_else(|| bad_request(format!("`{k}` is a number"))),
        }
    };
    let (dx, dy) = (num("dx")?, num("dy")?);
    let (s, h, v) = adjustments(w).ok_or_else(|| not_actionable(p, "nothing scrolls here"))?;
    let by = |a: &Option<gtk::Adjustment>, d: f64| {
        if let Some(a) = a
            && d != 0.0
        {
            a.set_value((a.value() + d).clamp(a.lower(), a.upper() - a.page_size()));
        }
    };
    by(&h, dx);
    by(&v, dy);
    let mut o = via("the scrollable's adjustments");
    o.insert("scrolled".into(), json!(id_of(&s)));
    o.insert(
        "scroll".into(),
        json!([h.map(|a| a.value()), v.map(|a| a.value())]),
    );
    Ok((o, Pending::default()))
}

/// A point in `container`'s coordinates from window coordinates.
fn to_container(
    window: &gtk::Window,
    container: &gtk::Widget,
    x: f64,
    y: f64,
) -> Option<(f64, f64)> {
    window
        .compute_point(container, &graphene::Point::new(x as f32, y as f32))
        .map(|p| (p.x() as f64, p.y() as f64))
}

/// A drag to run: the container, from, to (its coordinates), steps, drop.
type DragPlan = (AnimatedContainer, (f64, f64), (f64, f64), u64, bool);

/// `drag`: a child of a reorderable `AnimatedContainer` (a tab of a tab strip too)
/// dragged along its own gesture's path without a device (`script_drag_begin` at its
/// centre, `script_drag_to` once per frame for `steps` frames, `script_drag_end`), to
/// `to`: another child (its centre) or `{"x","y"}` in window pixels. `drop: false`
/// cancels as Escape does. A drag out of the container is a real drag and drop:
/// `needs-real-input`.
fn drag(p: &Picked, window: &gtk::Window, r: &Value, then: Then) {
    let parsed = (|| -> Result<DragPlan, Error> {
        let w = p.widget()?;
        let Some((container, _item)) = container_item(w) else {
            return Err(error(
                "needs-real-input",
                format!(
                    "{} isn't a child of an AnimatedContainer, whose drags the app can run itself",
                    p.line
                ),
            )
            .hint("only a real pointer drags it: `real: true`"));
        };
        if !container.property::<bool>("reorderable") {
            return Err(not_actionable(p, "its container isn't reorderable"));
        }
        if p.has("offscreen") {
            return Err(error("offscreen", format!("{} is out of view", p.line))
                .hint("`scroll_to` it first"));
        }
        let c = container.upcast_ref::<gtk::Widget>();
        let cbox = tree::bounds_in(c, window.upcast_ref())
            .map(|b| {
                [
                    b.x() as f64,
                    b.y() as f64,
                    b.width() as f64,
                    b.height() as f64,
                ]
            })
            .unwrap_or([0.0; 4]);
        let (tx, ty) = match r.get("to") {
            Some(Value::Object(o)) => {
                let x = o.get("x").and_then(Value::as_f64);
                let y = o.get("y").and_then(Value::as_f64);
                match (x, y) {
                    (Some(x), Some(y)) => (x, y),
                    _ => return Err(bad_request("`to` is a target or {\"x\":…,\"y\":…}")),
                }
            }
            Some(_) => {
                let t = arg_target(r, "to")?
                    .ok_or_else(|| bad_request("`to` is a target or {\"x\":…,\"y\":…}"))?;
                let to = pick(window, &t)?;
                let tw = to.widget()?;
                let same = container_item(tw).is_some_and(|(c2, _)| c2 == container);
                if !same {
                    return Err(error(
                        "needs-real-input",
                        format!("{} isn't in the same container: a drag out of it is a real drag and drop", to.line),
                    )
                    .hint("only a real pointer drags out: `real: true`"));
                }
                (to.rect[0] + to.rect[2] / 2.0, to.rect[1] + to.rect[3] / 2.0)
            }
            None => {
                return Err(
                    bad_request("`drag` needs `to`").hint(r#""to":23 or "to":{"x":400,"y":30}"#)
                );
            }
        };
        let inside =
            tx >= cbox[0] && tx <= cbox[0] + cbox[2] && ty >= cbox[1] && ty <= cbox[1] + cbox[3];
        if !inside {
            let at = format!(
                "@{},{} {}×{}",
                cbox[0].round(),
                cbox[1].round(),
                cbox[2].round(),
                cbox[3].round()
            );
            return Err(error(
                "needs-real-input",
                format!("({tx}, {ty}) is outside the container {at}: a drag out of it is a real drag and drop"),
            )
            .hint("only a real pointer drags out: `real: true`"));
        }
        let (fx, fy) = (p.rect[0] + p.rect[2] / 2.0, p.rect[1] + p.rect[3] / 2.0);
        let from = to_container(window, c, fx, fy)
            .ok_or_else(|| not_actionable(p, "no place in its container"))?;
        let to = to_container(window, c, tx, ty)
            .ok_or_else(|| not_actionable(p, "no place in its container"))?;
        let steps = arg_u64(r, "steps")?.unwrap_or(12).clamp(1, 600);
        let drop = match r.get("drop") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(bad_request("`drop` is true or false")),
        };
        Ok((container, from, to, steps, drop))
    })();
    let (container, from, to, steps, drop) = match parsed {
        Ok(p) => p,
        Err(e) => return then(Err(e)),
    };
    let key = window.as_ptr() as usize;
    if DRAGGING.get() == key {
        return then(Err(error("busy", "a drag runs on this window already")));
    }
    if !container.script_drag_begin(from) {
        return then(Err(not_actionable(
            p,
            "its container didn't start a drag there",
        )));
    }
    DRAGGING.set(key);
    let then = Rc::new(std::cell::RefCell::new(Some(then)));
    let step = Rc::new(Cell::new(0u64));
    container.add_tick_callback(move |c, _| {
        let k = step.get() + 1;
        step.set(k);
        let t = k as f64 / steps as f64;
        c.script_drag_to((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
        if k < steps {
            return glib::ControlFlow::Continue;
        }
        c.script_drag_end(drop);
        DRAGGING.set(0);
        if let Some(then) = then.borrow_mut().take() {
            let mut o = via(if drop {
                "AnimatedContainer script_drag_begin, _to, _end (dropped)"
            } else {
                "AnimatedContainer script_drag_begin, _to, _end (cancelled)"
            });
            o.insert("steps".into(), json!(steps));
            then(Ok((o, Pending::default())));
        }
        glib::ControlFlow::Break
    });
}

/// Brings `p` into view as `scroll_to` does (for real input aimed at a node out of view).
pub(crate) fn scroll_into_view(p: &Picked) -> Result<(), Error> {
    scroll_to(p).map(|_| ())
}

/// Focuses `p` for keys sent to it, as `key` with a target does.
pub(crate) fn focus_for_keys(p: &Picked, window: &gtk::Window) -> Result<(), Error> {
    let w = p.widget()?;
    w.grab_focus();
    if !focus_within(window, w) {
        return Err(
            not_actionable(p, "it didn't take the focus, so the keys can't go to it")
                .hint("leave `target` out: the keys go to the window's focus"),
        );
    }
    Ok(())
}

/// Focuses `p`'s text for typing as `type` does (as a click into it: nothing selected,
/// the cursor where it was), and returns the editable widget.
pub(crate) fn focus_for_typing(p: &Picked) -> Result<gtk::Widget, Error> {
    let w = p.widget()?;
    let editable = find_part(w, &|x| x.is::<gtk::Editable>() || x.is::<gtk::TextView>())
        .ok_or_else(|| not_actionable(p, "no text to type into"))?;
    let can_edit = editable
        .dynamic_cast_ref::<gtk::Editable>()
        .map(|e| e.is_editable())
        .or_else(|| {
            editable
                .downcast_ref::<gtk::TextView>()
                .map(|t| t.is_editable())
        })
        .unwrap_or(false);
    if !can_edit {
        return Err(not_actionable(p, "its text can't be edited"));
    }
    let inside = editable
        .root()
        .and_then(|r| gtk::prelude::RootExt::focus(&r))
        .is_some_and(|f| f == editable || f.is_ancestor(&editable));
    if !inside {
        match find_in(&editable, &|x| x.is::<gtk::Text>()).and_downcast::<gtk::Text>() {
            Some(t) => {
                t.grab_focus_without_selecting();
            }
            None => {
                editable.grab_focus();
            }
        }
    }
    Ok(editable)
}

/// `select` with `from` and `to` (window pixels): a rubber band over an
/// `AnimatedContainer` in multiple selection, along its gesture's own path without a
/// device (`script_rubberband_begin` at `from`, `script_rubberband_to` once a frame
/// for `steps` frames, `script_rubberband_end`), as a drag from its empty space does;
/// `extend` holds Control (adds to the selection).
fn rubberband(p: &Picked, window: &gtk::Window, r: &Value, then: Then) {
    // The container, the band's two ends (container coordinates), the steps, `extend`.
    type Band = (AnimatedContainer, (f64, f64), (f64, f64), u64, bool);
    let parsed = (|| -> Result<Band, Error> {
        let w = p.widget()?;
        let container = w
            .downcast_ref::<AnimatedContainer>()
            .cloned()
            .or_else(|| w.ancestor(AnimatedContainer::static_type()).and_downcast())
            .ok_or_else(|| {
                error(
                    "needs-real-input",
                    format!("{} isn't in an AnimatedContainer, whose rubber band the app can run itself", p.line),
                )
                .hint("a real drag draws it: the same `select` with `real: true`")
            })?;
        if container.selection_mode() != gtk::SelectionMode::Multiple {
            return Err(not_actionable(
                p,
                "its container doesn't select several children",
            ));
        }
        let point = |key: &str| -> Result<(f64, f64), Error> {
            match r.get(key) {
                Some(Value::Object(o)) => match (
                    o.get("x").and_then(Value::as_f64),
                    o.get("y").and_then(Value::as_f64),
                ) {
                    (Some(x), Some(y)) => Ok((x, y)),
                    _ => Err(bad_request(format!("`{key}` is {{\"x\":…,\"y\":…}}"))),
                },
                _ => Err(bad_request(
                    "a rubber band needs `from` and `to`, {\"x\":…,\"y\":…} in window pixels",
                )),
            }
        };
        let c = container.upcast_ref::<gtk::Widget>();
        let (fx, fy) = point("from")?;
        let (tx, ty) = point("to")?;
        let from = to_container(window, c, fx, fy)
            .ok_or_else(|| not_actionable(p, "no place in its container"))?;
        let to = to_container(window, c, tx, ty)
            .ok_or_else(|| not_actionable(p, "no place in its container"))?;
        let steps = arg_u64(r, "steps")?.unwrap_or(12).clamp(1, 600);
        Ok((container, from, to, steps, arg_bool(r, "extend")?))
    })();
    let (container, from, to, steps, extend) = match parsed {
        Ok(p) => p,
        Err(e) => return then(Err(e)),
    };
    let key = window.as_ptr() as usize;
    if DRAGGING.get() == key {
        return then(Err(error("busy", "a drag runs on this window already")));
    }
    DRAGGING.set(key);
    let modifiers = if extend {
        gtk::gdk::ModifierType::CONTROL_MASK
    } else {
        gtk::gdk::ModifierType::empty()
    };
    container.script_rubberband_begin(from, modifiers);
    let then = Rc::new(std::cell::RefCell::new(Some(then)));
    let step = Rc::new(Cell::new(0u64));
    container.add_tick_callback(move |c, _| {
        let k = step.get() + 1;
        step.set(k);
        let t = k as f64 / steps as f64;
        c.script_rubberband_to((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
        if k < steps {
            return glib::ControlFlow::Continue;
        }
        c.script_rubberband_end(true);
        DRAGGING.set(0);
        if let Some(then) = then.borrow_mut().take() {
            let mut o = via("AnimatedContainer script_rubberband_begin, _to, _end");
            o.insert("steps".into(), json!(steps));
            then(Ok((o, Pending::default())));
        }
        glib::ControlFlow::Break
    });
}

/// A JSON value as a variant of `ty` (`s`, `b`, numbers; anything else from GVariant's
/// text form in a string).
fn to_variant(v: &Value, ty: Option<&str>) -> Result<glib::Variant, Error> {
    let bad = || {
        bad_request(format!(
            "`param` {v} doesn't fit the action's type {}",
            ty.unwrap_or("?")
        ))
    };
    Ok(match (ty, v) {
        (Some("s") | None, Value::String(s)) => s.to_variant(),
        (Some("b") | None, Value::Bool(b)) => b.to_variant(),
        (Some("i"), Value::Number(n)) => (n.as_i64().ok_or_else(bad)? as i32).to_variant(),
        (Some("u"), Value::Number(n)) => (n.as_u64().ok_or_else(bad)? as u32).to_variant(),
        (Some("x"), Value::Number(n)) => n.as_i64().ok_or_else(bad)?.to_variant(),
        (Some("t"), Value::Number(n)) => n.as_u64().ok_or_else(bad)?.to_variant(),
        (Some("d"), Value::Number(n)) => n.as_f64().ok_or_else(bad)?.to_variant(),
        (None, Value::Number(n)) if n.is_i64() => (n.as_i64().unwrap_or(0) as i32).to_variant(),
        (None, Value::Number(n)) => n.as_f64().unwrap_or(0.0).to_variant(),
        (Some(t), Value::String(s)) => {
            let ty = glib::VariantTy::new(t).map_err(|_| bad())?;
            glib::Variant::parse(Some(ty), s).map_err(|_| bad())?
        }
        _ => return Err(bad()),
    })
}

/// `action`: `gtk_widget_activate_action(name, param)` from the target (or the
/// window): `win.…`, `app.…`, a widget class's actions (`list.…`, `navigation.pop`).
fn named_action(p: Option<&Picked>, window: &gtk::Window, r: &Value) -> Did {
    let name = arg_str(r, "name")?.ok_or_else(|| {
        bad_request("`action` needs a `name`").hint(r#""name":"win.open","param":3"#)
    })?;
    let from: gtk::Widget = match p {
        Some(p) => p.widget()?.clone(),
        None => window.clone().upcast(),
    };
    let (prefix, short) = name.split_once('.').unwrap_or(("", name));
    let group: Option<gtk::gio::ActionGroup> = match prefix {
        "win" => window.dynamic_cast_ref::<gtk::gio::ActionGroup>().cloned(),
        "app" => gtk::gio::Application::default().map(|a| a.upcast()),
        _ => None,
    };
    let mut ty: Option<String> = None;
    if let Some(g) = &group {
        if !g.has_action(short) {
            return Err(error("not-found", format!("no action `{name}`"))
                .hint(format!("{prefix}.… has: {}", g.list_actions().join(", "))));
        }
        if !g.is_action_enabled(short) {
            return Err(error(
                "disabled",
                format!("the action `{name}` is disabled"),
            ));
        }
        ty = g
            .action_parameter_type(short)
            .map(|t| t.as_str().to_string());
    } else {
        let mut c = Some(from.clone());
        while let Some(x) = c {
            if let Some((_, t)) = class_actions(&x).into_iter().find(|(n, _)| n == name) {
                ty = t;
                break;
            }
            c = x.parent();
        }
    }
    let param = match r.get("param") {
        None | Some(Value::Null) => None,
        Some(v) => Some(to_variant(v, ty.as_deref())?),
    };
    from.activate_action(name, param.as_ref()).map_err(|_| {
        error(
            "not-found",
            format!(
                "no action `{name}` from {}",
                p.map_or("the window".to_string(), |p| p.line.clone())
            ),
        )
        .hint("`node` lists the actions of a node")
    })?;
    Ok((via("gtk_widget_activate_action"), Pending::default()))
}

/// What `act` can do with `w` (for `node`).
pub fn available(w: &gtk::Widget) -> Vec<&'static str> {
    let mut out = Vec::new();
    let item = container_item(w);
    if activate_signal(w).is_some() || item.is_some() || activatable_row(w).is_some() {
        out.push("click");
    }
    if w.can_focus() && find_part(w, &|x| x.is_focusable()).is_some() {
        out.push("focus");
        out.push("key");
    }
    if let Some(e) = find_part(w, &|x| x.is::<gtk::Editable>() || x.is::<gtk::TextView>()) {
        let editable = e.dynamic_cast_ref::<gtk::Editable>().map_or_else(
            || {
                e.downcast_ref::<gtk::TextView>()
                    .is_some_and(|t| t.is_editable())
            },
            |e| e.is_editable(),
        );
        if editable {
            out.push("type");
        }
    }
    if two_state(w, false).is_some_and(|t| matches!(t, Two::Activate(_, "active"))) {
        out.extend(["toggle", "check", "uncheck"]);
    }
    if two_state(w, true).is_some() {
        out.extend(["expand", "collapse"]);
    }
    let selectable = item
        .as_ref()
        .is_some_and(|(c, _)| c.selection_mode() != gtk::SelectionMode::None)
        || list_row(w).is_some()
        || w.is::<gtk::ListBoxRow>()
        || w.is::<gtk::FlowBoxChild>()
        || find_part(w, &|x| {
            x.find_property("selected").is_some()
                && x.find_property("model").is_some()
                && x.find_property("expression").is_some()
        })
        .is_some();
    if selectable {
        out.extend(["select", "unselect"]);
    }
    if find_part(w, &|x| x.is::<gtk::SpinButton>() || x.is::<gtk::Range>()).is_some() {
        out.push("set_value");
    }
    if w.parent().and_then(|p| adjustments(&p)).is_some() {
        out.push("scroll_to");
    }
    if adjustments(w).is_some() {
        out.push("scroll");
    }
    if item
        .as_ref()
        .is_some_and(|(c, _)| c.property::<bool>("reorderable"))
    {
        out.push("drag");
    }
    out.push("action");
    out
}
