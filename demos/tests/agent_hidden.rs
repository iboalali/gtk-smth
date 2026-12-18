//! Hidden sessions: `gtk-smth-mcp`'s `smth_launch` with `session: "hidden"`, its
//! `--run-hidden`, and the Python client's `launch(…, session='hidden')`. Each starts an
//! app in a private, invisible GNOME session of its own (a bus, a headless shell, a
//! virtual monitor), where real input goes through that shell's Mutter with no dialog.
//!
//! - real input there at scales 1 and 2, left to right and right to left: clicks (a
//!   button, a canvas only real input reaches), typing with characters the keyboard
//!   lacks, a drag on a slider (the right way for the direction), a touch swipe that
//!   scrolls; `agent-cases`' pad (a click, a mouse drag, a touch swipe) in a second hidden
//!   session at the same time; the in-app actions and pictures there too (the picture at
//!   the session's scale);
//! - the end of a session: the app quitting, `smth_apps` `stop`, an app that never
//!   listens, the server's standard input closing and the server killed: no process of
//!   the session, no directory, no socket left;
//! - the owner's look: settings read from the owner's (here a test's own) dconf database
//!   reach the app (a dark color scheme, a larger text scale), and that database is
//!   never written;
//! - the viewer (`view: true`, `mutter-devkit`) where it is installed: its window in the
//!   outer (test) session, a real click that doesn't move that session's pointer;
//! - the Python client.
//!
//! These sessions run nested in the test session (`demos/scripts/headless.sh`), never on
//! a desktop; skipped elsewhere. Needs `gtk-smth-mcp` built next to the demos (`cargo
//! test --workspace` builds it).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use gtk::{glib, prelude::*};
use serde_json::{Value, json};

fn mcp_binary() -> PathBuf {
    let p = Path::new(env!("CARGO_BIN_EXE_controls")).with_file_name("gtk-smth-mcp");
    assert!(
        p.exists(),
        "{} isn't built: cargo build -p gtk-smth-agent --bin gtk-smth-mcp",
        p.display()
    );
    p
}

/// The server over its standard input and output (2025-11-25, after `initialize`).
struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    early: HashMap<u64, Value>,
    next: u64,
}

impl Mcp {
    fn start(env: &[(&str, &Path)]) -> Mcp {
        let mut cmd = Command::new(mcp_binary());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd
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
        let mut mcp = Mcp {
            stdin: child.stdin.take(),
            child,
            lines,
            early: HashMap::new(),
            next: 0,
        };
        let r = mcp.request(
            "initialize",
            json!({"protocolVersion": "2025-11-25", "capabilities": {},
                   "clientInfo": {"name": "agent_hidden test", "version": "1"}}),
        );
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25", "{r}");
        mcp.write(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        mcp
    }

    fn write(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("standard input open");
        let mut line = serde_json::to_vec(message).unwrap();
        line.push(b'\n');
        stdin.write_all(&line).unwrap();
        stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let end = Instant::now() + Duration::from_secs(90);
        loop {
            if let Some(v) = self.early.remove(&id) {
                return v;
            }
            let left = end.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("no answer to {method} in 90 s"));
            let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
                panic!("standard output carried something not JSON ({e}): {line:?}")
            });
            let got = v["id"].as_u64().unwrap_or_else(|| panic!("an id: {v}"));
            self.early.insert(got, v);
        }
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        let r = self.request("tools/call", json!({"name": name, "arguments": args}));
        r.get("result")
            .unwrap_or_else(|| panic!("{name} answered with a protocol error: {r}"))
            .clone()
    }

    /// The text of a call that must succeed.
    fn ok(&mut self, name: &str, args: Value) -> String {
        let what = format!("{name} {args}");
        let r = self.call(name, args);
        assert!(
            r.get("isError").is_none_or(|e| e == false),
            "{what} failed: {}",
            text(&r)
        );
        text(&r)
    }

    /// The text of a call that must fail as a tool error.
    fn fails(&mut self, name: &str, args: Value) -> String {
        let what = format!("{name} {args}");
        let r = self.call(name, args);
        assert_eq!(
            r["isError"],
            true,
            "{what} should have failed: {}",
            text(&r)
        );
        text(&r)
    }

    /// Ends the server by closing its standard input, as a client does; waits for it.
    fn close(mut self) {
        self.stdin.take();
        let start = Instant::now();
        while self.child.try_wait().unwrap().is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the server ends when its standard input closes"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn text(r: &Value) -> String {
    r["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"] == "text")
        .map(|c| c["text"].as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The image of a result, decoded by GDK: its size and its mean brightness (0 to 1).
fn image(r: &Value) -> (i32, i32, f64) {
    let data = r["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "image")
        .unwrap_or_else(|| panic!("an image: {}", text(r)))["data"]
        .as_str()
        .unwrap()
        .to_string();
    let bytes = glib::base64_decode(&data);
    let texture = gtk::gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).expect("a PNG");
    let (w, h) = (texture.width(), texture.height());
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    texture.download(&mut pixels, w as usize * 4);
    let sum: f64 = pixels
        .chunks(4)
        .map(|p| (p[0] as f64 + p[1] as f64 + p[2] as f64) / (3.0 * 255.0))
        .sum();
    (w, h, sum / (w * h) as f64)
}

fn default_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"))
        .join("gtk-smth-agent")
}

/// The hidden session a launch reply names (`smth-hidden-…`).
fn session_name(launched: &str) -> String {
    launched
        .split_whitespace()
        .find(|w| w.starts_with("smth-hidden-"))
        .unwrap_or_else(|| panic!("a hidden session in:\n{launched}"))
        .trim_end_matches([',', ')', ':'])
        .to_string()
}

/// The socket a launch reply names.
fn socket_of(launched: &str) -> PathBuf {
    let s = launched
        .split_whitespace()
        .find(|w| w.ends_with(".sock"))
        .unwrap_or_else(|| panic!("a socket in:\n{launched}"));
    PathBuf::from(s)
}

/// The processes that carry a session's mark.
fn marked(name: &str) -> Vec<(u32, String)> {
    let mark = format!("SMTH_HEADLESS_NAME={name}");
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read(format!("/proc/{pid}/environ"))
                .is_ok_and(|env| env.split(|&b| b == 0).any(|v| v == mark.as_bytes()))
        })
        .map(|pid| {
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            (pid, comm.trim().to_string())
        })
        .collect()
}

/// What is left of a session: its processes, its directory, its display's socket and
/// the app's agent socket.
fn left_of(name: &str, socket: Option<&Path>) -> Vec<String> {
    let mut left: Vec<String> = marked(name)
        .into_iter()
        .map(|(pid, comm)| format!("process {pid} {comm}"))
        .collect();
    let dir = default_dir().join(name.trim_start_matches("smth-"));
    let rt = default_dir().parent().unwrap().to_path_buf();
    for p in [dir, rt.join(name), rt.join(format!("{name}.lock"))]
        .into_iter()
        .chain(socket.map(Path::to_path_buf))
    {
        if p.exists() {
            left.push(p.display().to_string());
        }
    }
    left
}

/// Waits (15 s at most) until nothing of the session is left; what is, if anything.
fn gone(name: &str, socket: Option<&Path>) -> Vec<String> {
    let start = Instant::now();
    loop {
        let left = left_of(name, socket);
        if left.is_empty() || start.elapsed() > Duration::from_secs(15) {
            return left;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The tree line of the first node a query matches.
fn find(mcp: &mut Mcp, app: &str, query: &str) -> String {
    let t = mcp.ok("smth_find", json!({"query": query, "app": app}));
    t.lines()
        .next()
        .unwrap_or_else(|| panic!("{query} in {app}"))
        .to_string()
}

fn id_of(line: &str) -> u64 {
    line.trim_start()
        .strip_prefix('[')
        .and_then(|l| l.split(']').next())
        .and_then(|i| i.parse().ok())
        .unwrap_or_else(|| panic!("an id in {line:?}"))
}

/// A node's box from its tree line (`@x,y w×h`): its width and height.
fn box_size(line: &str) -> (f64, f64) {
    let size = line
        .split_whitespace()
        .find(|w| w.contains('×') && w.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .unwrap_or_else(|| panic!("a size in {line:?}"));
    let (w, h) = size.split_once('×').unwrap();
    (w.parse().unwrap(), h.parse().unwrap())
}

/// The demo's `Last: …` label.
fn last(mcp: &mut Mcp, app: &str) -> String {
    let l = find(mcp, app, "label \"Last: *\"");
    l.split_once("\"Last: ")
        .and_then(|(_, r)| r.split_once('"'))
        .map(|(s, _)| s.to_string())
        .unwrap_or_default()
}

/// A value after `key` in a line (`value=55/…`, `scroll=y 397/…`).
fn number_after(line: &str, key: &str) -> f64 {
    line.split_once(key)
        .and_then(|(_, r)| r.split('/').next())
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or_else(|| panic!("{key} in {line:?}"))
}

#[derive(Default)]
struct Checks(Vec<String>);

impl Checks {
    fn check(&mut self, what: &str, ok: bool) {
        println!("  check {what}: {}", if ok { "ok" } else { "FAILED" });
        if !ok {
            self.0.push(what.to_string());
        }
    }
}

/// Real input in hidden sessions at `scale`, left to right or right to left; with
/// `agent-cases` in a second session at the same time (left to right: the demo has no
/// right to left).
fn real_input(scale: f64, rtl: bool) {
    let mut c = Checks::default();
    let mut mcp = Mcp::start(&[]);
    let mut env = json!({});
    if rtl {
        env["SMTH_RTL"] = json!("1");
    }
    let launched = mcp.ok(
        "smth_launch",
        json!({"command": [env!("CARGO_BIN_EXE_controls")], "session": "hidden",
               "scale": scale, "env": env, "quiet": true}),
    );
    let name = session_name(&launched);
    let socket = socket_of(&launched);
    c.check(
        &format!("controls launched in a hidden session at scale {scale}:\n{launched}"),
        launched.contains(&format!("scale {scale}")),
    );
    let app = "Controls";
    let apps = mcp.ok("smth_apps", json!({"real": "check"}));
    c.check(
        &format!("smth_apps: hidden, real input through Mutter with no dialog:\n{apps}"),
        apps.contains(&format!("session {name}"))
            && apps.contains("in a hidden session")
            && apps.contains("available; backend mutter"),
    );

    let r = mcp.ok(
        "smth_act",
        json!({"action": "click", "target": "button \"Say hello\"", "real": true}),
    );
    c.check(
        &format!("a real click ({})", last(&mut mcp, app)),
        r.contains("real, through Mutter's remote desktop") && last(&mut mcp, app) == "hello",
    );
    let r = mcp.ok(
        "smth_act",
        json!({"action": "click", "target": "img \"Canvas\"", "real": true}),
    );
    c.check(
        &format!("a real click on a canvas only real input reaches ({r:.80})"),
        last(&mut mcp, app) == "canvas clicked",
    );
    mcp.ok(
        "smth_act",
        json!({"action": "type", "target": "text-box \"Name\"", "text": "Zoë Ünal €5 ✓",
               "replace": true, "real": true}),
    );
    mcp.ok(
        "smth_act",
        json!({"action": "key", "target": "text-box \"Name\"", "key": "Return", "real": true}),
    );
    c.check(
        &format!(
            "typed with characters the keyboard lacks, then Return ({})",
            last(&mut mcp, app)
        ),
        last(&mut mcp, app) == "name Zoë Ünal €5 ✓",
    );
    // A drag along the slider, from its middle to four fifths of it: its value follows
    // the pointer, the other way round right to left.
    let slider = find(&mut mcp, app, "slider \"Volume\"");
    let (w, h) = box_size(&slider);
    mcp.ok(
        "smth_act",
        json!({"action": "drag", "target": id_of(&slider), "real": true,
               "at": {"x": w * 0.5, "y": h / 2.0},
               "to": id_of(&slider), "to_at": {"x": w * 0.8, "y": h / 2.0}}),
    );
    let value = number_after(&find(&mut mcp, app, "slider \"Volume\""), "value=");
    c.check(
        &format!("a real drag on the slider: value {value}"),
        if rtl {
            (5.0..35.0).contains(&value)
        } else {
            (65.0..95.0).contains(&value)
        },
    );
    // A touch swipe up the page scrolls it down.
    let page = find(&mut mcp, app, "generic");
    let page = mcp
        .ok("smth_tree", json!({}))
        .lines()
        .find(|l| l.contains("scroll=y"))
        .map(str::to_string)
        .unwrap_or(page);
    let r = mcp.ok(
        "smth_act",
        json!({"action": "swipe", "target": id_of(&page), "dy": -200, "real": true}),
    );
    let y = number_after(
        &find(&mut mcp, app, &format!("[{}]", id_of(&page))),
        "scroll=y ",
    );
    c.check(
        &format!("a touch swipe scrolls the page ({y}; {r:.60})"),
        y > 100.0,
    );
    // In the app, and pictures.
    let r = mcp.ok(
        "smth_act",
        json!({"action": "check", "target": "checkbox \"Subscribe\""}),
    );
    c.check(
        &format!("an action in the app ({})", last(&mut mcp, app)),
        !r.contains("real") && last(&mut mcp, app).contains("subscribe"),
    );
    let window = mcp.ok("smth_apps", json!({}));
    let size = window
        .lines()
        .find(|l| l.contains("window [") && l.contains("\"Controls\""))
        .map(box_size)
        .unwrap_or_else(|| panic!("the window in:\n{window}"));
    let pic = mcp.call("smth_picture", json!({"scale": "device", "marks": false}));
    let (pw, ph, _) = image(&pic);
    c.check(
        &format!(
            "a picture at the session's scale: {pw}×{ph} for {}×{} at {scale}",
            size.0, size.1
        ),
        (pw as f64 - size.0 * scale).abs() <= 1.0 && (ph as f64 - size.1 * scale).abs() <= 1.0,
    );

    // A second app in a hidden session of its own, at the same time.
    let mut second = None;
    if !rtl {
        let launched = mcp.ok(
            "smth_launch",
            json!({"command": [env!("CARGO_BIN_EXE_agent-cases")], "session": "hidden",
                   "scale": scale, "quiet": true}),
        );
        let name2 = session_name(&launched);
        c.check(
            &format!("a second hidden session ({name2}, the first {name})"),
            name2 != name,
        );
        let app2 = "AgentCases";
        let pad = id_of(&find(&mut mcp, app2, "img \"Pad\""));
        for (req, want) in [
            (json!({"action": "click"}), "pad button 1 ×1 mouse"),
            (
                json!({"action": "drag", "at": {"x": 40, "y": 30}, "to": pad, "to_at": {"x": 200, "y": 90}}),
                "pad drag 160,60 mouse",
            ),
            (
                json!({"action": "swipe", "dx": 150, "at": {"x": 60, "y": 60}}),
                "pad drag 150,0 touch",
            ),
        ] {
            let mut req = req;
            req["target"] = json!(pad);
            req["real"] = json!(true);
            req["app"] = json!(app2);
            mcp.ok("smth_act", req.clone());
            let got = last(&mut mcp, app2);
            c.check(&format!("{req}: {want:?} ({got:?})"), got == want);
        }
        // The first one still answers real input.
        mcp.ok(
            "smth_act",
            json!({"action": "click", "target": "button \"Say hello\"", "real": true, "app": app}),
        );
        c.check(
            "the first app still takes real input",
            last(&mut mcp, app) == "hello",
        );
        let apps = mcp.ok("smth_apps", json!({}));
        c.check(
            &format!("both listed in their hidden sessions:\n{apps}"),
            apps.contains(&format!("session {name}")) && apps.contains(&format!("session {name2}")),
        );
        second = Some((name2, socket_of(&launched)));
    }

    mcp.close();
    let left = gone(&name, Some(&socket));
    c.check(
        &format!("the server closed: nothing of {name} left {left:?}"),
        left.is_empty(),
    );
    if let Some((name2, socket2)) = second {
        let left = gone(&name2, Some(&socket2));
        c.check(
            &format!("nothing of {name2} left {left:?}"),
            left.is_empty(),
        );
    }
    assert!(
        c.0.is_empty(),
        "hidden real input at scale {scale}{}: {} failed",
        if rtl { ", right to left" } else { "" },
        c.0.len()
    );
}

/// The ends of a session: the app quits, `stop`, an app that never listens, the server
/// killed.
fn ends() {
    let mut c = Checks::default();
    let mut mcp = Mcp::start(&[]);
    let launch = |mcp: &mut Mcp| {
        let l = mcp.ok(
            "smth_launch",
            json!({"command": [env!("CARGO_BIN_EXE_controls")], "session": "hidden", "quiet": true}),
        );
        (session_name(&l), socket_of(&l))
    };

    // The app quits (here: it is killed): the session ends with it.
    let (name, socket) = launch(&mut mcp);
    let apps = mcp.ok("smth_apps", json!({}));
    let pid = apps
        .lines()
        .find_map(|l| l.split_once("org.example.Controls pid "))
        .and_then(|(_, r)| r.split(' ').next())
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or_else(|| panic!("the app's pid in:\n{apps}"));
    let _ = Command::new("kill").arg(pid.to_string()).status();
    let left = gone(&name, Some(&socket));
    c.check(
        &format!("the app gone: nothing of its session left {left:?}"),
        left.is_empty(),
    );
    let e = mcp.fails("smth_tree", json!({}));
    c.check(
        &format!("a call after it says how it ended ({e})"),
        e.contains("signal 15"),
    );

    // Stopped with smth_apps.
    let (name, socket) = launch(&mut mcp);
    let r = mcp.ok("smth_apps", json!({"stop": "Controls"}));
    let left = left_of(&name, Some(&socket));
    c.check(
        &format!("stopped ({r:.40}): nothing left at once {left:?}"),
        left.is_empty(),
    );

    // A program that never listens (a release build would not): stopped at the timeout.
    let e = mcp.fails(
        "smth_launch",
        json!({"command": ["sleep", "60"], "session": "hidden", "timeout_ms": 6000}),
    );
    let pid = mcp.child.id();
    let leftover = std::fs::read_dir(default_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&format!("hidden-{pid}-")))
        .collect::<Vec<_>>();
    c.check(
        &format!("never listened: refused ({e}), nothing left {leftover:?}"),
        e.contains("didn't open its socket") && leftover.is_empty(),
    );

    // Two sessions, then the server killed: both end.
    let (a, sa) = launch(&mut mcp);
    let (b, sb) = launch(&mut mcp);
    let _ = mcp.child.kill();
    let _ = mcp.child.wait();
    for (name, socket) in [(a, sa), (b, sb)] {
        let left = gone(&name, Some(&socket));
        c.check(
            &format!("the server killed: nothing of {name} left {left:?}"),
            left.is_empty(),
        );
    }
    assert!(c.0.is_empty(), "hidden session ends: {} failed", c.0.len());
}

/// A directory of the test's own, removed afterwards.
struct TempDir(PathBuf);

impl TempDir {
    fn new(what: &str) -> TempDir {
        let p = std::env::temp_dir().join(format!("gtk-smth-hidden-{what}-{}", std::process::id()));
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

/// The owner's look: a configuration directory of the test's own stands for the
/// owner's, with a dconf database made by `dconf compile` (dark, text scaled 1.5). The
/// hidden session starts with those values; the database is never written.
fn owner_look() {
    if Command::new("dconf").arg("help").output().is_err() {
        println!("  (no dconf: skipped)");
        return;
    }
    let mut c = Checks::default();
    let owner = TempDir::new("owner");
    let keyfiles = owner.0.join("keyfiles.d");
    std::fs::create_dir_all(&keyfiles).unwrap();
    std::fs::write(
        keyfiles.join("00-look"),
        "[org/gnome/desktop/interface]\ncolor-scheme='prefer-dark'\ntext-scaling-factor=1.5\n",
    )
    .unwrap();
    let config = owner.0.join("config");
    std::fs::create_dir_all(config.join("dconf")).unwrap();
    let db = config.join("dconf/user");
    let ok = Command::new("dconf")
        .arg("compile")
        .arg(&db)
        .arg(&keyfiles)
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "dconf compile");
    let before = std::fs::read(&db).unwrap();

    let look = |config: Option<&Path>| {
        let env: Vec<(&str, &Path)> = config.map(|c| ("XDG_CONFIG_HOME", c)).into_iter().collect();
        let mut mcp = Mcp::start(&env);
        let launched = mcp.ok(
            "smth_launch",
            json!({"command": [env!("CARGO_BIN_EXE_controls")], "session": "hidden", "quiet": true}),
        );
        let label = box_size(&find(&mut mcp, "Controls", "label \"Last: *\""));
        let (_, _, light) = image(&mcp.call("smth_picture", json!({"marks": false})));
        let name = session_name(&launched);
        mcp.close();
        (launched, label, light, name)
    };
    let (launched, label, light, name) = look(Some(&config));
    let (_, label0, light0, name0) = look(None);
    c.check(
        &format!("the owner's two settings read:\n{launched}"),
        launched.contains("the owner's look: 2 settings"),
    );
    c.check(
        &format!("dark: brightness {light:.2} against {light0:.2}"),
        light < 0.35 && light0 > 0.6,
    );
    c.check(
        &format!(
            "text scaled: the status line {}px high against {}px",
            label.1, label0.1
        ),
        label.1 > label0.1 * 1.3,
    );
    c.check(
        "the owner's database unchanged",
        std::fs::read(&db).unwrap() == before,
    );
    for n in [name, name0] {
        let left = gone(&n, None);
        c.check(&format!("nothing of {n} left {left:?}"), left.is_empty());
    }
    assert!(c.0.is_empty(), "the owner's look: {} failed", c.0.len());
}

/// An outer session's D-Bus call (the test session's own shell), as `gdbus` prints it.
fn outer(dest: &str, path: &str, method: &str, args: &[&str]) -> String {
    let out = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            dest,
            "--object-path",
            path,
            "--method",
            method,
        ])
        .args(args)
        .output()
        .expect("gdbus");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn outer_pointer() -> String {
    outer(
        "org.gnome.Shell",
        "/org/gnome/Shell",
        "org.gnome.Shell.Eval",
        &["global.get_pointer().slice(0, 2).join(',')"],
    )
}

fn outer_windows() -> String {
    outer(
        "org.gnome.Shell.Introspect",
        "/org/gnome/Shell/Introspect",
        "org.gnome.Shell.Introspect.GetWindows",
        &[],
    )
}

/// The viewer (`view: true`): only where `mutter-devkit` is installed (or named by
/// `GTK_SMTH_MDK`). Its window opens in the test session, which stands for the owner's
/// desktop here; the test session's pointer doesn't move.
fn viewer() {
    let mdk = std::env::var_os("GTK_SMTH_MDK")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/libexec/mutter-devkit"));
    if !mdk.is_file() {
        let mut mcp = Mcp::start(&[]);
        let e = mcp.fails(
            "smth_launch",
            json!({"command": [env!("CARGO_BIN_EXE_controls")], "session": "hidden", "view": true}),
        );
        assert!(e.contains("mutter-dev-bin"), "says what to install: {e}");
        println!(
            "  ({} isn't installed: the viewer itself skipped)",
            mdk.display()
        );
        return;
    }
    let mut c = Checks::default();
    let mut mcp = Mcp::start(&[]);
    let pointer = outer_pointer();
    let launched = mcp.ok(
        "smth_launch",
        json!({"command": [env!("CARGO_BIN_EXE_controls")], "session": "hidden",
               "view": true, "quiet": true}),
    );
    let name = session_name(&launched);
    let windows = outer_windows();
    c.check(
        &format!("the viewer's window in the outer session: {windows:.300}"),
        windows.contains("org.gnome.Mutter.Mdk"),
    );
    mcp.ok(
        "smth_act",
        json!({"action": "click", "target": "button \"Say hello\"", "real": true}),
    );
    c.check(
        "a real click in the viewed session",
        last(&mut mcp, "Controls") == "hello",
    );
    let after = outer_pointer();
    c.check(
        &format!("the outer pointer didn't move ({pointer} → {after})"),
        pointer == after && !pointer.is_empty(),
    );
    mcp.close();
    let left = gone(&name, None);
    c.check(&format!("nothing of {name} left {left:?}"), left.is_empty());
    let start = Instant::now();
    while outer_windows().contains("org.gnome.Mutter.Mdk")
        && start.elapsed() < Duration::from_secs(5)
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    c.check(
        "the viewer's window closed with the session",
        !outer_windows().contains("org.gnome.Mutter.Mdk"),
    );
    assert!(c.0.is_empty(), "the viewer: {} failed", c.0.len());
}

/// `--run-hidden` through the Python client: `launch(…, session='hidden')`.
fn python() {
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
    let script = r#"
import json, sys
from smth_agent import launch
with launch([sys.argv[1]], options='quiet', session='hidden', scale=2) as app:
    hello = app.hello()
    r = app.click('button "Say hello"', real=True)
    last = app.lines('label "Last: *"')
    print(json.dumps({'session': hello.get('session'), 'via': r['via'], 'last': last, 'windows': app.windows()}))
"#;
    let out = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(env!("CARGO_BIN_EXE_controls"))
        .env("PYTHONPATH", &scripts)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("GTK_SMTH_MCP", mcp_binary())
        .output()
        .expect("python3");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "the Python client: {stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let r: Value = serde_json::from_str(stdout.trim()).expect("its JSON");
    let name = r["session"].as_str().unwrap_or_default().to_string();
    let mut c = Checks::default();
    c.check(
        &format!("the Python client in a hidden session: {r}"),
        name.starts_with("smth-hidden-")
            && r["via"].as_str().is_some_and(|v| v.contains("Mutter"))
            && r["last"].to_string().contains("Last: hello")
            && r["windows"].to_string().contains("scale 2"),
    );
    let left = gone(&name, None);
    c.check(&format!("nothing of {name} left {left:?}"), left.is_empty());
    assert!(c.0.is_empty(), "the Python client: {} failed", c.0.len());
}

fn run(name: &str, f: impl FnOnce()) {
    println!("test {name} ...");
    f();
    println!("test {name} ... ok");
}

fn main() {
    let session = std::env::var("SMTH_TEST_SESSION").ok();
    if session.is_none() || std::env::var("WAYLAND_DISPLAY").ok() != session {
        println!(
            "not in the test session (demos/scripts/headless.sh): skipping the hidden session tests"
        );
        return;
    }
    let only = std::env::args().nth(1).filter(|a| !a.starts_with('-'));
    let wanted = |n: &str| only.as_deref().is_none_or(|o| n.contains(o));
    for (name, scale, rtl) in [
        ("hidden_real_input", 1.0, false),
        ("hidden_real_input_scale_2", 2.0, false),
        ("hidden_real_input_rtl", 1.0, true),
        ("hidden_real_input_rtl_scale_2", 2.0, true),
    ] {
        if wanted(name) {
            run(name, || real_input(scale, rtl));
        }
    }
    if wanted("hidden_ends") {
        run("hidden_ends", ends);
    }
    if wanted("hidden_owner_look") {
        run("hidden_owner_look", owner_look);
    }
    if wanted("hidden_viewer") {
        run("hidden_viewer", viewer);
    }
    if wanted("hidden_python") {
        run("hidden_python", python);
    }
}
