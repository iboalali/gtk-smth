//! Real input (`real: true`): the agent's actions done with the headless shell's
//! pointer, keyboard and touchscreen (Mutter's remote desktop, recording the app's own
//! window), each compared with the same action done in the app where both exist: the
//! end states must match.

use std::time::{Duration, Instant};

use gtk::{gio, glib};
use serde_json::{Value, json};

use super::act::{Remote, act, diff, find, line, normalized, refused, settled};
use super::{App, Checks, TempDir, bx, launch, launch_options};

/// `act` with real input.
fn real(app: &mut App, mut req: Value) -> Value {
    req["real"] = json!(true);
    act(app, req)
}

/// The tree compared between the two ways: `normalized`, without the focus (a real
/// click moves it, as for a user; the app's `clicked` doesn't).
fn compared(app: &mut App) -> Vec<String> {
    normalized(app)
        .into_iter()
        .map(|l| l.replace(" focused", ""))
        .collect()
}

/// The demo's `Last: …` label.
fn last(app: &mut App) -> String {
    let t = app.conn.ok(json!({"cmd": "tree"}));
    t["tree"]
        .as_str()
        .unwrap()
        .lines()
        .find_map(|l| l.split_once("label \"Last: ").map(|(_, r)| r))
        .and_then(|r| r.split_once('"'))
        .map(|(s, _)| s.to_string())
        .unwrap_or_default()
}

/// The first lines where two trees differ.
fn differences(a: &[String], b: &[String]) -> String {
    let mut out: String = a
        .iter()
        .zip(b)
        .filter(|(x, y)| x != y)
        .take(4)
        .map(|(x, y)| format!("\n    real:  {x}\n    in app: {y}"))
        .collect();
    if a.len() != b.len() {
        out.push_str(&format!("\n    {} lines against {}", a.len(), b.len()));
    }
    out
}

/// The vertical scroll position in a node's line (`scroll=y 120/…`).
fn scroll_y(l: &str) -> f64 {
    l.split_once("scroll=y ")
        .and_then(|(_, r)| r.split_once('/'))
        .and_then(|(v, _)| v.parse().ok())
        .unwrap_or(f64::NAN)
}

/// `real`: available here, through Mutter; `hello` says so too. With the switch's
/// `real=off`, not available, and a real action refused with why.
pub fn status() {
    let mut c = Checks::default();
    let mut app = launch("controls", &[]);
    settled(&mut app);
    let hello = app.conn.ok(json!({"cmd": "hello"}));
    let s = app.conn.ok(json!({"cmd": "real"}));
    println!("  hello: {}; real: {s}", hello["real"]);
    c.check(
        &format!("available, through Mutter's remote desktop: {s}"),
        s["available"] == json!(true) && s["backend"] == json!("mutter"),
    );
    c.check(
        &format!("hello says how: {}", hello["real"]),
        hello["real"]
            .as_str()
            .is_some_and(|r| r.starts_with("mutter")),
    );
    let e = refused(
        &mut app,
        json!({"action": "set_value", "target": "slider \"Volume\"", "value": 3, "real": true}),
    );
    c.check(
        &format!("an action without a real form: bad-request ({e})"),
        e["code"] == "bad-request",
    );
    drop(app);
    let mut off = launch_options("controls", &[], "real=off");
    settled(&mut off);
    let s = off.conn.ok(json!({"cmd": "real"}));
    c.check(
        &format!("real=off: not available, and why ({s})"),
        s["available"] == json!(false) && s["reason"].as_str().is_some_and(|r| r.contains("off")),
    );
    let e = refused(
        &mut off,
        json!({"action": "click", "target": "button \"Say hello\"", "real": true}),
    );
    c.check(
        &format!("a real click with real=off: real-unavailable ({e})"),
        e["code"] == "real-unavailable",
    );
    assert!(c.0.is_empty(), "real status: {} failed", c.0.len());
}

/// The stock controls of `controls`, each action done in the app and with real input on
/// two windows of the demo: the same tree after each, the focus aside. Text with
/// characters the keyboard doesn't have (typed by their code); Return in a text box.
pub fn controls(rtl: bool) {
    let env: &[(&str, &str)] = if rtl { &[("SMTH_RTL", "1")] } else { &[] };
    let mut c = Checks::default();
    let steps = [
        json!({"action": "click", "target": "button \"Say hello\""}),
        json!({"action": "toggle", "target": "toggle-button \"Bold\""}),
        json!({"action": "check", "target": "checkbox \"Subscribe\""}),
        json!({"action": "check", "target": "switch \"Wi-Fi\""}),
        json!({"action": "type", "target": "text-box \"Name\"", "text": "Zoë Ünal €5 ✓", "replace": true}),
        json!({"action": "key", "target": "text-box \"Name\"", "key": "Return"}),
        json!({"action": "type", "target": "text-box \"Notes\"", "text": "zwei Zeilen\nä"}),
        json!({"action": "expand", "target": "button \"Details\""}),
        json!({"action": "uncheck", "target": "checkbox \"Subscribe\""}),
    ];
    let mut trees: [Vec<Vec<String>>; 2] = Default::default();
    for (k, real_input) in [true, false].into_iter().enumerate() {
        let mut app = launch("controls", env);
        settled(&mut app);
        for step in &steps {
            let mut req = step.clone();
            req["real"] = json!(real_input);
            let r = act(&mut app, req);
            if real_input {
                c.check(
                    &format!("{step}: real ({})", r["via"]),
                    r["via"].as_str().is_some_and(|v| v.contains("real")),
                );
                c.check(
                    &format!("{step}: no warning ({})", r["warning"]),
                    r.get("warning").is_none(),
                );
            }
            trees[k].push(compared(&mut app));
        }
    }
    for (step, (a, b)) in steps.iter().zip(trees[0].iter().zip(&trees[1])) {
        c.check(
            &format!(
                "{step}: the same tree after it, real and in the app{}",
                differences(a, b)
            ),
            a == b,
        );
    }
    let typed = trees[0][5]
        .iter()
        .any(|l| l.contains("Last: name Zoë Ünal €5 ✓"));
    c.check("the text typed, and Return taken by the entry", typed);

    // Out of view: scrolled to first, then clicked.
    let mut app = launch("controls", env);
    settled(&mut app);
    let r = real(
        &mut app,
        json!({"action": "click", "target": "button \"Far 30\""}),
    );
    c.check(
        &format!(
            "a button out of view: scrolled to, then clicked ({})",
            r["via"]
        ),
        diff(&r).contains("Last: far 30"),
    );
    // Refused: disabled; a point where the button doesn't take the pointer (its
    // rounded corner).
    let e = refused(
        &mut app,
        json!({"action": "click", "target": "button \"Never\"", "real": true}),
    );
    c.check(&format!("disabled ({e})"), e["code"] == "disabled");
    let e = refused(
        &mut app,
        json!({"action": "click", "target": "button \"Say hello\"", "at": {"x": 0.5, "y": 0.5}, "real": true}),
    );
    c.check(
        &format!("its corner: covered ({e})"),
        e["code"] == "covered",
    );
    // A context menu, from the right button; Escape closes it.
    let r = real(
        &mut app,
        json!({"action": "click", "target": "text-box \"Name\"", "button": "right"}),
    );
    c.check(
        &format!("right click: the entry's context menu ({})", diff(&r)),
        diff(&r).contains("+ ") && diff(&r).contains("menu"),
    );
    let r = real(&mut app, json!({"action": "key", "key": "Escape"}));
    c.check(
        &format!("Escape closes it ({})", diff(&r)),
        diff(&r).contains("- ") && diff(&r).contains("menu"),
    );
    assert!(
        c.0.is_empty(),
        "real controls{}: {} failed",
        if rtl { " (right to left)" } else { "" },
        c.0.len()
    );
}

/// `agent-cases`' pad (a drawing area with a click, a long press and a drag gesture, which
/// only real input reaches): clicks of each button, a double click, long presses with the
/// mouse and a finger, a tap, a touch drag and a mouse drag. Enter in an entry whose key
/// controller takes it before the entry; a modal dialog: real input inside it, what it
/// blocks refused.
pub fn pointer() {
    let mut c = Checks::default();
    let mut app = launch("agent-cases", &[]);
    settled(&mut app);
    let pad = find(&mut app, "img \"Pad\"")[0];
    let e = refused(&mut app, json!({"action": "click", "target": pad}));
    c.check(
        &format!("in the app: needs-real-input ({e})"),
        e["code"] == "needs-real-input",
    );
    for (req, want) in [
        (json!({"action": "click"}), "pad button 1 ×1 mouse"),
        (
            json!({"action": "click", "count": 2}),
            "pad button 1 ×2 mouse",
        ),
        (
            json!({"action": "click", "button": "right"}),
            "pad button 3 ×1 mouse",
        ),
        (
            json!({"action": "click", "button": "middle"}),
            "pad button 2 ×1 mouse",
        ),
        (json!({"action": "long_press"}), "pad long press mouse"),
        (
            json!({"action": "long_press", "source": "touch"}),
            "pad long press touch",
        ),
        (json!({"action": "tap"}), "pad button 1 ×1 touch"),
        (
            json!({"action": "swipe", "dx": 150, "at": {"x": 60, "y": 60}}),
            "pad drag 150,0 touch",
        ),
        (
            json!({"action": "drag", "at": {"x": 40, "y": 30}, "to": pad, "to_at": {"x": 200, "y": 90}}),
            "pad drag 160,60 mouse",
        ),
    ] {
        let mut req = req;
        req["target"] = json!(pad);
        let r = real(&mut app, req.clone());
        let got = last(&mut app);
        c.check(
            &format!("{req}: {want:?} (the app says {got:?}; {})", r["via"]),
            got == want && r.get("warning").is_none(),
        );
    }
    let hover = real(
        &mut app,
        json!({"action": "hover", "target": "button \"Open dialog\""}),
    );
    c.check(
        &format!("hover ({})", hover["via"]),
        hover["ok"] == json!(true),
    );

    // Enter in the message entry: its key controller sends; in the app only a warning.
    let message = find(&mut app, "text-box \"Message\"")[0];
    real(
        &mut app,
        json!({"action": "type", "target": message, "text": "hi there"}),
    );
    let r = real(
        &mut app,
        json!({"action": "key", "target": message, "key": "Return"}),
    );
    c.check(
        &format!(
            "real Return: the app's key controller sends ({}; {})",
            last(&mut app),
            r["via"]
        ),
        last(&mut app) == "sent hi there" && r.get("warning").is_none(),
    );

    // A modal dialog: what it blocks is refused, real input inside it works.
    real(
        &mut app,
        json!({"action": "click", "target": "button \"Open dialog\""}),
    );
    settled(&mut app);
    let e = refused(
        &mut app,
        json!({"action": "click", "target": "button \"Item 3\"", "real": true}),
    );
    c.check(
        &format!("behind the dialog: inert ({e})"),
        e["code"] == "inert",
    );
    let r = real(
        &mut app,
        json!({"action": "click", "target": "button \"Close dialog\""}),
    );
    c.check(
        &format!("a real click in the dialog closes it ({})", diff(&r)),
        find(&mut app, "button \"Close dialog\"").is_empty(),
    );
    assert!(c.0.is_empty(), "real pointer: {} failed", c.0.len());
}

/// Scrolling `long-list`'s list: smooth (a touchpad) by the same amount as in the app;
/// wheel clicks down and up.
pub fn scroll() {
    let mut c = Checks::default();
    let mut app = launch("long-list", &[("SMTH_SEED", "7")]);
    settled(&mut app);
    let list = find(&mut app, "list")[0];
    let at = |app: &mut App| scroll_y(&line(app, &format!("[{list}]")));
    let y0 = at(&mut app);
    let r = real(
        &mut app,
        json!({"action": "scroll", "target": list, "dy": 300}),
    );
    let y1 = at(&mut app);
    act(
        &mut app,
        json!({"action": "scroll", "target": list, "dy": 300}),
    );
    let y2 = at(&mut app);
    println!(
        "  smooth: {y0} → {y1} (real) → {y2} (in the app); {}",
        r["via"]
    );
    c.check(
        &format!("300 px smooth, real and in the app, the same within 3 px ({y0} → {y1} → {y2})"),
        (y1 - y0 - 300.0).abs() <= 3.0 && (y2 - y1 - 300.0).abs() <= 3.0,
    );
    let r = real(
        &mut app,
        json!({"action": "scroll", "target": list, "dy": 2, "wheel": true}),
    );
    let y3 = at(&mut app);
    real(
        &mut app,
        json!({"action": "scroll", "target": list, "dy": -2, "wheel": true}),
    );
    let y4 = at(&mut app);
    println!("  wheel: {y2} → {y3} → {y4}; {}", r["via"]);
    c.check(
        &format!("two wheel clicks down, two up ({y2} → {y3} → {y4})"),
        y3 > y2 + 20.0 && (y4 - y2).abs() <= 1.0,
    );
    assert!(c.0.is_empty(), "real scroll: {} failed", c.0.len());
}

/// The cards in each column of `board` (and the backlog's rows in view), by their
/// first label.
fn board_columns(app: &mut App) -> Vec<Vec<String>> {
    let lists = find(app, "list");
    lists
        .into_iter()
        .map(|id| {
            let t = app.conn.ok(json!({"cmd": "tree", "root": id, "depth": 2}));
            let mut names = Vec::new();
            let mut item = false;
            for l in t["tree"].as_str().unwrap().lines() {
                if l.contains("] list-item") {
                    item = true;
                } else if item && let Some((_, r)) = l.split_once("] label \"") {
                    names.push(r.split('"').next().unwrap_or("").to_string());
                    item = false;
                }
            }
            names
        })
        .collect()
}

/// `board`: a card dragged within its column (as in the app: the same order), to another
/// column and to the backlog (a drag out of the container, a drop elsewhere: only real
/// input), let go outside the window and cancelled with Escape (back where it was).
pub fn board() {
    let mut c = Checks::default();
    let mut orders = Vec::new();
    for real_input in [true, false] {
        let mut app = launch("board", &[]);
        settled(&mut app);
        let lists = app.conn.ok(json!({"cmd": "find", "query": "list"}));
        let column = lists["ids"]
            .as_array()
            .unwrap()
            .iter()
            .zip(lists["lines"].as_array().unwrap())
            .find(|(_, l)| !l.as_str().unwrap().contains("rows="))
            .map(|(id, _)| id.as_u64().unwrap())
            .unwrap();
        let cards = find(&mut app, &format!("[{column}] > list-item"));
        act(
            &mut app,
            json!({"action": "drag", "target": cards[0], "to": cards[2], "real": real_input}),
        );
        orders.push(board_columns(&mut app));
    }
    c.check(
        &format!(
            "within a column: the same order, real and in the app ({:?} and {:?})",
            orders[0], orders[1]
        ),
        orders[0] == orders[1],
    );

    let mut app = launch("board", &[]);
    settled(&mut app);
    let lists = app.conn.ok(json!({"cmd": "find", "query": "list"}));
    let all: Vec<(u64, bool)> = lists["ids"]
        .as_array()
        .unwrap()
        .iter()
        .zip(lists["lines"].as_array().unwrap())
        .map(|(id, l)| (id.as_u64().unwrap(), l.as_str().unwrap().contains("rows=")))
        .collect();
    let backlog = all.iter().position(|(_, b)| *b).expect("the backlog");
    let columns: Vec<usize> = (0..all.len()).filter(|k| !all[*k].1).collect();
    let before = board_columns(&mut app);
    let (from, to) = (columns[0], columns[1]);
    let card = find(&mut app, &format!("[{}] > list-item", all[from].0))[0];
    let name = before[from][0].clone();
    let r = real(
        &mut app,
        json!({"action": "drag", "target": card, "to": all[to].0}),
    );
    let after = board_columns(&mut app);
    c.check(
        &format!(
            "{name:?} to the next column ({}; {:?})",
            r["via"], after[to]
        ),
        after[to].contains(&name) && !after[from].contains(&name),
    );
    let card = find(&mut app, &format!("[{}] > list-item", all[from].0))[0];
    let name = after[from][0].clone();
    real(
        &mut app,
        json!({"action": "drag", "target": card, "to": all[backlog].0}),
    );
    let after = board_columns(&mut app);
    c.check(
        &format!("{name:?} to the backlog (a list view)"),
        after[backlog].iter().any(|n| n.starts_with(name.as_str())) && !after[from].contains(&name),
    );
    // Let go outside the window, and cancelled with Escape: nothing changes.
    let window = bx(&app.conn.ok(json!({"cmd": "node", "target": 1})));
    let card = find(&mut app, &format!("[{}] > list-item", all[from].0))[0];
    real(
        &mut app,
        json!({"action": "drag", "target": card, "to": {"x": window[2] + 30.0, "y": 150.0}}),
    );
    let outside = board_columns(&mut app);
    c.check(
        &format!(
            "let go outside the window: back where it was ({:?}, before {:?})",
            outside[from], after[from]
        ),
        outside == after,
    );
    let card = find(&mut app, &format!("[{}] > list-item", all[from].0))[0];
    real(
        &mut app,
        json!({"action": "drag", "target": card, "to": all[columns[2]].0, "drop": false}),
    );
    c.check(
        "cancelled with Escape: back where it was",
        board_columns(&mut app) == outside,
    );
    assert!(c.0.is_empty(), "real board: {} failed", c.0.len());
}

/// The selected tiles of `tiles-model`, by their lines without the selection.
fn selected_tiles(app: &mut App) -> Vec<u64> {
    let r = app.conn.ok(json!({"cmd": "find", "query": "list-item"}));
    r["ids"]
        .as_array()
        .unwrap()
        .iter()
        .zip(r["lines"].as_array().unwrap())
        .filter(|(_, l)| l.as_str().unwrap().contains(" selected"))
        .map(|(id, _)| id.as_u64().unwrap())
        .collect()
}

/// A rubber band on `tiles-model` from a gap: real and in the app, the same tiles
/// selected; with Control, added to.
pub fn rubberband() {
    let mut c = Checks::default();
    let mut app = launch("tiles-model", &[("SMTH_SEED", "5")]);
    settled(&mut app);
    let list = find(&mut app, "list")[0];
    let tiles = app
        .conn
        .ok(json!({"cmd": "find", "query": format!("[{list}] > list-item")}));
    // A gap: just left of the second tile in the first row, below the first row.
    let boxes: Vec<[f64; 4]> = tiles["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| bx(&app.conn.ok(json!({"cmd": "node", "target": id}))))
        .collect();
    let first = boxes[0];
    let from = json!({"x": first[0] + first[2] + 6.0, "y": first[1] + first[3] + 6.0});
    let lb = bx(&app.conn.ok(json!({"cmd": "node", "target": list})));
    let to = json!({"x": lb[0] + lb[2] - 30.0, "y": first[1] + first[3] + 200.0});
    act(
        &mut app,
        json!({"action": "select", "target": list, "from": from, "to": to}),
    );
    let in_app = selected_tiles(&mut app);
    for id in &in_app {
        act(&mut app, json!({"action": "unselect", "target": id}));
    }
    c.check(
        "none selected in between",
        selected_tiles(&mut app).is_empty(),
    );
    let r = real(
        &mut app,
        json!({"action": "select", "target": list, "from": from, "to": to}),
    );
    let by_hand = selected_tiles(&mut app);
    c.check(
        &format!(
            "the same tiles selected, real ({by_hand:?}; {}) and in the app ({in_app:?})",
            r["via"]
        ),
        !in_app.is_empty() && by_hand == in_app,
    );
    assert!(c.0.is_empty(), "real rubber band: {} failed", c.0.len());
}

/// `long-list`'s row page: back to the list by a touch swipe and by a touchpad swipe (the
/// navigation view's own gestures), the same tree after as after Escape in the app.
pub fn swipe_back(rtl: bool) {
    let env: &[(&str, &str)] = if rtl {
        &[("SMTH_SEED", "7"), ("SMTH_RTL", "1")]
    } else {
        &[("SMTH_SEED", "7")]
    };
    let mut c = Checks::default();
    let mut trees = Vec::new();
    for how in ["touch", "touchpad", "escape"] {
        let mut app = launch("long-list", env);
        settled(&mut app);
        let row = find(&mut app, "list-item")[3];
        act(
            &mut app,
            json!({"action": "click", "target": format!("[{row}] > button \"Open\"")}),
        );
        let page = find(&mut app, "group")[0];
        let r = if how == "escape" {
            act(&mut app, json!({"action": "key", "key": "Escape"}))
        } else {
            real(
                &mut app,
                json!({"action": "swipe", "target": page, "at": {"x": if rtl { 1000 } else { 200 }, "y": 300}, "dx": if rtl { -600 } else { 600 }, "source": how}),
            )
        };
        c.check(
            &format!("{how}: back on the list ({})", r["via"]),
            find(&mut app, "button \"Back\"").is_empty(),
        );
        trees.push(compared(&mut app));
    }
    for (k, how) in ["touch", "touchpad"].iter().enumerate() {
        c.check(
            &format!(
                "{how} swipe: the same tree as Escape in the app{}",
                differences(&trees[k], &trees[2])
            ),
            trees[k] == trees[2],
        );
    }
    assert!(
        c.0.is_empty(),
        "real swipe back{}: {} failed",
        if rtl { " (right to left)" } else { "" },
        c.0.len()
    );
}

/// The tab order of `tabs`.
fn tab_order(app: &mut App) -> Vec<String> {
    let r = app.conn.ok(json!({"cmd": "find", "query": "tab"}));
    r["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            l.as_str()
                .unwrap()
                .split('"')
                .nth(1)
                .unwrap_or("")
                .to_string()
        })
        .collect()
}

/// `tabs`: a tab dragged along the strip (the same order as in the app), and off it,
/// let go in the window (a drag out, then back where it was).
pub fn tabs(rtl: bool) {
    let env: &[(&str, &str)] = if rtl { &[("SMTH_RTL", "1")] } else { &[] };
    let mut c = Checks::default();
    let mut orders = Vec::new();
    for real_input in [true, false] {
        let mut app = launch("tabs", env);
        settled(&mut app);
        act(
            &mut app,
            json!({"action": "drag", "target": "tab \"Calendar\"", "to": "tab \"Recipes\"", "real": real_input}),
        );
        orders.push(tab_order(&mut app));
    }
    c.check(
        &format!(
            "along the strip: the same order, real and in the app ({:?} and {:?})",
            orders[0], orders[1]
        ),
        orders[0] == orders[1],
    );
    let mut app = launch("tabs", env);
    settled(&mut app);
    let before = tab_order(&mut app);
    let strip_id = find(&mut app, "tab-list")[0];
    let strip = bx(&app.conn.ok(json!({"cmd": "node", "target": strip_id})));
    let r = real(
        &mut app,
        json!({"action": "drag", "target": "tab \"Notes\"", "to": {"x": strip[0] + strip[2] / 2.0, "y": strip[1] + strip[3] + 200.0}}),
    );
    c.check(
        &format!(
            "off the strip, let go in the window: back ({}; {:?})",
            r["via"],
            tab_order(&mut app)
        ),
        tab_order(&mut app) == before,
    );
    assert!(
        c.0.is_empty(),
        "real tabs{}: {} failed",
        if rtl { " (right to left)" } else { "" },
        c.0.len()
    );
}

/// The headless shell's windows: (id, app id, title) (`org.gnome.Shell.Introspect`, which
/// the shell's unsafe mode opens to the tests).
fn shell_windows() -> Vec<(u64, String, String)> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).expect("the bus");
    let r = bus
        .call_sync(
            Some("org.gnome.Shell.Introspect"),
            "/org/gnome/Shell/Introspect",
            "org.gnome.Shell.Introspect",
            "GetWindows",
            None,
            Some(glib::VariantTy::new("(a{ta{sv}})").unwrap()),
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        )
        .expect("the shell's windows");
    let all = r.child_value(0);
    (0..all.n_children())
        .map(|k| {
            let e = all.child_value(k);
            let id = e.child_value(0).get::<u64>().unwrap_or(0);
            let d = glib::VariantDict::new(Some(&e.child_value(1)));
            let s = |key: &str| d.lookup::<String>(key).ok().flatten().unwrap_or_default();
            (id, s("wm-class"), s("title"))
        })
        .collect()
}

/// Through the portal (`real=portal`; the test session runs xdg-desktop-portal-gnome): the
/// first real action opens the owner's dialog, and waits on it; declined there (Escape),
/// the action is refused, so is the next one without asking again, and nothing is stored.
/// (Approving is the owner's: TODO.md has that check by hand.)
pub fn portal_declined() {
    let mut c = Checks::default();
    let state = TempDir::new("portal-state");
    let state_home = state.0.to_str().unwrap().to_string();
    let mut app = launch_options(
        "controls",
        &[("XDG_STATE_HOME", state_home.as_str())],
        "real=portal",
    );
    settled(&mut app);
    let s = app.conn.ok(json!({"cmd": "real"}));
    c.check(
        &format!("through the portal, not approved before ({s})"),
        s["available"] == json!(true)
            && s["backend"] == json!("portal")
            && s["approved_before"] == json!(false),
    );
    let before: Vec<u64> = shell_windows().into_iter().map(|w| w.0).collect();
    let id = app.conn.send(
        json!({"cmd": "act", "action": "click", "target": "button \"Say hello\"", "real": true}),
    );
    let start = Instant::now();
    let dialog = loop {
        let new: Vec<_> = shell_windows()
            .into_iter()
            .filter(|w| !before.contains(&w.0))
            .collect();
        if !new.is_empty() || start.elapsed() > Duration::from_secs(15) {
            break new;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    println!("  the dialog: {dialog:?}");
    c.check(
        &format!("the portal's dialog opens ({dialog:?})"),
        dialog.iter().any(|w| w.1.contains("portal")),
    );
    let s = app.conn.ok(json!({"cmd": "real"}));
    c.check(
        &format!("meanwhile: starting, nothing clicked ({s})"),
        s["state"] == json!("starting"),
    );
    // Declined: Escape, the dialog having the keyboard.
    let remote = Remote::new();
    std::thread::sleep(Duration::from_millis(300));
    for _ in 0..5 {
        remote.tap(0xff1b);
        std::thread::sleep(Duration::from_millis(400));
        if shell_windows().iter().all(|w| before.contains(&w.0)) {
            break;
        }
    }
    let r = app.conn.receive();
    c.check(
        &format!("declined: the click refused, and why ({r})"),
        r["id"] == json!(id)
            && r["ok"] == json!(false)
            && r["error"]["code"] == json!("real-unavailable")
            && r["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("declined")),
    );
    c.check("nothing clicked", last(&mut app) != "hello");
    let before: Vec<u64> = shell_windows().into_iter().map(|w| w.0).collect();
    let e = refused(
        &mut app,
        json!({"action": "click", "target": "button \"Say hello\"", "real": true}),
    );
    std::thread::sleep(Duration::from_millis(500));
    c.check(
        &format!("the next one refused without asking again ({e})"),
        e["code"] == json!("real-unavailable")
            && shell_windows().iter().all(|w| before.contains(&w.0)),
    );
    let stored: Vec<_> = walk(&state.0);
    c.check(
        &format!("no restore token stored ({stored:?})"),
        stored.iter().all(|p| !p.ends_with(".token")),
    );
    assert!(
        c.0.is_empty(),
        "real input through the portal: {} failed",
        c.0.len()
    );
}

/// Every file under `dir`.
fn walk(dir: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p.display().to_string());
        }
    }
    out
}
