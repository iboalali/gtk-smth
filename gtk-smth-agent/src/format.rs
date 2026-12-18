//! The tree as compact text (one line per node) and as JSON.

use gtk::{glib, graphene, prelude::*};
use gtk_smth::introspect::{FlightStage, Motion, MotionKind};
use serde_json::{Map, Value, json};

use crate::ids::id_of;
use crate::tree::{Node, Snapshot, fmt_num, quote};

fn r(v: f64) -> i64 {
    v.round() as i64
}

fn box_text(b: [f64; 4]) -> String {
    format!("@{},{} {}×{}", r(b[0]), r(b[1]), r(b[2]), r(b[3]))
}

fn grect(b: &graphene::Rect) -> [f64; 4] {
    [
        b.x() as f64,
        b.y() as f64,
        b.width() as f64,
        b.height() as f64,
    ]
}

fn value_text(k: &str, v: &str) -> String {
    if matches!(k, "text" | "placeholder" | "key") && v != "•••" {
        quote(v)
    } else {
        v.to_string()
    }
}

fn kind_word(k: &MotionKind) -> &'static str {
    match k {
        MotionKind::Glide => "glide",
        MotionKind::Enter => "enter",
        MotionKind::Leave => "leave",
        MotionKind::Arrive => "arrive",
        MotionKind::Dragged => "dragged",
        MotionKind::Row => "row",
        MotionKind::RowArrive => "row-arrive",
        MotionKind::Flight { .. } => "flight",
        MotionKind::ContentFade => "content-fade",
        MotionKind::Free => "free",
        _ => "motion",
    }
}

fn stage_word(s: FlightStage) -> &'static str {
    match s {
        FlightStage::Waiting => "waiting",
        FlightStage::Flying => "flying",
        FlightStage::Fading => "fading",
    }
}

/// The id a motion's object is shown under, or the object's own id.
fn obj_id(snap: &Snapshot, o: &glib::Object) -> u64 {
    snap.shown_id(o).unwrap_or_else(|| id_of(o))
}

fn key_text(snap: &Snapshot, m: &Motion) -> String {
    match (&m.key, &m.key_item) {
        (Some(n), Some(i)) => format!("{} item[{}]", quote(n), obj_id(snap, i)),
        (Some(n), None) => quote(n),
        (None, Some(i)) => format!("item[{}]", obj_id(snap, i)),
        (None, None) => "-".into(),
    }
}

/// The id of what moves, if it has one: its own (a row's model item's), not a parent's.
fn motion_id(m: &Motion) -> Option<u64> {
    m.model_item
        .as_ref()
        .map(id_of)
        .or_else(|| m.widget.as_ref().map(id_of))
}

/// `~row → @0,91 1280×44` on a node's line.
fn inline_motion(m: &Motion) -> String {
    let mut s = format!("~{}", kind_word(&m.kind));
    if let Some(p) = m.progress {
        s.push_str(&format!(" {}%", r(p * 100.0)));
    }
    if m.opacity < 0.995 {
        s.push_str(&format!(" opacity {}", fmt_num(m.opacity)));
    }
    if let Some(t) = &m.target {
        s.push_str(&format!(" → {}", box_text(grect(t))));
    }
    s
}

/// One line of the `moving:` section.
pub fn moving_line(snap: &Snapshot, m: &Motion) -> String {
    let mut s = match m.kind {
        MotionKind::Flight {
            stage,
            container_transform,
            openness,
        } => {
            let ends = |o: &Option<glib::Object>| {
                o.as_ref()
                    .map_or("-".to_string(), |o| format!("[{}]", obj_id(snap, o)))
            };
            let mut s = format!(
                "flight {} {}→{} {}",
                key_text(snap, m),
                ends(&m.from),
                ends(&m.to),
                stage_word(stage)
            );
            if let Some(p) = m.progress {
                s.push_str(&format!(" {}%", r(p * 100.0)));
            }
            if container_transform {
                s.push_str(&format!(" container-transform open {}", fmt_num(openness)));
            }
            s
        }
        MotionKind::Free => {
            let on = m.owner.as_ref().map_or("-".into(), |o| {
                format!("[{}]", obj_id(snap, o.upcast_ref()))
            });
            format!("free {on}")
        }
        k => {
            let id = motion_id(m).map_or("-".into(), |id| format!("[{id}]"));
            format!("{} {id}", kind_word(&k))
        }
    };
    if let Some(d) = &m.drawn {
        s.push_str(&format!(" {}", box_text(grect(d))));
    }
    if let Some(t) = &m.target {
        s.push_str(&format!(" → {}", box_text(grect(t))));
    }
    if m.opacity < 0.995 && !matches!(m.kind, MotionKind::Free) {
        s.push_str(&format!(" opacity {}", fmt_num(m.opacity)));
    }
    s
}

/// A node's line, without indentation.
pub fn line(snap: &Snapshot, n: &Node) -> String {
    line_without(snap, n, &[])
}

/// A node's line without the states in `skip`.
fn line_without(snap: &Snapshot, n: &Node, skip: &[&str]) -> String {
    let mut s = format!("[{}] {}", n.id, n.role);
    if !n.name.is_empty() {
        s.push(' ');
        s.push_str(&quote(&n.name));
    }
    s.push(' ');
    s.push_str(&box_text(n.rect));
    for st in n.states.iter().filter(|st| !skip.contains(st)) {
        s.push(' ');
        s.push_str(st);
    }
    for (k, v) in &n.values {
        s.push_str(&format!(" {k}={}", value_text(k, v)));
    }
    if n.cut > 0 {
        s.push_str(&format!(" more={}", n.cut));
    }
    if let Some(m) = n.motion {
        s.push(' ');
        s.push_str(&inline_motion(&snap.motions[m]));
    }
    s
}

/// The header: `window [1] "Long list" 1280×800 scale 1 · settled`.
pub fn header(snap: &Snapshot) -> String {
    let n = &snap.root;
    let mut s = format!("{} [{}]", n.role, n.id);
    if !n.name.is_empty() {
        s.push(' ');
        s.push_str(&quote(&n.name));
    }
    s.push_str(&format!(
        " {}×{} scale {}",
        r(n.rect[2]),
        r(n.rect[3]),
        fmt_num(snap.scale)
    ));
    for st in &n.states {
        if *st != "focused" {
            s.push(' ');
            s.push_str(st);
        }
    }
    // What blocks input to part of it (a modal dialog), and how many nodes it hides.
    let blocker = snap.modality.blocker(&snap.shown);
    match (snap.inert_left_out, blocker) {
        (0, Some(b)) => s.push_str(&format!(" · inert behind {b}")),
        (n, Some(b)) => s.push_str(&format!(" · {n} inert behind {b}")),
        (0, None) => {}
        (n, None) => s.push_str(&format!(" · {n} inert")),
    }
    s.push_str(" · ");
    s.push_str(snap.settle.word());
    let moving = snap.motions.len();
    if moving > 0 {
        s.push_str(&format!(" {moving}"));
    }
    s
}

/// The compact text of a whole snapshot (or of the subtree at `root`).
pub fn text(snap: &Snapshot, root: Option<&Node>) -> String {
    text_without(snap, root, &[])
}

/// The compact text a diff compares: the tree with its inert nodes, without the word
/// `inert` (a dialog opening changes the header, not every line under it).
pub fn diff_text(snap: &Snapshot) -> String {
    text_without(snap, None, &["inert"])
}

fn text_without(snap: &Snapshot, root: Option<&Node>, skip: &[&str]) -> String {
    let mut out = String::new();
    fn go(snap: &Snapshot, n: &Node, depth: usize, skip: &[&str], out: &mut String) {
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push_str(&line_without(snap, n, skip));
        out.push('\n');
        for c in &n.children {
            go(snap, c, depth + 1, skip, out);
        }
    }
    match root {
        Some(n) => go(snap, n, 0, skip, &mut out),
        None => {
            out.push_str(&header(snap));
            out.push('\n');
            for c in &snap.root.children {
                go(snap, c, 1, skip, &mut out);
            }
        }
    }
    let moving = moving_lines(snap);
    if !moving.is_empty() {
        out.push_str("moving:\n");
        for l in moving {
            out.push_str("  ");
            out.push_str(&l);
            out.push('\n');
        }
    }
    out
}

/// The motions not shown on a node's line.
pub fn moving_lines(snap: &Snapshot) -> Vec<String> {
    snap.motions
        .iter()
        .zip(&snap.inline)
        .filter(|(_, shown)| !**shown)
        .map(|(m, _)| moving_line(snap, m))
        .collect()
}

/// Every motion, one line each (the `motion` command).
pub fn all_motions(snap: &Snapshot) -> Vec<String> {
    snap.motions.iter().map(|m| moving_line(snap, m)).collect()
}

fn motion_json(snap: &Snapshot, m: &Motion) -> Value {
    let mut o = Map::new();
    o.insert("kind".into(), json!(kind_word(&m.kind)));
    if let Some(id) = motion_id(m) {
        o.insert("id".into(), json!(id));
    }
    if let MotionKind::Flight {
        stage,
        container_transform,
        openness,
    } = m.kind
    {
        o.insert("stage".into(), json!(stage_word(stage)));
        o.insert("container_transform".into(), json!(container_transform));
        if container_transform {
            o.insert("openness".into(), json!(openness));
        }
        o.insert(
            "from".into(),
            json!(m.from.as_ref().map(|f| obj_id(snap, f))),
        );
        o.insert("to".into(), json!(m.to.as_ref().map(|t| obj_id(snap, t))));
    }
    if let Some(k) = &m.key {
        o.insert("key".into(), json!(k));
    }
    if let Some(i) = &m.key_item {
        o.insert("key_item".into(), json!(obj_id(snap, i)));
    }
    if let Some(ow) = &m.owner {
        o.insert("owner".into(), json!(obj_id(snap, ow.upcast_ref())));
    }
    if let Some(d) = &m.drawn {
        o.insert(
            "drawn".into(),
            json!(grect(d).map(|v| (v * 100.0).round() / 100.0)),
        );
    }
    if let Some(t) = &m.target {
        o.insert(
            "target".into(),
            json!(grect(t).map(|v| (v * 100.0).round() / 100.0)),
        );
    }
    if let Some(p) = m.progress {
        o.insert("progress".into(), json!(p));
    }
    o.insert("opacity".into(), json!(m.opacity));
    Value::Object(o)
}

pub fn node_json(snap: &Snapshot, n: &Node) -> Value {
    let mut o = Map::new();
    o.insert("id".into(), json!(n.id));
    o.insert("role".into(), json!(n.role));
    if !n.name.is_empty() {
        o.insert("name".into(), json!(n.name));
        o.insert("name_from".into(), json!(n.name_from));
    }
    o.insert(
        "box".into(),
        json!(n.rect.map(|v| (v * 100.0).round() / 100.0)),
    );
    if !n.states.is_empty() {
        o.insert("states".into(), json!(n.states));
    }
    if !n.values.is_empty() {
        let v: Map<String, Value> = n
            .values
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        o.insert("values".into(), Value::Object(v));
    }
    if let Some(m) = n.motion {
        o.insert("motion".into(), motion_json(snap, &snap.motions[m]));
    }
    if n.cut > 0 {
        o.insert("more".into(), json!(n.cut));
    }
    if !n.children.is_empty() {
        o.insert(
            "children".into(),
            Value::Array(n.children.iter().map(|c| node_json(snap, c)).collect()),
        );
    }
    Value::Object(o)
}

/// The JSON form: the window node with its children, and what moves.
pub fn json(snap: &Snapshot, root: Option<&Node>) -> Value {
    let mut tree = node_json(snap, root.unwrap_or(&snap.root));
    if root.is_none()
        && let Value::Object(o) = &mut tree
    {
        o.insert("scale".into(), json!(snap.scale));
        o.insert("settled".into(), json!(snap.settle.settled()));
        o.insert("smth_idle".into(), json!(snap.settle.smth_idle));
    }
    let moving: Vec<Value> = snap
        .motions
        .iter()
        .zip(&snap.inline)
        .filter(|(_, s)| !**s)
        .map(|(m, _)| motion_json(snap, m))
        .collect();
    json!({ "tree": tree, "moving": moving })
}

pub fn motions_json(snap: &Snapshot) -> Vec<Value> {
    snap.motions.iter().map(|m| motion_json(snap, m)).collect()
}

/// A line of the tree's text, keyed for the diff: the header, a node by its id (and the
/// how-manyth line with that id), or a line of `moving:` by its text.
fn diff_lines(text: &str) -> Vec<(String, usize, &str)> {
    let mut seen: std::collections::HashMap<String, usize> = Default::default();
    let mut out = Vec::new();
    let mut moving = false;
    for (k, l) in text.lines().enumerate() {
        let t = l.trim_start();
        let depth = (l.len() - t.len()) / 2;
        let key = if k == 0 && !t.starts_with('[') {
            "header".to_string()
        } else if t == "moving:" {
            moving = true;
            continue;
        } else if moving {
            format!("m {t}")
        } else if let Some(id) = t.strip_prefix('[').and_then(|r| r.split_once(']')) {
            id.0.to_string()
        } else {
            format!("? {t}")
        };
        let n = seen.entry(key.clone()).or_default();
        *n += 1;
        out.push((format!("{key}#{n}"), depth, l));
    }
    out
}

/// The header without what it says of motion (`· settled`, `· moving 2`).
fn head(line: &str) -> &str {
    line.rsplit_once(" · ").map_or(line, |(h, _)| h)
}

/// What changed between two texts of the same window's tree, one line each: `- ` a node
/// gone (with how many nodes inside it went with it, not listed), `+ ` a node that came
/// (its whole subtree), `~ ` a node whose line changed (its new line). Lines keep their
/// indentation. Empty when nothing changed.
pub fn diff(before: &str, after: &str) -> String {
    let b = diff_lines(before);
    let a = diff_lines(after);
    let before_keys: std::collections::HashMap<&str, &str> =
        b.iter().map(|(k, _, l)| (k.as_str(), *l)).collect();
    let after_keys: std::collections::HashSet<&str> =
        a.iter().map(|(k, _, _)| k.as_str()).collect();
    let mut out = String::new();
    // Gone: only the topmost of each gone subtree, with a count of the rest. (A node
    // inside that stayed is not counted: it moved.)
    let gone: Vec<bool> = b
        .iter()
        .map(|(k, _, _)| !after_keys.contains(k.as_str()))
        .collect();
    let mut top: Vec<Option<usize>> = vec![None; b.len()];
    let mut inside = vec![0usize; b.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (k, (key, depth, _)) in b.iter().enumerate() {
        if key.starts_with("m ") {
            stack.clear();
        } else {
            while stack.last().is_some_and(|&p| b[p].1 >= *depth) {
                stack.pop();
            }
        }
        if gone[k] {
            match stack.last().and_then(|&p| top[p]) {
                Some(t) if !key.starts_with("m ") => {
                    top[k] = Some(t);
                    inside[t] += 1;
                }
                _ => top[k] = Some(k),
            }
        }
        if !key.starts_with("m ") {
            stack.push(k);
        }
    }
    for (k, (_, _, line)) in b.iter().enumerate() {
        if top[k] == Some(k) {
            out.push_str("- ");
            out.push_str(line);
            if inside[k] > 0 {
                out.push_str(&format!(" (and {} inside)", inside[k]));
            }
            out.push('\n');
        }
    }
    for (key, _, line) in &a {
        match before_keys.get(key.as_str()) {
            None => {
                out.push_str("+ ");
                out.push_str(line);
                out.push('\n');
            }
            // (The header's `· settled` / `· moving 2` is in the reply's `settled`.)
            Some(old) if key.starts_with("header") && head(old) == head(line) => {}
            Some(old) if old.trim_start() != line.trim_start() => {
                out.push_str("~ ");
                out.push_str(line);
                out.push('\n');
            }
            Some(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::diff;

    #[test]
    fn diffs() {
        let before = "window [1] \"A\" 100×100 scale 1 · settled\n  [2] list @0,0 10×10\n    [3] list-item \"a\" @0,0 10×5\n      [4] button \"Open\" @0,0 5×5\n  [5] search-box @0,0 5×5 text=\"\"\n";
        let after = "window [1] \"A\" 100×100 scale 1 · settled\n  [5] search-box @0,0 5×5 text=\"x\"\n  [6] button \"Back\" @0,0 5×5\n";
        assert_eq!(
            diff(before, after),
            "-   [2] list @0,0 10×10 (and 2 inside)\n~   [5] search-box @0,0 5×5 text=\"x\"\n+   [6] button \"Back\" @0,0 5×5\n"
        );
        assert_eq!(diff(before, before), "");
        // A node kept while its parent went is not counted as gone.
        let after2 = "window [1] \"A\" 100×100 scale 1 · moving 1\n  [4] button \"Open\" @0,0 5×5\n  [5] search-box @0,0 5×5 text=\"\"\n";
        assert_eq!(
            diff(before, after2),
            "-   [2] list @0,0 10×10 (and 1 inside)\n"
        );
    }
}
