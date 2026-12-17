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
    let mut s = format!("[{}] {}", n.id, n.role);
    if !n.name.is_empty() {
        s.push(' ');
        s.push_str(&quote(&n.name));
    }
    s.push(' ');
    s.push_str(&box_text(n.rect));
    for st in &n.states {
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
    let mut out = String::new();
    fn go(snap: &Snapshot, n: &Node, depth: usize, out: &mut String) {
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push_str(&line(snap, n));
        out.push('\n');
        for c in &n.children {
            go(snap, c, depth + 1, out);
        }
    }
    match root {
        Some(n) => go(snap, n, 0, &mut out),
        None => {
            out.push_str(&header(snap));
            out.push('\n');
            for c in &snap.root.children {
                go(snap, c, 1, &mut out);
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
