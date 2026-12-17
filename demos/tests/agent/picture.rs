//! The agent's `picture` from outside: what it shows against a real picture of the
//! screen, its marks against the tree, a node's crop, a popover, a picture during a
//! flight, and the size caps.
//!
//! The screen comes from the headless shell's own screen cast
//! (`org.gnome.Mutter.ScreenCast`, one frame of its monitor through PipeWire with
//! `gst-launch-1.0`); the shell's screenshot call is refused to other programs. The
//! window is found in it by its pixels.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, prelude::*};
use serde_json::{Value, json};

use super::{App, Checks, bx, has_state, launch, launch_with, name, nodes, role};

/// The marks' colour (`picture.rs`: 0.85, 0, 0.55).
const MARK: [u8; 3] = [217, 0, 140];

/// An image as straight RGBA bytes.
#[derive(Clone, PartialEq)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    px: Vec<u8>,
}

impl Image {
    fn from_texture(t: &gdk::Texture) -> Image {
        let mut d = gdk::TextureDownloader::new(t);
        d.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, stride) = d.download_bytes();
        let (w, h) = (t.width() as usize, t.height() as usize);
        let mut px = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            px.extend_from_slice(&bytes[y * stride..y * stride + w * 4]);
        }
        Image { w, h, px }
    }

    pub fn load(path: &Path) -> Image {
        let t = gdk::Texture::from_filename(path)
            .unwrap_or_else(|e| panic!("can't read {}: {e}", path.display()));
        Image::from_texture(&t)
    }

    fn from_base64(b64: &str) -> Image {
        let png = glib::base64_decode(b64);
        let t = gdk::Texture::from_bytes(&glib::Bytes::from_owned(png)).expect("a PNG");
        Image::from_texture(&t)
    }

    pub fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let o = (y * self.w + x) * 4;
        [self.px[o], self.px[o + 1], self.px[o + 2], self.px[o + 3]]
    }

    /// The same pixels outside `mask` (image pixels: x, y, width, height).
    fn same_outside(&self, other: &Image, mask: Option<[usize; 4]>) -> bool {
        if self.w != other.w || self.h != other.h {
            return false;
        }
        let Some(m) = mask else {
            return self == other;
        };
        (0..self.h).all(|y| (0..self.w).all(|x| masked(m, x, y) || self.at(x, y) == other.at(x, y)))
    }

    fn crop(&self, x: usize, y: usize, w: usize, h: usize) -> Image {
        let mut px = Vec::with_capacity(w * h * 4);
        for row in y..y + h {
            px.extend_from_slice(&self.px[(row * self.w + x) * 4..(row * self.w + x + w) * 4]);
        }
        Image { w, h, px }
    }
}

/// One frame of the test session's monitor, through its screen cast.
pub fn screen(dir: &Path) -> Image {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).expect("the bus");
    let call = |path: &str, iface: &str, method: &str, args: Option<&glib::Variant>| {
        bus.call_sync(
            Some("org.gnome.Mutter.ScreenCast"),
            path,
            iface,
            method,
            args,
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        )
        .unwrap_or_else(|e| panic!("screen cast {method}: {e}"))
    };
    let state = bus
        .call_sync(
            Some("org.gnome.Mutter.DisplayConfig"),
            "/org/gnome/Mutter/DisplayConfig",
            "org.gnome.Mutter.DisplayConfig",
            "GetCurrentState",
            None,
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        )
        .expect("the display's state");
    let connector = state
        .child_value(1)
        .child_value(0)
        .child_value(0)
        .child_value(0)
        .get::<String>()
        .expect("a monitor");
    let no_options = glib::VariantDict::new(None).end();
    let session = call(
        "/org/gnome/Mutter/ScreenCast",
        "org.gnome.Mutter.ScreenCast",
        "CreateSession",
        Some(&glib::Variant::tuple_from_iter([no_options])),
    )
    .child_value(0)
    .str()
    .expect("a session")
    .to_string();
    let options = glib::VariantDict::new(None);
    options.insert("cursor-mode", 0u32);
    let stream = call(
        &session,
        "org.gnome.Mutter.ScreenCast.Session",
        "RecordMonitor",
        Some(&glib::Variant::tuple_from_iter([
            connector.to_variant(),
            options.end(),
        ])),
    )
    .child_value(0)
    .str()
    .expect("a stream")
    .to_string();
    let node = std::rc::Rc::new(std::cell::Cell::new(None::<u32>));
    let n = node.clone();
    #[allow(deprecated)]
    let subscription = bus.signal_subscribe(
        None,
        Some("org.gnome.Mutter.ScreenCast.Stream"),
        Some("PipeWireStreamAdded"),
        Some(&stream),
        None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, params| {
            n.set(params.child_value(0).get::<u32>());
        },
    );
    call(
        &session,
        "org.gnome.Mutter.ScreenCast.Session",
        "Start",
        None,
    );
    let context = glib::MainContext::default();
    let start = Instant::now();
    while node.get().is_none() && start.elapsed() < Duration::from_secs(5) {
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
    #[allow(deprecated)]
    bus.signal_unsubscribe(subscription);
    let node = node.get().expect("the screen cast's PipeWire stream");
    let out = dir.join("screen.png");
    let _ = std::fs::remove_file(&out);
    let status = Command::new("gst-launch-1.0")
        .args([
            "-q",
            "pipewiresrc",
            &format!("path={node}"),
            "num-buffers=1",
            "always-copy=true",
            "!",
            "videoconvert",
            "!",
            "pngenc",
            "!",
            "filesink",
            &format!("location={}", out.display()),
        ])
        .status()
        .expect("gst-launch-1.0");
    call(
        &session,
        "org.gnome.Mutter.ScreenCast.Session",
        "Stop",
        None,
    );
    assert!(status.success(), "gst-launch-1.0 failed");
    Image::load(&out)
}

/// Where `pic` (opaque pixels) is in `screen`: the offset where every sample matches.
pub fn locate(pic: &Image, screen: &Image) -> Option<(usize, usize)> {
    if pic.w > screen.w || pic.h > screen.h {
        return None;
    }
    let samples: Vec<(usize, usize)> = (0..pic.h)
        .step_by(13)
        .flat_map(|y| (0..pic.w).step_by(17).map(move |x| (x, y)))
        .filter(|&(x, y)| pic.at(x, y)[3] == 255)
        .collect();
    let mut best: Option<((usize, usize), usize)> = None;
    for dy in 0..=screen.h - pic.h {
        for dx in 0..=screen.w - pic.w {
            let same =
                |&&(x, y): &&(usize, usize)| pic.at(x, y)[..3] == screen.at(x + dx, y + dy)[..3];
            if !samples.iter().take(200).all(|s| same(&s)) {
                continue;
            }
            let hits = samples.iter().filter(same).count();
            if best.is_none_or(|(_, h)| hits > h) {
                best = Some(((dx, dy), hits));
            }
        }
    }
    best.map(|(o, _)| o)
}

fn masked(m: [usize; 4], x: usize, y: usize) -> bool {
    x >= m[0] && x < m[0] + m[2] && y >= m[1] && y < m[1] + m[3]
}

/// The box of `long-list`'s status label in image pixels at `scale`: it counts the
/// window's own frames and changes every 250 ms while anything paints, faster than a
/// screen cast frame can be fetched, so the comparisons leave it out. (`None` in other
/// demos.)
fn live_label(app: &mut App, scale: f64) -> Option<[usize; 4]> {
    let t = app.conn.ok(json!({"cmd": "tree", "format": "json"}));
    let all = nodes(&t["tree"]);
    let label = all
        .iter()
        .map(|(n, _)| n)
        .find(|n| role(n) == "label" && name(n).contains(" fps · "))?;
    let b = bx(label);
    Some([
        (b[0] * scale).floor() as usize,
        (b[1] * scale).floor() as usize,
        (b[2] * scale).ceil() as usize + 1,
        (b[3] * scale).ceil() as usize + 1,
    ])
}

/// How `pic` differs from `screen` at `offset`, over the picture's opaque pixels.
#[derive(Debug, Default)]
pub struct Diff {
    pub opaque: usize,
    pub differing: Vec<(usize, usize)>,
    pub max: u8,
}

pub fn compare(
    pic: &Image,
    screen: &Image,
    (dx, dy): (usize, usize),
    mask: Option<[usize; 4]>,
) -> Diff {
    let mut d = Diff::default();
    for y in 0..pic.h {
        for x in 0..pic.w {
            let p = pic.at(x, y);
            if p[3] != 255 || mask.is_some_and(|m| masked(m, x, y)) {
                continue;
            }
            d.opaque += 1;
            let q = screen.at(x + dx, y + dy);
            let m = (0..3).map(|k| p[k].abs_diff(q[k])).max().unwrap();
            if m > 0 {
                d.differing.push((x, y));
                d.max = d.max.max(m);
            }
        }
    }
    d
}

fn picture(app: &mut App, mut request: Value) -> Value {
    request["cmd"] = json!("picture");
    app.conn.ok(request)
}

/// A picture written to `file` in the app's directory, and read back.
fn picture_file(app: &mut App, request: Value, file: &str) -> (Value, Image) {
    let path = app.dir.0.join(file);
    let mut r = request;
    r["path"] = json!(path.display().to_string());
    let reply = picture(app, r);
    (reply, Image::load(&path))
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// A picture at the screen's scale against the screen itself; that the marks leave the
/// window as it was; and what pictures cost there.
pub fn matches_screen(demo: &str, renderer: Option<&str>, scale: f64) {
    let env: Vec<(&str, &str)> = renderer.map(|r| ("GSK_RENDERER", r)).into_iter().collect();
    let mut app = launch(demo, &env);
    let mut c = Checks::default();
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
    let device = json!({"marks": false, "scale": "device"});
    let mask = live_label(&mut app, scale);
    // The screen between two pictures that are the same.
    let mut found = None;
    for _ in 0..5 {
        let (r1, p1) = picture_file(&mut app, device.clone(), "p1.png");
        let shot = screen(&app.dir.0);
        let (_, p2) = picture_file(&mut app, device.clone(), "p2.png");
        if p1.same_outside(&p2, mask) {
            found = Some((r1, p1, shot));
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let Some((reply, pic, shot)) = found else {
        panic!("{demo}: the window kept changing between pictures");
    };
    let what = format!(
        "{demo} ({}, scale {scale})",
        reply["renderer"].as_str().unwrap_or("?")
    );
    c.check(
        &format!(
            "{what}: the picture at the screen's scale ({:?})",
            reply["size"]
        ),
        reply["scale"] == json!(scale) && pic.w > 0,
    );
    match locate(&pic, &shot) {
        None => c.check(&format!("{what}: the window found on the screen"), false),
        Some(offset) => {
            let d = compare(&pic, &shot, offset, mask);
            println!(
                "  {what}: {}×{} at {offset:?} on the screen: {} of {} opaque pixels differ (by at most {}){}",
                pic.w,
                pic.h,
                d.differing.len(),
                d.opaque,
                d.max,
                mask.map_or(String::new(), |m| format!(
                    "; the live status label left out ({}×{} pixels)",
                    m[2], m[3]
                ))
            );
            c.check(
                &format!(
                    "{what}: the same bytes as the screen (first differences at {:?})",
                    &d.differing[..d.differing.len().min(5)]
                ),
                d.differing.is_empty(),
            );
        }
    }
    // The marks never change the window: unmarked pictures before and after a marked
    // one are the same (tried again if a live label changed in between).
    let mut kept = false;
    for _ in 0..5 {
        let (_, before) = picture_file(&mut app, device.clone(), "before.png");
        let (_, marked) = picture_file(&mut app, json!({"scale": "device"}), "marked.png");
        let (_, after) = picture_file(&mut app, device.clone(), "after.png");
        if before.same_outside(&after, mask) && marked != before {
            kept = true;
            break;
        }
    }
    c.check(
        &format!("{what}: the window the same after a marked picture"),
        kept,
    );
    // The cost: five pictures with marks, at the screen's scale, written to a file and
    // inline.
    let mut render = Vec::new();
    let mut main = Vec::new();
    let mut all = Vec::new();
    for k in 0..5 {
        let r = if k % 2 == 0 {
            picture_file(&mut app, json!({"scale": "device"}), "cost.png").0
        } else {
            picture(&mut app, json!({"scale": "device"}))
        };
        render.push(r["render_ms"].as_f64().unwrap());
        main.push(r["main_ms"].as_f64().unwrap());
        all.push(r["ms"].as_f64().unwrap());
    }
    println!(
        "  {what}: render {:.1} ms, on the main loop {:.1} ms, with the PNG {:.1} ms (medians of 5)",
        median(render),
        median(main),
        median(all)
    );
    assert!(c.0.is_empty(), "{what}: {} failed", c.0.len());
}

/// `[16] @1236,97 32×32` → (16, [1236, 97, 32, 32]).
fn parse_mark(line: &str) -> (u64, [f64; 4]) {
    let (id, rest) = line[1..].split_once("] @").expect("a mark line");
    let first = rest.split(' ').take(2).collect::<Vec<_>>();
    let (x, y) = first[0].split_once(',').unwrap();
    let (w, h) = first[1].split_once('×').unwrap();
    (
        id.parse().unwrap(),
        [x, y, w, h].map(|v| v.parse::<f64>().unwrap()),
    )
}

fn is_mark(p: [u8; 4]) -> bool {
    p[0].abs_diff(MARK[0]) <= 10 && p[1] <= 12 && p[2].abs_diff(MARK[2]) <= 12
}

/// The marks against the tree: the same ids and boxes, drawn on those boxes.
pub fn marks_on_boxes(scale: f64) {
    let mut app = launch("long-list", &[]);
    let mut c = Checks::default();
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
    let t = app.conn.ok(json!({"cmd": "tree", "format": "json"}));
    let reply = picture(&mut app, json!({"scale": "device", "tree": true}));
    let img = Image::from_base64(reply["png"].as_str().expect("an inline PNG"));
    let s = reply["scale"].as_f64().unwrap();
    c.check(
        "the inline PNG as big as the reply says",
        json!([img.w, img.h]) == reply["size"] && s == scale,
    );
    let marks: Vec<(u64, [f64; 4])> = reply["marks"]
        .as_str()
        .unwrap()
        .lines()
        .map(parse_mark)
        .collect();
    let all = nodes(&t["tree"]);
    let by_id = |id: u64| all.iter().map(|(n, _)| n).find(|n| n["id"] == json!(id));
    let wrong: Vec<u64> = marks
        .iter()
        .filter(|(id, b)| by_id(*id).is_none_or(|n| bx(n).map(f64::round) != *b))
        .map(|(id, _)| *id)
        .collect();
    c.check(
        &format!(
            "every mark is a node of the tree, with its box ({} marks; wrong: {wrong:?})",
            marks.len()
        ),
        marks.len() >= 30 && wrong.is_empty(),
    );
    let marked: std::collections::HashSet<u64> = marks.iter().map(|(id, _)| *id).collect();
    let actionable = |n: &Value| {
        matches!(
            role(n),
            "button" | "toggle-button" | "combo-box" | "search-box" | "list-item"
        ) && !has_state(n, "offscreen")
    };
    let missed: Vec<String> = all
        .iter()
        .map(|(n, _)| n)
        .filter(|n| actionable(n) && !marked.contains(&n["id"].as_u64().unwrap()))
        .map(|n| format!("{} {:?}", role(n), name(n)))
        .collect();
    c.check(
        &format!("every button, combo box, search box and row is marked (missed: {missed:?})"),
        missed.is_empty(),
    );
    c.check(
        "labels aren't marked",
        all.iter()
            .map(|(n, _)| n)
            .filter(|n| role(n) == "label")
            .all(|n| !marked.contains(&n["id"].as_u64().unwrap())),
    );
    let tree_lines: Vec<&str> = reply["tree"].as_str().unwrap_or("").lines().collect();
    c.check(
        "the tree of the marked nodes: one line each, in the same order",
        tree_lines.len() == marks.len()
            && tree_lines
                .iter()
                .zip(&marks)
                .all(|(l, (id, _))| l.starts_with(&format!("[{id}] "))),
    );
    // Each box's outline in the picture: the middle of three of its four edges at
    // least (a number may cover one), in the marks' colour.
    let mut off = Vec::new();
    for (id, b) in &marks {
        let [x0, y0] = [(b[0] * s).max(0.0), (b[1] * s).max(0.0)];
        let [x1, y1] = [
            ((b[0] + b[2]) * s - 1.0).min(img.w as f64 - 1.0),
            ((b[1] + b[3]) * s - 1.0).min(img.h as f64 - 1.0),
        ];
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let edges = [(x0, my), (x1, my), (mx, y0), (mx, y1)];
        let hits = edges
            .iter()
            .filter(|(x, y)| is_mark(img.at(*x as usize, *y as usize)))
            .count();
        if hits < 3 {
            off.push((*id, hits));
        }
    }
    c.check(
        &format!("each outline on its box at scale {scale} (not: {off:?})"),
        off.is_empty(),
    );
    assert!(c.0.is_empty(), "marks on the boxes: {} failed", c.0.len());
}

/// A node's crop: its box, the same pixels as the whole picture there.
pub fn node_crop() {
    let mut app = launch("long-list", &[]);
    let mut c = Checks::default();
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
    let found = app
        .conn
        .ok(json!({"cmd": "find", "query": "list-item \"Row 3:*\" > button \"Open\""}));
    let id = found["ids"][0].as_u64().expect("row 3's open button");
    let node = app.conn.ok(json!({"cmd": "node", "target": id}));
    let b = bx(&node);
    let device = json!({"marks": false, "scale": "device"});
    let mut crop_device = device.clone();
    crop_device["clip"] = json!(id);
    // The crop between two whole pictures that are the same.
    let mut found = None;
    for _ in 0..5 {
        let (full_reply, full) = picture_file(&mut app, device.clone(), "full.png");
        let mask = live_label(&mut app, full_reply["scale"].as_f64().unwrap());
        let (crop_reply, crop) = picture_file(&mut app, crop_device.clone(), "crop.png");
        let (_, full2) = picture_file(&mut app, device.clone(), "full2.png");
        if full.same_outside(&full2, mask) {
            found = Some((full_reply, full, crop_reply, crop));
            break;
        }
    }
    let (full_reply, full, crop_reply, crop) =
        found.expect("the window kept changing between pictures");
    let s = full_reply["scale"].as_f64().unwrap();
    c.check(
        &format!(
            "the crop is the node's box: {:?} at {:?} ({:?} × {s})",
            crop_reply["size"], crop_reply["origin"], b
        ),
        crop.w == (b[2] * s).round() as usize
            && crop.h == (b[3] * s).round() as usize
            && crop_reply["origin"] == json!([b[0], b[1]]),
    );
    let (x, y) = ((b[0] * s).round() as usize, (b[1] * s).round() as usize);
    c.check(
        &format!("the crop's pixels are the whole picture's there (box {b:?})"),
        crop == full.crop(x, y, crop.w, crop.h),
    );
    let marked = picture(&mut app, json!({"clip": id}));
    c.check(
        &format!("the crop's marks: the node's ({})", marked["marks"]),
        marked["marks"]
            .as_str()
            .is_some_and(|m| m.lines().any(|l| l.starts_with(&format!("[{id}] ")))),
    );
    assert!(c.0.is_empty(), "a node's crop: {} failed", c.0.len());
}

/// Real pointer and keys through the test session's remote desktop.
struct Remote {
    bus: gio::DBusConnection,
    session: String,
}

impl Remote {
    fn new() -> Remote {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
        let session = bus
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
            .expect("a remote desktop session")
            .child_value(0)
            .str()
            .unwrap()
            .to_string();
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

    /// The pointer to `(x, y)` from the screen's top left corner, and a click there.
    fn click_at(&self, x: f64, y: f64) {
        self.call(
            "NotifyPointerMotionRelative",
            Some(&(-5000.0f64, -5000.0f64).to_variant()),
        );
        self.call("NotifyPointerMotionRelative", Some(&(x, y).to_variant()));
        std::thread::sleep(Duration::from_millis(100));
        for down in [true, false] {
            self.call("NotifyPointerButton", Some(&(0x110i32, down).to_variant()));
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn tap(&self, keysym: u32) {
        for down in [true, false] {
            self.call("NotifyKeyboardKeysym", Some(&(keysym, down).to_variant()));
            std::thread::sleep(Duration::from_millis(40));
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

/// A drop-down's popover, opened with a real click: in the picture where the screen
/// shows it.
pub fn popover(scale: f64) {
    let mut app = launch("long-list", &[]);
    let mut c = Checks::default();
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
    let device = json!({"marks": false, "scale": "device"});
    let mask = live_label(&mut app, scale);
    let (_, closed) = picture_file(&mut app, device.clone(), "closed.png");
    let shot = screen(&app.dir.0);
    let (ox, oy) = locate(&closed, &shot).expect("the window on the screen");
    let found = app
        .conn
        .ok(json!({"cmd": "find", "query": "combo-box \"Store order\""}));
    let id = found["ids"][0].as_u64().expect("the drop-down");
    let b = bx(&app.conn.ok(json!({"cmd": "node", "target": id})));
    let remote = Remote::new();
    // (The remote desktop's first events can be lost while its devices come up: the
    // click is tried again until the drop-down is open.)
    let mut open = false;
    for _ in 0..4 {
        remote.click_at(
            ox as f64 / scale + b[0] + b[2] / 2.0,
            oy as f64 / scale + b[1] + b[3] / 2.0,
        );
        let start = Instant::now();
        while !open && start.elapsed() < Duration::from_secs(1) {
            let n = app.conn.ok(json!({"cmd": "node", "target": id}));
            open = n["states"]
                .as_array()
                .is_some_and(|s| s.contains(&json!("expanded")));
            std::thread::sleep(Duration::from_millis(50));
        }
        if open {
            break;
        }
    }
    c.check("the drop-down opened", open);
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
    let mut found = None;
    for _ in 0..5 {
        let (r1, p1) = picture_file(&mut app, device.clone(), "open.png");
        let shot = screen(&app.dir.0);
        let (_, p2) = picture_file(&mut app, device.clone(), "open2.png");
        if p1.same_outside(&p2, mask) {
            found = Some((r1, p1, shot));
            break;
        }
    }
    let (reply, pic, shot) = found.expect("the same picture twice");
    let popups: Vec<[f64; 4]> = reply["popups"]
        .as_array()
        .into_iter()
        .flatten()
        .map(bx_of)
        .collect();
    c.check(
        &format!("the reply lists the popover ({:?})", reply["popups"]),
        popups.len() == 1,
    );
    let origin = reply["origin"].as_array().map_or([0.0, 0.0], |o| {
        [o[0].as_f64().unwrap(), o[1].as_f64().unwrap()]
    });
    let in_popup = |x: usize, y: usize, grow: f64| {
        let (lx, ly) = (x as f64 / scale + origin[0], y as f64 / scale + origin[1]);
        popups.iter().any(|p| {
            lx >= p[0] - grow
                && lx < p[0] + p[2] + grow
                && ly >= p[1] - grow
                && ly < p[1] + p[3] + grow
        })
    };
    // The picture's top left corner on the screen: the window's, moved by the origin
    // (where a popup sticks out of the window).
    let (px, py) = (
        (ox as f64 + origin[0] * scale).round() as isize,
        (oy as f64 + origin[1] * scale).round() as isize,
    );
    c.check("the picture inside the screen", px >= 0 && py >= 0);
    // (The status label's box, in the picture's pixels.)
    let shift = |v: usize, o: f64| (v as f64 - o * scale).round().max(0.0) as usize;
    let mask = mask.map(|m| [shift(m[0], origin[0]), shift(m[1], origin[1]), m[2], m[3]]);
    let d = compare(&pic, &shot, (px.max(0) as usize, py.max(0) as usize), mask);
    let inside = d
        .differing
        .iter()
        .filter(|(x, y)| in_popup(*x, *y, 0.0))
        .count();
    let near = d
        .differing
        .iter()
        .filter(|(x, y)| !in_popup(*x, *y, 0.0) && in_popup(*x, *y, 24.0))
        .count();
    let far = d.differing.len() - inside - near;
    let popup_pixels = (0..pic.h)
        .flat_map(|y| (0..pic.w).map(move |x| (x, y)))
        .filter(|(x, y)| in_popup(*x, *y, 0.0))
        .count();
    println!(
        "  popover at scale {scale}: {popup_pixels} pixels in its box; differing from the screen: {inside} inside it, {near} up to 24 px around it, {far} elsewhere (by at most {})",
        d.max
    );
    c.check(
        "the popover drawn: its box isn't the closed window's there",
        (0..pic.h.min(closed.h))
            .flat_map(|y| (0..pic.w.min(closed.w)).map(move |x| (x, y)))
            .filter(|(x, y)| in_popup(*x, *y, 0.0))
            .any(|(x, y)| pic.at(x, y) != closed.at(x, y)),
    );
    // The screen draws the popover into a surface of its own (8 bits, premultiplied)
    // and the compositor blends that over the window's; the picture blends the two
    // drawings in one render. Where the popover is translucent over the window (its
    // shadow, its rounded corners) the two round apart: by 1 at scale 1, 2 at scale 2.
    c.check(
        "the popover's box the same bytes as the screen, but for 2 at most where it's translucent",
        d.max <= 2 && popup_pixels > 1000,
    );
    c.check(
        "nothing differs outside the popover's box",
        near == 0 && far == 0,
    );
    remote.tap(0xff1b);
    drop(remote);
    assert!(c.0.is_empty(), "a popover: {} failed", c.0.len());
}

fn bx_of(v: &Value) -> [f64; 4] {
    let a = v.as_array().expect("a box");
    [0, 1, 2, 3].map(|k| a[k].as_f64().unwrap())
}

/// Pictures while `long-list`'s row tour flies rows into pages and back: each is a frame
/// of the window, the frames keep their pace, the tour's own checks pass and `wait`
/// still settles.
pub fn during_flight(renderer: Option<&str>, scale: f64) {
    let mut env = vec![("SMTH_LIST_TOUR", "-")];
    if let Some(r) = renderer {
        env.push(("GSK_RENDERER", r));
    }
    let mut app = launch_with("long-list", &env, true);
    let stdout = app.child.stdout.take().unwrap();
    let lines = std::thread::spawn(move || {
        std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .collect::<Vec<String>>()
    });
    let mut c = Checks::default();
    let start = Instant::now();
    loop {
        let m = app.conn.ok(json!({"cmd": "motion"}));
        if m["moving"].as_array().is_some_and(|a| {
            a.iter()
                .any(|l| l.as_str().is_some_and(|l| l.starts_with("flight ")))
        }) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "no flight in long-list's tour"
        );
    }
    let mut taken = 0;
    let mut gaps = Vec::new();
    let mut typical = Vec::new();
    let mut late = Vec::new();
    let mut pauses = 0;
    let mut missed = 0;
    let mut main = Vec::new();
    let mut bad = Vec::new();
    let mut used = String::new();
    // The frame each picture is of, and whether it differs from the one before.
    let mut frames: Vec<u64> = Vec::new();
    let mut changed = 0;
    let mut last: Option<Image> = None;
    let start = Instant::now();
    // (4 s of pictures, and 10 at least: at the screen's scale 2 each takes longer.)
    while (start.elapsed() < Duration::from_secs(4) || taken < 10)
        && start.elapsed() < Duration::from_secs(15)
    {
        let r = app.conn.call(json!({"cmd": "picture", "scale": "device"}));
        if r["ok"] != json!(true) {
            bad.push(r.to_string());
            continue;
        }
        let img = Image::from_base64(r["png"].as_str().unwrap());
        if json!([img.w, img.h]) != r["size"] {
            bad.push(format!("size {:?} vs {}×{}", r["size"], img.w, img.h));
        }
        taken += 1;
        frames.extend(r["frame"].as_u64());
        if last.as_ref().is_some_and(|l| *l != img) {
            changed += 1;
        }
        last = Some(img);
        used = r["renderer"].as_str().unwrap_or("?").to_string();
        let m = r["main_ms"].as_f64().unwrap();
        main.push(m);
        let steps = [
            r["snapshot_ms"].as_f64().unwrap(),
            r["render_ms"].as_f64().unwrap(),
        ];
        if let (Some(g), Some(t)) = (r["frame_gaps_ms"].as_array(), r["typical_gap_ms"].as_f64()) {
            typical.push(t);
            // Each turn of the main loop the picture took (the snapshot right after a
            // frame, the render right after the next), and the frame after it: late
            // beyond that turn's own time (and a millisecond's slack), or a pause of
            // the tour (far longer than anything the picture held).
            let g: Vec<f64> = g.iter().filter_map(Value::as_f64).collect();
            for (k, gap) in g.iter().enumerate() {
                let own = if g.len() == 2 { steps[k] } else { m };
                gaps.push(*gap);
                if *gap > t + own + 100.0 {
                    pauses += 1;
                } else if *gap > t + own + 1.0 {
                    late.push((*gap, t, own));
                }
                if *gap > t * 1.5 && *gap <= t + own + 100.0 {
                    missed += 1;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    println!(
        "  during flights ({used}, scale {scale}): {taken} pictures, {} frames after one of their turns of the main loop: {:.1} ms apart (median) against {:.1} ms usually, {missed} a frame or more late, {pauses} pauses of the tour; on the main loop {:.1} ms a picture (median), {:.1} ms at most; later than the turn's own time: {late:?}",
        gaps.len(),
        median(gaps.clone()),
        median(typical.clone()),
        median(main.clone()),
        main.iter().cloned().fold(0.0, f64::max),
    );
    c.check(
        &format!("every picture made ({bad:?})"),
        bad.is_empty() && taken >= 10,
    );
    c.check("pictures were taken right after frames", gaps.len() >= 10);
    // The frame on screen then, not an old one: the frame counter never goes back from
    // picture to picture, and most pictures differ from the one before (the tour pauses
    // between flights, with no frames: then two pictures can be of one frame).
    println!(
        "  frames {frames:?}; {changed} of {} pictures differ from the one before",
        taken - 1
    );
    c.check(
        "no picture is of an earlier frame than the one before",
        frames.len() == taken && frames.windows(2).all(|f| f[1] >= f[0]),
    );
    c.check(
        "most pictures differ from the one before",
        changed * 2 >= taken - 1,
    );
    let w = app
        .conn
        .call(json!({"cmd": "wait", "until": "settled", "timeout_ms": 30000}));
    c.check(
        &format!("`wait` settles after ({w})"),
        w["ok"] == json!(true),
    );
    // The tour's own checks (positions in every frame) pass with pictures taken.
    let _ = app.child.wait();
    let out = lines.join().unwrap();
    let summary = out
        .iter()
        .find(|l| l.starts_with("checks: "))
        .cloned()
        .unwrap_or_default();
    println!("  the tour: {summary}");
    // (A failed check's reason is the indented line before it.)
    for (k, l) in out.iter().enumerate() {
        if l.starts_with("check ") && !l.ends_with(": ok") {
            if let Some(why) = k
                .checked_sub(1)
                .map(|k| &out[k])
                .filter(|w| w.starts_with("  "))
            {
                println!("  the tour:{why}");
            }
            println!("  the tour: {l}");
        }
    }
    c.check(
        &format!("the tour's checks pass ({summary})"),
        summary.contains(" 0 failed"),
    );
    assert!(
        c.0.is_empty(),
        "pictures during flights: {} failed",
        c.0.len()
    );
}

/// The open bench's frame statistics: (dropped, refreshes without a new frame, fps on
/// screen).
fn bench_stats(out: &[String]) -> Option<(u64, u64, f64)> {
    let num = |l: &str, before: &str| -> Option<f64> {
        let head = &l[..l.find(before)?];
        head.rsplit(' ').find(|w| !w.is_empty())?.parse().ok()
    };
    let rows = out.iter().find(|l| l.contains(" dropped · "))?;
    let presented = out.iter().find(|l| l.starts_with("presented "))?;
    Some((
        num(rows, " dropped")? as u64,
        num(presented, " refreshes without a new frame")? as u64,
        num(presented, " fps on screen")?,
    ))
}

/// The app's frame pacing with pictures taken all the time against without: `long-list`'s
/// open bench (a row opened and closed every 700 ms for 6 s) run without pictures, then
/// with a picture (marks, the default scale 1) every 100 ms: one frame dropped or refresh
/// missed for every four pictures at most, more than without (a few that the pictures'
/// turns of the main loop don't account for, mostly on a scale 2 screen and a busy
/// machine: `findings.md`). On a scale 2 screen once more with pictures at the screen's
/// scale, whose render alone is 11 to 18 ms for 2560×1536: one late frame at most for each.
pub fn pacing(renderer: Option<&str>, scale: f64) {
    let mut c = Checks::default();
    let mut runs = Vec::new();
    let mut kinds = vec![None, Some(json!({"cmd": "picture"}))];
    if scale > 1.0 {
        kinds.push(Some(json!({"cmd": "picture", "scale": "device"})));
    }
    for request in &kinds {
        let mut env = vec![("SMTH_OPEN_BENCH", "6")];
        if let Some(r) = renderer {
            env.push(("GSK_RENDERER", r));
        }
        let mut app = launch_with("long-list", &env, true);
        let stdout = app.child.stdout.take().unwrap();
        let lines = std::thread::spawn(move || {
            std::io::BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
                .collect::<Vec<String>>()
        });
        let mut taken = 0;
        let mut main = Vec::new();
        while let Some(request) = request
            && app.child.try_wait().unwrap().is_none()
        {
            let Some(r) = app.conn.try_call(request.clone()) else {
                break;
            };
            if r["ok"] == json!(true) {
                taken += 1;
                main.push(r["main_ms"].as_f64().unwrap_or(0.0));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = app.child.wait();
        let out = lines.join().unwrap();
        let stats = bench_stats(&out);
        println!(
            "  open bench ({}, scale {scale}){}: {:?} (dropped, refreshes without a new frame, fps on screen)",
            renderer.unwrap_or("GPU"),
            match request {
                Some(r) => format!(
                    " with {taken} pictures at scale {} ({:.1} ms on the main loop, median)",
                    r.get("scale").and_then(|s| s.as_str()).unwrap_or("1"),
                    median(main)
                ),
                None => " without pictures".into(),
            },
            stats
        );
        c.check("the bench printed its frames", stats.is_some());
        runs.push((stats.unwrap_or((0, 0, 0.0)), taken));
    }
    let ((d0, m0, f0), _) = runs[0];
    let ((d1, m1, f1), taken) = runs[1];
    c.check("pictures taken all through the bench", taken >= 20);
    let more = taken / 4;
    c.check(
        &format!(
            "one frame dropped or refresh missed for every four pictures at most ({more} more)"
        ),
        d1 <= d0 + more && m1 <= m0 + more,
    );
    c.check("the frame rate on screen within 3 fps", f1 >= f0 - 3.0);
    if let Some(&((d2, m2, _), taken)) = runs.get(2) {
        c.check(
            "pictures at the screen's scale taken all through the bench",
            taken >= 10,
        );
        c.check(
            "one late frame at most for each picture at the screen's scale",
            d2 <= d0 + taken && m2 <= m0 + taken,
        );
    }
    assert!(c.0.is_empty(), "the frame pacing: {} failed", c.0.len());
}

/// `max_side` and `scale`, and the arguments refused.
pub fn size_caps(scale: f64) {
    let mut app = launch("long-list", &[]);
    let mut c = Checks::default();
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
    let w = app.conn.ok(json!({"cmd": "windows", "format": "json"}));
    let size = &w["windows"][0]["size"];
    let (ww, wh) = (size[0].as_f64().unwrap(), size[1].as_f64().unwrap());
    let r = picture(&mut app, json!({"max_side": 300}));
    let img = Image::from_base64(r["png"].as_str().unwrap());
    c.check(
        &format!("max_side 300: the longer side 300 ({}×{})", img.w, img.h),
        img.w.max(img.h) == 300 && json!([img.w, img.h]) == r["size"],
    );
    let r = picture(&mut app, json!({"scale": 0.5, "marks": false}));
    c.check(
        &format!("scale 0.5: half the window ({:?})", r["size"]),
        r["size"] == json!([(ww / 2.0).ceil() as u64, (wh / 2.0).ceil() as u64]),
    );
    let r = picture(&mut app, json!({"scale": "device", "max_side": 1000}));
    c.check(
        &format!(
            "scale device with max_side 1000: within it ({:?})",
            r["size"]
        ),
        r["size"][0]
            .as_u64()
            .unwrap()
            .max(r["size"][1].as_u64().unwrap())
            <= 1000,
    );
    let r = picture(&mut app, json!({"scale": "device"}));
    c.check(
        &format!(
            "scale device: the window's size × {scale} ({:?})",
            r["size"]
        ),
        r["size"] == json!([(ww * scale) as u64, (wh * scale) as u64]),
    );
    let found = app
        .conn
        .ok(json!({"cmd": "find", "query": "button \"Shuffle\""}));
    let r = picture(
        &mut app,
        json!({"clip": found["ids"][0], "max_side": 20, "scale": "device"}),
    );
    c.check(
        &format!("a crop with max_side 20 ({:?})", r["size"]),
        r["size"][0]
            .as_u64()
            .unwrap()
            .max(r["size"][1].as_u64().unwrap())
            == 20,
    );
    let code = |r: &Value| r["error"]["code"].as_str().unwrap_or("").to_string();
    for (bad, want) in [
        (json!({"max_side": 4}), "bad-request"),
        (json!({"scale": 0}), "bad-request"),
        (json!({"scale": "big"}), "bad-request"),
        (json!({"path": "relative.png"}), "bad-request"),
        (json!({"ids": "all"}), "bad-request"),
        (json!({"clip": 999_999_999u64}), "unknown"),
    ] {
        let mut req = bad.clone();
        req["cmd"] = json!("picture");
        let e = app.conn.call(req);
        c.check(&format!("{bad} answers {want} ({e})"), code(&e) == want);
    }
    let r = picture(&mut app, json!({"ids": [999_999_999u64]}));
    c.check(
        "an id not shown is listed as unmarked",
        r["unmarked"] == json!([999_999_999u64]),
    );
    assert!(c.0.is_empty(), "the size caps: {} failed", c.0.len());
}

/// Saves one marked picture to `dir` (for a look by hand: `SMTH_AGENT_PICTURE_TO`).
pub fn save_example(dir: &Path) {
    let mut app = launch("long-list", &[]);
    app.conn
        .ok(json!({"cmd": "wait", "until": "settled", "timeout_ms": 15000}));
    let path: PathBuf = dir.join("long-list-marked.png");
    let r = picture(&mut app, json!({"path": path.display().to_string()}));
    println!("  saved {} ({:?})", path.display(), r["size"]);
}
