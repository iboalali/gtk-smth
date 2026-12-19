//! The commands: `hello`, `windows`, `tree`, `node`, `find`, `motion`, `wait` (and
//! `picture`, in `picture.rs`, and `act`, in `act.rs`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{glib, prelude::*};
use serde_json::{Map, Value, json};

use crate::format;
use crate::ids::{self, Lookup, id_of};
use crate::query::{self, Target};
use crate::settle;
use crate::tree::{self, Node, Options, Snapshot};

/// The protocol's version: it changes with the commands and replies.
pub const PROTOCOL: u32 = 1;

pub(crate) const QUIET_MS: u64 = 64;
const WAIT_TIMEOUT_MS: u64 = 10_000;
/// The longest `timeout_ms` a wait or an act takes: 10 minutes.
pub(crate) const MAX_TIMEOUT_MS: u64 = 600_000;

thread_local! {
    /// Whether the client whose request runs now is still connected (set around
    /// `dispatch`): a wait it started stops polling once it has gone.
    static CLIENT: RefCell<Option<Rc<Cell<bool>>>> = const { RefCell::new(None) };
}

/// Runs `f` with `connected` as the client of the requests it dispatches.
pub(crate) fn for_client<R>(connected: Option<&Rc<Cell<bool>>>, f: impl FnOnce() -> R) -> R {
    let before = CLIENT.with_borrow_mut(|c| std::mem::replace(c, connected.cloned()));
    let r = f();
    CLIENT.with_borrow_mut(|c| *c = before);
    r
}

/// The client of the request being dispatched (see `for_client`).
pub(crate) fn client() -> Option<Rc<Cell<bool>>> {
    CLIENT.with_borrow(|c| c.clone())
}

/// A request's `timeout_ms`, `default` if it has none, at most `MAX_TIMEOUT_MS`.
pub(crate) fn arg_timeout(r: &Value, default: u64) -> Result<u64, Error> {
    match arg_u64(r, "timeout_ms")? {
        None => Ok(default),
        Some(t) if t <= MAX_TIMEOUT_MS => Ok(t),
        Some(_) => Err(bad_request(format!(
            "`timeout_ms` is at most {MAX_TIMEOUT_MS} (10 minutes)"
        ))),
    }
}

/// A failed request.
pub struct Error {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    hint: Option<String>,
    /// Fields of the reply beside `error` (what a timed-out wait found).
    pub(crate) extra: Map<String, Value>,
}

pub(crate) fn error(code: &'static str, message: impl Into<String>) -> Error {
    Error {
        code,
        message: message.into(),
        hint: None,
        extra: Map::new(),
    }
}

impl Error {
    pub(crate) fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn to_json(&self) -> Value {
        let mut e = Map::new();
        e.insert("code".into(), json!(self.code));
        e.insert("message".into(), json!(self.message));
        if let Some(h) = &self.hint {
            e.insert("hint".into(), json!(h));
        }
        let mut reply = self.extra.clone();
        reply.insert("ok".into(), json!(false));
        reply.insert("error".into(), Value::Object(e));
        Value::Object(reply)
    }
}

pub fn bad_request(message: impl Into<String>) -> Error {
    error("bad-request", message)
}

pub(crate) type Done = Box<dyn FnOnce(Result<Map<String, Value>, Error>)>;

/// Runs `request` and calls `done` with its reply: at once, or later for `wait`.
pub fn dispatch(request: &Value, done: Done) {
    let Some(cmd) = request.get("cmd").and_then(Value::as_str) else {
        done(Err(bad_request("no `cmd`").hint(r#"{"id":1,"cmd":"tree"}"#)));
        return;
    };
    let result = match cmd {
        "hello" => hello(),
        "windows" => windows(request),
        "tree" => tree_cmd(request),
        "node" => node_cmd(request),
        "find" => find_cmd(request),
        "motion" => motion_cmd(request),
        "wait" => return wait(request, done),
        "picture" => return crate::picture::picture(request, done),
        "act" => return crate::act::act(request, done),
        "real" => return crate::real::status(request, done),
        other => Err(bad_request(format!("unknown command {other:?}"))
            .hint("hello, windows, tree, node, find, motion, wait, picture, act, real")),
    };
    done(result);
}

pub(crate) fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

pub(crate) fn arg_bool(r: &Value, k: &str) -> Result<bool, Error> {
    match r.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad_request(format!("`{k}` is true or false"))),
    }
}

pub(crate) fn arg_u64(r: &Value, k: &str) -> Result<Option<u64>, Error> {
    match r.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| bad_request(format!("`{k}` is a whole number"))),
    }
}

pub(crate) fn arg_str<'a>(r: &'a Value, k: &str) -> Result<Option<&'a str>, Error> {
    match r.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(bad_request(format!("`{k}` is a string"))),
    }
}

/// A target: an id as a number or a string, or a query.
pub(crate) fn arg_target(r: &Value, k: &str) -> Result<Option<Target>, Error> {
    match r.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .map(|id| Some(Target::Id(id)))
            .ok_or_else(|| bad_request(format!("`{k}` is an id or a query"))),
        Some(Value::String(s)) => query::parse(s).map(Some).map_err(|e| {
            bad_request(e)
                .hint(r#"an id (17) or a query: button "Open", list-item "17 *" > button"#)
        }),
        Some(_) => Err(bad_request(format!("`{k}` is an id or a query"))),
    }
}

fn toplevels() -> Vec<gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .filter(|w| w.is_mapped())
        .collect()
}

/// The window a request is about: its `window`, or the active window, else the newest.
pub(crate) fn window_of(r: &Value) -> Result<gtk::Window, Error> {
    if let Some(id) = arg_u64(r, "window")? {
        return match ids::lookup(id) {
            Lookup::Live(o) => o
                .downcast::<gtk::Window>()
                .map_err(|_| error("bad-request", format!("[{id}] isn't a window"))),
            Lookup::Gone => Err(error("gone", format!("window [{id}] is gone"))
                .hint("`windows` lists the open ones")),
            Lookup::Unknown => {
                Err(error("unknown", format!("no window [{id}]"))
                    .hint("`windows` lists the open ones"))
            }
        };
    }
    let all = toplevels();
    all.iter()
        .find(|w| w.is_active())
        .or_else(|| all.iter().max_by_key(|w| id_of(*w)))
        .cloned()
        .ok_or_else(|| error("not-found", "no window is open"))
}

fn window_line(w: &gtk::Window) -> (String, Value) {
    let scale = w.surface().map_or(w.scale_factor() as f64, |s| s.scale());
    let title = w.title().map(|t| t.to_string()).unwrap_or_default();
    let mut line = format!(
        "[{}] {} {}×{} scale {}",
        id_of(w),
        tree::quote(&title),
        w.width(),
        w.height(),
        tree::fmt_num(scale)
    );
    if w.is_active() {
        line.push_str(" active");
    }
    if w.is_modal() {
        line.push_str(" modal");
    }
    let (sx, sy) = w.surface_transform();
    let v = json!({
        "id": id_of(w), "title": title, "size": [w.width(), w.height()], "scale": scale,
        "active": w.is_active(), "modal": w.is_modal(), "surface_transform": [sx, sy],
    });
    (line, v)
}

fn hello() -> Result<Map<String, Value>, Error> {
    let app_id = gtk::gio::Application::default()
        .and_then(|a| a.application_id())
        .map(|s| s.to_string());
    let windows: Vec<String> = toplevels().iter().map(|w| window_line(w).0).collect();
    Ok(obj(json!({
        "protocol": PROTOCOL,
        "app_id": app_id,
        "pid": std::process::id(),
        "gtk": format!("{}.{}.{}", gtk::major_version(), gtk::minor_version(), gtk::micro_version()),
        "gtk_smth": env!("CARGO_PKG_VERSION"),
        "windows": windows,
        "real": crate::real::summary(),
        "session": private_session(),
    })))
}

/// The private session the app runs in (`demos/scripts/headless.sh`'s or a hidden session
/// of gtk-smth-mcp's: `SMTH_TEST_SESSION` naming its Wayland display), if it runs in one.
fn private_session() -> Option<String> {
    let session = std::env::var("SMTH_TEST_SESSION").ok()?;
    (!session.is_empty() && std::env::var("WAYLAND_DISPLAY").ok()? == session).then_some(session)
}

fn windows(r: &Value) -> Result<Map<String, Value>, Error> {
    let lines: Vec<(String, Value)> = toplevels().iter().map(window_line).collect();
    Ok(match arg_str(r, "format")? {
        Some("json") => {
            obj(json!({ "windows": lines.into_iter().map(|(_, v)| v).collect::<Vec<_>>() }))
        }
        None | Some("text") => obj(
            json!({ "windows": lines.into_iter().map(|(l, _)| l).collect::<Vec<_>>().join("\n") }),
        ),
        Some(f) => return Err(bad_request(format!("unknown format {f:?}")).hint("text or json")),
    })
}

/// The node `target` names in `snap`: exactly one.
pub(crate) fn resolve<'a>(snap: &'a Snapshot, target: &Target) -> Result<&'a Node, Error> {
    match target {
        Target::Id(id) => match snap.find_id(*id) {
            Some(n) => Ok(n),
            None => match ids::lookup(*id) {
                Lookup::Unknown => {
                    Err(error("unknown", format!("no node [{id}]")).hint("`find` or `tree` again"))
                }
                Lookup::Gone => {
                    Err(error("gone", format!("[{id}] is gone")).hint("`find` or `tree` again"))
                }
                Lookup::Live(_) => Err(error(
                    "not-found",
                    format!("[{id}] isn't in this window now (hidden, or in another window)"),
                )
                .hint("`find` or `tree` again")),
            },
        },
        Target::Query(segments) => {
            let mut found = query::find(snap, segments);
            // (Of several, the one input reaches: a dialog's "Close", not the window's
            // behind it.)
            if found.len() > 1 {
                let live: Vec<&Node> = found
                    .iter()
                    .copied()
                    .filter(|n| !n.states.contains(&"inert"))
                    .collect();
                if live.len() == 1 {
                    found = live;
                }
            }
            match found.len() {
                0 => Err(error("not-found", "nothing matches").hint("`tree` shows what there is")),
                1 => Ok(found[0]),
                n => {
                    let lines: Vec<String> = found
                        .iter()
                        .take(20)
                        .map(|m| format::line(snap, m))
                        .collect();
                    Err(error(
                        "ambiguous",
                        format!("{n} nodes match:\n{}", lines.join("\n")),
                    )
                    .hint("name one by its id, or add `parent >` to the query"))
                }
            }
        }
    }
}

fn tree_cmd(r: &Value) -> Result<Map<String, Value>, Error> {
    let window = window_of(r)?;
    let opts = Options {
        all: arg_bool(r, "all")?,
        offscreen: arg_bool(r, "offscreen")?,
        depth: arg_u64(r, "depth")?.map(|d| d as usize),
        inert: arg_bool(r, "inert")?,
    };
    let quiet = arg_u64(r, "quiet_ms")?.unwrap_or(QUIET_MS);
    let root = arg_target(r, "root")?;
    let format = arg_str(r, "format")?.unwrap_or("text");
    if !matches!(format, "text" | "json") {
        return Err(bad_request(format!("unknown format {format:?}")).hint("text or json"));
    }
    // With a root, the subtree is taken from the whole walk and cut to `depth` below it.
    let snap = tree::snapshot(
        &window,
        if root.is_some() {
            Options {
                depth: None,
                ..opts
            }
        } else {
            opts
        },
        quiet,
    );
    ids::prune();
    let node = match &root {
        Some(t) => Some(resolve(&snap, t)?),
        None => None,
    };
    let mut reply = Map::new();
    match (format, node, opts.depth) {
        ("json", n, _) => {
            reply = obj(format::json(&snap, n));
        }
        (_, Some(n), Some(d)) => {
            let mut out = String::new();
            fn go(snap: &Snapshot, n: &Node, depth: usize, max: usize, out: &mut String) {
                out.push_str(&"  ".repeat(depth));
                out.push_str(&format::line(snap, n));
                out.push('\n');
                if depth < max {
                    for c in &n.children {
                        go(snap, c, depth + 1, max, out);
                    }
                }
            }
            go(&snap, n, 0, d, &mut out);
            reply.insert("tree".into(), json!(out));
        }
        (_, n, _) => {
            reply.insert("tree".into(), json!(format::text(&snap, n)));
        }
    }
    reply.insert("settled".into(), json!(snap.settle.settled()));
    reply.insert("ms".into(), json!((snap.ms * 10.0).round() / 10.0));
    Ok(reply)
}

/// The pruned tree with what is off screen and what is inert: what queries and ids are
/// looked up in.
pub(crate) fn full(window: &gtk::Window) -> Snapshot {
    tree::snapshot(
        window,
        Options {
            all: false,
            offscreen: true,
            depth: None,
            inert: true,
        },
        QUIET_MS,
    )
}

/// Every node, none pruned (`tree` with `all`): where an id the pruned tree leaves out
/// (a plain box, a label its parent's name says) is found.
pub(crate) fn every(window: &gtk::Window) -> Snapshot {
    tree::snapshot(
        window,
        Options {
            all: true,
            offscreen: true,
            depth: None,
            inert: true,
        },
        QUIET_MS,
    )
}

/// The snapshot `target` is found in: the pruned one, or, for an id it leaves out that
/// is still a widget of this window, the whole tree (what `tree` with `all` shows).
pub(crate) fn snapshot_for(window: &gtk::Window, target: &Target) -> Snapshot {
    let snap = full(window);
    if let Target::Id(id) = target
        && snap.find_id(*id).is_none()
        && let Lookup::Live(o) = ids::lookup(*id)
        && in_window(&o, window)
    {
        return every(window);
    }
    snap
}

/// Whether `o` is a widget (or a canvas box's accessible) in `window` now.
fn in_window(o: &glib::Object, window: &gtk::Window) -> bool {
    match o.downcast_ref::<gtk::Widget>() {
        Some(w) => {
            w.root().as_ref().map(|r| r.upcast_ref::<gtk::Widget>()) == Some(window.upcast_ref())
        }
        None => true,
    }
}

fn node_cmd(r: &Value) -> Result<Map<String, Value>, Error> {
    let window = window_of(r)?;
    let target = arg_target(r, "target")?
        .ok_or_else(|| bad_request("`target` is missing").hint(r#"{"cmd":"node","target":17}"#))?;
    let snap = snapshot_for(&window, &target);
    let n = resolve(&snap, &target)?;
    let mut o = obj(format::node_json(&snap, n));
    o.remove("children");
    o.insert("line".into(), json!(format::line(&snap, n)));
    o.insert("type".into(), json!(n.object.type_().name()));
    o.insert(
        "children".into(),
        json!(n.children.iter().map(|c| c.id).collect::<Vec<_>>()),
    );
    if let Some(parent) = snap
        .flat()
        .into_iter()
        .find(|(m, _, _)| m.children.iter().any(|c| std::ptr::eq(c, n)))
        .map(|(p, _, _)| p.id)
    {
        o.insert("parent".into(), json!(parent));
    }
    let accessible = n.object.downcast_ref::<gtk::Accessible>();
    if let Some(a) = accessible {
        // GTK's own accessible attributes the name and description come from.
        let mut raw = Map::new();
        for (key, property) in [
            ("label", gtk::AccessibleProperty::Label),
            ("description", gtk::AccessibleProperty::Description),
        ] {
            if let Some(v) = crate::a11y::string_property(a, property) {
                raw.insert(key.into(), json!(v));
            }
        }
        let by_address = |addrs: Vec<usize>| -> Vec<Value> {
            addrs
                .iter()
                .map(|addr| {
                    snap.flat()
                        .into_iter()
                        .find(|(m, _, _)| m.object.as_ptr() as usize == *addr)
                        .map_or_else(|| json!(format!("0x{addr:x}")), |(m, _, _)| json!(m.id))
                })
                .collect()
        };
        for (key, relation) in [
            ("labelled_by", gtk::AccessibleRelation::LabelledBy),
            ("described_by", gtk::AccessibleRelation::DescribedBy),
        ] {
            if let Some(addrs) = crate::a11y::relation_addresses(a, relation) {
                raw.insert(key.into(), json!(by_address(addrs)));
            }
        }
        if let Some(d) = raw.get("description") {
            o.insert("description".into(), d.clone());
        }
        o.insert("accessible".into(), Value::Object(raw));
    }
    if let Some(w) = &n.widget {
        if let Some(id) = w
            .dynamic_cast_ref::<gtk::Buildable>()
            .and_then(|b| b.buildable_id())
        {
            o.insert("ui_id".into(), json!(id.as_str()));
        }
        let css: Vec<String> = w.css_classes().iter().map(|c| c.to_string()).collect();
        if !css.is_empty() {
            o.insert("css".into(), json!(css));
        }
        if let Some(t) = w.tooltip_text() {
            o.insert("tooltip".into(), json!(t.as_str()));
        }
        // What `act` can do with it, the actions its class installs, the action it runs
        // and its own shortcuts.
        o.insert("actions".into(), json!(crate::act::available(w)));
        let installed: Vec<String> = crate::act::class_actions(w)
            .into_iter()
            .map(|(n, t)| match t {
                Some(t) => format!("{n}({t})"),
                None => n,
            })
            .collect();
        if !installed.is_empty() {
            o.insert("widget_actions".into(), json!(installed));
        }
        if let Some(a) = w.dynamic_cast_ref::<gtk::Actionable>()
            && let Some(name) = a.action_name()
        {
            o.insert("action_name".into(), json!(name.as_str()));
            if let Some(t) = a.action_target_value() {
                o.insert("action_target".into(), json!(t.print(true).as_str()));
            }
        }
        let (shortcuts, n) = crate::keys::shortcuts_of(w, 40);
        if !shortcuts.is_empty() {
            o.insert("shortcuts".into(), json!(shortcuts));
            if n > shortcuts.len() {
                o.insert("shortcuts_more".into(), json!(n - shortcuts.len()));
            }
        }
        if let Some(f) = gtk_smth::introspect::widget_facts(w) {
            let mut s = Map::new();
            if let Some((selected, pos)) = f.item {
                s.insert(
                    "container_child".into(),
                    json!({ "selected": selected, "position": pos.map(|(p, n)| [p, n]) }),
                );
            }
            if let Some((item, position)) = &f.model_item {
                s.insert(
                    "model_item".into(),
                    json!({ "type": item.type_().name(), "position": position }),
                );
            }
            if f.recycled {
                s.insert("recycled".into(), json!(true));
            }
            if let Some((name, item)) = &f.shared_key {
                s.insert(
                    "shared_key".into(),
                    json!({ "name": name, "item": item.as_ref().map(id_of) }),
                );
            }
            if !f.bounds.is_empty() {
                s.insert(
                    "canvas_boxes".into(),
                    json!(
                        f.bounds
                            .iter()
                            .map(|b| id_of(&b.accessible))
                            .collect::<Vec<_>>()
                    ),
                );
            }
            o.insert("smth".into(), Value::Object(s));
        }
    }
    Ok(o)
}

fn find_cmd(r: &Value) -> Result<Map<String, Value>, Error> {
    let window = window_of(r)?;
    let q = arg_str(r, "query")?.ok_or_else(|| {
        bad_request("`query` is missing").hint(r#"{"cmd":"find","query":"button \"Open\""}"#)
    })?;
    let snap = full(&window);
    let found: Vec<&Node> = match query::parse(q).map_err(bad_request)? {
        Target::Id(id) => snap.find_id(id).into_iter().collect(),
        Target::Query(segments) => query::find(&snap, &segments),
    };
    Ok(obj(json!({
        "ids": found.iter().map(|n| n.id).collect::<Vec<_>>(),
        "lines": found.iter().map(|n| format::line(&snap, n)).collect::<Vec<_>>(),
    })))
}

fn motion_cmd(r: &Value) -> Result<Map<String, Value>, Error> {
    let window = window_of(r)?;
    let snap = full(&window);
    let mut o = Map::new();
    o.insert("moving".into(), json!(format::all_motions(&snap)));
    if arg_str(r, "format")? == Some("json") {
        o.insert("list".into(), json!(format::motions_json(&snap)));
    }
    o.insert("settled".into(), json!(snap.settle.settled()));
    o.insert("smth_idle".into(), json!(snap.settle.smth_idle));
    let blinking = settle::blinking(&window);
    if !blinking.is_empty() {
        o.insert(
            "blinking".into(),
            json!(
                blinking
                    .iter()
                    .map(|w| snap.shown_id(w.upcast_ref()).unwrap_or_else(|| id_of(w)))
                    .collect::<Vec<_>>()
            ),
        );
    }
    if let Some(ms) = snap.settle.since_caret_ms {
        o.insert("caret_frame_ms".into(), json!(ms.round()));
    }
    Ok(o)
}

/// What a `wait` waits for.
pub(crate) enum Until {
    Settled,
    SmthIdle,
    Node(&'static str, Target, Option<String>),
}

/// Checks a wait's condition once: `Ok(Some(line))` when met (the node's line, if any).
fn check(window: &gtk::Window, until: &Until, quiet: u64) -> Result<Option<Option<String>>, Error> {
    match until {
        Until::Settled => Ok(settle::state(window, quiet).settled().then_some(None)),
        Until::SmthIdle => {
            let s = settle::state(window, quiet);
            Ok((s.smth_idle && s.stock.is_empty()).then_some(None))
        }
        Until::Node(what, target, value) => {
            // An id whose widget was destroyed, or taken out of the window (rebuilt as
            // a new widget), can't come back: `gone` at once (`absent` is met).
            if let Target::Id(id) = target {
                let gone = match ids::lookup(*id) {
                    Lookup::Gone => true,
                    Lookup::Live(o) => !in_window(&o, window),
                    Lookup::Unknown => false,
                };
                if gone {
                    if *what == "absent" {
                        return Ok(Some(None));
                    }
                    return Err(error(
                        "gone",
                        format!("[{id}] is gone: its widget was destroyed or taken out of the window (rebuilt as a new one?)"),
                    )
                    .hint("`find` the new node and wait on it"));
                }
            }
            let snap = snapshot_for(window, target);
            let found = match target {
                Target::Id(id) => snap.find_id(*id).into_iter().collect::<Vec<_>>(),
                Target::Query(segments) => query::find(&snap, segments),
            };
            if *what == "absent" {
                return Ok(found.is_empty().then_some(None));
            }
            if found.len() > 1 {
                let lines: Vec<String> = found
                    .iter()
                    .take(20)
                    .map(|m| format::line(&snap, m))
                    .collect();
                return Err(error(
                    "ambiguous",
                    format!("{} nodes match:\n{}", found.len(), lines.join("\n")),
                )
                .hint("name one by its id, or add `parent >` to the query"));
            }
            let Some(n) = found.first() else {
                return Ok(None);
            };
            let has = |s: &str| n.states.contains(&s);
            let met = match *what {
                "present" => true,
                "visible" => !has("offscreen"),
                "enabled" => !has("disabled"),
                "focused" => has("focused"),
                "selected" => has("selected"),
                "checked" => has("checked") || has("pressed"),
                "text" => {
                    let pattern = value.as_deref().unwrap_or("");
                    let text = n
                        .values
                        .iter()
                        .find(|(k, _)| *k == "text")
                        .map_or(n.name.as_str(), |(_, v)| v.as_str());
                    query::glob(pattern, text)
                }
                _ => unreachable!(),
            };
            Ok(met.then(|| Some(format::line(&snap, n))))
        }
    }
}

/// What still moves or paints, for a wait that ran out.
pub(crate) fn still(window: &gtk::Window, quiet: u64) -> (settle::State, Vec<String>) {
    let snap = full(window);
    let s = settle::state(window, quiet);
    let mut out = format::all_motions(&snap);
    out.extend(s.stock.iter().cloned());
    if s.since_paint_ms < quiet as f64 {
        out.push(format!(
            "frames: the last one {} ms ago",
            s.since_paint_ms.round()
        ));
    }
    (s, out)
}

/// How a wait ended.
pub(crate) enum WaitEnd {
    /// Met, with the node's line for a node's condition.
    Met(Option<String>),
    /// Not met in time: the `timeout` error, with what still moves in its `extra`.
    Timeout(Error),
    Failed(Error),
}

/// Waits until `until` holds in `window`, checking at once, then after every chance it
/// can have changed (no fixed sleeps): right when the window can have been quiet long
/// enough, every 16 ms while something moves, every 50 ms for a node's condition. It
/// stops (failed) once the client that asked for it is gone (`client`).
pub(crate) fn wait_until(
    window: &gtk::Window,
    until: Until,
    quiet: u64,
    timeout: u64,
    on_end: Box<dyn FnOnce(WaitEnd)>,
) {
    let start = Instant::now();
    match check(window, &until, quiet) {
        Err(e) => return on_end(WaitEnd::Failed(e)),
        Ok(Some(line)) => return on_end(WaitEnd::Met(line)),
        Ok(None) => {}
    }
    fn next_delay(window: &gtk::Window, until: &Until, quiet: u64) -> Duration {
        match until {
            Until::Settled => {
                let s = settle::state(window, quiet);
                if s.smth_idle && s.stock.is_empty() {
                    Duration::from_millis(
                        ((quiet as f64 - s.since_paint_ms).ceil().max(1.0) as u64).min(50),
                    )
                } else {
                    Duration::from_millis(16)
                }
            }
            Until::SmthIdle => Duration::from_millis(16),
            Until::Node(..) => Duration::from_millis(50),
        }
    }
    type OnEnd = Rc<RefCell<Option<Box<dyn FnOnce(WaitEnd)>>>>;
    fn end(on_end: &OnEnd, e: WaitEnd) {
        if let Some(f) = on_end.borrow_mut().take() {
            f(e);
        }
    }
    fn schedule(
        window: glib::WeakRef<gtk::Window>,
        until: Rc<Until>,
        quiet: u64,
        timeout: u64,
        start: Instant,
        on_end: OnEnd,
        client: Option<Rc<Cell<bool>>>,
    ) {
        if client.as_ref().is_some_and(|c| !c.get()) {
            return end(
                &on_end,
                WaitEnd::Failed(error("gone", "the client went away while waiting")),
            );
        }
        let Some(w) = window.upgrade() else {
            return end(
                &on_end,
                WaitEnd::Failed(error("gone", "the window closed while waiting")),
            );
        };
        let delay = next_delay(&w, &until, quiet);
        glib::timeout_add_local_once(delay, move || {
            let Some(w) = window.upgrade() else {
                return end(
                    &on_end,
                    WaitEnd::Failed(error("gone", "the window closed while waiting")),
                );
            };
            match check(&w, &until, quiet) {
                Err(e) => end(&on_end, WaitEnd::Failed(e)),
                Ok(Some(line)) => end(&on_end, WaitEnd::Met(line)),
                Ok(None) if start.elapsed() >= Duration::from_millis(timeout) => {
                    let (s, what) = still(&w, quiet);
                    let painting = s.smth_idle && s.stock.is_empty();
                    let mut e = error(
                        "timeout",
                        format!(
                            "not met after {timeout} ms; still: {}",
                            if what.is_empty() {
                                "nothing seen".into()
                            } else {
                                what.join("; ")
                            }
                        ),
                    );
                    if painting && matches!(*until, Until::Settled) {
                        e = e.hint("frames keep coming with nothing of gtk-smth moving: a spinner, a focused text box's caret (it blinks for 10 s; the `quiet` option of GTK_SMTH_AGENT stops it) or another animation; `until: \"smth-idle\"` waits for gtk-smth alone");
                    }
                    e.extra.insert("settled".into(), json!(false));
                    e.extra.insert("smth_idle".into(), json!(s.smth_idle));
                    e.extra.insert("still".into(), json!(what));
                    end(&on_end, WaitEnd::Timeout(e));
                }
                Ok(None) => schedule(window, until, quiet, timeout, start, on_end, client),
            }
        });
    }
    schedule(
        window.downgrade(),
        Rc::new(until),
        quiet,
        timeout,
        start,
        Rc::new(RefCell::new(Some(on_end))),
        client(),
    );
}

/// A wait's condition: `until`, with its target and value (named `target_key` and
/// `value_key` in the request, for the error).
pub(crate) fn parse_until(
    until: &str,
    target: Option<Target>,
    value: Option<String>,
    target_key: &str,
    value_key: &str,
) -> Result<Until, Error> {
    Ok(match until {
        "settled" => Until::Settled,
        "smth-idle" => Until::SmthIdle,
        w @ ("present" | "absent" | "visible" | "enabled" | "focused" | "selected" | "checked"
        | "text") => {
            let what: &'static str = match w {
                "present" => "present",
                "absent" => "absent",
                "visible" => "visible",
                "enabled" => "enabled",
                "focused" => "focused",
                "selected" => "selected",
                "checked" => "checked",
                _ => "text",
            };
            let target =
                target.ok_or_else(|| bad_request(format!("`until: {w}` needs `{target_key}`")))?;
            if what == "text" && value.is_none() {
                return Err(bad_request(format!("`until: text` needs `{value_key}`")));
            }
            Until::Node(what, target, value)
        }
        other => {
            return Err(bad_request(format!("unknown `until` {other:?}")).hint(
                "settled, smth-idle, present, absent, visible, enabled, focused, selected, checked, text",
            ));
        }
    })
}

fn wait(r: &Value, done: Done) {
    let parsed = (|| -> Result<(gtk::Window, Until, u64, u64), Error> {
        let window = window_of(r)?;
        let quiet = arg_u64(r, "quiet_ms")?.unwrap_or(QUIET_MS);
        let timeout = arg_timeout(r, WAIT_TIMEOUT_MS)?;
        let until = parse_until(
            arg_str(r, "until")?.unwrap_or("settled"),
            arg_target(r, "target")?,
            arg_str(r, "value")?.map(str::to_string),
            "target",
            "value",
        )?;
        Ok((window, until, quiet, timeout))
    })();
    let (window, until, quiet, timeout) = match parsed {
        Ok(p) => p,
        Err(e) => return done(Err(e)),
    };
    let start = Instant::now();
    wait_until(
        &window,
        until,
        quiet,
        timeout,
        Box::new(move |end| match end {
            WaitEnd::Met(line) => {
                let mut o = Map::new();
                o.insert("ms".into(), json!(start.elapsed().as_millis() as u64));
                if let Some(l) = line {
                    o.insert("line".into(), json!(l));
                }
                done(Ok(o))
            }
            WaitEnd::Timeout(e) | WaitEnd::Failed(e) => done(Err(e)),
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeouts_have_a_cap() {
        assert_eq!(arg_timeout(&json!({}), 5).ok(), Some(5));
        assert_eq!(
            arg_timeout(&json!({"timeout_ms": MAX_TIMEOUT_MS}), 5).ok(),
            Some(MAX_TIMEOUT_MS)
        );
        let e = arg_timeout(&json!({"timeout_ms": u64::MAX}), 5)
            .err()
            .expect("refused");
        assert!(e.message.contains("at most"), "{}", e.message);
    }

    /// A wait whose client has gone stops at its next check instead of polling on until
    /// its timeout.
    #[test]
    fn a_wait_stops_when_its_client_goes() {
        crate::on_gtk::on_gtk(|| {
            let window = gtk::Window::builder()
                .default_width(200)
                .default_height(100)
                .build();
            window.present();
            let target = crate::query::parse(r#"button "never there""#).unwrap();
            let until = parse_until("present", Some(target), None, "target", "value")
                .ok()
                .unwrap();
            let connected = Rc::new(Cell::new(true));
            let ended: Rc<RefCell<Option<String>>> = Rc::default();
            let e = ended.clone();
            for_client(Some(&connected), || {
                wait_until(
                    &window,
                    until,
                    QUIET_MS,
                    MAX_TIMEOUT_MS,
                    Box::new(move |end| {
                        e.replace(Some(match end {
                            WaitEnd::Met(_) => "met".into(),
                            WaitEnd::Timeout(e) | WaitEnd::Failed(e) => e.code.into(),
                        }));
                    }),
                )
            });
            let run = |ms: u64| {
                let end = Instant::now() + Duration::from_millis(ms);
                while Instant::now() < end && ended.borrow().is_none() {
                    glib::MainContext::default().iteration(false);
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            run(200);
            assert_eq!(
                *ended.borrow(),
                None,
                "still waiting while the client is there"
            );
            connected.set(false);
            run(1000);
            assert_eq!(ended.borrow().as_deref(), Some("gone"));
            window.destroy();
        });
    }
}
