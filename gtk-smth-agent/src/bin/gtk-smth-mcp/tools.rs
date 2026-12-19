//! The tools: their schemas, and each call turned into a request to the app's socket and
//! its reply into MCP content (text, and an image for pictures).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::apps::{Apps, CallError};
use crate::hidden;

/// What the server tells a client about itself (`instructions`): the loop and the
/// token tips, once, instead of in every tool's description.
pub const INSTRUCTIONS: &str = "\
Reads and drives the open windows of gtk-smth apps (GTK 4) through each app's agent \
socket. Only debug builds started with GTK_SMTH_AGENT set answer.
Loop: read with smth_find or smth_tree, act by id with smth_act, then read the diff it \
returns: the action has already waited until the window settled, so most steps need no \
smth_wait and no new tree. Ids stay the same while widgets move or rows scroll.
Settled means nothing moves or paints (a blinking caret doesn't count); it can't see \
work the app still does out of sight (a network reply, a load, a timer): when a result \
comes later, give smth_act `until` (smth_wait's conditions, e.g. until=present with \
until_target) or smth_wait until=present on what should appear, not settled.
A modal dialog, a modal window or an open popover blocks what is behind it: those nodes \
are left out of the tree (inert=true lists them) and acts on them are refused; act \
inside it. A `warning` in an act's reply says the app may have done something else for \
a real user (its own key handling).
Real input (smth_act real=true) uses the system's pointer, keyboard and touchscreen, as a \
hand would. Prefer it when the app handles the input itself: a canvas or custom gesture \
(needs-real-input), a key the app's own key controller takes (a `warning` said so), drag \
and drop out of a container, right clicks, double clicks, long presses, touch and \
touchpad gestures, typing through the input method; and to check what a user gets. \
Otherwise act in the app (the default): faster, and it doesn't need the pointer. For \
real input, prefer starting the app with smth_launch session=hidden when it needn't be \
the owner's own window: a private invisible session of its own with the owner's look, \
no dialog, and the owner's pointer, keyboard and focus untouched (size, scale; it ends \
with the app). On the owner's desktop the first real action asks the owner to approve in \
the system's dialog; smth_apps real=check says whether real input works and why not.
Save tokens: smth_find before smth_tree; smth_tree with root and depth; the act diff \
instead of a new tree; smth_picture only when the look matters, with max_side (800 is \
plenty to read a layout).
Apps: with one running it is attached by itself; smth_apps lists several and attaches \
one; every tool takes `app` to pick another; smth_launch starts a program with the \
agent on.";

fn app_props() -> Value {
    json!({
        "app": {"type": "string", "description": "App id (or its last part), pid or socket path. Default: the current app"},
        "window": {"type": "integer", "description": "Window id. Default: the active window"},
    })
}

const TARGET: &str = "Node: an id (17) or a query: button \"Open\", \"Open\", list-item \"Row 1*\" (glob), list-item \"Row 1*\" > button \"Open\" (inside), [22] > button";

fn target() -> Value {
    json!({"type": ["integer", "string"], "description": TARGET})
}

fn with_app(mut props: Value) -> Value {
    if let (Value::Object(p), Value::Object(a)) = (&mut props, app_props()) {
        p.extend(a);
    }
    props
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    props: Value,
    required: &[&str],
    read_only: bool,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": {
            "title": title,
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "idempotentHint": read_only,
            "openWorldHint": false,
        },
    })
}

/// Every action of the agent's `act`.
pub const ACTIONS: [&str; 21] = [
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

/// The tools, in a fixed order.
pub fn list() -> Vec<Value> {
    vec![
        tool(
            "smth_apps",
            "gtk-smth apps",
            "List running gtk-smth apps with the agent on: app id, pid, socket, how real input goes, windows; * marks the current one. `attach` makes an app current; `stop` ends one smth_launch started; `real` checks real input on the current app.",
            json!({
                "attach": {"type": "string", "description": "App id (or its last part), pid or socket path to make current"},
                "stop": {"type": "string", "description": "An app smth_launch started, to stop"},
                "real": {"type": "string", "enum": ["check", "start"], "description": "check: whether real input works in the current app, and why not; start: also open it now (on a desktop the owner approves in the system's dialog)"},
            }),
            &[],
            false,
        ),
        tool(
            "smth_launch",
            "Launch a gtk-smth app",
            "Start exactly `command` (no shell) with GTK_SMTH_AGENT set to a fresh socket, wait until it listens and make it the current app. Only debug builds of apps that call gtk_smth_agent::start() answer. Stopped when this server ends. session=hidden: in a private, invisible GNOME session of its own with the owner's look, where real input needs no dialog and never touches the owner's pointer or keyboard; it ends with the app.",
            json!({
                "command": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Program and arguments, e.g. [\"target/debug/long-list\"]"},
                "session": {"type": "string", "enum": ["current", "hidden"], "description": "current (default): the session this server runs in; hidden: a private invisible one of its own"},
                "size": {"type": "string", "description": "hidden: the monitor in logical pixels, WIDTHxHEIGHT. Default 1280x800"},
                "scale": {"type": "number", "minimum": 1, "maximum": 4, "description": "hidden: the monitor's scale (1, 1.25, 1.5, 2, …). Default 1"},
                "view": {"type": "boolean", "description": "hidden: also show the session in a viewer window on the owner's desktop (needs mutter-devkit; the viewer's window sets the size and scale)"},
                "env": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Extra environment variables. hidden: those of the session's isolation (XDG_*, DBUS_*, HOME, displays, …) are refused"},
                "quiet": {"type": "boolean", "description": "Stop the text caret blinking so windows settle sooner (for tests). Default false"},
                "timeout_ms": {"type": "integer", "minimum": 1, "description": "How long to wait for the socket. Default 30000"},
            }),
            &["command"],
            false,
        ),
        tool(
            "smth_tree",
            "Widget tree",
            "The window as a compact tree, one line per node: [id] role \"name\" @x,y w×h, states, values, ~motion → where it lands. The header says whether the window has settled. Pruned to what matters.",
            with_app(json!({
                "root": target(),
                "depth": {"type": "integer", "minimum": 0, "description": "Levels below root to show"},
                "all": {"type": "boolean", "description": "Keep nodes pruned by default"},
                "offscreen": {"type": "boolean", "description": "Keep nodes scrolled out of view, marked offscreen"},
                "inert": {"type": "boolean", "description": "Keep nodes behind a modal dialog or popover, marked inert"},
                "format": {"type": "string", "enum": ["text", "json"], "description": "Default text; json is far larger"},
            })),
            &[],
            true,
        ),
        tool(
            "smth_find",
            "Find nodes",
            "The tree lines of the nodes a query matches (cheaper than a whole tree).",
            with_app(json!({
                "query": {"type": "string", "description": TARGET},
            })),
            &["query"],
            true,
        ),
        tool(
            "smth_node",
            "One node in full",
            "Every fact of one node as JSON: type, CSS classes, name and where it came from, states, value, box, the actions it takes, its shortcuts.",
            with_app(json!({"target": target()})),
            &["target"],
            true,
        ),
        tool(
            "smth_wait",
            "Wait",
            "Wait until the window has settled (nothing moves or paints) or a node reaches a state. smth_act already waits for settled; use this for what comes later (a timer, a reply).",
            with_app(json!({
                "until": {"type": "string", "enum": ["settled", "smth-idle", "present", "absent", "visible", "enabled", "focused", "selected", "checked", "text"], "description": "Default settled; the others need target"},
                "target": target(),
                "value": {"type": "string", "description": "The text, for until=text"},
                "timeout_ms": {"type": "integer", "minimum": 0, "maximum": 600000, "description": "Default 10000"},
                "quiet_ms": {"type": "integer", "minimum": 0, "description": "Paint-free time that counts as settled. Default 64"},
            })),
            &[],
            true,
        ),
        tool(
            "smth_picture",
            "Picture of the window",
            "The window as the app draws it (PNG, open popovers included), with numbered magenta marks matching tree ids on what can be acted on; the marks' boxes come as text. An image costs far more tokens than the tree.",
            with_app(json!({
                "max_side": {"type": "integer", "minimum": 16, "description": "Longest side in pixels, scaling down to fit"},
                "scale": {"type": ["number", "string"], "description": "Image pixels per window pixel, default 1; \"device\" for the screen's"},
                "clip": target(),
                "marks": {"type": "boolean", "description": "Default true"},
                "ids": {"type": "array", "items": {"type": "integer"}, "description": "Mark these ids instead"},
                "tree": {"type": "boolean", "description": "Add the marked nodes' tree lines"},
            })),
            &[],
            true,
        ),
        tool(
            "smth_act",
            "Act on a node",
            "Do what a user would, inside the app, then wait until the window settles and return the change as a diff of tree lines (- gone, + new, ~ changed). Actions: click, activate, focus; type (text, replace); key (key: \"Escape\", \"ctrl+a Delete\", \"shift+Tab\"; to the focus, or target focused first); toggle, check, uncheck (on); expand, collapse; select, unselect (option or index for a drop-down; extend); set_value (value); scroll_to; scroll (dx, dy); drag (to; steps; drop) reorders inside an animated container; action (name like \"win.save\", param; target optional). Disabled and inert targets are refused. until: wait for a later change first. real=true: with the real pointer, keyboard or touchscreen (click with button, count; scroll with wheel; drag anywhere, outside the window too; select with from, to: a rubber band; and only real: long_press, hover, tap, swipe).",
            with_app(json!({
                "action": {"type": "string", "enum": ACTIONS},
                "target": target(),
                "real": {"type": "boolean", "description": "Real input instead of acting in the app. Default false (long_press, hover, tap, swipe are always real)"},
                "at": {"type": "object", "description": "real: the point in the target's box, {\"x\":…,\"y\":…} from its top left. Default its centre"},
                "button": {"type": "string", "enum": ["left", "right", "middle"], "description": "real click: the button. Default left"},
                "count": {"type": "integer", "minimum": 1, "maximum": 3, "description": "real click: 2 is a double click"},
                "ms": {"type": "integer", "minimum": 0, "description": "long_press, hover, swipe: how long"},
                "source": {"type": "string", "enum": ["mouse", "touch", "touchpad"], "description": "long_press: touch; swipe: touch (default) or touchpad"},
                "wheel": {"type": "boolean", "description": "real scroll: dx, dy are wheel clicks"},
                "from": {"type": "object", "description": "select: a rubber band from this window point to `to`"},
                "to_at": {"type": "object", "description": "real drag: the point in the `to` node's box"},
                "hold_ms": {"type": "integer", "minimum": 0, "description": "real drag: hold before moving"},
                "release_ms": {"type": "integer", "minimum": 0, "description": "swipe: rest before lifting"},
                "text": {"type": "string", "description": "type: the text"},
                "replace": {"type": "boolean", "description": "type: replace the whole text"},
                "key": {"type": "string", "description": "key: one key or several, space-separated"},
                "on": {"type": "boolean", "description": "toggle: set instead of flip"},
                "option": {"type": "string", "description": "select: a drop-down's option by its text"},
                "index": {"type": "integer", "minimum": 0, "description": "select: a drop-down's option by position"},
                "extend": {"type": "boolean", "description": "select: add to the selection"},
                "value": {"type": "number", "description": "set_value: the value"},
                "dx": {"type": "number", "description": "scroll, swipe: pixels"},
                "dy": {"type": "number", "description": "scroll, swipe: pixels"},
                "to": {"description": "drag: a node (id or query) of the same container (real: any node), or {\"x\":…,\"y\":…} in the window; select: a rubber band's end"},
                "steps": {"type": "integer", "minimum": 1, "description": "drag: frames, default 12"},
                "drop": {"type": "boolean", "description": "drag: false cancels like Escape. Default true"},
                "name": {"type": "string", "description": "action: the action's name"},
                "param": {"description": "action: its parameter"},
                "settle": {"type": "boolean", "description": "Wait until settled before answering. Default true"},
                "result": {"type": "string", "enum": ["diff", "tree", "picture", "none"], "description": "What to return after. Default diff"},
                "picture": {"type": "object", "description": "result=picture: smth_picture's options, e.g. {\"max_side\":800}"},
                "until": {"type": "string", "enum": ["present", "absent", "visible", "enabled", "focused", "selected", "checked", "text"], "description": "Wait for this (as smth_wait) before settling and the diff: a change that comes later"},
                "until_target": {"type": ["integer", "string"], "description": "until's node, an id or query. Default: target"},
                "until_value": {"type": "string", "description": "The text, for until=text"},
                "timeout_ms": {"type": "integer", "minimum": 0, "maximum": 600000, "description": "Longest wait, until and settle. Default 5000"},
                "quiet_ms": {"type": "integer", "minimum": 0, "description": "Paint-free time that counts as settled. Default 64"},
            })),
            &["action"],
            false,
        ),
    ]
}

/// A tool's result: its content, and whether it failed (`isError`).
pub struct Outcome {
    pub content: Vec<Value>,
    pub is_error: bool,
}

impl Outcome {
    fn text(text: impl Into<String>) -> Outcome {
        Outcome {
            content: vec![json!({"type": "text", "text": text.into()})],
            is_error: false,
        }
    }

    fn error(text: impl Into<String>) -> Outcome {
        Outcome {
            content: vec![json!({"type": "text", "text": text.into()})],
            is_error: true,
        }
    }
}

/// `Err(Outcome)` for an argument that is wrong (a tool error, so the model can fix it).
type Args<'a> = &'a Map<String, Value>;

fn string<'a>(a: Args<'a>, k: &str) -> Result<Option<&'a str>, Outcome> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(Outcome::error(format!("`{k}` is a string"))),
    }
}

/// Runs a tool. `None`: no such tool (a protocol error).
pub fn call(apps: &Arc<Mutex<Apps>>, name: &str, args: &Map<String, Value>) -> Option<Outcome> {
    let result = match name {
        "smth_apps" => apps_tool(apps, args),
        "smth_launch" => launch(apps, args),
        "smth_tree" => relay(
            apps,
            args,
            "tree",
            &["root", "depth", "all", "offscreen", "inert", "format"],
            &[],
        ),
        "smth_find" => relay(apps, args, "find", &["query"], &["query"]),
        "smth_node" => relay(apps, args, "node", &["target"], &["target"]),
        "smth_wait" => relay(
            apps,
            args,
            "wait",
            &["until", "target", "value", "timeout_ms", "quiet_ms"],
            &[],
        ),
        "smth_picture" => relay(
            apps,
            args,
            "picture",
            &["max_side", "scale", "clip", "marks", "ids", "tree"],
            &[],
        ),
        "smth_act" => relay(
            apps,
            args,
            "act",
            &[
                "action",
                "target",
                "real",
                "at",
                "button",
                "count",
                "ms",
                "source",
                "wheel",
                "from",
                "to_at",
                "hold_ms",
                "release_ms",
                "text",
                "replace",
                "key",
                "on",
                "option",
                "index",
                "extend",
                "value",
                "dx",
                "dy",
                "to",
                "steps",
                "drop",
                "name",
                "param",
                "settle",
                "result",
                "picture",
                "until",
                "until_target",
                "until_value",
                "timeout_ms",
                "quiet_ms",
            ],
            &["action"],
        ),
        _ => return None,
    };
    Some(result.unwrap_or_else(|e| e))
}

fn known(args: Args, allowed: &[&str]) -> Result<(), Outcome> {
    for k in args.keys() {
        if !allowed.contains(&k.as_str()) && k != "app" && k != "window" {
            return Err(Outcome::error(format!(
                "unknown argument `{k}`; this tool takes: {}",
                allowed.join(", ")
            )));
        }
    }
    Ok(())
}

fn apps_tool(apps: &Arc<Mutex<Apps>>, args: Args) -> Result<Outcome, Outcome> {
    for k in args.keys() {
        if k != "attach" && k != "stop" && k != "real" {
            return Err(Outcome::error(format!(
                "unknown argument `{k}`; this tool takes: attach, stop, real"
            )));
        }
    }
    let attach = string(args, "attach")?;
    let stop = string(args, "stop")?;
    let real = match string(args, "real")? {
        None => None,
        Some("check") => Some(false),
        Some("start") => Some(true),
        Some(o) => {
            return Err(Outcome::error(format!(
                "`real` is check or start, not {o:?}"
            )));
        }
    };
    let mut out = apps
        .lock()
        .unwrap()
        .list(attach, stop)
        .map_err(Outcome::error)?;
    if let Some(start) = real {
        // (Starting may wait for the owner's approval in the portal's dialog.)
        let timeout = Duration::from_secs(if start { 240 } else { 30 });
        let (conn, label) = apps.lock().unwrap().conn(None).map_err(Outcome::error)?;
        let reply = conn
            .call(json!({"cmd": "real", "start": start}), timeout)
            .map_err(|_| Outcome::error(format!("{label} didn't answer `real`")))?;
        out.push_str(&format!("\nreal input in {label}: {}", real_line(&reply)));
    }
    Ok(Outcome::text(out))
}

/// The `real` reply in a line: available or why not, the way, the state.
fn real_line(r: &Value) -> String {
    let mut parts = Vec::new();
    if r["available"] == json!(true) {
        parts.push("available".to_string());
    } else {
        parts.push(format!(
            "not available: {}",
            r["reason"]
                .as_str()
                .or(r["error"]["message"].as_str())
                .unwrap_or("?")
        ));
    }
    for k in ["backend", "state"] {
        if let Some(v) = r[k].as_str() {
            parts.push(format!("{k} {v}"));
        }
    }
    if let Some(b) = r["approved_before"].as_bool() {
        parts.push(if b {
            "approved before".into()
        } else {
            "not approved yet".into()
        });
    }
    for k in ["note", "start_error", "stream_error"] {
        if let Some(v) = r[k].as_str() {
            parts.push(v.to_string());
        }
    }
    parts.join("; ")
}

fn launch(apps: &Arc<Mutex<Apps>>, args: Args) -> Result<Outcome, Outcome> {
    const TAKES: [&str; 8] = [
        "command",
        "env",
        "quiet",
        "timeout_ms",
        "session",
        "size",
        "scale",
        "view",
    ];
    for k in args.keys() {
        if !TAKES.contains(&k.as_str()) {
            return Err(Outcome::error(format!(
                "unknown argument `{k}`; this tool takes: {}",
                TAKES.join(", ")
            )));
        }
    }
    let command: Vec<String> = match args.get("command") {
        Some(Value::Array(a)) if !a.is_empty() && a.iter().all(Value::is_string) => {
            a.iter().map(|v| v.as_str().unwrap().to_string()).collect()
        }
        Some(Value::String(_)) => {
            return Err(Outcome::error(
                "`command` is an array: the program, then each argument (no shell)",
            ));
        }
        _ => return Err(Outcome::error("`command` is a non-empty array of strings")),
    };
    let env: Vec<(String, String)> = match args.get("env") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(o)) => o
            .iter()
            .map(|(k, v)| match v {
                Value::String(s) => Ok((k.clone(), s.clone())),
                _ => Err(Outcome::error(format!("`env.{k}` is a string"))),
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(Outcome::error("`env` is an object of strings")),
    };
    let quiet = match args.get("quiet") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(Outcome::error("`quiet` is true or false")),
    };
    let timeout = match args.get("timeout_ms") {
        None | Some(Value::Null) => 30_000,
        Some(v) => v
            .as_u64()
            .filter(|&t| t > 0)
            .ok_or_else(|| Outcome::error("`timeout_ms` is a whole number of milliseconds"))?,
    };
    let hidden = match string(args, "session")? {
        None | Some("current") => None,
        Some("hidden") => Some(hidden_spec(args)?),
        Some(o) => {
            return Err(Outcome::error(format!(
                "`session` is current or hidden, not {o:?}"
            )));
        }
    };
    if hidden.is_some()
        && let Some((k, _)) = env.iter().find(|(k, _)| hidden::breaks_isolation(k))
    {
        return Err(Outcome::error(format!(
            "`env.{k}` would undo the hidden session's isolation (its bus, displays, \
             settings and directories are its own); leave it out. Refused in a hidden \
             session: SMTH_HEADLESS_*, XDG_*, DBUS_*, GSETTINGS_*, HOME, DISPLAY, \
             WAYLAND_DISPLAY, WAYLAND_SOCKET, XAUTHORITY, AT_SPI_BUS_ADDRESS, DCONF_PROFILE, \
             PIPEWIRE_RUNTIME_DIR, GDK_BACKEND, SMTH_TEST_SESSION, GTK_SMTH_AGENT"
        )));
    }
    if let Some((k, _)) = env
        .iter()
        .find(|(k, _)| k.is_empty() || k.contains(['=', '\0']))
    {
        return Err(Outcome::error(format!(
            "`env` has a name that can't be a variable's: {k:?}"
        )));
    }
    if hidden.is_none() {
        for k in ["size", "scale", "view"] {
            if args.get(k).is_some_and(|v| !v.is_null()) {
                return Err(Outcome::error(format!(
                    "`{k}` is for a hidden session (session=hidden)"
                )));
            }
        }
    }
    apps.lock()
        .unwrap()
        .launch(
            &command,
            &env,
            quiet,
            Duration::from_millis(timeout),
            hidden.as_ref(),
        )
        .map(Outcome::text)
        .map_err(Outcome::error)
}

/// A hidden session's `size`, `scale` and `view`.
fn hidden_spec(args: Args) -> Result<hidden::Spec, Outcome> {
    let mut spec = hidden::Spec::default();
    if let Some(size) = string(args, "size")? {
        spec.size = hidden::parse_size(size).map_err(Outcome::error)?;
    }
    match args.get("scale") {
        None | Some(Value::Null) => {}
        Some(v) => {
            let s = v
                .as_f64()
                .ok_or_else(|| Outcome::error("`scale` is a number"))?;
            spec.scale = hidden::check_scale(s).map_err(Outcome::error)?;
        }
    }
    spec.view = match args.get("view") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(Outcome::error("`view` is true or false")),
    };
    if spec.view && (args.get("size").is_some() || args.get("scale").is_some()) {
        return Err(Outcome::error(
            "with `view` the viewer's window sets the size and scale; leave them out",
        ));
    }
    Ok(spec)
}

/// Sends `cmd` with the tool's arguments to the app and turns the reply into content.
fn relay(
    apps: &Arc<Mutex<Apps>>,
    args: Args,
    cmd: &str,
    allowed: &[&str],
    required: &[&str],
) -> Result<Outcome, Outcome> {
    known(args, allowed)?;
    for r in required {
        if args.get(*r).is_none_or(Value::is_null) {
            return Err(Outcome::error(format!("`{r}` is missing")));
        }
    }
    let app = string(args, "app")?;
    let mut request = Map::new();
    request.insert("cmd".into(), json!(cmd));
    for (k, v) in args {
        if k != "app" && !v.is_null() {
            request.insert(k.clone(), v.clone());
        }
    }
    // How long the app may take: a wait's or a settle's own timeout and some.
    let own = args.get("timeout_ms").and_then(Value::as_u64);
    let timeout = Duration::from_millis(match cmd {
        "wait" => own.unwrap_or(10_000).saturating_add(15_000),
        // (A first real action may wait for the owner's approval in the portal's dialog.)
        "act"
            if args.get("real") == Some(&json!(true))
                || args
                    .get("action")
                    .and_then(Value::as_str)
                    .is_some_and(|a| ["long_press", "hover", "tap", "swipe"].contains(&a)) =>
        {
            own.unwrap_or(5_000).saturating_add(240_000)
        }
        "act" => own.unwrap_or(5_000).saturating_add(30_000),
        "picture" => 60_000,
        _ => 30_000,
    });
    let (conn, label) = apps.lock().unwrap().conn(app).map_err(Outcome::error)?;
    let reply = match conn.call(Value::Object(request), timeout) {
        Ok(r) => r,
        Err(CallError::Closed) => {
            let how = apps.lock().unwrap().closed(&conn);
            let after = if cmd == "act" {
                " (if the action was meant to close the app, that is what happened)"
            } else {
                ""
            };
            return Err(Outcome::error(format!(
                "app-gone: {how} during `{cmd}`{after}. The next call reconnects if it runs \
                 again; `smth_apps` lists what runs, `smth_launch` starts an app"
            )));
        }
        Err(CallError::Timeout(t)) => {
            return Err(Outcome::error(format!(
                "no-reply: {label} didn't answer `{cmd}` in {} s (busy, or stopped in a \
                 debugger?)",
                t.as_secs()
            )));
        }
        Err(CallError::NotReading(t)) => {
            apps.lock().unwrap().closed(&conn);
            return Err(Outcome::error(format!(
                "not-reading: {label} didn't take `{cmd}` in {} s: it doesn't read its \
                 socket (its main loop hangs, or it is stopped in a debugger?). `{cmd}` may not \
                 have reached it whole, and the connection is closed; the next call reconnects",
                t.as_secs_f64()
            )));
        }
    };
    let Value::Object(mut reply) = reply else {
        return Err(Outcome::error(
            "the app answered something that isn't an object",
        ));
    };
    reply.remove("id");
    if reply.remove("ok") != Some(json!(true)) {
        return Err(Outcome::error(agent_error(reply)));
    }
    Ok(match cmd {
        "tree" => Outcome::text(match reply.remove("tree") {
            Some(Value::String(s)) => s,
            Some(v) => v.to_string(),
            None => String::new(),
        }),
        "find" => {
            let lines: Vec<&str> = reply["lines"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            Outcome::text(if lines.is_empty() {
                "no match".to_string()
            } else {
                lines.join("\n")
            })
        }
        "node" => Outcome::text(Value::Object(reply).to_string()),
        "wait" => Outcome::text(fields(&reply, &["ms", "line"])),
        "picture" => picture(reply),
        _ => act(reply),
    })
}

/// An agent's `ok: false`: `code: message`, the hint, and what else it said.
fn agent_error(mut reply: Map<String, Value>) -> String {
    let e = reply.remove("error").unwrap_or(Value::Null);
    let mut text = format!(
        "{}: {}",
        e["code"].as_str().unwrap_or("error"),
        e["message"].as_str().unwrap_or("")
    );
    if let Some(h) = e["hint"].as_str() {
        text.push_str(&format!("\nhint: {h}"));
    }
    let rest = fields(&reply, &[]);
    if !rest.is_empty() {
        text.push('\n');
        text.push_str(&rest);
    }
    text
}

/// `key: value` lines, `first` in that order, then the rest by name; text of several
/// lines as a block under its key. Timings of the parts are left out (tokens).
fn fields(reply: &Map<String, Value>, first: &[&str]) -> String {
    let mut keys: Vec<&String> = reply.keys().collect();
    keys.sort_by_key(|k| {
        (
            first.iter().position(|f| f == k).unwrap_or(first.len()),
            k.as_str(),
        )
    });
    let mut out = String::new();
    for k in keys {
        let v = &reply[k];
        if k.ends_with("_ms") || k == "frame" || k == "renderer" {
            continue;
        }
        match v {
            Value::String(s) if s.contains('\n') || k == "diff" || k == "tree" => {
                out.push_str(&format!("{k}:\n{}", s.trim_end_matches('\n')));
            }
            Value::String(s) => out.push_str(&format!("{k}: {s}")),
            Value::Array(a) if a.iter().all(Value::is_string) && !a.is_empty() => {
                let lines: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
                out.push_str(&format!("{k}:\n  {}", lines.join("\n  ")));
            }
            v => out.push_str(&format!("{k}: {v}")),
        }
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// A picture: the image, then the marks and the rest as text.
fn picture(mut reply: Map<String, Value>) -> Outcome {
    let mut content = Vec::new();
    if let Some(Value::String(png)) = reply.remove("png") {
        content.push(json!({"type": "image", "data": png, "mimeType": "image/png"}));
    }
    content.push(json!({"type": "text", "text": fields(&reply, &["size", "scale", "capped", "origin", "marks", "tree"])}));
    Outcome {
        content,
        is_error: false,
    }
}

/// An action's reply: what it did, the target's line, then the diff (or tree, or
/// picture).
fn act(mut reply: Map<String, Value>) -> Outcome {
    let png = reply.remove("png");
    if reply.get("diff").is_some_and(|d| d.as_str() == Some("")) {
        reply.insert("diff".into(), json!("(no change)"));
    }
    let text = fields(
        &reply,
        &[
            "action",
            "target",
            "via",
            "warning",
            "until_met",
            "settled",
            "ms",
            "still",
            "line",
            "target_gone",
        ],
    );
    let mut text = text;
    // (The diff last, so it reads as the answer.)
    if let Some(at) = text.find("\ndiff:\n")
        && let Some(Value::String(d)) = reply.get("diff")
    {
        let block = format!("\ndiff:\n{}", d.trim_end_matches('\n'));
        text.replace_range(at..at + block.len(), "");
        text.push_str(&block);
    }
    let mut content = Vec::new();
    if let Some(Value::String(png)) = png {
        content.push(json!({"type": "image", "data": png, "mimeType": "image/png"}));
    }
    content.push(json!({"type": "text", "text": text}));
    Outcome {
        content,
        is_error: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_follow_the_spec() {
        // 1 to 128 of A-Z a-z 0-9 _ - . (MCP 2025-11-25 and later), unique, few.
        let tools = list();
        let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.iter().all(|n| {
            !n.is_empty()
                && n.len() <= 128
                && n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
        }));
        names.dedup();
        assert_eq!(names.len(), tools.len());
        for t in &tools {
            assert_eq!(t["inputSchema"]["type"], "object", "{t}");
            assert!(t["description"].as_str().unwrap().len() < 900, "{t}");
        }
    }

    #[test]
    fn an_act_reply_as_text() {
        let reply = json!({"action": "click", "target": 18, "via": "GtkButton::clicked",
            "settled": true, "ms": 412, "line": "[18] button \"Open\" @1,2 3×4",
            "diff": "- [13] list\n+ [66] button \"Back\"\n", "activated": true});
        let out = act(reply.as_object().unwrap().clone());
        let text = out.content[0]["text"].as_str().unwrap();
        assert!(
            text.starts_with("action: click\ntarget: 18\nvia: GtkButton::clicked"),
            "{text}"
        );
        assert!(
            text.ends_with("diff:\n- [13] list\n+ [66] button \"Back\""),
            "{text}"
        );
        assert!(text.contains("activated: true"), "{text}");
    }

    #[test]
    fn an_agent_error_as_text() {
        let reply = json!({"error": {"code": "not-found", "message": "nothing matches", "hint": "find"}, "settled": false});
        let text = agent_error(reply.as_object().unwrap().clone());
        assert_eq!(
            text,
            "not-found: nothing matches\nhint: find\nsettled: false"
        );
    }
}
