//! The agent interface (`gtk-smth-agent`) from outside, as an agent or a test uses it: the
//! demos started as they are with `GTK_SMTH_AGENT` set to a socket path, and read over
//! that socket (JSON lines).
//!
//! - `long-list` at rest: roles, names, states and values; boxes in window logical
//!   pixels (inside the window, rows stacked edge to edge across the list, the buttons
//!   inside their rows, the same sizes at scale 1 and 2); `find`, `node`; the errors.
//! - `long-list`'s change tour (`SMTH_DEMO`): rows gliding (`~row`), each id always on
//!   the same row while the list view recycles its row widgets for other items, and a
//!   row's id the same before, while and after it moves.
//! - `board`'s tour (`SMTH_BOARD`): a card that moves to another column keeps its id,
//!   `~arrive` on its way, and is in the other column's list after.
//! - `long-list`'s row tour (`SMTH_LIST_TOUR`): a flight listed under `moving:` while it
//!   runs, the window not settled then, and a `wait` for settled answered only after the
//!   last frame that showed it (watched on a second connection).
//! - `tabs` at rest: the tab list, its tabs and their close buttons.
//! - No socket without the switch (unset, or `0`), and the default path with `1`.
//!
//! Once more at scale 2 where the test session's monitor can be set to it
//! (`demos/scripts/headless.sh -s 2560x1600`). Only in the test session
//! (`demos/scripts/headless.sh`); skipped elsewhere. The walk's time on `long-list` and
//! `tabs` is printed.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use serde_json::{Value, json};

#[path = "agent/picture.rs"]
mod picture;

#[path = "agent/act.rs"]
mod act;

#[path = "agent/cases.rs"]
mod cases;

#[path = "agent/real.rs"]
mod real;

/// A directory of this test's own, removed afterwards.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let p =
            std::env::temp_dir().join(format!("gtk-smth-agent-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("a temporary directory");
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A demo started with the switch, and a connection to its socket.
struct App {
    child: Child,
    conn: Conn,
    socket: PathBuf,
    dir: TempDir,
}

struct Conn {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next: u64,
}

impl Conn {
    fn open(path: &Path) -> Conn {
        let s = UnixStream::connect(path).expect("connect to the agent");
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        Conn {
            reader: BufReader::new(s.try_clone().unwrap()),
            writer: s,
            next: 0,
        }
    }

    fn send(&mut self, mut request: Value) -> u64 {
        self.next += 1;
        request["id"] = json!(self.next);
        let mut line = serde_json::to_vec(&request).unwrap();
        line.push(b'\n');
        self.writer.write_all(&line).expect("write a request");
        self.next
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.reader.read_line(&mut line).expect("read a reply");
        serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("a reply that isn't JSON ({e}): {line:?}"))
    }

    fn call(&mut self, request: Value) -> Value {
        let id = self.send(request);
        let reply = self.receive();
        assert_eq!(reply["id"], json!(id), "the reply to request {id}: {reply}");
        reply
    }

    /// A call that may find the app gone (`None`).
    fn try_call(&mut self, mut request: Value) -> Option<Value> {
        self.next += 1;
        request["id"] = json!(self.next);
        let mut line = serde_json::to_vec(&request).unwrap();
        line.push(b'\n');
        self.writer.write_all(&line).ok()?;
        let mut reply = String::new();
        if self.reader.read_line(&mut reply).ok()? == 0 {
            return None;
        }
        serde_json::from_str(&reply).ok()
    }

    /// A call that must succeed.
    fn ok(&mut self, request: Value) -> Value {
        let what = request.to_string();
        let reply = self.call(request);
        assert_eq!(reply["ok"], json!(true), "{what} failed: {reply}");
        reply
    }
}

fn launch(name: &str, env: &[(&str, &str)]) -> App {
    launch_with(name, env, false)
}

/// `launch`, with the demo's standard output to read (`piped`: a tour's check lines).
fn launch_with(name: &str, env: &[(&str, &str)], piped: bool) -> App {
    launch_full(name, env, piped, true, "")
}

/// `launch`, with the text cursor blinking as for a user (`quiet` off).
fn launch_blinking(name: &str, env: &[(&str, &str)]) -> App {
    launch_full(name, env, false, false, "")
}

/// `launch`, with more of the switch's options (`real=off`).
fn launch_options(name: &str, env: &[(&str, &str)], options: &str) -> App {
    launch_full(name, env, false, true, options)
}

fn launch_full(name: &str, env: &[(&str, &str)], piped: bool, quiet: bool, options: &str) -> App {
    let dir = TempDir::new(name);
    let socket = dir.0.join("agent.sock");
    let mut command = Command::new(binary(name));
    command
        .env(
            "GTK_SMTH_AGENT",
            format!(
                "{}{}{}{options}",
                socket.display(),
                if quiet { ",quiet" } else { "" },
                if options.is_empty() { "" } else { "," }
            ),
        )
        .stdout(if piped { Stdio::piped() } else { Stdio::null() })
        .stderr(Stdio::null());
    for (k, v) in env {
        command.env(k, v);
    }
    let mut child = command.spawn().expect("start the demo");
    let start = Instant::now();
    while UnixStream::connect(&socket).is_err() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "{name} exited before it listened"
        );
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{name} never listened on {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let conn = Conn::open(&socket);
    App {
        child,
        conn,
        socket,
        dir,
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn binary(name: &str) -> &'static str {
    match name {
        "long-list" => env!("CARGO_BIN_EXE_long-list"),
        "board" => env!("CARGO_BIN_EXE_board"),
        "tabs" => env!("CARGO_BIN_EXE_tabs"),
        "controls" => env!("CARGO_BIN_EXE_controls"),
        "gallery" => env!("CARGO_BIN_EXE_gallery"),
        "agent-cases" => env!("CARGO_BIN_EXE_agent-cases"),
        "tiles-model" => env!("CARGO_BIN_EXE_tiles-model"),
        _ => unreachable!("{name}"),
    }
}

/// Every node of a JSON tree, depth first, with its ancestors.
fn nodes(tree: &Value) -> Vec<(Value, Vec<Value>)> {
    fn go(n: &Value, path: &mut Vec<Value>, out: &mut Vec<(Value, Vec<Value>)>) {
        out.push((n.clone(), path.clone()));
        path.push(n.clone());
        for c in n["children"].as_array().into_iter().flatten() {
            go(c, path, out);
        }
        path.pop();
    }
    let mut out = Vec::new();
    go(tree, &mut Vec::new(), &mut out);
    out
}

fn bx(n: &Value) -> [f64; 4] {
    let b = n["box"].as_array().expect("a box");
    [0, 1, 2, 3].map(|k| b[k].as_f64().unwrap())
}

fn has_state(n: &Value, s: &str) -> bool {
    n["states"]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v == s))
}

fn name(n: &Value) -> &str {
    n["name"].as_str().unwrap_or("")
}

fn role(n: &Value) -> &str {
    n["role"].as_str().unwrap_or("")
}

fn inside(inner: [f64; 4], outer: [f64; 4]) -> bool {
    inner[0] >= outer[0] - 0.5
        && inner[1] >= outer[1] - 0.5
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

/// Collects failures instead of stopping at the first.
#[derive(Default)]
struct Checks(Vec<String>);

impl Checks {
    fn check(&mut self, what: &str, ok: bool) {
        if !ok {
            println!("  FAILED: {what}");
            self.0.push(what.to_string());
        }
    }
}

/// The sizes compared between scale 1 and 2: a row's height, a row button's size.
fn long_list_at_rest(scale: f64, sizes: Option<(f64, f64)>) -> (f64, f64) {
    let mut app = launch("long-list", &[]);
    let mut c = Checks::default();
    let hello = app.conn.ok(json!({"cmd": "hello"}));
    c.check(
        "hello: the protocol, the app id, the pid",
        hello["protocol"] == json!(1)
            && hello["app_id"] == json!("org.example.LongList")
            && hello["pid"] == json!(app.child.id()),
    );
    // (long-list's status label repaints every 250 ms: a tree can come within 64 ms of
    // it, and then isn't settled. A few tries, each right after `wait`.)
    let mut tree_after_wait = || {
        app.conn
            .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
        let text = app.conn.ok(json!({"cmd": "tree"}));
        let header = text["tree"]
            .as_str()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .to_string();
        (text, header)
    };
    let (mut text, mut header) = tree_after_wait();
    for _ in 0..4 {
        if header.ends_with("· settled") {
            break;
        }
        (text, header) = tree_after_wait();
    }
    println!("  {header} (walk {} ms)", text["ms"]);
    c.check(
        "the header says settled and the scale",
        header.ends_with("· settled") && header.contains(&format!("scale {}", scale as i64)),
    );
    let tree = app.conn.ok(json!({"cmd": "tree", "format": "json"}));
    let root = &tree["tree"];
    c.check(
        &format!(
            "the root is the window ({} {:?}, scale {}, settled {})",
            role(root),
            name(root),
            root["scale"],
            root["settled"]
        ),
        role(root) == "window"
            && name(root) == "Long list"
            && root["scale"] == json!(scale)
            // (Not necessarily true here: long-list's status label repaints every 250
            // ms, and this tree can come within 64 ms of it.)
            && root["settled"].is_boolean(),
    );
    let win = bx(root);
    let all = nodes(root);
    c.check(
        "every box is inside the window",
        all.iter().all(|(n, _)| inside(bx(n), win)),
    );
    let list = all
        .iter()
        .map(|(n, _)| n)
        .find(|n| role(n) == "list")
        .expect("a list");
    c.check(
        "the list: 5000 rows, scrolled to the top",
        list["values"]["rows"] == json!("5000")
            && list["values"]["scroll"]
                .as_str()
                .is_some_and(|s| s.starts_with("y 0/")),
    );
    let rows: Vec<&Value> = list["children"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| role(n) == "list-item")
        .collect();
    c.check(
        "ten rows at least, named \"Row N: …\"",
        rows.len() >= 10 && rows.iter().all(|r| name(r).starts_with("Row ")),
    );
    let lb = bx(list);
    c.check(
        "each row as wide as the list",
        rows.iter()
            .all(|r| (bx(r)[0] - lb[0]).abs() < 0.5 && (bx(r)[2] - lb[2]).abs() < 0.5),
    );
    c.check(
        "the rows stacked edge to edge",
        rows.windows(2)
            .all(|w| (bx(w[0])[1] + bx(w[0])[3] - bx(w[1])[1]).abs() < 0.5),
    );
    c.check(
        "the first row at the top of the list",
        (bx(rows[0])[1] - lb[1]).abs() < 0.5,
    );
    let row_buttons = |r: &Value| {
        r["children"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| role(b) == "button")
            .cloned()
            .collect::<Vec<_>>()
    };
    c.check(
        "each row: buttons \"Open\" and \"Remove\" inside it",
        rows.iter().all(|r| {
            let b = row_buttons(r);
            b.len() == 2
                && name(&b[0]) == "Open"
                && name(&b[1]) == "Remove"
                && b.iter().all(|b| inside(bx(b), bx(r)))
        }),
    );
    let ids: std::collections::HashSet<u64> =
        all.iter().map(|(n, _)| n["id"].as_u64().unwrap()).collect();
    c.check("ids unique", ids.len() == all.len());
    c.check(
        "rows of a list under a ListAnimator aren't marked recycled",
        rows.iter().all(|r| !has_state(r, "recycled")),
    );
    let find = |role_: &str, name_: &str| {
        all.iter()
            .map(|(n, _)| n)
            .find(|n| role(n) == role_ && name(n) == name_)
            .cloned()
    };
    let animate = find("toggle-button", "Animate");
    c.check(
        "\"Animate\" is a pressed toggle button",
        animate.as_ref().is_some_and(|a| has_state(a, "pressed")),
    );
    c.check(
        "\"Live\" is a toggle button, not pressed",
        find("toggle-button", "Live").is_some_and(|a| !has_state(&a, "pressed")),
    );
    let search = all.iter().map(|(n, _)| n).find(|n| role(n) == "search-box");
    c.check(
        "the search box: empty, placeholder \"Filter\", unlabeled (its label is only a placeholder)",
        search.is_some_and(|s| s["values"]["text"] == json!("") && s["values"]["placeholder"] == json!("Filter") && has_state(s, "unlabeled")),
    );
    c.check(
        "the drop-down \"Store order\": a collapsed combo box",
        find("combo-box", "Store order").is_some_and(|d| has_state(&d, "collapsed")),
    );
    let close = find("button", "Close");
    c.check(
        "the window's close button at its top right",
        close.as_ref().is_some_and(|b| {
            bx(b)[0] + bx(b)[2] <= win[2] + 0.5
                && bx(b)[0] + bx(b)[2] > win[2] - 30.0
                && bx(b)[1] < 20.0
        }),
    );
    let open = row_buttons(rows[0])[0].clone();
    let sizes_here = (bx(rows[0])[3], bx(&open)[2]);
    if let Some(s) = sizes {
        c.check(
            &format!(
                "a row's height and a button's width as at scale 1 ({s:?}, here {sizes_here:?})"
            ),
            s == sizes_here,
        );
    }
    // `find`, `node`.
    let row3 = rows[3];
    let q = format!(
        "list-item {} > button \"Open\"",
        serde_json::to_string(name(row3)).unwrap()
    );
    let found = app.conn.ok(json!({"cmd": "find", "query": q}));
    c.check(
        "find: one match, the row's open button",
        found["ids"]
            .as_array()
            .is_some_and(|a| a.len() == 1 && a[0] == row_buttons(row3)[0]["id"]),
    );
    let node = app.conn.ok(json!({"cmd": "node", "target": q}));
    c.check(
        "node: the button's facts",
        node["type"] == json!("GtkButton")
            && node["role"] == json!("button")
            && node["name"] == json!("Open")
            && node["parent"] == row3["id"]
            && node["line"]
                .as_str()
                .is_some_and(|l| l.contains("button \"Open\" @")),
    );
    let row_node = app.conn.ok(json!({"cmd": "node", "target": row3["id"]}));
    c.check(
        "node: a row shows its model item and position",
        row_node["smth"]["model_item"]["position"] == json!(3),
    );
    let sub = app
        .conn
        .ok(json!({"cmd": "tree", "root": row3["id"], "depth": 0}));
    c.check(
        "tree from a root, cut to a depth",
        sub["tree"]
            .as_str()
            .is_some_and(|t| t.lines().count() == 1 && t.contains("list-item")),
    );
    // The errors.
    let code = |r: &Value| r["error"]["code"].as_str().unwrap_or("").to_string();
    let e = app
        .conn
        .call(json!({"cmd": "node", "target": 999_999_999u64}));
    c.check(
        &format!("an id never given: unknown ({e})"),
        e["ok"] == json!(false) && code(&e) == "unknown",
    );
    let e = app
        .conn
        .call(json!({"cmd": "node", "target": "button \"Open\""}));
    c.check(
        "a query matching several: ambiguous, listing them",
        code(&e) == "ambiguous"
            && e["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("[")),
    );
    let e = app
        .conn
        .call(json!({"cmd": "node", "target": "button \"No such button\""}));
    c.check(
        "a query matching nothing: not-found",
        code(&e) == "not-found",
    );
    let e = app
        .conn
        .call(json!({"cmd": "find", "query": "button \"Open"}));
    c.check("a broken query: bad-request", code(&e) == "bad-request");
    let e = app.conn.call(json!({"cmd": "frobnicate"}));
    c.check("an unknown command: bad-request", code(&e) == "bad-request");
    let e = app.conn.call(json!({"cmd": "wait", "until": "present", "target": "button \"No such button\"", "timeout_ms": 200}));
    c.check("a wait that runs out: timeout", code(&e) == "timeout");
    app.conn.writer.write_all(b"this isn't json\n").unwrap();
    let e = app.conn.receive();
    c.check(
        "a line that isn't JSON: bad-request",
        code(&e) == "bad-request",
    );
    assert!(c.0.is_empty(), "long-list at rest: {} failed", c.0.len());
    sizes_here
}

/// Rows of `long-list` while its change tour moves them.
fn long_list_rows_moving() {
    let mut app = launch("long-list", &[("SMTH_DEMO", "-")]);
    let mut c = Checks::default();
    let mut names: std::collections::HashMap<u64, String> = std::collections::HashMap::new();
    let mut wrong: Vec<String> = Vec::new();
    let mut moving_snapshots = 0;
    // id → the boxes it was drawn at while it had a `~row`.
    let mut moved: std::collections::HashMap<u64, Vec<f64>> = std::collections::HashMap::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        let t = app.conn.ok(json!({"cmd": "tree", "format": "json"}));
        let mut any = false;
        for (n, _) in nodes(&t["tree"]) {
            if role(&n) != "list-item" {
                continue;
            }
            let id = n["id"].as_u64().unwrap();
            let nm = name(&n).to_string();
            match names.get(&id) {
                Some(old) if *old != nm => wrong.push(format!("[{id}] was {old:?}, now {nm:?}")),
                _ => {
                    names.insert(id, nm);
                }
            }
            if n["motion"]["kind"] == json!("row") {
                any = true;
                moved.entry(id).or_default().push(bx(&n)[1]);
            }
        }
        moving_snapshots += any as u32;
    }
    let travelled = moved
        .values()
        .filter(|ys| {
            ys.iter().cloned().fold(f64::NAN, f64::max)
                - ys.iter().cloned().fold(f64::NAN, f64::min)
                > 5.0
        })
        .count();
    println!(
        "  {} rows seen, {moving_snapshots} trees with rows moving, {travelled} rows seen at different places while moving",
        names.len()
    );
    c.check(
        "rows moved (`~row`) in several trees",
        moving_snapshots >= 3,
    );
    c.check("rows kept their ids while they moved", travelled >= 3);
    c.check(
        &format!(
            "every id always on the same row ({})",
            wrong.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        ),
        wrong.is_empty(),
    );
    assert!(
        c.0.is_empty(),
        "long-list's rows moving: {} failed",
        c.0.len()
    );
}

/// A card of `board` moved to another column by its tour.
fn board_card_moves() {
    let mut app = launch("board", &[("SMTH_BOARD", "-")]);
    let mut c = Checks::default();
    // card id → (name, the column list it was in) as last seen; and the moves seen.
    let mut seen: std::collections::HashMap<u64, (String, u64)> = std::collections::HashMap::new();
    let mut moves: Vec<(u64, u64, u64)> = Vec::new();
    let mut arriving: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut renamed = Vec::new();
    let start = Instant::now();
    // (Watched a moment after the move too: the card flies in from the next frame on.)
    let mut moved_at: Option<Instant> = None;
    while start.elapsed() < Duration::from_secs(8)
        && moved_at.is_none_or(|t| t.elapsed() < Duration::from_millis(1500))
    {
        let t = app.conn.ok(json!({"cmd": "tree", "format": "json"}));
        for (n, path) in nodes(&t["tree"]) {
            // The cards: the children of a column's list (an AnimatedContainer).
            let Some(column) = path.last().filter(|p| role(p) == "list") else {
                continue;
            };
            if role(&n) != "list-item" {
                continue;
            }
            let id = n["id"].as_u64().unwrap();
            let col = column["id"].as_u64().unwrap();
            if n["motion"]["kind"] == json!("arrive") {
                arriving.insert(id);
            }
            if let Some((nm, old)) = seen.get(&id) {
                if *nm != name(&n) {
                    renamed.push(id);
                }
                if *old != col {
                    moves.push((id, *old, col));
                    moved_at.get_or_insert_with(Instant::now);
                }
            }
            seen.insert(id, (name(&n).to_string(), col));
        }
    }
    println!("  moves seen: {moves:?}; arriving: {arriving:?}");
    c.check(
        "a card moved to another column, keeping its id",
        !moves.is_empty(),
    );
    c.check(
        "it was `~arrive` on its way",
        moves
            .first()
            .is_some_and(|(id, _, _)| arriving.contains(id)),
    );
    c.check("cards kept their names with their ids", renamed.is_empty());
    assert!(c.0.is_empty(), "board's card move: {} failed", c.0.len());
}

/// A flight in `long-list`'s row tour, and a wait for settled.
fn long_list_flight_and_settled() {
    let mut app = launch("long-list", &[("SMTH_LIST_TOUR", "-")]);
    let mut c = Checks::default();
    // A flight under `moving:`.
    let start = Instant::now();
    let mut flight = None;
    while start.elapsed() < Duration::from_secs(20) {
        let t = app.conn.ok(json!({"cmd": "tree"}));
        let text = t["tree"].as_str().unwrap().to_string();
        if let Some(l) = text.lines().find(|l| l.trim_start().starts_with("flight ")) {
            flight = Some((
                l.trim().to_string(),
                text.lines().next().unwrap().to_string(),
                t["settled"].clone(),
            ));
            break;
        }
    }
    let Some((line, header, settled)) = flight else {
        panic!("no flight seen under `moving:`");
    };
    println!("  {header}\n  moving: {line}");
    c.check(
        "the flight's line: key, ends, stage, progress, boxes",
        line.contains("→[") && line.contains('%') && line.matches('@').count() == 2,
    );
    c.check(
        "not settled while it flies",
        settled == json!(false) && header.contains("· moving"),
    );
    // A wait sent now is answered after the last frame that shows the flight (watched on
    // a second connection).
    let mut watcher = Conn::open(&app.socket);
    let id = app
        .conn
        .send(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
    let waiting = std::thread::spawn(move || {
        let reply = app.conn.receive();
        (reply, Instant::now(), app)
    });
    let mut last_flight = None;
    let mut polls = 0;
    while !waiting.is_finished() {
        let m = watcher.ok(json!({"cmd": "motion"}));
        polls += 1;
        if m["moving"].as_array().is_some_and(|a| {
            a.iter()
                .any(|l| l.as_str().is_some_and(|l| l.starts_with("flight ")))
        }) {
            last_flight = Some(Instant::now());
        }
    }
    let (reply, answered, mut app) = waiting.join().unwrap();
    c.check(
        &format!("the wait succeeded ({reply})"),
        reply["ok"] == json!(true) && reply["id"] == json!(id),
    );
    c.check(
        &format!("it was answered after the flight ended ({polls} polls on the second connection)"),
        last_flight.is_some_and(|t| t < answered),
    );
    let m = app.conn.ok(json!({"cmd": "motion"}));
    c.check(
        "right after: nothing moves",
        m["moving"].as_array().is_some_and(|a| a.is_empty()) && m["smth_idle"] == json!(true),
    );
    drop(app);
    assert!(
        c.0.is_empty(),
        "long-list's flight and settled: {} failed",
        c.0.len()
    );
}

fn tabs_at_rest() {
    let mut app = launch("tabs", &[]);
    let mut c = Checks::default();
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
    let t = app.conn.ok(json!({"cmd": "tree", "format": "json"}));
    println!("  tabs: walk {} ms", t["ms"]);
    let all = nodes(&t["tree"]);
    let strip = all
        .iter()
        .map(|(n, _)| n)
        .find(|n| role(n) == "tab-list")
        .expect("a tab list");
    let tabs: Vec<&Value> = strip["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| role(n) == "tab")
        .collect();
    c.check(
        "five tabs: Inbox, Calendar, Notes, Recipes, Weather",
        tabs.iter().map(|t| name(t)).collect::<Vec<_>>()
            == ["Inbox", "Calendar", "Notes", "Recipes", "Weather"],
    );
    c.check(
        "each tab inside the strip, left to right",
        tabs.iter().all(|t| inside(bx(t), bx(strip)))
            && tabs.windows(2).all(|w| bx(w[0])[0] < bx(w[1])[0]),
    );
    c.check(
        "each with a \"Close tab\" button inside it",
        tabs.iter().all(|t| {
            nodes(t)
                .iter()
                .any(|(b, _)| role(b) == "button" && name(b) == "Close tab" && inside(bx(b), bx(t)))
        }),
    );
    c.check(
        "the tab panel shows \"Inbox\"",
        all.iter()
            .any(|(n, _)| role(n) == "tab-panel" && name(n) == "Inbox"),
    );
    assert!(c.0.is_empty(), "tabs at rest: {} failed", c.0.len());
}

/// Without the switch no socket is opened; with `1` it is in the per-user directory.
fn switch_off_and_default_path() {
    let mut c = Checks::default();
    let runtime = glib::user_runtime_dir();
    let wayland = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let display = if wayland.starts_with('/') {
        PathBuf::from(&wayland)
    } else {
        runtime.join(&wayland)
    };
    for value in [None, Some("0"), Some("1")] {
        let dir = TempDir::new("runtime");
        std::fs::set_permissions(&dir.0, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let mut command = Command::new(binary("long-list"));
        // A runtime directory of its own (the display by its full path), and the tour:
        // its first check line says the window is up.
        command
            .env("XDG_RUNTIME_DIR", &dir.0)
            .env("WAYLAND_DISPLAY", &display)
            .env("SMTH_LIST_TOUR", "-")
            .env_remove("GTK_SMTH_AGENT");
        if let Some(v) = value {
            command.env("GTK_SMTH_AGENT", v);
        }
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start long-list");
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        let mut up = false;
        while out.read_line(&mut line).unwrap_or(0) > 0 {
            if line.starts_with("check ") {
                up = true;
                break;
            }
            line.clear();
        }
        let agent_dir = dir.0.join("gtk-smth-agent");
        let sockets: Vec<PathBuf> = std::fs::read_dir(&agent_dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        let _ = child.kill();
        let _ = child.wait();
        let mut err = String::new();
        let _ = std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut err);
        c.check(&format!("GTK_SMTH_AGENT={value:?}: the window came up"), up);
        match value {
            Some("1") => {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                let expected = agent_dir.join(format!("org.example.LongList-{}.sock", child.id()));
                c.check(
                    &format!("1: a socket at {} ({sockets:?})", expected.display()),
                    sockets == [expected.clone()],
                );
                c.check(
                    "1: the directory 0700, the socket 0600",
                    std::fs::metadata(&agent_dir).is_ok_and(|m| m.mode() & 0o777 == 0o700)
                        && std::fs::metadata(&expected)
                            .is_ok_and(|m| m.permissions().mode() & 0o777 == 0o600),
                );
                c.check(
                    "1: it said where",
                    err.contains("gtk-smth-agent: listening on"),
                );
            }
            _ => {
                c.check(
                    &format!("{value:?}: no directory, no socket"),
                    !agent_dir.exists(),
                );
                c.check(
                    &format!("{value:?}: nothing said"),
                    !err.contains("gtk-smth-agent"),
                );
            }
        }
    }
    assert!(c.0.is_empty(), "the switch: {} failed", c.0.len());
}

/// Sets the test session's own monitor to `scale` (a temporary configuration of the
/// headless shell; never outside a test session). `false` when it can't be.
fn monitor_scale(scale: f64) -> bool {
    if std::env::var_os("SMTH_TEST_SESSION").is_none() {
        return false;
    }
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    let call = |method: &str, args: Option<&glib::Variant>| {
        bus.call_sync(
            Some("org.gnome.Mutter.DisplayConfig"),
            "/org/gnome/Mutter/DisplayConfig",
            "org.gnome.Mutter.DisplayConfig",
            method,
            args,
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        )
    };
    let Ok(state) = call("GetCurrentState", None) else {
        return false;
    };
    let serial = state.child_value(0).get::<u32>().unwrap_or(0);
    let monitors = state.child_value(1);
    if monitors.n_children() != 1 {
        return false;
    }
    let monitor = monitors.child_value(0);
    let connector = monitor
        .child_value(0)
        .child_value(0)
        .get::<String>()
        .unwrap_or_default();
    let modes = monitor.child_value(1);
    let Some(mode) = (0..modes.n_children())
        .map(|k| modes.child_value(k))
        .find(|m| {
            let current = glib::VariantDict::new(Some(&m.child_value(6)))
                .lookup::<bool>("is-current")
                .ok()
                .flatten()
                .unwrap_or(false);
            let scales = m.child_value(5);
            current
                && (0..scales.n_children()).any(|k| {
                    scales
                        .child_value(k)
                        .get::<f64>()
                        .is_some_and(|s| (s - scale).abs() < 1e-6)
                })
        })
    else {
        return false;
    };
    let mode_id = mode.child_value(0).get::<String>().unwrap_or_default();
    let props = glib::VariantDict::new(None).end();
    let config = glib::Variant::tuple_from_iter([
        serial.to_variant(),
        1u32.to_variant(),
        glib::Variant::array_from_iter_with_type(
            glib::VariantTy::new("(iiduba(ssa{sv}))").unwrap(),
            [glib::Variant::tuple_from_iter([
                0i32.to_variant(),
                0i32.to_variant(),
                scale.to_variant(),
                0u32.to_variant(),
                true.to_variant(),
                glib::Variant::array_from_iter_with_type(
                    glib::VariantTy::new("(ssa{sv})").unwrap(),
                    [glib::Variant::tuple_from_iter([
                        connector.to_variant(),
                        mode_id.to_variant(),
                        props.clone(),
                    ])],
                ),
            ])],
        ),
        props,
    ]);
    call("ApplyMonitorsConfig", Some(&config)).is_ok()
}

/// The `picture` tests at the session's scale (1, or 2 in the second run), those whose
/// names `wanted` takes.
fn pictures(scale: f64, wanted: &dyn Fn(&str) -> bool) {
    let s = if scale == 1.0 { "" } else { " (scale 2)" };
    let go = |name: String, f: &dyn Fn()| {
        if wanted(&name) {
            run(&name, f);
        }
    };
    for (demo, renderer) in [
        ("long-list", None),
        ("long-list", Some("cairo")),
        ("tabs", None),
        ("tabs", Some("cairo")),
    ] {
        let r = renderer.map_or(String::new(), |r| format!(", {r}"));
        go(format!("picture_matches_screen ({demo}{r}){s}"), &|| {
            picture::matches_screen(demo, renderer, scale)
        });
    }
    go(format!("picture_marks_on_boxes{s}"), &|| {
        picture::marks_on_boxes(scale)
    });
    go(format!("picture_node_crop{s}"), &picture::node_crop);
    go(format!("picture_popover{s}"), &|| picture::popover(scale));
    for renderer in [None, Some("cairo")] {
        let r = renderer.map_or(String::new(), |r| format!(" ({r})"));
        go(format!("picture_during_flight{r}{s}"), &|| {
            picture::during_flight(renderer, scale)
        });
        go(format!("picture_frame_pacing{r}{s}"), &|| {
            picture::pacing(renderer, scale)
        });
    }
    go(format!("picture_size_caps{s}"), &|| {
        picture::size_caps(scale)
    });
}

/// The `act` tests at the session's scale (1, or 2 in the second run), those whose names
/// `wanted` takes.
fn actions(scale: f64, wanted: &dyn Fn(&str) -> bool) {
    let s = if scale == 1.0 { "" } else { " (scale 2)" };
    let go = |name: String, f: &dyn Fn()| {
        if wanted(&name) {
            run(&name, f);
        }
    };
    go(format!("act_controls{s}"), &|| act::controls(false));
    go(format!("act_tabs{s}"), &|| act::tabs(false));
    go(
        format!("act_real_input_compare{s}"),
        &act::real_input_compare,
    );
    go(format!("real_controls{s}"), &|| real::controls(false));
    go(format!("real_pointer{s}"), &real::pointer);
    go(format!("real_scroll{s}"), &real::scroll);
    go(format!("real_swipe_back{s}"), &|| real::swipe_back(false));
    if scale != 1.0 {
        return;
    }
    go("real_status".into(), &real::status);
    go("real_portal_declined".into(), &real::portal_declined);
    go("real_controls_rtl".into(), &|| real::controls(true));
    go("real_board".into(), &real::board);
    go("real_rubberband".into(), &real::rubberband);
    go("real_tabs".into(), &|| real::tabs(false));
    go("real_tabs_rtl".into(), &|| real::tabs(true));
    go("real_swipe_back_rtl".into(), &|| real::swipe_back(true));
    go("act_controls_rtl".into(), &|| act::controls(true));
    go("act_tabs_rtl".into(), &|| act::tabs(true));
    go("act_board".into(), &act::board);
    go(
        "act_long_list_end_to_end".into(),
        &act::long_list_end_to_end,
    );
    go("act_mid_animation".into(), &act::mid_animation);
    go("act_python_client".into(), &act::python_client);
    go("cases_caret_blink".into(), &cases::caret_blink);
    go("cases_modal".into(), &cases::modal);
    go("cases_popover_name".into(), &cases::popover_name);
    go("cases_key_controller".into(), &cases::key_controller);
    go("cases_wait_gone".into(), &cases::wait_gone);
    go("cases_node_pruned".into(), &cases::node_pruned);
    go("cases_custom_entry".into(), &cases::custom_entry);
    go("cases_tags".into(), &cases::tags);
    go("cases_act_until".into(), &cases::act_until);
}

fn run(name: &str, f: impl FnOnce()) {
    println!("test {name} ...");
    f();
    println!("test {name} ... ok");
}

fn main() {
    let session = std::env::var("SMTH_TEST_SESSION").ok();
    if session.is_none() || std::env::var("WAYLAND_DISPLAY").ok() != session {
        println!("not in the test session (demos/scripts/headless.sh): skipping the agent tests");
        return;
    }
    let only = std::env::args().nth(1).filter(|a| !a.starts_with('-'));
    // (Alternatives with `|`: `at_rest|during_flight` also runs the scale 2 pass.)
    let wanted = |n: &str| {
        only.as_deref()
            .is_none_or(|o| o.split('|').any(|o| n.contains(o)))
    };
    let scaled = std::env::var("SMTH_AGENT_TEST_SIZES").ok();
    if let Some(sizes) = scaled {
        // The second run, at scale 2: the sizes of the first to compare with.
        let (h, w) = sizes.split_once(',').expect("two sizes");
        let sizes = (h.parse().unwrap(), w.parse().unwrap());
        run("long_list_at_rest (scale 2)", || {
            long_list_at_rest(2.0, Some(sizes));
        });
        if wanted("flight") {
            run(
                "long_list_flight_and_settled (scale 2)",
                long_list_flight_and_settled,
            );
        }
        pictures(2.0, &wanted);
        actions(2.0, &wanted);
        return;
    }
    let mut sizes = None;
    if wanted("at_rest") {
        run("long_list_at_rest", || {
            sizes = Some(long_list_at_rest(1.0, None))
        });
    }
    if wanted("rows") {
        run("long_list_rows_moving", long_list_rows_moving);
    }
    if wanted("board") {
        run("board_card_moves", board_card_moves);
    }
    if wanted("flight") {
        run("long_list_flight_and_settled", long_list_flight_and_settled);
    }
    if wanted("tabs") {
        run("tabs_at_rest", tabs_at_rest);
    }
    if wanted("switch") {
        run("switch_off_and_default_path", switch_off_and_default_path);
    }
    pictures(1.0, &wanted);
    actions(1.0, &wanted);
    if let Some(dir) = std::env::var_os("SMTH_AGENT_PICTURE_TO") {
        picture::save_example(Path::new(&dir));
    }
    // Once more at scale 2 where the test session's monitor can be set to it (a monitor
    // of 2560 × 1600: `demos/scripts/headless.sh -s 2560x1600`).
    if let Some((h, w)) = sizes {
        if monitor_scale(2.0) {
            let mut command = Command::new(std::env::current_exe().expect("this test"));
            command.env("SMTH_AGENT_TEST_SIZES", format!("{h},{w}"));
            if let Some(o) = &only {
                command.arg(o);
            }
            let status = command.status().expect("run again");
            assert!(
                monitor_scale(1.0),
                "the test session's monitor back at scale 1"
            );
            assert!(status.success(), "the agent tests at scale 2 failed");
        } else {
            println!("the monitor can't be set to scale 2 here: tested at scale 1 only");
        }
    }
}
