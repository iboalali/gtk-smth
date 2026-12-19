//! `gtk-smth-mcp`'s protocol without an app: both revisions' lifecycles (2026-07-28's
//! `_meta` on every request and `server/discover`; `initialize` and its version
//! negotiation for 2025-11-25, 2025-06-18 and 2025-03-26), `ping`, `tools/list`, the
//! JSON-RPC errors, batches, tool errors as `isError` results, and nothing but protocol
//! on standard output. With the apps (the tools against the demos) in
//! `demos/tests/agent_mcp.rs`, in the headless session.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{Value, json};

const MODERN: &str = "2026-07-28";

struct Server {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    _dir: TempDir,
}

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Server {
    /// The server with a runtime directory of its own: no app is found in it.
    fn start(tag: &str) -> Server {
        let dir =
            std::env::temp_dir().join(format!("gtk-smth-mcp-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_gtk-smth-mcp"))
            .env("XDG_RUNTIME_DIR", &dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start gtk-smth-mcp");
        let out = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Server {
            stdin: child.stdin.take(),
            child,
            lines,
            _dir: TempDir(dir),
        }
    }

    fn write(&mut self, text: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(text.as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
        stdin.flush().unwrap();
    }

    /// The next message on standard output, which must be one JSON-RPC 2.0 message (or
    /// a batch of them) on one line.
    fn read(&mut self) -> Value {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(20))
            .expect("an answer within 20 s");
        let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
            panic!("standard output carried something not JSON ({e}): {line:?}")
        });
        let each = match &v {
            Value::Array(a) => a.clone(),
            v => vec![v.clone()],
        };
        for m in each {
            assert_eq!(m["jsonrpc"], "2.0", "{m}");
            assert!(
                m.get("result").is_some() != m.get("error").is_some(),
                "result or error: {m}"
            );
        }
        v
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.write(
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string(),
        );
        let reply = self.read();
        assert_eq!(reply["id"], id, "{reply}");
        reply
    }

    /// A 2026-07-28 request: `_meta` with the version and the client's capabilities.
    fn modern(&mut self, id: u64, method: &str, mut params: Value) -> Value {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": MODERN,
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
        });
        self.request(id, method, params)
    }

    fn initialize(&mut self, version: &str) -> Value {
        let r = self.request(
            1,
            "initialize",
            json!({"protocolVersion": version, "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
        );
        self.write(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        r
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn code(reply: &Value) -> i64 {
    reply["error"]["code"]
        .as_i64()
        .unwrap_or_else(|| panic!("an error: {reply}"))
}

/// A `CallToolResult` as the spec has it: `content` of text or image items, `isError` a
/// boolean if there.
fn check_tool_result(r: &Value) {
    let content = r["content"]
        .as_array()
        .unwrap_or_else(|| panic!("content: {r}"));
    assert!(!content.is_empty(), "{r}");
    for c in content {
        match c["type"].as_str() {
            Some("text") => assert!(c["text"].is_string(), "{c}"),
            Some("image") => assert!(c["data"].is_string() && c["mimeType"] == "image/png", "{c}"),
            _ => panic!("a content item of an unknown type: {c}"),
        }
    }
    assert!(r.get("isError").is_none_or(Value::is_boolean), "{r}");
}

#[test]
fn legacy_handshake_and_version_negotiation() {
    for (asked, answered) in [
        ("2025-11-25", "2025-11-25"),
        ("2025-06-18", "2025-06-18"),
        ("2025-03-26", "2025-03-26"),
        ("2024-11-05", "2025-11-25"),
        ("2099-01-01", "2025-11-25"),
    ] {
        let mut s = Server::start("init");
        let r = s.initialize(asked);
        let result = &r["result"];
        assert_eq!(result["protocolVersion"], answered, "asked {asked}: {r}");
        assert!(result["capabilities"]["tools"].is_object(), "{r}");
        assert_eq!(result["serverInfo"]["name"], "gtk-smth-mcp");
        assert!(result["serverInfo"]["version"].is_string());
        assert!(
            result["instructions"]
                .as_str()
                .unwrap()
                .contains("smth_act")
        );
        let p = s.request(2, "ping", json!({}));
        assert_eq!(p["result"], json!({}));
        let t = s.request(3, "tools/list", json!({}));
        assert!(t["result"]["tools"].as_array().unwrap().len() == 8, "{t}");
        // (Legacy results carry no 2026 fields.)
        assert!(t["result"].get("resultType").is_none(), "{t}");
    }
}

#[test]
fn stateless_requests() {
    let mut s = Server::start("modern");
    // Without `_meta` and without `initialize`: invalid params, naming what it wants.
    let r = s.request(1, "tools/list", json!({}));
    assert_eq!(code(&r), -32602, "{r}");
    assert!(
        r["error"]["data"]["supported"]
            .as_array()
            .unwrap()
            .contains(&json!(MODERN))
    );
    // `server/discover`.
    let d = s.modern(2, "server/discover", json!({}));
    let result = &d["result"];
    assert_eq!(result["resultType"], "complete", "{d}");
    assert_eq!(result["supportedVersions"], json!([MODERN]));
    assert!(result["capabilities"]["tools"].is_object());
    assert_eq!(
        result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "gtk-smth-mcp"
    );
    assert!(result["instructions"].is_string());
    assert!(result["ttlMs"].is_number() && result["cacheScope"].is_string());
    // `tools/list`: every tool with a name of the allowed characters, a description, an
    // object schema; the 2026 fields.
    let t = s.modern(3, "tools/list", json!({}));
    let result = &t["result"];
    assert_eq!(result["resultType"], "complete");
    assert!(result["ttlMs"].is_number() && result["cacheScope"].is_string());
    let names: Vec<&str> = result["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            assert_eq!(t["inputSchema"]["type"], "object", "{t}");
            assert!(
                t["description"].is_string() && t["title"].is_string(),
                "{t}"
            );
            t["name"].as_str().unwrap()
        })
        .collect();
    assert_eq!(
        names,
        [
            "smth_apps",
            "smth_launch",
            "smth_tree",
            "smth_find",
            "smth_node",
            "smth_wait",
            "smth_picture",
            "smth_act"
        ]
    );
    // A version it doesn't serve: -32022 with what it does.
    s.write(
        &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list", "params": {"_meta": {
        "io.modelcontextprotocol/protocolVersion": "2099-01-01",
        "io.modelcontextprotocol/clientCapabilities": {}}}})
        .to_string(),
    );
    let r = s.read();
    assert_eq!(code(&r), -32022, "{r}");
    assert_eq!(r["error"]["data"]["requested"], "2099-01-01");
    // The client's capabilities missing: invalid params.
    s.write(
        &json!({"jsonrpc": "2.0", "id": 5, "method": "tools/list", "params": {"_meta": {
        "io.modelcontextprotocol/protocolVersion": MODERN}}})
        .to_string(),
    );
    assert_eq!(code(&s.read()), -32602);
    // A tool call: no app runs here, a tool error (not a protocol error) saying so.
    let c = s.modern(
        6,
        "tools/call",
        json!({"name": "smth_tree", "arguments": {}}),
    );
    check_tool_result(&c["result"]);
    assert_eq!(c["result"]["isError"], true, "{c}");
    assert_eq!(c["result"]["resultType"], "complete");
    assert!(
        c["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("smth_launch")
    );
}

#[test]
fn json_rpc_errors() {
    let mut s = Server::start("errors");
    s.initialize("2025-06-18");
    s.write("{not json");
    let r = s.read();
    assert_eq!(code(&r), -32700);
    assert_eq!(r["id"], Value::Null);
    s.write(r#"{"jsonrpc":"2.0","id":2}"#);
    assert_eq!(code(&s.read()), -32600);
    s.write(r#"{"jsonrpc":"1.0","id":3,"method":"ping"}"#);
    assert_eq!(code(&s.read()), -32600);
    assert_eq!(code(&s.request(4, "resources/list", json!({}))), -32601);
    let r = s.request(
        5,
        "tools/call",
        json!({"name": "no_such_tool", "arguments": {}}),
    );
    assert_eq!(code(&r), -32602);
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no_such_tool")
    );
    assert_eq!(
        code(&s.request(6, "tools/call", json!({"arguments": {}}))),
        -32602
    );
    // Wrong arguments are tool errors the model can read and fix.
    for (id, name, args, says) in [
        (7, "smth_find", json!({}), "`query` is missing"),
        (
            8,
            "smth_tree",
            json!({"rooot": 1}),
            "unknown argument `rooot`",
        ),
        (9, "smth_launch", json!({"command": "ls -l"}), "is an array"),
        (10, "smth_launch", json!({"command": []}), "non-empty"),
    ] {
        let r = s.request(id, "tools/call", json!({"name": name, "arguments": args}));
        check_tool_result(&r["result"]);
        assert_eq!(r["result"]["isError"], true, "{r}");
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(says), "{name}: {text}");
    }
    // Notifications get no answer; the next request's answer comes next.
    s.write(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":99}}"#);
    s.write(r#"{"jsonrpc":"2.0","method":"notifications/whatever"}"#);
    assert_eq!(s.request(11, "ping", json!({}))["result"], json!({}));
    // Batches are not part of 2025-06-18.
    s.write(r#"[{"jsonrpc":"2.0","id":12,"method":"ping"}]"#);
    assert_eq!(code(&s.read()), -32600);
}

#[test]
fn batches_in_2025_03_26() {
    let mut s = Server::start("batch");
    s.initialize("2025-03-26");
    s.write(r#"[{"jsonrpc":"2.0","id":2,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/x"},{"jsonrpc":"2.0","id":3,"method":"tools/list"}]"#);
    let r = s.read();
    let a = r.as_array().expect("a batch answered with a batch");
    assert_eq!(a.len(), 2, "{r}");
    assert_eq!(a[0]["id"], 2);
    assert_eq!(a[1]["result"]["tools"].as_array().unwrap().len(), 8);
}

#[test]
fn launching_something_that_never_listens() {
    let mut s = Server::start("launch");
    s.initialize("2025-11-25");
    // A program that isn't a gtk-smth app ends before it listens: a clear tool error.
    let r = s.request(
        2,
        "tools/call",
        json!({"name": "smth_launch", "arguments": {"command": ["true"]}}),
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("exited with status 0 before it listened"),
        "{text}"
    );
    // One that keeps running without a socket: stopped after the timeout.
    let r = s.request(
        3,
        "tools/call",
        json!({"name": "smth_launch", "arguments": {"command": ["sleep", "30"], "timeout_ms": 300}}),
    );
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        r["result"]["isError"] == true && text.contains("didn't open its socket"),
        "{text}"
    );
    // Nothing there.
    let r = s.request(
        4,
        "tools/call",
        json!({"name": "smth_launch", "arguments": {"command": ["/no/such/program"]}}),
    );
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        r["result"]["isError"] == true && text.contains("can't start"),
        "{text}"
    );
    // A launched program's standard output never reaches the protocol's: this one
    // prints and ends; the next answer is still the first line that comes.
    let r = s.request(
        5,
        "tools/call",
        json!({"name": "smth_launch", "arguments": {"command": ["echo", "noise"]}}),
    );
    assert_eq!(r["result"]["isError"], true);
    assert_eq!(s.request(6, "ping", json!({}))["result"], json!({}));
}

#[test]
fn a_hidden_session_keeps_its_isolation() {
    let mut s = Server::start("isolation");
    s.initialize("2025-11-25");
    // Variables that would point the session at the owner's bus, displays, settings or
    // directories (or name the directory removed at its end) are refused before anything
    // starts.
    for (id, k) in [
        (2, "SMTH_HEADLESS_TMP"),
        (3, "XDG_CONFIG_HOME"),
        (4, "DBUS_SESSION_BUS_ADDRESS"),
        (5, "GSETTINGS_BACKEND"),
        (6, "HOME"),
        (7, "WAYLAND_DISPLAY"),
    ] {
        let r = s.request(
            id,
            "tools/call",
            json!({"name": "smth_launch", "arguments": {"command": ["true"], "session": "hidden",
                "env": {"RUST_LOG": "debug", k: "/tmp"}}}),
        );
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            r["result"]["isError"] == true
                && text.contains(&format!(
                    "`env.{k}` would undo the hidden session's isolation"
                )),
            "{text}"
        );
    }
    // A name no variable can have.
    let r = s.request(
        8,
        "tools/call",
        json!({"name": "smth_launch", "arguments": {"command": ["true"], "env": {"A=B": "c"}}}),
    );
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        r["result"]["isError"] == true && text.contains("can't be a variable's"),
        "{text}"
    );
}

#[test]
fn answers_still_come_after_standard_input_closes() {
    let mut s = Server::start("eof");
    s.initialize("2025-11-25");
    s.write(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"smth_apps","arguments":{}}}"#);
    s.stdin.take();
    let r = s.read();
    assert_eq!(r["id"], 2);
    check_tool_result(&r["result"]);
    assert!(
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("no app"),
        "{r}"
    );
    let status = s.child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn a_cancelled_call_is_not_answered() {
    let mut s = Server::start("cancel");
    s.initialize("2025-11-25");
    // A call that takes a while (a program that never listens, for 1.5 s), cancelled.
    s.write(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "smth_launch",
        "arguments": {"command": ["sleep", "30"], "timeout_ms": 1500}}}).to_string());
    std::thread::sleep(Duration::from_millis(200));
    s.write(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2,"reason":"test"}}"#);
    assert_eq!(s.request(3, "ping", json!({}))["result"], json!({}));
    std::thread::sleep(Duration::from_millis(2000));
    // The next message is the next request's answer: the cancelled call's never came.
    assert_eq!(s.request(4, "ping", json!({}))["id"], 4);
    // An id used again after it was answered is answered again.
    assert_eq!(s.request(2, "ping", json!({}))["result"], json!({}));
}
