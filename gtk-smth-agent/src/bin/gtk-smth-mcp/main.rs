//! `gtk-smth-mcp`: an MCP server over stdio for the agent interface of gtk-smth apps.
//!
//! It speaks the [Model Context Protocol](https://modelcontextprotocol.io/specification/2026-07-28)
//! on its standard input and output (JSON-RPC 2.0, one message per line; its own logs
//! and what launched apps print go to standard error) and passes each tool call on to an
//! app's agent socket (`gtk_smth_agent::start()`, `GTK_SMTH_AGENT`). It holds no GTK
//! state and links no GTK: a plain client of the socket, so it reaches only debug builds
//! of gtk-smth apps started with the switch.
//!
//! ```text
//! gtk-smth-mcp                          attach to the one app running (or pick later)
//! gtk-smth-mcp --app org.example.App    attach to it by app id (or pid, or its last part)
//! gtk-smth-mcp --socket /path/x.sock    attach to that socket
//! gtk-smth-mcp --launch target/debug/long-list [ARGS…]
//!                                       start it with the switch, attach, stop it on exit
//! gtk-smth-mcp --hidden [--size 1280x800] [--scale 2] [--view] --launch PROGRAM [ARGS…]
//!                                       the same in a hidden session of its own
//! gtk-smth-mcp --run-hidden [--size WxH] [--scale S] [--view] PROGRAM [ARGS…]
//!                                       not a server: runs PROGRAM in a hidden session
//!                                       and exits with its status (for scripts)
//! ```
//!
//! # Hidden sessions
//!
//! `smth_launch` with `session: "hidden"` (or `--hidden`) starts the program in a
//! private, invisible GNOME session of its own: its own D-Bus session bus, a headless
//! GNOME Shell with a virtual monitor (`size`, `scale`), the owner's look (their font,
//! theme, color scheme, accent color, text scale and contrast settings, read only), and
//! settings that live in the session's own directory. Real input there goes to that
//! shell's own pointer, keyboard and touchscreen through Mutter's remote desktop, with no
//! dialog, and never reaches the owner's. Each launch gets a session of its own, which
//! ends with the program, when it is stopped, and when this server ends or is killed:
//! nothing of it is left. `view: true` also shows it in a viewer window on the owner's
//! desktop (`mutter-devkit`). See `hidden.rs` and `session.sh`.
//!
//! # Protocol
//!
//! MCP 2026-07-28, stateless: each request carries
//! `_meta["io.modelcontextprotocol/protocolVersion"]` and `…/clientCapabilities`, and
//! `server/discover` says what the server is. A client of an earlier revision sends
//! `initialize` first; the server then answers as that revision: 2025-11-25, 2025-06-18
//! or 2025-03-26 (with JSON-RPC batches for the last), and 2025-11-25 for any other it
//! asks for. `ping` is answered in both. Requests run one thread each, so a long
//! `smth_wait` doesn't hold up the next call; `notifications/cancelled` drops the
//! cancelled call's answer.
//!
//! # Tools
//!
//! | Tool | What it does |
//! |---|---|
//! | `smth_apps` | lists the apps running with the agent (`$XDG_RUNTIME_DIR/gtk-smth-agent/`) and how real input goes in each, attaches one (`attach`), stops one it launched (`stop`), checks or starts real input in the current one (`real`: `check`, `start`) |
//! | `smth_launch` | starts exactly the given `command` with `GTK_SMTH_AGENT` set to a fresh socket, attaches |
//! | `smth_tree` | the compact tree (`root`, `depth`, `all`, `offscreen`, `format`) |
//! | `smth_find` | the tree lines a query matches |
//! | `smth_node` | one node's facts as JSON |
//! | `smth_wait` | until settled, or a node's state |
//! | `smth_picture` | the window as a PNG (image content) with numbered marks, the marks as text |
//! | `smth_act` | every action of the agent's `act`, answered with the diff; `real: true` for real input (a first one may wait up to four minutes for the owner's approval) |
//!
//! Each app tool takes `app` (an app id, its last part, a pid or a socket path) and
//! `window`. An app that quits or crashes turns the call into a tool error (`isError`)
//! saying so; the next call reconnects if it runs again (an app attached by its app id
//! is found again under its new pid).
//!
//! The agent's protocol is in the `gtk-smth-agent` crate docs; the design in
//! `docs/agent-design.md`.

mod apps;
mod hidden;
mod tools;

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

use apps::Apps;

/// The revision served statelessly, with `_meta` on every request.
const MODERN: &str = "2026-07-28";
/// Revisions served after `initialize`, newest first.
const LEGACY: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;

struct Server {
    out: Mutex<std::io::Stdout>,
    apps: Arc<Mutex<Apps>>,
    /// The revision `initialize` agreed on, if a client of an earlier revision sent it.
    legacy: Mutex<Option<&'static str>>,
    /// Ids of requests the client cancelled (as JSON text), whose answers are dropped.
    cancelled: Mutex<HashSet<String>>,
    /// Ids of the tool calls under way (as JSON text), so their answers go out before
    /// the server ends.
    running: (Mutex<HashSet<String>>, std::sync::Condvar),
}

fn server_info() -> Value {
    json!({
        "name": "gtk-smth-mcp",
        "title": "gtk-smth agent",
        "version": env!("CARGO_PKG_VERSION"),
    })
}

fn error(id: &Value, code: i64, message: impl Into<String>, data: Option<Value>) -> Value {
    let mut e = json!({"code": code, "message": message.into()});
    if let Some(d) = data {
        e["data"] = d;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": e})
}

fn result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn supported() -> Value {
    let mut all = vec![MODERN];
    all.extend(LEGACY);
    json!(all)
}

impl Server {
    /// Writes one message: one line, nothing else ever goes to standard output.
    fn send(&self, message: &Value) {
        let mut line = serde_json::to_vec(message).expect("JSON");
        line.push(b'\n');
        let mut out = self.out.lock().unwrap();
        if out.write_all(&line).and_then(|_| out.flush()).is_err() {
            // The client is gone.
            self.exit();
        }
    }

    fn exit(&self) -> ! {
        if let Ok(mut apps) = self.apps.lock() {
            apps.stop_launched();
        }
        std::process::exit(0);
    }

    /// One line from the client: a message, or (2025-03-26) a batch of them.
    fn line(self: &Arc<Self>, line: &[u8]) {
        let message: Value = match serde_json::from_slice(line) {
            Ok(v) => v,
            Err(e) => {
                self.send(&error(
                    &Value::Null,
                    PARSE_ERROR,
                    format!("Parse error: {e}"),
                    None,
                ));
                return;
            }
        };
        match message {
            Value::Array(batch) => {
                if *self.legacy.lock().unwrap() != Some("2025-03-26") || batch.is_empty() {
                    self.send(&error(
                        &Value::Null,
                        INVALID_REQUEST,
                        "JSON-RPC batches are only part of MCP 2025-03-26",
                        None,
                    ));
                    return;
                }
                let replies: Vec<Value> = batch
                    .into_iter()
                    .filter_map(|m| self.message(m, false))
                    .collect();
                if !replies.is_empty() {
                    self.send(&Value::Array(replies));
                }
            }
            m => {
                if let Some(reply) = self.message(m, true) {
                    self.send(&reply);
                }
            }
        }
    }

    /// Handles one message; its reply, unless there is none (a notification) or it
    /// comes later from a thread of its own (`threaded`, a tool call).
    fn message(self: &Arc<Self>, message: Value, threaded: bool) -> Option<Value> {
        let Value::Object(m) = message else {
            return Some(error(
                &Value::Null,
                INVALID_REQUEST,
                "Invalid Request: not an object",
                None,
            ));
        };
        let id = m.get("id").cloned();
        let Some(method) = m.get("method").and_then(Value::as_str) else {
            // A response (this server sends no requests) or something else: dropped,
            // unless it has an id to answer.
            if m.contains_key("result") || m.contains_key("error") {
                return None;
            }
            return Some(error(
                &id.unwrap_or(Value::Null),
                INVALID_REQUEST,
                "Invalid Request: no method",
                None,
            ));
        };
        if m.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return id.map(|id| {
                error(
                    &id,
                    INVALID_REQUEST,
                    "Invalid Request: jsonrpc must be \"2.0\"",
                    None,
                )
            });
        }
        let params = m.get("params").cloned().unwrap_or(Value::Null);
        let Some(id) = id else {
            self.notification(method, &params);
            return None;
        };
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return Some(error(
                &Value::Null,
                INVALID_REQUEST,
                "Invalid Request: id must be a string or an integer",
                None,
            ));
        }
        if !(params.is_object() || params.is_null()) {
            return Some(error(&id, INVALID_PARAMS, "params must be an object", None));
        }
        self.request(id, method, &params, threaded)
    }

    fn notification(&self, method: &str, params: &Value) {
        // (`notifications/initialized`, before 2026-07-28, and the rest need nothing.)
        if method != "notifications/cancelled" {
            return;
        }
        let Some(id) = params.get("requestId") else {
            return;
        };
        // Only a call still under way: an id can be used again once answered.
        let key = id.to_string();
        if self.running.0.lock().unwrap().contains(&key) {
            let reason = params["reason"].as_str().unwrap_or("");
            eprintln!("gtk-smth-mcp: request {id} cancelled {reason}");
            self.cancelled.lock().unwrap().insert(key);
        }
    }

    fn request(
        self: &Arc<Self>,
        id: Value,
        method: &str,
        params: &Value,
        threaded: bool,
    ) -> Option<Value> {
        let meta = params.get("_meta");
        let version = meta.and_then(|m| m.get(META_VERSION));
        match method {
            "initialize" => return Some(self.initialize(&id, params)),
            "ping" => return Some(result(&id, json!({}))),
            _ => {}
        }
        // Which revision this request is of: one with `_meta` is 2026-07-28's
        // (stateless), one without is of the revision `initialize` agreed on.
        let modern = match version {
            Some(v) => {
                if v.as_str() != Some(MODERN) {
                    return Some(error(
                        &id,
                        UNSUPPORTED_VERSION,
                        "Unsupported protocol version",
                        Some(json!({"supported": supported(), "requested": v})),
                    ));
                }
                if !meta
                    .and_then(|m| m.get(META_CAPABILITIES))
                    .is_some_and(Value::is_object)
                {
                    return Some(error(
                        &id,
                        INVALID_PARAMS,
                        format!("`_meta` needs \"{META_CAPABILITIES}\" (an object)"),
                        None,
                    ));
                }
                true
            }
            None if self.legacy.lock().unwrap().is_some() => false,
            None => {
                return Some(error(
                    &id,
                    INVALID_PARAMS,
                    format!(
                        "no `_meta` \"{META_VERSION}\": send it on every request (MCP {MODERN}), \
                         or `initialize` first (MCP {})",
                        LEGACY.join(", ")
                    ),
                    Some(json!({"supported": supported()})),
                ));
            }
        };
        let finish = move |mut r: Value| {
            if modern {
                r["resultType"] = json!("complete");
                r["_meta"] = json!({ META_SERVER: server_info() });
            }
            r
        };
        match method {
            "server/discover" => Some(result(
                &id,
                finish(json!({
                    "supportedVersions": [MODERN],
                    "capabilities": {"tools": {}},
                    "instructions": tools::INSTRUCTIONS,
                    "ttlMs": 3_600_000,
                    "cacheScope": "public",
                })),
            )),
            "tools/list" => {
                let mut r = json!({"tools": tools::list()});
                if modern {
                    r["ttlMs"] = json!(3_600_000);
                    r["cacheScope"] = json!("public");
                }
                Some(result(&id, finish(r)))
            }
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(error(&id, INVALID_PARAMS, "tools/call needs `name`", None));
                };
                let args = match params.get("arguments") {
                    None | Some(Value::Null) => Map::new(),
                    Some(Value::Object(a)) => a.clone(),
                    Some(_) => {
                        return Some(error(
                            &id,
                            INVALID_PARAMS,
                            "`arguments` must be an object",
                            None,
                        ));
                    }
                };
                if !tools::list().iter().any(|t| t["name"] == name) {
                    return Some(error(
                        &id,
                        INVALID_PARAMS,
                        format!("Unknown tool: {name}"),
                        None,
                    ));
                }
                let name = name.to_string();
                let key = id.to_string();
                let this = self.clone();
                let run = move || {
                    let outcome = tools::call(&this.apps, &name, &args).expect("a known tool");
                    let mut r = json!({"content": outcome.content});
                    if outcome.is_error {
                        r["isError"] = json!(true);
                    }
                    result(&id, finish(r))
                };
                if !threaded {
                    return Some(run());
                }
                let this = self.clone();
                self.running.0.lock().unwrap().insert(key.clone());
                std::thread::spawn(move || {
                    let reply = run();
                    if !this.cancelled.lock().unwrap().remove(&key) {
                        this.send(&reply);
                    }
                    this.running.0.lock().unwrap().remove(&key);
                    this.running.1.notify_all();
                });
                None
            }
            other => Some(error(
                &id,
                METHOD_NOT_FOUND,
                format!("Method not found: {other}"),
                None,
            )),
        }
    }

    /// `initialize`, from a client of a revision before 2026-07-28.
    fn initialize(&self, id: &Value, params: &Value) -> Value {
        let Some(asked) = params.get("protocolVersion").and_then(Value::as_str) else {
            return error(
                id,
                INVALID_PARAMS,
                "initialize needs `protocolVersion`",
                None,
            );
        };
        // The revision asked for if it is one of these, else the newest of them.
        let version = LEGACY
            .iter()
            .copied()
            .find(|v| *v == asked)
            .unwrap_or(LEGACY[0]);
        *self.legacy.lock().unwrap() = Some(version);
        let client = params["clientInfo"]["name"].as_str().unwrap_or("a client");
        eprintln!("gtk-smth-mcp: {client} asked for {asked}, answering as {version}");
        result(
            id,
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": server_info(),
                "instructions": tools::INSTRUCTIONS,
            }),
        )
    }
}

const USAGE: &str = "\
usage: gtk-smth-mcp [--app APP | --socket PATH | [HIDDEN] --launch PROGRAM [ARGS...]]
       gtk-smth-mcp --run-hidden [--size WxH] [--scale S] [--view] PROGRAM [ARGS...]

An MCP server (stdio) for gtk-smth apps started with GTK_SMTH_AGENT set (debug builds).
  --app APP        attach to a running app: its app id, the id's last part, or its pid
  --socket PATH    attach to the app listening on PATH
  --launch ...     start PROGRAM with the switch on, attach, and stop it on exit
  HIDDEN: --hidden [--size WxH] [--scale S] [--view]
                   launch it in a private, invisible GNOME session of its own
Without one it attaches to the only app running, or lets the client pick (smth_apps).
Sockets are looked for in $XDG_RUNTIME_DIR/gtk-smth-agent/.

--run-hidden runs PROGRAM in a hidden session and exits with its status; the session
ends with it, or on SIGTERM (for scripts: the environment, GTK_SMTH_AGENT included,
is passed on).";

/// `--run-hidden`: this process becomes the hidden session's core (`exec`), so a signal
/// to it ends the session, and it ends when the process that started it does.
fn run_in_hidden(command: &[String], spec: &hidden::Spec) -> ! {
    use std::os::unix::process::CommandExt;
    let dir = apps::default_dir();
    if let Err(e) = apps::make_dir(&dir) {
        eprintln!("gtk-smth-mcp: {e}");
        std::process::exit(125);
    }
    let (mut cmd, session) = match hidden::prepare(&dir, "run", spec, command) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("gtk-smth-mcp: {e}");
            std::process::exit(125);
        }
    };
    // (The caller's switch is the program's: the session drops the server's own.)
    if let Some(switch) = std::env::var_os("GTK_SMTH_AGENT") {
        cmd.env("GTK_SMTH_AGENT", switch);
    }
    eprintln!(
        "gtk-smth-mcp: running {} in a {}",
        command[0],
        session.line()
    );
    apps::end_with_parent();
    let e = cmd.exec();
    eprintln!("gtk-smth-mcp: can't start the hidden session: {e}");
    session.clean_up();
    std::process::exit(125);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut attach = None;
    let mut launch = None;
    let mut hidden: Option<hidden::Spec> = None;
    let mut run_hidden = false;
    let usage = |what: String| -> ! {
        eprintln!("{what}\n{USAGE}");
        std::process::exit(2);
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--hidden" => {
                hidden.get_or_insert_with(hidden::Spec::default);
            }
            "--run-hidden" => {
                hidden.get_or_insert_with(hidden::Spec::default);
                run_hidden = true;
            }
            "--size" => {
                let v = args
                    .next()
                    .unwrap_or_else(|| usage("--size needs WxH".into()));
                let size = hidden::parse_size(&v).unwrap_or_else(|e| usage(e));
                hidden.get_or_insert_with(hidden::Spec::default).size = size;
            }
            "--scale" => {
                let v = args
                    .next()
                    .unwrap_or_else(|| usage("--scale needs a number".into()));
                let scale = v
                    .parse::<f64>()
                    .map_err(|_| format!("--scale needs a number, not {v:?}"))
                    .and_then(hidden::check_scale)
                    .unwrap_or_else(|e| usage(e));
                hidden.get_or_insert_with(hidden::Spec::default).scale = scale;
            }
            "--view" => {
                hidden.get_or_insert_with(hidden::Spec::default).view = true;
            }
            _ if run_hidden && !a.starts_with('-') => {
                let mut command = vec![a];
                command.extend(args.by_ref());
                run_in_hidden(&command, hidden.as_ref().unwrap());
            }
            "--app" | "--socket" => match args.next() {
                Some(v) => attach = Some(v),
                None => {
                    eprintln!("{a} needs a value\n{USAGE}");
                    std::process::exit(2);
                }
            },
            "--launch" => {
                let command: Vec<String> = args.by_ref().collect();
                if command.is_empty() {
                    eprintln!("--launch needs a program\n{USAGE}");
                    std::process::exit(2);
                }
                launch = Some(command);
            }
            "--version" => {
                println!("gtk-smth-mcp {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            other => {
                eprintln!("unknown argument {other:?}\n{USAGE}");
                std::process::exit(2);
            }
        }
    }
    if run_hidden {
        usage("--run-hidden needs a program".into());
    }
    if hidden.is_some() && launch.is_none() {
        usage("--hidden, --size, --scale and --view go with --launch".into());
    }
    let server = Arc::new(Server {
        out: Mutex::new(std::io::stdout()),
        apps: Arc::new(Mutex::new(Apps::new(apps::default_dir()))),
        legacy: Mutex::new(None),
        cancelled: Mutex::new(HashSet::new()),
        running: (Mutex::new(HashSet::new()), std::sync::Condvar::new()),
    });
    // Attaching and launching at start run beside the protocol, so a client's first
    // request is answered at once; tool calls wait for them (they hold the apps).
    let apps = server.apps.clone();
    let (ready, started) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut apps = apps.lock().unwrap();
        let _ = ready.send(());
        let said = match (&attach, &launch) {
            (_, Some(command)) => apps.launch(
                command,
                &[],
                false,
                Duration::from_secs(30),
                hidden.as_ref(),
            ),
            (Some(key), None) => apps
                .attach_at_start(key)
                .map(|l| format!("attached to {l}")),
            (None, None) => return,
        };
        match said {
            Ok(s) => eprintln!("gtk-smth-mcp: {}", s.lines().next().unwrap_or("")),
            Err(e) => {
                eprintln!("gtk-smth-mcp: {e}");
                if let Some(key) = attach {
                    apps.prefer(&key);
                }
            }
        }
    });
    let _ = started.recv_timeout(Duration::from_secs(1));
    // (Apps it started that ended are noted at once: none stays a zombie, and a hidden
    // session's leftovers go.)
    let apps = server.apps.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if let Ok(mut apps) = apps.try_lock() {
                apps.reap_all();
            }
        }
    });
    eprintln!(
        "gtk-smth-mcp {}: MCP {MODERN} (and {} after initialize) on stdio; apps in {}",
        env!("CARGO_PKG_VERSION"),
        LEGACY.join(", "),
        apps::default_dir().display()
    );
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        match input.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        server.line(&line);
    }
    // Standard input closed: the client is done. The calls under way still answer (a
    // client that wrote its last requests and closed reads them), for 10 s at most.
    let (count, done) = &server.running;
    let _ = done.wait_timeout_while(count.lock().unwrap(), Duration::from_secs(10), |r| {
        !r.is_empty()
    });
    server.exit();
}
