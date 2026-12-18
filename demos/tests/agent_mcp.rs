//! `gtk-smth-mcp`, the agent's MCP server, against the demos, spoken to over its
//! standard input and output as an MCP client does:
//!
//! - one app attached by its socket (2025-11-25, after `initialize`): `tools/list`, then
//!   `smth_tree`, `smth_find`, `smth_node`, `smth_act` (type, click, a refusal, a
//!   picture as the result), `smth_wait`, `smth_picture` (a PNG that decodes, its marks
//!   as text), a large reply (the whole tree as JSON); the app killed mid-call and
//!   between calls (tool errors, the server goes on), started again on the same socket
//!   (the next call reconnects);
//! - launch and attach (2026-07-28, `_meta` on every request): two apps launched and a
//!   third started with `GTK_SMTH_AGENT=1`, listed by `smth_apps`, picked by `app` and by
//!   `attach`; a launched app killed (its signal in the error) while the others answer;
//!   `smth_apps` `real` (real input checked) and a real click; `smth_apps` `stop`; the
//!   launched apps stopped when standard input closes.
//!
//! Every reply is checked against the spec's shapes: one JSON-RPC message per line on
//! standard output and nothing else, `content` of text and image items, `isError`.
//! Only in the test session (`demos/scripts/headless.sh`); skipped elsewhere. Needs
//! `gtk-smth-mcp` built next to the demos (`cargo test --workspace` builds it).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use gtk::{glib, prelude::*};
use serde_json::{Value, json};

const MODERN: &str = "2026-07-28";

fn mcp_binary() -> PathBuf {
    let p = Path::new(env!("CARGO_BIN_EXE_controls")).with_file_name("gtk-smth-mcp");
    assert!(
        p.exists(),
        "{} isn't built: cargo build -p gtk-smth-agent --bin gtk-smth-mcp",
        p.display()
    );
    p
}

fn binary(name: &str) -> &'static str {
    match name {
        "controls" => env!("CARGO_BIN_EXE_controls"),
        "tabs" => env!("CARGO_BIN_EXE_tabs"),
        "long-list" => env!("CARGO_BIN_EXE_long-list"),
        _ => unreachable!("{name}"),
    }
}

/// The server, and its answers read on a thread of their own.
struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    /// Answers that came while another was awaited (calls under way at once).
    early: HashMap<u64, Value>,
    next: u64,
    /// 2026-07-28 requests with `_meta` (else: after `initialize`).
    modern: bool,
}

impl Mcp {
    fn start(args: &[&str]) -> Mcp {
        let mut child = Command::new(mcp_binary())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if std::env::var_os("SMTH_MCP_LOG").is_some() {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .spawn()
            .expect("start gtk-smth-mcp");
        let out = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut out = BufReader::new(out);
            let mut line = String::new();
            while out.read_line(&mut line).is_ok_and(|n| n > 0) {
                if tx.send(std::mem::take(&mut line)).is_err() {
                    break;
                }
            }
        });
        Mcp {
            stdin: child.stdin.take(),
            child,
            lines,
            early: HashMap::new(),
            next: 100,
            modern: false,
        }
    }

    fn write(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("standard input open");
        let mut line = serde_json::to_vec(message).unwrap();
        line.push(b'\n');
        stdin.write_all(&line).unwrap();
        stdin.flush().unwrap();
    }

    /// Sends a request; its id.
    fn send(&mut self, method: &str, mut params: Value) -> u64 {
        self.next += 1;
        if self.modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": MODERN,
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": {"name": "agent_mcp test", "version": "1"},
            });
        }
        let id = self.next;
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    /// The answer to request `id`; every line on standard output must be one JSON-RPC
    /// response.
    fn answer(&mut self, id: u64, timeout: Duration) -> Value {
        let end = Instant::now() + timeout;
        loop {
            if let Some(v) = self.early.remove(&id) {
                return v;
            }
            let left = end.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("no answer to request {id} in {timeout:?}"));
            let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
                panic!("standard output carried something not JSON ({e}): {line:?}")
            });
            assert!(!line.trim_end().contains('\n'), "one message per line");
            assert_eq!(v["jsonrpc"], "2.0", "{v}");
            assert!(v.get("result").is_some() != v.get("error").is_some(), "{v}");
            let got = v["id"]
                .as_u64()
                .unwrap_or_else(|| panic!("a response with an id: {v}"));
            self.early.insert(got, v);
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        self.answer(id, Duration::from_secs(60))
    }

    fn initialize(&mut self) {
        let r = self.request(
            "initialize",
            json!({"protocolVersion": "2025-11-25", "capabilities": {},
                   "clientInfo": {"name": "agent_mcp test", "version": "1"}}),
        );
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25", "{r}");
        self.write(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    }

    /// A tool call's result, checked against the spec's `CallToolResult`.
    fn call(&mut self, name: &str, args: Value) -> Value {
        let id = self.send("tools/call", json!({"name": name, "arguments": args}));
        self.result(id)
    }

    fn result(&mut self, id: u64) -> Value {
        let r = self.answer(id, Duration::from_secs(60));
        let result = r
            .get("result")
            .unwrap_or_else(|| panic!("a tool call answered with a protocol error: {r}"))
            .clone();
        check_tool_result(&result, self.modern);
        result
    }

    /// The text of a call that must succeed.
    fn ok(&mut self, name: &str, args: Value) -> String {
        let what = format!("{name} {args}");
        let r = self.call(name, args);
        assert!(
            r.get("isError").is_none_or(|e| e == false),
            "{what} failed: {r}"
        );
        text(&r)
    }

    /// The text of a call that must fail as a tool error.
    fn fails(&mut self, name: &str, args: Value) -> String {
        let what = format!("{name} {args}");
        let r = self.call(name, args);
        assert_eq!(r["isError"], true, "{what} should have failed: {r}");
        text(&r)
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The spec's `CallToolResult`: `content`, a non-empty list of text items (`text`) and
/// image items (`data` in base64, `mimeType`), `isError` a boolean if there, and with
/// 2026-07-28 `resultType`.
fn check_tool_result(r: &Value, modern: bool) {
    let content = r["content"]
        .as_array()
        .unwrap_or_else(|| panic!("content: {r}"));
    assert!(!content.is_empty(), "{r}");
    for c in content {
        match c["type"].as_str() {
            Some("text") => assert!(c["text"].is_string(), "{c}"),
            Some("image") => {
                assert_eq!(c["mimeType"], "image/png", "{c}");
                assert!(
                    c["data"].as_str().is_some_and(|d| !d.is_empty()),
                    "image data"
                );
            }
            _ => panic!("an unknown content item: {c}"),
        }
    }
    assert!(r.get("isError").is_none_or(Value::is_boolean), "{r}");
    if modern {
        assert_eq!(r["resultType"], "complete", "{r}");
    }
}

fn text(r: &Value) -> String {
    r["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == "text")
        .map(|c| c["text"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The PNG of a result's image: decoded from base64, read by GDK. Its size.
fn png_size(r: &Value) -> (i32, i32) {
    let images: Vec<&Value> = r["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == "image")
        .collect();
    assert_eq!(images.len(), 1, "one image: {r}");
    let bytes = glib::base64_decode(images[0]["data"].as_str().unwrap());
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "a PNG signature");
    let texture =
        gtk::gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).expect("a PNG GDK can read");
    (texture.width(), texture.height())
}

/// A demo started by the test with the switch set to `socket` (`None`: `1`, the default
/// directory).
struct Demo {
    child: Child,
    /// Its socket in the default directory, removed after it (a killed app leaves it).
    default_socket: Option<PathBuf>,
}

impl Demo {
    fn start(name: &str, socket: Option<&Path>) -> Demo {
        let switch = socket.map_or("1,quiet".into(), |p| format!("{},quiet", p.display()));
        let child = Command::new(binary(name))
            .env("GTK_SMTH_AGENT", switch)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the demo");
        let default_socket = socket.is_none().then(|| {
            let app_id = match name {
                "long-list" => "org.example.LongList",
                "tabs" => "org.example.Tabs",
                _ => "org.example.Controls",
            };
            default_dir().join(format!("{app_id}-{}.sock", child.id()))
        });
        Demo {
            child,
            default_socket,
        }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Demo {
    fn drop(&mut self) {
        self.kill();
        if let Some(p) = &self.default_socket {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// A directory of the test's own, removed afterwards (a failed check too).
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        let p = std::env::temp_dir().join(format!("gtk-smth-mcp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait_for_socket(path: &Path) {
    let start = Instant::now();
    while UnixStream::connect(path).is_err() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "nothing listens on {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn alive(pid: u32) -> bool {
    // (A zombie still answers signal 0: the state in /proc tells.)
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
        !s.rsplit(')')
            .next()
            .unwrap_or("")
            .trim_start()
            .starts_with('Z')
    })
}

/// The pid an `smth_apps` line gives for an app id.
fn pid_of(list: &str, app_id: &str) -> u32 {
    list.lines()
        .find(|l| {
            l.trim_start_matches(['*', ' '])
                .starts_with(&format!("{app_id} pid "))
        })
        .and_then(|l| l.split(" pid ").nth(1))
        .and_then(|l| l.split(' ').next())
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("{app_id} in the list:\n{list}"))
}

fn one_app_by_socket() {
    let dir = TempDir::new();
    let socket = dir.0.join("controls.sock");
    let mut demo = Demo::start("controls", Some(&socket));
    wait_for_socket(&socket);

    let mut mcp = Mcp::start(&["--socket", socket.to_str().unwrap()]);
    mcp.initialize();
    let tools = mcp.request("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 8, "{names:?}");

    // Read.
    mcp.ok("smth_wait", json!({}));
    let tree = mcp.ok("smth_tree", json!({}));
    assert!(
        tree.starts_with("window [") && tree.contains("button \"Say hello\""),
        "{tree}"
    );
    let found = mcp.ok("smth_find", json!({"query": "text-box \"Name\""}));
    assert_eq!(found.lines().count(), 1, "{found}");
    let id: u64 = found[1..found.find(']').unwrap()].parse().unwrap();
    assert!(mcp.ok("smth_find", json!({"query": "button \"Nothing like it\""})) == "no match");
    let node: Value = serde_json::from_str(&mcp.ok("smth_node", json!({"target": id}))).unwrap();
    assert_eq!(node["role"], "text-box", "{node}");

    // Act: type, then click; each answered with the diff.
    let typed = mcp.ok(
        "smth_act",
        json!({"action": "type", "target": id, "text": "Ada"}),
    );
    assert!(
        typed.contains("settled: true") && typed.contains("text=\"Ada\""),
        "{typed}"
    );
    assert!(typed.contains("\ndiff:\n~"), "the diff last: {typed}");
    let clicked = mcp.ok(
        "smth_act",
        json!({"action": "click", "target": "button \"Say hello\""}),
    );
    assert!(clicked.contains("label \"Last: hello\""), "{clicked}");
    // `until` on an act: waited for, and said whether it was met.
    let until = mcp.ok(
        "smth_act",
        json!({"action": "click", "target": "button \"Say hello\"", "until": "present",
               "until_target": "label \"Last: hello\"", "timeout_ms": 2000}),
    );
    assert!(until.contains("until_met: true"), "{until}");
    let inert = mcp.ok("smth_tree", json!({"inert": true, "depth": 1}));
    assert!(inert.starts_with("window ["), "{inert}");
    // A refusal is a tool error with the agent's code and hint.
    let refused = mcp.fails(
        "smth_act",
        json!({"action": "click", "target": "button \"Never\""}),
    );
    assert!(
        refused.starts_with("disabled: ") && refused.contains("hint: "),
        "{refused}"
    );
    let bad = mcp.fails("smth_act", json!({"action": "fly", "target": 1}));
    assert!(bad.starts_with("bad-request: "), "{bad}");
    // Wait for a node's state.
    let waited = mcp.ok(
        "smth_wait",
        json!({"until": "text", "target": id, "value": "Ada", "timeout_ms": 5000}),
    );
    assert!(
        waited.contains("line: [") && waited.contains("Ada"),
        "{waited}"
    );
    let timed_out = mcp.fails(
        "smth_wait",
        json!({"until": "present", "target": "button \"Nothing like it\"", "timeout_ms": 200}),
    );
    assert!(timed_out.starts_with("timeout: "), "{timed_out}");

    // A picture: an image item (a PNG of the asked size), the marks as text.
    let r = mcp.call("smth_picture", json!({"max_side": 400}));
    let (w, h) = png_size(&r);
    assert!(w.max(h) <= 400 && w.max(h) >= 390, "{w}×{h}");
    let t = text(&r);
    assert!(t.contains("marks:\n  [") || t.contains("marks:\n["), "{t}");
    assert!(!t.contains("render_ms"), "no timings: {t}");
    // An action answered with a picture.
    let r = mcp.call(
        "smth_act",
        json!({"action": "toggle", "target": "toggle-button \"Bold\"", "result": "picture",
               "picture": {"max_side": 200}}),
    );
    let (w, h) = png_size(&r);
    assert!(w.max(h) <= 200, "{w}×{h}");
    assert!(text(&r).contains("via: "), "{r}");

    // Large replies: the whole tree as JSON, a picture at twice the window's size.
    let json_tree = mcp.ok("smth_tree", json!({"all": true, "format": "json"}));
    let parsed: Value = serde_json::from_str(&json_tree).expect("the JSON tree whole");
    assert!(parsed["children"].is_array(), "{json_tree}");
    let r = mcp.call("smth_picture", json!({"scale": 2}));
    let (w, _) = png_size(&r);
    let data = r["content"][0]["data"].as_str().unwrap().len();
    let window = &tree[..tree.find('\n').unwrap()];
    assert!(
        data > 100_000 && window.contains(&format!(" {}×", w / 2)),
        "{data} bytes, {w} wide, {window}"
    );
    // Several calls under way at once: a long wait doesn't hold up a tree.
    let waiting = mcp.send(
        "tools/call",
        json!({"name": "smth_wait", "arguments": {"until": "present",
               "target": "button \"Nothing like it\"", "timeout_ms": 3000}}),
    );
    let quick = mcp.send(
        "tools/call",
        json!({"name": "smth_find", "arguments": {"query": "button \"Say hello\""}}),
    );
    let started = Instant::now();
    let r = mcp.result(quick);
    assert!(started.elapsed() < Duration::from_secs(2) && text(&r).contains("Say hello"));
    assert_eq!(mcp.result(waiting)["isError"], true);

    // The app killed mid-call: the call ends with a tool error, the server goes on.
    let waiting = mcp.send(
        "tools/call",
        json!({"name": "smth_wait", "arguments": {"until": "present",
               "target": "button \"Nothing like it\"", "timeout_ms": 20000}}),
    );
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    demo.kill();
    let r = mcp.result(waiting);
    assert_eq!(r["isError"], true, "{r}");
    assert!(
        text(&r).starts_with("app-gone: ") && started.elapsed() < Duration::from_secs(5),
        "{r}"
    );
    // And between calls: nothing listens.
    let gone = mcp.fails("smth_tree", json!({}));
    assert!(gone.contains("is gone"), "{gone}");
    assert_eq!(mcp.request("ping", json!({}))["result"], json!({}));
    // Started again on the same socket: the next call reconnects.
    let _ = std::fs::remove_file(&socket);
    let _demo = Demo::start("controls", Some(&socket));
    wait_for_socket(&socket);
    mcp.ok("smth_wait", json!({}));
    let tree = mcp.ok("smth_tree", json!({}));
    assert!(tree.contains("button \"Say hello\""), "{tree}");
}

fn launch_and_several_apps() {
    let mut mcp = Mcp::start(&[]);
    mcp.modern = true;
    // A third app started outside, with the default socket.
    let outside = Demo::start("long-list", None);
    wait_for_socket(outside.default_socket.as_ref().unwrap());

    let launched = mcp.ok(
        "smth_launch",
        json!({"command": [binary("controls")], "quiet": true}),
    );
    assert!(
        launched.starts_with("launched and attached: org.example.Controls (pid "),
        "{launched}"
    );
    let launched = mcp.ok(
        "smth_launch",
        json!({"command": [binary("tabs")], "env": {"SMTH_REDUCED_MOTION": "1"}, "quiet": true}),
    );
    assert!(launched.contains("org.example.Tabs"), "{launched}");
    let list = mcp.ok("smth_apps", json!({}));
    let controls = pid_of(&list, "org.example.Controls");
    let tabs = pid_of(&list, "org.example.Tabs");
    assert_eq!(
        pid_of(&list, "org.example.LongList"),
        outside.pid(),
        "{list}"
    );
    assert!(
        list.lines()
            .any(|l| l.starts_with("* org.example.Tabs") && l.ends_with("(launched here)")),
        "the last launched is current:\n{list}"
    );
    assert!(list.contains("    window ["), "windows listed:\n{list}");

    // The current app (tabs), and the others by `app`: app id, last part, pid.
    mcp.ok("smth_wait", json!({}));
    assert!(
        mcp.ok("smth_find", json!({"query": "tab-list"}))
            .contains("tab-list")
    );
    assert_eq!(
        mcp.ok("smth_find", json!({"query": "button \"Say hello\""})),
        "no match"
    );
    mcp.ok("smth_wait", json!({"app": "Controls"}));
    assert!(
        mcp.ok(
            "smth_find",
            json!({"query": "button \"Say hello\"", "app": "Controls"})
        )
        .contains("Say hello")
    );
    assert!(
        mcp.ok(
            "smth_find",
            json!({"query": "button \"Say hello\"", "app": controls.to_string()})
        )
        .contains("Say hello")
    );
    mcp.ok("smth_wait", json!({"app": "org.example.LongList"}));
    assert!(
        mcp.ok(
            "smth_find",
            json!({"query": "search-box", "app": "org.example.LongList"})
        )
        .contains("search-box")
    );
    let nobody = mcp.fails("smth_tree", json!({"app": "org.example.Nobody"}));
    assert!(nobody.contains("no running app matches"), "{nobody}");
    // `attach` makes another current.
    let attached = mcp.ok("smth_apps", json!({"attach": "Controls"}));
    assert!(
        attached.starts_with("attached to org.example.Controls"),
        "{attached}"
    );
    assert!(
        mcp.ok("smth_find", json!({"query": "button \"Say hello\""}))
            .contains("Say hello")
    );
    // Real input: listed, checked, used.
    let list = mcp.ok("smth_apps", json!({"real": "check"}));
    assert!(
        list.contains("· real input: mutter")
            && list.contains("real input in org.example.Controls")
            && list.contains(": available; backend mutter"),
        "{list}"
    );
    let clicked = mcp.ok(
        "smth_act",
        json!({"action": "click", "target": "button \"Say hello\"", "real": true}),
    );
    assert!(
        clicked.contains("real, through Mutter's remote desktop")
            && clicked.contains("Last: hello"),
        "{clicked}"
    );

    // A launched app killed: its signal in the error, the others still answer.
    unsafe { libc::kill(controls as i32, libc::SIGKILL) };
    let start = Instant::now();
    while alive(controls) && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let gone = mcp.fails("smth_tree", json!({}));
    assert!(gone.contains("ended by signal 9"), "{gone}");
    assert!(
        mcp.ok("smth_find", json!({"query": "tab-list", "app": "Tabs"}))
            .contains("tab-list")
    );
    let list = mcp.ok("smth_apps", json!({}));
    assert!(
        list.contains("org.example.Controls") && list.contains("ended by signal 9"),
        "{list}"
    );
    // `stop` ends one this server launched, and only those.
    let refused = mcp.fails("smth_apps", json!({"stop": "LongList"}));
    assert!(refused.contains("only those can be stopped"), "{refused}");
    assert!(
        mcp.ok("smth_apps", json!({"stop": "Tabs"}))
            .starts_with("stopped org.example.Tabs")
    );
    assert!(!alive(tabs), "tabs stopped");
    assert!(alive(outside.pid()), "long-list, started outside, runs on");

    // Launched again, then standard input closed: the server ends and stops it.
    mcp.ok(
        "smth_launch",
        json!({"command": [binary("controls")], "quiet": true}),
    );
    let list = mcp.ok("smth_apps", json!({}));
    let again = pid_of(&list, "org.example.Controls");
    mcp.stdin.take();
    let start = Instant::now();
    while mcp.child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(10), "the server ends");
        std::thread::sleep(Duration::from_millis(20));
    }
    let start = Instant::now();
    while alive(again) && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(again), "the launched app stopped with the server");
    assert!(alive(outside.pid()), "the outside app runs on");
}

fn default_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"))
        .join("gtk-smth-agent")
}

fn run(name: &str, f: impl FnOnce()) {
    println!("test {name} ...");
    f();
    println!("test {name} ... ok");
}

fn main() {
    let session = std::env::var("SMTH_TEST_SESSION").ok();
    if session.is_none() || std::env::var("WAYLAND_DISPLAY").ok() != session {
        println!("not in the test session (demos/scripts/headless.sh): skipping the MCP tests");
        return;
    }
    let only = std::env::args().nth(1).filter(|a| !a.starts_with('-'));
    let wanted = |n: &str| only.as_deref().is_none_or(|o| n.contains(o));
    if wanted("one_app_by_socket") {
        run("one_app_by_socket", one_app_by_socket);
    }
    if wanted("launch_and_several_apps") {
        run("launch_and_several_apps", launch_and_several_apps);
    }
}
