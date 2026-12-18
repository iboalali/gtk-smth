//! The agent's actions (`act`) on the demos, from outside, as an agent does them: each
//! action by id or query, the wait until settled after it and the diff of the tree it
//! answers with; refusals; actions while things move; left to right and right to left;
//! the Python client; and actions against the same done with real input through the
//! headless shell's remote desktop.

use std::process::Command;
use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use serde_json::{Value, json};

use super::{App, Checks, bx, launch};

/// An `act` that must succeed.
pub(super) fn act(app: &mut App, mut req: Value) -> Value {
    req["cmd"] = json!("act");
    app.conn.ok(req)
}

/// An `act` that must fail: its error.
pub(super) fn refused(app: &mut App, mut req: Value) -> Value {
    req["cmd"] = json!("act");
    let what = req.to_string();
    let r = app.conn.call(req);
    assert_eq!(r["ok"], json!(false), "{what} should have failed: {r}");
    r["error"].clone()
}

pub(super) fn find(app: &mut App, q: &str) -> Vec<u64> {
    let r = app.conn.ok(json!({"cmd": "find", "query": q}));
    r["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

pub(super) fn line(app: &mut App, q: &str) -> String {
    let r = app.conn.ok(json!({"cmd": "find", "query": q}));
    r["lines"][0].as_str().unwrap_or("").to_string()
}

pub(super) fn diff(r: &Value) -> &str {
    r["diff"].as_str().unwrap_or("")
}

pub(super) fn settled(app: &mut App) {
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
}

/// The x of a node's box.
fn x_of(app: &mut App, q: &str) -> f64 {
    let id = find(app, q)[0];
    let n = app.conn.ok(json!({"cmd": "node", "target": id}));
    bx(&n)[0]
}

/// Every stock control of the `controls` demo, one action each, the effect read from the
/// tree (the demo's `Last: …` label says what the app saw).
pub fn controls(rtl: bool) {
    let env: &[(&str, &str)] = if rtl { &[("SMTH_RTL", "1")] } else { &[] };
    let mut app = launch("controls", env);
    let mut c = Checks::default();
    settled(&mut app);

    // Activate: a button's `clicked` (250 ms after the activation, as GTK does it), the
    // diff after it.
    let r = act(
        &mut app,
        json!({"action": "click", "target": "button \"Say hello\""}),
    );
    c.check(
        &format!("click: settled, `clicked` seen, in the diff ({r})"),
        r["settled"] == json!(true)
            && diff(&r).contains("label \"Last: hello\"")
            && r["via"]
                .as_str()
                .unwrap()
                .starts_with("gtk_widget_activate")
            && r["focused"] == json!(true),
    );
    c.check(
        "the diff has only what changed: the label and the focus",
        diff(&r).lines().count() <= 3 && diff(&r).lines().all(|l| l.starts_with("~ ")),
    );
    // A disabled target: refused (decision 9), with what disables it.
    let e = refused(
        &mut app,
        json!({"action": "click", "target": "button \"Never\""}),
    );
    c.check(
        &format!("a disabled button is refused, its disabled action named ({e})"),
        e["code"] == "disabled" && e["hint"].as_str().unwrap().contains("win.never"),
    );
    c.check(
        "and nothing happened",
        line(&mut app, "label \"Last: *\"").contains("Last: hello"),
    );

    // Toggle and check.
    let r = act(
        &mut app,
        json!({"action": "toggle", "target": "toggle-button \"Bold\""}),
    );
    c.check(
        &format!("toggle: pressed ({r})"),
        r["line"].as_str().unwrap().contains("pressed") && diff(&r).contains("bold true"),
    );
    let r = act(
        &mut app,
        json!({"action": "toggle", "target": "toggle-button \"Bold\"", "on": true}),
    );
    c.check(
        "toggle on: on already, unchanged",
        r["unchanged"] == json!(true) && diff(&r).is_empty(),
    );
    let r = act(
        &mut app,
        json!({"action": "check", "target": "checkbox \"Subscribe\""}),
    );
    c.check(
        "check: checked",
        r["line"].as_str().unwrap().contains("checked") && diff(&r).contains("subscribe true"),
    );
    let r = act(
        &mut app,
        json!({"action": "uncheck", "target": "checkbox \"Subscribe\""}),
    );
    c.check(
        "uncheck: not checked",
        !r["line"].as_str().unwrap().contains("checked") && diff(&r).contains("subscribe false"),
    );
    let r = act(
        &mut app,
        json!({"action": "check", "target": "switch \"Wi-Fi\""}),
    );
    c.check(
        &format!("a switch checked ({r})"),
        r["line"].as_str().unwrap().contains("checked") && diff(&r).contains("wifi true"),
    );

    // Values.
    let r = act(
        &mut app,
        json!({"action": "set_value", "target": "slider \"Volume\"", "value": 55.4}),
    );
    c.check(
        &format!("a scale set through `change-value`, rounded as it rounds ({r})"),
        r["value"] == json!(55.0) && r["line"].as_str().unwrap().contains("value=55/0..100"),
    );
    let r = act(
        &mut app,
        json!({"action": "set_value", "target": "spin-button \"Copies\"", "value": 4}),
    );
    c.check(
        "a spin button set",
        r["line"].as_str().unwrap().contains("value=4/1..10") && diff(&r).contains("copies 4"),
    );
    let r = act(
        &mut app,
        json!({"action": "set_value", "target": "spin-button \"Copies\"", "value": 99}),
    );
    c.check("clamped to its range", r["value"] == json!(10.0));

    // Typing: at the cursor, then replacing; Enter to the focus.
    act(
        &mut app,
        json!({"action": "type", "target": "text-box \"Name\"", "text": "Ada"}),
    );
    let r = act(
        &mut app,
        json!({"action": "type", "target": "text-box \"Name\"", "text": " Lovelace"}),
    );
    c.check(
        &format!("typed at the cursor ({r})"),
        r["line"]
            .as_str()
            .unwrap()
            .contains("text=\"Ada Lovelace\"")
            && r["line"].as_str().unwrap().contains("focused"),
    );
    let r = act(
        &mut app,
        json!({"action": "type", "target": "text-box \"Name\"", "text": "Grace", "replace": true}),
    );
    c.check(
        "replaced",
        r["line"].as_str().unwrap().contains("text=\"Grace\""),
    );
    let r = act(&mut app, json!({"action": "key", "key": "Return"}));
    c.check(
        &format!("Enter in the entry: its `activate` ({r})"),
        diff(&r).contains("Last: name Grace")
            && r["keys"][0].as_str().unwrap().contains("activate"),
    );
    let r = act(
        &mut app,
        json!({"action": "type", "target": "text-box \"Notes\"", "text": "line one"}),
    );
    c.check(
        "a text view typed into",
        r["line"].as_str().unwrap().contains("text=\"line one\""),
    );

    // Expand and collapse: an expander, a revealer (its transition waited for), a
    // drop-down's option chosen, a menu opened and an item of it activated.
    let r = act(
        &mut app,
        json!({"action": "expand", "target": "button \"Details\""}),
    );
    c.check(
        &format!("an expander expanded ({r})"),
        r["line"].as_str().unwrap().contains("expanded") && diff(&r).contains("details true"),
    );
    let r = act(
        &mut app,
        json!({"action": "collapse", "target": r["target"]}),
    );
    c.check(
        "and collapsed",
        r["line"].as_str().unwrap().contains("collapsed"),
    );
    let revealer = find(&mut app, "group \"More\"");
    let r = act(&mut app, json!({"action": "expand", "target": revealer[0]}));
    c.check(
        &format!("a revealer revealed, settled after its transition ({r})"),
        r["settled"] == json!(true)
            && diff(&r).contains("more true")
            && diff(&r).contains("toggle-button \"More\"")
            && r["ms"].as_u64().unwrap() >= 200,
    );
    let r = act(
        &mut app,
        json!({"action": "select", "target": "combo-box \"Size\"", "option": "Large"}),
    );
    c.check(
        &format!("a drop-down's option chosen by its text ({r})"),
        r["selected"] == json!(2) && diff(&r).contains("Last: size 2"),
    );
    let e = refused(
        &mut app,
        json!({"action": "select", "target": "combo-box", "option": "Huge"}),
    );
    c.check(
        &format!("an option it hasn't: not-found, its options listed ({e})"),
        e["code"] == "not-found" && e["hint"].as_str().unwrap().contains("\"Medium\""),
    );
    let r = act(
        &mut app,
        json!({"action": "expand", "target": "button \"Menu\""}),
    );
    c.check(
        &format!("a menu button's menu opened ({r})"),
        diff(&r).contains("+ ") && diff(&r).contains("menu "),
    );
    let items = find(&mut app, "menu > menu-item");
    c.check("two items in it", items.len() == 2);
    if let Some(first) = items.first() {
        let r = act(&mut app, json!({"action": "click", "target": first}));
        c.check(
            &format!("its first item activated: the menu closed, its action ran ({r})"),
            diff(&r).contains("Last: hi") && find(&mut app, "menu").is_empty(),
        );
    }
    let r = act(&mut app, json!({"action": "key", "key": "ctrl+s"}));
    c.check(
        &format!("Ctrl+S: the application's accelerator ({r})"),
        diff(&r).contains("Last: saved 1") && r["keys"][0].as_str().unwrap().contains("win.save"),
    );

    // Tree rows: expanded, a row selected and activated, collapsed.
    let r = act(
        &mut app,
        json!({"action": "expand", "target": "button \"Fruits\""}),
    );
    c.check(
        &format!("a tree row expanded: its rows in the diff ({r})"),
        ["Apple", "Pear", "Plum"]
            .iter()
            .all(|f| diff(&r).contains("+         [") && diff(&r).contains(f))
            && r["via"] == json!("listitem.expand"),
    );
    let pear = find(&mut app, "list-item > button \"Pear\"");
    let r = act(&mut app, json!({"action": "select", "target": pear[0]}));
    c.check(
        &format!("a row selected ({r})"),
        diff(&r).contains("selected") && r["via"].as_str().unwrap().starts_with("listitem.select"),
    );
    let r = act(&mut app, json!({"action": "click", "target": pear[0]}));
    c.check(
        &format!("a row activated through its expander ({r})"),
        diff(&r).contains("Last: opened Pear"),
    );
    let r = act(
        &mut app,
        json!({"action": "collapse", "target": "button \"Fruits\""}),
    );
    c.check(
        "collapsed: its rows gone",
        diff(&r).contains("- ") && find(&mut app, "button \"Pear\"").is_empty(),
    );

    // What only real input does.
    let e = refused(
        &mut app,
        json!({"action": "click", "target": "img \"Canvas\""}),
    );
    c.check(
        &format!("a bare gesture: needs-real-input ({e})"),
        e["code"] == "needs-real-input",
    );
    let e = refused(
        &mut app,
        json!({"action": "key", "target": "img \"Canvas\"", "key": "x"}),
    );
    c.check(
        &format!("a key only a key controller takes: needs-real-input ({e})"),
        e["code"] == "needs-real-input"
            && e["message"].as_str().unwrap().contains("key controller"),
    );

    // Scrolling: to a node out of view, then by an amount.
    settled(&mut app);
    let far = line(&mut app, "button \"Far 30\"");
    c.check(
        &format!("Far 30 starts out of view ({far})"),
        far.is_empty() || far.contains("offscreen"),
    );
    let r = act(
        &mut app,
        json!({"action": "scroll_to", "target": "button \"Far 30\""}),
    );
    c.check(
        &format!("scrolled to it: in view, in the diff ({})", r["line"]),
        !r["line"].as_str().unwrap().contains("offscreen") && diff(&r).contains("+     ["),
    );
    let r = act(
        &mut app,
        json!({"action": "click", "target": "button \"Far 30\""}),
    );
    c.check("and clicked", diff(&r).contains("Last: far 30"));
    let r = act(
        &mut app,
        json!({"action": "scroll", "target": "button \"Far 30\"", "dy": -200}),
    );
    let before = r["scroll"][1].as_f64().unwrap();
    c.check(
        &format!("scrolled by 200 px up ({r})"),
        r["line"].as_str().unwrap().contains("@12,") && diff(&r).contains("scroll=y"),
    );
    let r = act(
        &mut app,
        json!({"action": "scroll", "target": "button \"Far 30\"", "dy": -1e9}),
    );
    c.check(
        "clamped at the top",
        r["scroll"][1] == json!(0.0) && before > 0.0,
    );

    // Focus, and the arrow and Tab keys moving it as GTK's own bindings do: in the row
    // of buttons the next one (after the disabled one) is to the right left to right,
    // to the left right to left.
    let r = act(
        &mut app,
        json!({"action": "focus", "target": "button \"Say hello\""}),
    );
    c.check(
        &format!("focused ({r})"),
        r["line"].as_str().unwrap().contains("focused"),
    );
    let hello_x = x_of(&mut app, "button \"Say hello\"");
    let bold_x = x_of(&mut app, "toggle-button \"Bold\"");
    c.check(
        &format!(
            "the buttons run {} ({hello_x} → {bold_x})",
            if rtl {
                "right to left"
            } else {
                "left to right"
            }
        ),
        (bold_x > hello_x) != rtl,
    );
    let toward = if rtl { "Left" } else { "Right" };
    let r = act(&mut app, json!({"action": "key", "key": toward}));
    c.check(
        &format!("{toward} moved the focus to Bold, past the disabled button ({r})"),
        line(&mut app, "toggle-button \"Bold\"").contains("focused")
            && r["keys"][0].as_str().unwrap().contains("move-focus"),
    );
    // Shift+Tab: GTK sorts the Tab chain by position, and right to left it ends up at
    // Subscribe, past the left edge of Bold (a real Shift+Tab through the shell does
    // the same; see findings.md).
    let r = act(&mut app, json!({"action": "key", "key": "shift+Tab"}));
    let back = if rtl {
        "checkbox \"Subscribe\""
    } else {
        "button \"Say hello\""
    };
    c.check(
        &format!("Shift+Tab: to {back} ({r})"),
        line(&mut app, back).contains("focused"),
    );

    // `node` lists what can be done.
    let n = app
        .conn
        .ok(json!({"cmd": "node", "target": "slider \"Volume\""}));
    c.check(
        &format!("node: a slider's actions ({})", n["actions"]),
        n["actions"]
            .as_array()
            .unwrap()
            .contains(&json!("set_value"))
            && n["actions"].as_array().unwrap().contains(&json!("focus")),
    );
    let n = app
        .conn
        .ok(json!({"cmd": "node", "target": "button \"Never\""}));
    c.check(
        &format!(
            "node: a button's action and shortcuts ({})",
            n["action_name"]
        ),
        n["action_name"] == json!("win.never")
            && n["actions"].as_array().unwrap().contains(&json!("click"))
            && n["shortcuts"].as_array().is_some_and(|s| !s.is_empty()),
    );

    // The answer's forms: no wait, the whole tree, a picture; errors of the request.
    let t0 = Instant::now();
    let r = act(
        &mut app,
        json!({"action": "click", "target": "button \"Say hello\"", "settle": false}),
    );
    c.check(
        &format!(
            "settle: false answers at once, without `settled` ({} ms)",
            t0.elapsed().as_millis()
        ),
        r.get("settled").is_none() && t0.elapsed() < Duration::from_millis(200),
    );
    let r = app
        .conn
        .ok(json!({"cmd": "wait", "until": "text", "target": "label \"Last: *\"", "value": "Last: hello"}));
    c.check("and `wait` sees its effect", r["line"].as_str().is_some());
    let r = act(
        &mut app,
        json!({"action": "toggle", "target": "toggle-button \"Bold\"", "result": "tree"}),
    );
    c.check(
        "result: tree",
        r["tree"].as_str().unwrap().starts_with("window [") && r.get("diff").is_none(),
    );
    let r = act(
        &mut app,
        json!({"action": "toggle", "target": "toggle-button \"Bold\"", "result": "none"}),
    );
    c.check(
        "result: none",
        r.get("diff").is_none() && r.get("tree").is_none(),
    );
    let r = act(
        &mut app,
        json!({"action": "toggle", "target": "toggle-button \"Bold\"", "result": "picture", "picture": {"max_side": 200}}),
    );
    c.check(
        "result: picture",
        r["png"].as_str().is_some_and(|p| !p.is_empty()) && r["marks"].as_str().is_some(),
    );
    for (req, code) in [
        (json!({"action": "fly", "target": 1}), "bad-request"),
        (json!({"action": "click"}), "bad-request"),
        (
            json!({"action": "set_value", "target": "slider", "value": "loud"}),
            "bad-request",
        ),
        (
            json!({"action": "click", "target": "button \"Nothing like this\""}),
            "not-found",
        ),
        (json!({"action": "click", "target": "button"}), "ambiguous"),
        (
            json!({"action": "set_value", "target": "button \"Say hello\"", "value": 1}),
            "not-actionable",
        ),
        (
            json!({"action": "set_value", "target": "slider \"Volume\"", "value": 3, "input": "real"}),
            "bad-request",
        ),
    ] {
        let e = refused(&mut app, req.clone());
        c.check(&format!("{req} → {code} ({e})"), e["code"] == code);
    }
    assert!(
        c.0.is_empty(),
        "controls{}: {} failed",
        if rtl { " (right to left)" } else { "" },
        c.0.len()
    );
}

/// long-list only through the agent: filter, open a row, back, the filter cleared;
/// rows selected and unselected; a disabled drop-down refused.
pub fn long_list_end_to_end() {
    let mut app = launch("long-list", &[]);
    let mut c = Checks::default();
    settled(&mut app);
    let r = act(
        &mut app,
        json!({"action": "type", "target": "search-box", "text": "garden"}),
    );
    let rows = app.conn.ok(json!({"cmd": "find", "query": "list-item"}));
    let lines: Vec<&str> = rows["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect();
    c.check(
        &format!(
            "filtered after the search box's delay: {} rows, each with \"garden\"",
            lines.len()
        ),
        r["settled"] == json!(true)
            && !lines.is_empty()
            && lines.iter().all(|l| l.contains("garden")),
    );
    c.check(
        "the diff says the list's rows changed",
        diff(&r).contains("rows=") && diff(&r).contains("- "),
    );
    let row = rows["ids"][1].as_u64().unwrap();
    let number = lines[1]
        .split("Row ")
        .nth(1)
        .unwrap()
        .split(':')
        .next()
        .unwrap()
        .to_string();
    let r = act(
        &mut app,
        json!({"action": "click", "target": format!("[{row}] > button \"Open\"")}),
    );
    c.check(
        &format!(
            "Open: the row's page, its number on it ({})",
            diff(&r).lines().take(3).collect::<Vec<_>>().join(" / ")
        ),
        r["settled"] == json!(true)
            && !find(&mut app, "button \"Back\"").is_empty()
            && !find(&mut app, &format!("label \"#{number}\"")).is_empty()
            && diff(&r).contains("+   ["),
    );
    let r = act(&mut app, json!({"action": "key", "key": "Escape"}));
    c.check(
        &format!(
            "Escape: the navigation view's shortcut, back on the list ({})",
            r["keys"]
        ),
        find(&mut app, "button \"Back\"").is_empty()
            && r["keys"][0].as_str().unwrap().contains("AdwNavigationView"),
    );
    c.check(
        "the focus back on the Open button it went from",
        line(&mut app, &format!("[{row}] > button \"Open\"")).contains("focused"),
    );
    // Selection: one row, a second added, one taken out.
    let ids = find(&mut app, "list-item");
    act(&mut app, json!({"action": "select", "target": ids[0]}));
    let r = act(
        &mut app,
        json!({"action": "select", "target": ids[2], "extend": true}),
    );
    c.check(
        &format!("two rows selected ({})", r["line"]),
        line(&mut app, &format!("[{}]", ids[0])).contains("selected")
            && r["line"].as_str().unwrap().contains("selected")
            && status_says(&mut app, "2 selected"),
    );
    let r = act(&mut app, json!({"action": "unselect", "target": ids[0]}));
    c.check(
        &format!("one taken out ({})", r["line"]),
        !r["line"].as_str().unwrap().contains("selected") && status_says(&mut app, "1 selected"),
    );
    let r = act(&mut app, json!({"action": "select", "target": ids[1]}));
    c.check(
        "a plain select: that row alone",
        r["line"].as_str().unwrap().contains("selected")
            && !line(&mut app, &format!("[{}]", ids[2])).contains("selected"),
    );
    let r = act(
        &mut app,
        json!({"action": "type", "target": "search-box", "text": "", "replace": true}),
    );
    c.check(
        &format!("the filter cleared: all 5000 rows ({})", r["line"]),
        line(&mut app, "list").contains("rows=5000"),
    );
    drop(app);
    // A disabled drop-down (no shared elements: `SMTH_OPEN=off`).
    let mut app = launch("long-list", &[("SMTH_OPEN", "off")]);
    settled(&mut app);
    let e = refused(
        &mut app,
        json!({"action": "select", "target": "combo-box \"Open: number\"", "option": "Open: row"}),
    );
    c.check(
        &format!("a disabled drop-down refused ({e})"),
        e["code"] == "disabled",
    );
    assert!(c.0.is_empty(), "long-list end to end: {} failed", c.0.len());
}

/// long-list's status line says `what`, within a few seconds: it is redrawn with its
/// frame numbers, a moment after a change.
fn status_says(app: &mut App, what: &str) -> bool {
    let r = app.conn.call(json!({"cmd": "wait", "until": "present",
        "target": format!("label \"5000 items * {what} *\""), "timeout_ms": 3000}));
    r["ok"] == json!(true)
}

/// Actions while things move: a row's Open clicked while the rows below a removed one
/// glide up, a tab selected and dragged while the strip moves.
pub fn mid_animation() {
    let mut app = launch("long-list", &[]);
    let mut c = Checks::default();
    settled(&mut app);
    // (A shuffle moves every row out of sight: the rows on screen fade out, others in.
    // A row removed: the rows under it glide up into its place.)
    let first = find(&mut app, "list-item")[0];
    act(&mut app, json!({"action": "select", "target": first}));
    act(
        &mut app,
        json!({"action": "click", "target": "button \"Remove the selected rows\"", "settle": false}),
    );
    let start = Instant::now();
    let mut moving: Vec<Value> = Vec::new();
    while start.elapsed() < Duration::from_secs(5)
        && !moving
            .iter()
            .any(|m| m.as_str().is_some_and(|m| m.starts_with("row [")))
    {
        let m = app.conn.ok(json!({"cmd": "motion"}));
        moving = m["moving"].as_array().unwrap().clone();
    }
    c.check(
        &format!("rows glide after the removal ({} moving)", moving.len()),
        !moving.is_empty(),
    );
    let target = moving.iter().filter_map(|m| m.as_str()).find_map(|m| {
        m.strip_prefix("row [")
            .and_then(|r| r.split(']').next())
            .and_then(|id| id.parse::<u64>().ok())
    });
    c.check("a moving row named", target.is_some());
    if let Some(row) = target {
        let r = act(
            &mut app,
            json!({"action": "click", "target": format!("[{row}] > button \"Open\"")}),
        );
        c.check(
            &format!(
                "its Open clicked while it glides: the page opens, settled after ({} ms)",
                r["ms"]
            ),
            r["settled"] == json!(true) && !find(&mut app, "button \"Back\"").is_empty(),
        );
        let r = act(
            &mut app,
            json!({"action": "key", "key": "Escape", "settle": false}),
        );
        let m = app.conn.ok(json!({"cmd": "motion"}));
        c.check(
            &format!("Escape: the way back flies ({})", m["moving"]),
            r.get("settled").is_none(),
        );
        // While the flight back runs: an action on the list.
        let ids = find(&mut app, "list-item");
        let r = act(&mut app, json!({"action": "select", "target": ids[0]}));
        c.check(
            &format!("a row selected mid-flight, settled after ({})", r["line"]),
            r["settled"] == json!(true) && r["line"].as_str().unwrap().contains("selected"),
        );
    }
    drop(app);
    let mut app = launch("tabs", &[]);
    settled(&mut app);
    act(
        &mut app,
        json!({"action": "select", "target": "tab \"Weather\"", "settle": false}),
    );
    let r = act(
        &mut app,
        json!({"action": "drag", "target": "tab \"Calendar\"", "to": "tab \"Recipes\""}),
    );
    c.check(
        &format!(
            "a tab dragged while the strip moves to the selected one ({})",
            r["via"]
        ),
        r["settled"] == json!(true)
            && x_of(&mut app, "tab \"Calendar\"") > x_of(&mut app, "tab \"Notes\""),
    );
    assert!(
        c.0.is_empty(),
        "actions mid-animation: {} failed",
        c.0.len()
    );
}

fn tab_order(app: &mut App) -> Vec<String> {
    let t = app
        .conn
        .ok(json!({"cmd": "find", "query": "tab-list > tab"}));
    let mut tabs: Vec<(f64, String)> = t["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let l = l.as_str().unwrap();
            let name = l.split('"').nth(1).unwrap_or("").to_string();
            let x: f64 = l
                .split('@')
                .nth(1)
                .unwrap()
                .split(',')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            (x, name)
        })
        .collect();
    tabs.sort_by(|a, b| a.0.total_cmp(&b.0));
    tabs.into_iter().map(|(_, n)| n).collect()
}

/// The tab strip: a tab selected, clicked, reordered by a drag (and a drag cancelled),
/// a shortcut, a drag out refused; left to right and right to left.
pub fn tabs(rtl: bool) {
    let env: &[(&str, &str)] = if rtl { &[("SMTH_RTL", "1")] } else { &[] };
    let mut app = launch("tabs", env);
    let mut c = Checks::default();
    settled(&mut app);
    let mut start: Vec<String> = ["Inbox", "Calendar", "Notes", "Recipes", "Weather"]
        .map(String::from)
        .to_vec();
    if rtl {
        start.reverse();
    }
    c.check(
        &format!(
            "the tabs on screen, left to right: {:?}",
            tab_order(&mut app)
        ),
        tab_order(&mut app) == start,
    );
    let r = act(
        &mut app,
        json!({"action": "select", "target": "tab \"Notes\""}),
    );
    c.check(
        &format!(
            "a tab selected: its panel shown ({})",
            diff(&r).replace('\n', " / ")
        ),
        r["line"].as_str().unwrap().contains("selected")
            && diff(&r).contains("tab-panel \"Notes\""),
    );
    let r = act(
        &mut app,
        json!({"action": "click", "target": "tab \"Recipes\""}),
    );
    c.check(
        "a tab clicked: selected, its panel shown",
        r["line"].as_str().unwrap().contains("selected")
            && diff(&r).contains("tab-panel \"Recipes\""),
    );
    // Inbox dragged onto Weather's place: last in the strip, at the left end right to left.
    let r = act(
        &mut app,
        json!({"action": "drag", "target": "tab \"Inbox\"", "to": "tab \"Weather\""}),
    );
    let mut want: Vec<String> = ["Calendar", "Notes", "Recipes", "Weather", "Inbox"]
        .map(String::from)
        .to_vec();
    if rtl {
        want.reverse();
    }
    c.check(
        &format!(
            "dragged to the end: {:?} ({})",
            tab_order(&mut app),
            r["via"]
        ),
        tab_order(&mut app) == want && r["settled"] == json!(true),
    );
    c.check(
        "the diff has the tabs that moved",
        diff(&r).matches("tab \"").count() >= 4,
    );
    let r = act(
        &mut app,
        json!({"action": "drag", "target": "tab \"Inbox\"", "to": "tab \"Calendar\"", "drop": false}),
    );
    c.check(
        &format!("a drag cancelled: back where it was ({})", r["via"]),
        tab_order(&mut app) == want,
    );
    let r = act(&mut app, json!({"action": "key", "key": "ctrl+Page_Down"}));
    c.check(
        &format!("Ctrl+Page Down: the next tab ({})", r["keys"]),
        line(&mut app, "tab \"Weather\"").contains("selected"),
    );
    let strip = find(&mut app, "tab-list")[0];
    let n = app.conn.ok(json!({"cmd": "node", "target": strip}));
    let b = bx(&n);
    let e = refused(
        &mut app,
        json!({"action": "drag", "target": "tab \"Notes\"", "to": {"x": b[0] + b[2] / 2.0, "y": b[1] + b[3] + 200.0}}),
    );
    c.check(
        &format!("a drag off the strip: needs-real-input ({e})"),
        e["code"] == "needs-real-input",
    );
    assert!(
        c.0.is_empty(),
        "tabs{}: {} failed",
        if rtl { " (right to left)" } else { "" },
        c.0.len()
    );
}

/// A card of the board reordered in its column; one dragged to another column is a
/// real drag and drop.
pub fn board() {
    let mut app = launch("board", &[]);
    let mut c = Checks::default();
    settled(&mut app);
    // The columns: lists that are `AnimatedContainer`s (the backlog is a list view: it
    // has `rows=`), left to right.
    let lists = app.conn.ok(json!({"cmd": "find", "query": "list"}));
    let columns: Vec<u64> = lists["ids"]
        .as_array()
        .unwrap()
        .iter()
        .zip(lists["lines"].as_array().unwrap())
        .filter(|(_, l)| !l.as_str().unwrap().contains("rows="))
        .map(|(id, _)| id.as_u64().unwrap())
        .collect();
    c.check(&format!("three columns ({columns:?})"), columns.len() == 3);
    let cards = find(&mut app, &format!("[{}] > list-item", columns[0]));
    c.check(&format!("cards in the first ({cards:?})"), cards.len() >= 3);
    let r = act(
        &mut app,
        json!({"action": "drag", "target": cards[0], "to": cards[2]}),
    );
    let y = |app: &mut App, id: u64| bx(&app.conn.ok(json!({"cmd": "node", "target": id})))[1];
    let (y0, y1, y2) = (
        y(&mut app, cards[0]),
        y(&mut app, cards[1]),
        y(&mut app, cards[2]),
    );
    c.check(
        &format!(
            "the first card dragged below the third ({y0} {y1} {y2}; {})",
            r["via"]
        ),
        r["settled"] == json!(true) && y0 > y1 && y0 > y2,
    );
    c.check(
        "it is still in its column, with the same id",
        find(&mut app, &format!("[{}] > list-item", columns[0])).contains(&cards[0]),
    );
    let other = find(&mut app, &format!("[{}] > list-item", columns[1]));
    let e = refused(
        &mut app,
        json!({"action": "drag", "target": cards[1], "to": other[0]}),
    );
    c.check(
        &format!("to another column: needs-real-input ({e})"),
        e["code"] == "needs-real-input",
    );
    assert!(c.0.is_empty(), "board: {} failed", c.0.len());
}

/// The Python client (`demos/scripts/smth_agent.py`): the scripts built on it pass.
pub fn python_client() {
    let mut c = Checks::default();
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts");
    for (script, demo) in [
        ("agent-long-list.py", env!("CARGO_BIN_EXE_long-list")),
        ("agent-dialog.py", env!("CARGO_BIN_EXE_gallery")),
    ] {
        let out = Command::new("python3")
            .arg(format!("{root}/{script}"))
            .arg(demo)
            .output()
            .expect("python3");
        let text = String::from_utf8_lossy(&out.stdout);
        for l in text.lines() {
            println!("  {script}: {l}");
        }
        c.check(
            &format!("{script} passed ({})", out.status),
            out.status.success() && text.contains(", 0 failed"),
        );
    }
    assert!(c.0.is_empty(), "the Python client: {} failed", c.0.len());
}

/// Real key presses through the headless shell's remote desktop.
pub struct Remote {
    bus: gio::DBusConnection,
    session: String,
}

impl Remote {
    pub fn new() -> Remote {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .expect("the session bus");
        let reply = bus
            .call_sync(
                Some("org.gnome.Mutter.RemoteDesktop"),
                "/org/gnome/Mutter/RemoteDesktop",
                "org.gnome.Mutter.RemoteDesktop",
                "CreateSession",
                None,
                Some(glib::VariantTy::new("(o)").unwrap()),
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .expect("a remote desktop session");
        let session = reply.child_value(0).str().unwrap().to_string();
        let r = Remote { bus, session };
        r.call("Start", None);
        r
    }

    fn call(&self, method: &str, args: Option<&glib::Variant>) {
        self.bus
            .call_sync(
                Some("org.gnome.Mutter.RemoteDesktop"),
                &self.session,
                "org.gnome.Mutter.RemoteDesktop.Session",
                method,
                args,
                None,
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .unwrap_or_else(|e| panic!("remote desktop {method}: {e}"));
    }

    pub fn tap(&self, keysym: u32) {
        for down in [true, false] {
            self.call("NotifyKeyboardKeysym", Some(&(keysym, down).to_variant()));
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// A click at the middle of the screen (the window under it becomes active).
    pub fn click_middle(&self) {
        self.call(
            "NotifyPointerMotionRelative",
            Some(&(-5000.0f64, -5000.0f64).to_variant()),
        );
        std::thread::sleep(Duration::from_millis(200));
        // (In small steps, as a hand moves it: one long jump may not arrive there.)
        for _ in 0..16 {
            self.call(
                "NotifyPointerMotionRelative",
                Some(&(40.0f64, 25.0f64).to_variant()),
            );
            std::thread::sleep(Duration::from_millis(16));
        }
        std::thread::sleep(Duration::from_millis(300));
        for down in [true, false] {
            self.call("NotifyPointerButton", Some(&(0x110i32, down).to_variant()));
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.bus.call_sync(
            Some("org.gnome.Mutter.RemoteDesktop"),
            &self.session,
            "org.gnome.Mutter.RemoteDesktop.Session",
            "Stop",
            None,
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        );
    }
}

/// The tree without its ids and live numbers (the status line's fps): what two runs of
/// the same steps compare on.
pub(super) fn normalized(app: &mut App) -> Vec<String> {
    settled(app);
    let t = app.conn.ok(json!({"cmd": "tree"}));
    t["tree"]
        .as_str()
        .unwrap()
        .lines()
        .skip(1)
        .filter(|l| !l.contains("items ·"))
        .map(|l| {
            let t = l.trim_start();
            let indent = l.len() - t.len();
            let rest = t.split_once("] ").map_or(t, |(_, r)| r);
            format!("{}{rest}", " ".repeat(indent))
        })
        .collect()
}

/// One run of long-list: the window made active by a real click, a row opened by the
/// agent, then back with Escape (`real`: a real key; else the agent's `key`), then the
/// filter typed (real keys into the focused search box, or the agent's `type`).
fn compare_run(real: bool) -> (Vec<String>, Vec<String>) {
    let remote = Remote::new();
    let mut app = launch("long-list", &[("SMTH_SEED", "7")]);
    settled(&mut app);
    // (The keyboard follows the click. GTK's `is-active` stays false in the headless
    // shell all the same; the keys arriving is what the comparison checks.)
    remote.click_middle();
    // (A first key the remote desktop sends may be lost: one that does nothing.)
    remote.tap(0xffe1);
    settled(&mut app);
    let row = find(&mut app, "list-item")[3];
    act(
        &mut app,
        json!({"action": "click", "target": format!("[{row}] > button \"Open\"")}),
    );
    if real {
        remote.tap(0xff1b);
        app.conn
            .ok(json!({"cmd": "wait", "until": "absent", "target": "button \"Back\"", "timeout_ms": 10000}));
    } else {
        act(&mut app, json!({"action": "key", "key": "Escape"}));
    }
    let after_back = normalized(&mut app);
    act(&mut app, json!({"action": "focus", "target": "search-box"}));
    if real {
        for k in "garden".chars() {
            remote.tap(k as u32);
        }
        app.conn
            .ok(json!({"cmd": "wait", "until": "text", "target": "search-box", "value": "garden", "timeout_ms": 10000}));
        // (Then the search box's delay, the filter and the rows' animation.)
        std::thread::sleep(Duration::from_millis(400));
    } else {
        act(
            &mut app,
            json!({"action": "type", "target": "search-box", "text": "garden"}),
        );
    }
    let after_typing = normalized(&mut app);
    (after_back, after_typing)
}

/// The same steps with real input and through the agent: the same end state (the tree
/// without ids, the focus included).
pub fn real_input_compare() {
    let mut c = Checks::default();
    let (real_back, real_typed) = compare_run(true);
    let (agent_back, agent_typed) = compare_run(false);
    println!(
        "  after Escape: {} lines, {} the same (the focus on {:?}); after typing: {} lines, {} the same",
        real_back.len(),
        real_back
            .iter()
            .zip(&agent_back)
            .filter(|(a, b)| a == b)
            .count(),
        real_back
            .iter()
            .find(|l| l.contains("focused"))
            .map(|l| l.trim()),
        real_typed.len(),
        real_typed
            .iter()
            .zip(&agent_typed)
            .filter(|(a, b)| a == b)
            .count(),
    );
    let show = |a: &[String], b: &[String]| {
        a.iter()
            .zip(b)
            .filter(|(x, y)| x != y)
            .take(4)
            .map(|(x, y)| format!("\n    real:  {x}\n    agent: {y}"))
            .collect::<String>()
    };
    c.check(
        &format!(
            "Escape, real and the agent's: the same tree after ({} lines; the focus on {:?}){}",
            real_back.len(),
            real_back
                .iter()
                .find(|l| l.contains("focused"))
                .map(|l| l.trim()),
            show(&real_back, &agent_back)
        ),
        real_back == agent_back && real_back.iter().any(|l| l.contains("focused")),
    );
    c.check(
        &format!(
            "\"garden\" typed with real keys and by the agent: the same tree after ({} lines){}",
            real_typed.len(),
            show(&real_typed, &agent_typed)
        ),
        real_typed == agent_typed && real_typed.iter().any(|l| l.contains("text=\"garden\"")),
    );
    assert!(
        c.0.is_empty(),
        "real input against the agent: {} failed",
        c.0.len()
    );
}
