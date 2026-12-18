//! What a real app showed the agent getting wrong, on the `agent-cases` demo: a blinking
//! text cursor holding off "settled", a modal dialog (and a modal window, and a popover)
//! not hiding what it blocks, a button named from its open popover and from a label
//! that isn't drawn, Enter in an entry whose own key controller takes it first, a `wait`
//! on a widget rebuilt as a new one, `node` missing a node `tree` shows, actions listed
//! that don't apply, a custom text entry shown only as its placeholder, the picture's
//! tags over the text they mark, and a change that comes after the action settled.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::act::Remote;
use super::{App, Checks, bx, launch, launch_blinking, nodes, role};

fn act(app: &mut App, mut req: Value) -> Value {
    req["cmd"] = json!("act");
    app.conn.ok(req)
}

fn refused(app: &mut App, mut req: Value) -> Value {
    req["cmd"] = json!("act");
    let what = req.to_string();
    let r = app.conn.call(req);
    assert_eq!(r["ok"], json!(false), "{what} should have failed: {r}");
    r["error"].clone()
}

fn find(app: &mut App, q: &str) -> (Vec<u64>, Vec<String>) {
    let r = app.conn.ok(json!({"cmd": "find", "query": q}));
    (
        r["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect(),
        r["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect(),
    )
}

fn one(app: &mut App, q: &str) -> u64 {
    let (ids, lines) = find(app, q);
    assert_eq!(ids.len(), 1, "one node for {q}: {lines:?}");
    ids[0]
}

fn settled(app: &mut App) {
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
}

fn tree(app: &mut App, extra: Value) -> String {
    let mut req = json!({"cmd": "tree"});
    for (k, v) in extra.as_object().unwrap() {
        req[k] = v.clone();
    }
    app.conn.ok(req)["tree"].as_str().unwrap().to_string()
}

fn status(app: &mut App) -> String {
    find(app, "label \"Last: *\"")
        .1
        .first()
        .cloned()
        .unwrap_or_default()
}

fn overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

/// A focused entry's caret blinks (the app runs without `quiet`): the window still
/// settles within a quiet spell, frames that only blink the caret don't count. A real
/// animation (a spinner) while it blinks still keeps it from settling.
pub fn caret_blink() {
    let mut c = Checks::default();
    let remote = Remote::new();
    let mut app = launch_blinking("agent-cases", &[]);
    settled(&mut app);
    // (Only the active window's caret blinks: a real click makes it active.)
    remote.click_middle();
    remote.tap(0xffe1);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut active = false;
    while !active && Instant::now() < deadline {
        let w = app.conn.ok(json!({"cmd": "windows", "format": "json"}));
        active = w["windows"][0]["active"] == json!(true);
        std::thread::sleep(Duration::from_millis(100));
    }
    c.check("the window active after a real click", active);
    let message = one(&mut app, "text-box \"Message\"");
    act(&mut app, json!({"action": "focus", "target": message}));
    // The caret blinks now: frames keep coming (GTK's blink runs on a tick callback).
    std::thread::sleep(Duration::from_millis(700));
    let m = app.conn.ok(json!({"cmd": "motion"}));
    println!("  while it blinks: {m}");
    c.check(
        &format!("the entry's caret blinks ({})", m["blinking"]),
        m["blinking"].as_array().is_some_and(|b| !b.is_empty()),
    );
    let start = Instant::now();
    let r = app
        .conn
        .call(json!({"cmd": "wait", "until": "settled", "timeout_ms": 3000}));
    let waited = start.elapsed().as_millis();
    c.check(
        &format!("settled with the caret blinking, in {waited} ms ({r})"),
        r["ok"] == json!(true) && waited < 1500,
    );
    let m = app.conn.ok(json!({"cmd": "motion"}));
    c.check(
        &format!(
            "caret frames still coming when it settled (the last {} ms ago)",
            m["caret_frame_ms"]
        ),
        m["caret_frame_ms"].as_f64().is_some_and(|ms| ms < 1300.0),
    );
    // An act that leaves the focus in the entry settles quickly too.
    let start = Instant::now();
    let r = act(
        &mut app,
        json!({"action": "type", "target": message, "text": "hi"}),
    );
    c.check(
        &format!(
            "`type` into the focused entry settles ({} ms, settled {})",
            start.elapsed().as_millis(),
            r["settled"]
        ),
        r["settled"] == json!(true) && start.elapsed() < Duration::from_millis(1500),
    );
    // A spinner turning while the caret blinks: never settled. (The toggle's `clicked`
    // comes 250 ms after its activation, and caret frames don't fill that gap: wait
    // for it to be on.)
    let spin = one(&mut app, "toggle-button \"Spin\"");
    let r = act(
        &mut app,
        json!({"action": "activate", "target": spin, "settle": false, "until": "checked"}),
    );
    c.check(
        &format!("the spinner on ({r})"),
        r["until_met"] == json!(true),
    );
    let r = app
        .conn
        .call(json!({"cmd": "wait", "until": "settled", "timeout_ms": 1200}));
    c.check(
        &format!("a spinner turning while the caret blinks: not settled ({r})"),
        r["ok"] == json!(false) && r["error"]["code"] == json!("timeout"),
    );
    act(&mut app, json!({"action": "activate", "target": spin}));
    // A button activated without settling, then `wait`: it settles only after the
    // button's `clicked` (250 ms on), though only the caret paints from its press's
    // transition until then.
    let item = one(&mut app, "button \"Item 2\"");
    act(
        &mut app,
        json!({"action": "activate", "target": item, "settle": false}),
    );
    let r = app
        .conn
        .call(json!({"cmd": "wait", "until": "settled", "timeout_ms": 3000}));
    let last = status(&mut app);
    c.check(
        &format!("settled after the button's click ({r}; {last})"),
        r["ok"] == json!(true) && last.contains("Last: item 2"),
    );
    drop(remote);
    assert!(c.0.is_empty(), "the caret blink: {} failed", c.0.len());
}

/// A modal `AdwDialog` hides what is behind it from the tree, the picture's marks and
/// actions (`inert`; listed with `inert: true`), and its node lists only actions that
/// apply; a modal window blocks its parent; an open popover blocks the rest of its
/// window but its own button.
pub fn modal() {
    let mut c = Checks::default();
    let mut app = launch("agent-cases", &[]);
    settled(&mut app);
    let open = one(&mut app, "button \"Open dialog\"");
    let item = one(&mut app, "button \"Item 3\"");
    act(&mut app, json!({"action": "click", "target": open}));
    settled(&mut app);
    let t = tree(&mut app, json!({}));
    let header = t.lines().next().unwrap_or("");
    println!("  {header}");
    c.check(
        &format!("the dialog in the tree:\n{t}"),
        t.contains("button \"Close dialog\"") && t.contains("Dialog body"),
    );
    c.check(
        "what the dialog blocks left out of the tree, the header says so",
        !t.contains("\"Open dialog\"") && !t.contains("\"Item 3\"") && header.contains("inert"),
    );
    let all = tree(&mut app, json!({"inert": true}));
    c.check(
        "`inert: true` lists them, marked inert",
        all.lines()
            .any(|l| l.contains("\"Open dialog\"") && l.contains(" inert"))
            && all
                .lines()
                .any(|l| l.contains("\"Close dialog\"") && !l.contains(" inert")),
    );
    let (_, lines) = find(&mut app, "button \"Item 3\"");
    c.check(
        &format!("`find` marks it inert: {lines:?}"),
        lines.len() == 1 && lines[0].contains(" inert"),
    );
    let e = refused(&mut app, json!({"action": "click", "target": item}));
    c.check(
        &format!("an act behind the dialog refused: {e}"),
        e["code"] == json!("inert"),
    );
    let e = refused(
        &mut app,
        json!({"action": "click", "target": "button \"Item 4\""}),
    );
    c.check(&format!("also by query: {e}"), e["code"] == json!("inert"));
    // The picture marks the dialog's nodes only.
    let dialog = one(&mut app, "dialog");
    let dialog_node = app.conn.ok(json!({"cmd": "node", "target": dialog}));
    let db = bx(&dialog_node);
    let p = app
        .conn
        .ok(json!({"cmd": "picture", "max_side": 800, "path": "/dev/null"}));
    let marks: Vec<[f64; 4]> = p["marks"]
        .as_str()
        .unwrap_or("")
        .lines()
        .filter_map(|l| {
            let (_, rest) = l.split_once(" @")?;
            let (xy, wh) = rest.split_once(' ')?;
            let (x, y) = xy.split_once(',')?;
            let wh = wh.split_whitespace().next()?;
            let (w, h) = wh.split_once('×')?;
            Some([
                x.parse().ok()?,
                y.parse().ok()?,
                w.parse().ok()?,
                h.parse().ok()?,
            ])
        })
        .collect();
    c.check(
        &format!(
            "{} marks, every one on the dialog ({:?}):\n{}",
            marks.len(),
            db,
            p["marks"]
        ),
        !marks.is_empty() && marks.iter().all(|m| overlap(*m, db)),
    );
    // Only the actions that apply to the dialog itself.
    let actions = dialog_node["actions"].clone();
    c.check(
        &format!("the dialog's actions: {actions}"),
        actions.as_array().is_some_and(|a| {
            !a.iter().any(|v| {
                [
                    "focus",
                    "key",
                    "expand",
                    "collapse",
                    "set_value",
                    "type",
                    "select",
                ]
                .contains(&v.as_str().unwrap_or(""))
            })
        }),
    );
    let spin = one(&mut app, "spin-button \"Count\"");
    let spin_actions = app.conn.ok(json!({"cmd": "node", "target": spin}))["actions"].clone();
    c.check(
        &format!("a spin button's actions: {spin_actions}"),
        spin_actions
            .as_array()
            .is_some_and(|a| a.contains(&json!("set_value")) && a.contains(&json!("type"))),
    );
    act(
        &mut app,
        json!({"action": "click", "target": "button \"Close dialog\""}),
    );
    settled(&mut app);
    let t = tree(&mut app, json!({}));
    c.check(
        "after Close, nothing inert",
        t.contains("\"Open dialog\"") && !t.contains(" inert"),
    );

    // A modal window: its parent is inert.
    let main = app.conn.ok(json!({"cmd": "windows", "format": "json"}))["windows"][0]["id"].clone();
    act(
        &mut app,
        json!({"action": "click", "target": "button \"Open window\""}),
    );
    settled(&mut app);
    let windows = app.conn.ok(json!({"cmd": "windows", "format": "json"}));
    let modal_id = windows["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["title"] == json!("Modal window"))
        .map(|w| w["id"].clone());
    c.check("the modal window opened", modal_id.is_some());
    let behind = app
        .conn
        .call(json!({"cmd": "act", "action": "click", "target": item, "window": main}));
    c.check(
        &format!("an act in the window under a modal window refused: {behind}"),
        behind["error"]["code"] == json!("inert"),
    );
    let t = app.conn.ok(json!({"cmd": "tree", "window": main}))["tree"]
        .as_str()
        .unwrap()
        .to_string();
    c.check(
        &format!("its tree says it is inert:\n{t}"),
        t.lines().next().is_some_and(|h| h.contains("inert")) && !t.contains("\"Item 3\""),
    );
    if let Some(m) = modal_id {
        app.conn
            .ok(json!({"cmd": "act", "action": "click", "target": "button \"Done\"", "window": m}));
    }
    app.conn
        .ok(json!({"cmd": "wait", "until": "present", "target": item, "window": main, "timeout_ms": 5000}));

    // An open popover: the rest of the window is inert, but the button it belongs to
    // closes it, and what is inside it acts.
    let options = one(&mut app, "button \"Options\"");
    act(&mut app, json!({"action": "expand", "target": options}));
    let e = refused(&mut app, json!({"action": "click", "target": item}));
    c.check(
        &format!("an act outside an open popover refused: {e}"),
        e["code"] == json!("inert"),
    );
    act(
        &mut app,
        json!({"action": "click", "target": "button \"Inside\""}),
    );
    c.check(
        "an act inside the popover runs",
        status(&mut app).contains("Last: inside"),
    );
    act(&mut app, json!({"action": "collapse", "target": options}));
    act(&mut app, json!({"action": "click", "target": item}));
    c.check(
        "after it closed, the rest acts again",
        status(&mut app).contains("Last: item 3"),
    );
    assert!(c.0.is_empty(), "the modal cases: {} failed", c.0.len());
}

/// A menu button with its popover open is named from its own content, not the
/// popover's; a label that isn't drawn (opacity 0) isn't part of a name.
pub fn popover_name() {
    let mut c = Checks::default();
    let mut app = launch("agent-cases", &[]);
    settled(&mut app);
    let options = one(&mut app, "button \"Options\"");
    act(&mut app, json!({"action": "expand", "target": options}));
    let n = app.conn.ok(json!({"cmd": "node", "target": options}));
    c.check(
        &format!("open, the menu button's name is its own: {:?}", n["name"]),
        n["name"] == json!("Options"),
    );
    let (_, send) = find(&mut app, "button \"Send*\"");
    c.check(
        &format!("a label at opacity 0 isn't in the name: {send:?}"),
        send.len() == 1 && send[0].contains("button \"Send\""),
    );
    act(&mut app, json!({"action": "collapse", "target": options}));
    assert!(c.0.is_empty(), "the names: {} failed", c.0.len());
}

/// Enter in an entry whose own key controller (capture phase) would take it first: the
/// reply warns; Enter in a text field with no such controller doesn't.
pub fn key_controller() {
    let mut c = Checks::default();
    let mut app = launch("agent-cases", &[]);
    settled(&mut app);
    let message = one(&mut app, "text-box \"Message\"");
    act(
        &mut app,
        json!({"action": "type", "target": message, "text": "hello"}),
    );
    let r = act(
        &mut app,
        json!({"action": "key", "target": message, "key": "Return"}),
    );
    println!("  {}", r["keys"]);
    c.check(
        &format!(
            "a warning that the app's key controller comes first: {}",
            r["warning"]
        ),
        r["warning"]
            .as_str()
            .is_some_and(|w| w.contains("key controller") && w.contains(&format!("[{message}]"))),
    );
    let (ids, lines) = find(&mut app, "text-box");
    let search = lines
        .iter()
        .position(|l| l.contains("Search messages"))
        .map(|k| ids[k])
        .expect("the search field as a text box");
    let r = act(
        &mut app,
        json!({"action": "key", "target": search, "key": "Return"}),
    );
    c.check(
        &format!("no warning where GTK's own controllers alone come first: {r}"),
        r.get("warning").is_none(),
    );
    assert!(c.0.is_empty(), "the key controller: {} failed", c.0.len());
}

/// `wait` on a widget the app has replaced with a new one ends at once with `gone`.
pub fn wait_gone() {
    let mut c = Checks::default();
    let mut app = launch("agent-cases", &[]);
    settled(&mut app);
    let label = one(&mut app, "label \"Count 0\"");
    act(
        &mut app,
        json!({"action": "click", "target": "button \"Rebuild\"", "settle": false}),
    );
    let start = Instant::now();
    let r = app.conn.call(
        json!({"cmd": "wait", "until": "text", "target": label, "value": "Count 1", "timeout_ms": 4000}),
    );
    let ms = start.elapsed().as_millis();
    c.check(
        &format!("`gone` once the widget went, in {ms} ms: {r}"),
        r["error"]["code"] == json!("gone") && ms < 2000,
    );
    let r = app
        .conn
        .call(json!({"cmd": "wait", "until": "absent", "target": label, "timeout_ms": 1000}));
    c.check(
        &format!("`absent` on it is met: {r}"),
        r["ok"] == json!(true),
    );
    assert!(
        c.0.is_empty(),
        "wait on a rebuilt widget: {} failed",
        c.0.len()
    );
}

/// `node` finds a node that only `tree` with `all` shows.
pub fn node_pruned() {
    let mut c = Checks::default();
    let mut app = launch("agent-cases", &[]);
    settled(&mut app);
    let t = app
        .conn
        .ok(json!({"cmd": "tree", "all": true, "format": "json"}));
    let hidden: Vec<u64> = nodes(&t["tree"])
        .iter()
        .filter(|(n, _)| role(n) == "none" || role(n) == "generic")
        .filter_map(|(n, _)| n["id"].as_u64())
        .collect();
    let pruned = tree(&mut app, json!({}));
    let id = hidden
        .iter()
        .copied()
        .find(|id| !pruned.contains(&format!("[{id}]")))
        .expect("a node the pruned tree leaves out");
    let n = app.conn.call(json!({"cmd": "node", "target": id}));
    c.check(
        &format!("`node {id}` (left out of the pruned tree): {}", n["line"]),
        n["ok"] == json!(true)
            && n["line"]
                .as_str()
                .is_some_and(|l| l.starts_with(&format!("[{id}] "))),
    );
    assert!(
        c.0.is_empty(),
        "node of a pruned node: {} failed",
        c.0.len()
    );
}

/// A bare `GtkText` in a box without a role is a text box, with its text and
/// placeholder.
pub fn custom_entry() {
    let mut c = Checks::default();
    let mut app = launch("agent-cases", &[]);
    settled(&mut app);
    let (ids, lines) = find(&mut app, "text-box");
    c.check(
        &format!("the custom entry found as a text box: {lines:?}"),
        lines
            .iter()
            .any(|l| l.contains("placeholder=\"Search messages\"") && l.contains("text=\"\"")),
    );
    let t = tree(&mut app, json!({}));
    c.check(
        "its placeholder isn't a label of its own in the tree",
        !t.lines().any(|l| l.contains("label \"Search messages\"")),
    );
    if let Some(k) = lines.iter().position(|l| l.contains("Search messages")) {
        let r = act(
            &mut app,
            json!({"action": "type", "target": ids[k], "text": "garden"}),
        );
        c.check(
            &format!("typed into: {}", r["line"]),
            r["line"]
                .as_str()
                .is_some_and(|l| l.contains("text=\"garden\"")),
        );
        c.check(
            "the app saw it",
            status(&mut app).contains("Last: search garden"),
        );
    }
    assert!(c.0.is_empty(), "the custom entry: {} failed", c.0.len());
}

/// At `max_side` 800 (the window at 0.625) no tag covers the text of a button or a row
/// (the letters, as the agent lists them with `tags`), where there is room: beside the
/// buttons, at the rows' end.
pub fn tags() {
    let mut c = Checks::default();
    let mut app = launch("agent-cases", &[]);
    settled(&mut app);
    let p = app
        .conn
        .ok(json!({"cmd": "picture", "max_side": 800, "path": "/dev/null", "tags": true}));
    let tags: Vec<(u64, [f64; 4])> = p["tags"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|t| {
                    (
                        t[0].as_u64().unwrap(),
                        [1, 2, 3, 4].map(|k| t[k].as_f64().unwrap()),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    c.check(&format!("tags listed ({})", tags.len()), !tags.is_empty());
    // Where the window draws text (each label's letters, its layout's ink box), as the
    // agent read it, inside the buttons and rows.
    let t = app.conn.ok(json!({"cmd": "tree", "format": "json"}));
    let controls: Vec<[f64; 4]> = nodes(&t["tree"])
        .iter()
        .filter(|(n, _)| role(n) == "button" || role(n) == "list-item")
        .map(|(n, _)| bx(n))
        .collect();
    let texts: Vec<(String, [f64; 4])> = p["texts"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|t| [0, 1, 2, 3].map(|k| t[k].as_f64().unwrap()))
                .filter(|t| controls.iter().any(|c| overlap(*t, *c)))
                .map(|t| (format!("text at {t:?}"), t))
                .collect()
        })
        .unwrap_or_default();
    let covered: Vec<String> = tags
        .iter()
        .flat_map(|(id, tag)| {
            texts
                .iter()
                // (Rounding: a pixel's edge.)
                .filter(|(_, b)| overlap(*tag, [b[0] + 1.0, b[1] + 1.0, b[2] - 2.0, b[3] - 2.0]))
                .map(move |(name, b)| format!("[{id}] {tag:?} over {name:?} {b:?}"))
        })
        .collect();
    c.check(
        &format!(
            "no tag over a button's or row's text ({} labels, scale {}): {covered:?}",
            texts.len(),
            p["scale"]
        ),
        covered.is_empty() && !texts.is_empty(),
    );
    assert!(c.0.is_empty(), "the tags: {} failed", c.0.len());
}

/// `act` with `until` waits for a change that comes after the window settled (a save
/// 1.2 s after the click), and its diff shows it.
pub fn act_until() {
    let mut c = Checks::default();
    let mut app = launch("agent-cases", &[]);
    settled(&mut app);
    let saved = one(&mut app, "label \"Not saved\"");
    let r = act(
        &mut app,
        json!({"action": "click", "target": "button \"Save later\"", "until": "text", "until_target": saved, "until_value": "Saved"}),
    );
    c.check(
        &format!(
            "the diff after `until` shows the save ({} ms):\n{}",
            r["ms"], r["diff"]
        ),
        r["diff"].as_str().is_some_and(|d| d.contains("\"Saved\""))
            && r["until_met"] == json!(true)
            && r["ms"].as_u64().is_some_and(|ms| ms >= 1100),
    );
    // Not met in time: still `ok` (the action ran), `until_met: false`.
    let r = act(
        &mut app,
        json!({"action": "click", "target": "button \"Item 1\"", "until": "present", "until_target": "button \"Nowhere\"", "timeout_ms": 600}),
    );
    c.check(
        &format!("an `until` not met: {r}"),
        r["until_met"] == json!(false),
    );
    assert!(c.0.is_empty(), "act with until: {} failed", c.0.len());
}
