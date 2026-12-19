//! Real input: `act` with `real: true` (or `input: "real"`) presses, moves, scrolls,
//! types and touches through GNOME's remote desktop, so the app gets real events: its
//! gestures, its own key controllers, rubber bands, drags and drops out of a container
//! or the window. See `session.rs` for how the session is made and where it goes
//! (Mutter directly in a test session, the portal with the owner's approval anywhere
//! else), `events.rs` for how an action knows the app has its events.
//!
//! Each action moves the pointer to the node's centre (or `at`, a point in its box) on
//! the window's own screen cast stream, checks that the app got it there, acts, waits
//! until the app has the last press, release or key, and then settles and answers with
//! the diff as any action does. A node out of view is scrolled into view first (as
//! `scroll_to`); one that something else covers is refused (`covered`). Keys go only to
//! a window that has the keyboard: never to whatever window another program has.

mod events;
mod session;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib::translate::{FromGlib, IntoGlib};
use gtk::{gdk, glib, graphene, prelude::*};
use serde_json::{Map, Value, json};

use crate::act::{self, Did, Pending, Picked, Then};
use crate::commands::{
    Done, Error, QUIET_MS, Until, WaitEnd, arg_bool, arg_str, arg_target, arg_u64, bad_request,
    error, window_of,
};
use crate::keys::Key;
use crate::query::Target;
use crate::tree;

use session::{Kind, Session, StreamId};
pub use session::{Mode, set_mode};

/// Actions that exist only as real input.
pub const ONLY_REAL: &[&str] = &["long_press", "hover", "tap", "swipe"];

/// Actions that have a real form.
const REAL: &[&str] = &[
    "click",
    "activate",
    "key",
    "type",
    "scroll",
    "drag",
    "toggle",
    "check",
    "uncheck",
    "expand",
    "collapse",
    "select",
    "unselect",
    "long_press",
    "hover",
    "tap",
    "swipe",
];

const BTN_LEFT: i32 = 0x110;
const BTN_RIGHT: i32 = 0x111;
const BTN_MIDDLE: i32 = 0x112;

thread_local! {
    /// A real action runs now (there is one pointer and one keyboard).
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// Whether the request asks for real input: `real: true` or `input: "real"`.
pub fn wanted(r: &Value, action: &str) -> Result<bool, Error> {
    let by_input = match arg_str(r, "input")? {
        None | Some("app") => false,
        Some("real") => true,
        Some(o) => return Err(bad_request(format!("unknown `input` {o:?}")).hint("app or real")),
    };
    let by_flag = match r.get("real") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad_request("`real` is true or false")),
    };
    let real = by_input || by_flag || ONLY_REAL.contains(&action);
    if real && !REAL.contains(&action) {
        return Err(bad_request(format!("`{action}` has no real form")).hint(
            "real input: click, key, type, scroll, drag, toggle, check, uncheck, expand, \
             collapse, select, long_press, hover, tap, swipe",
        ));
    }
    Ok(real)
}

/// One line on real input for `hello`: the way it goes, or why there is none (without
/// asking any service).
pub fn summary() -> String {
    match session::kind() {
        Ok(k) => format!("{} ({})", k.name(), session::state_name()),
        Err(why) => format!("off: {why}"),
    }
}

/// `real`: whether real input is available here and why not; `start: true` opens the
/// session now (the portal asks the owner, unless approved before).
pub fn status(r: &Value, done: Done) {
    let start = match arg_bool(r, "start") {
        Ok(s) => s,
        Err(e) => return done(Err(e)),
    };
    let window = window_of(r).ok();
    glib::MainContext::default().spawn_local(async move {
        let mut o = Map::new();
        match session::kind() {
            Err(why) => {
                o.insert("available".into(), json!(false));
                o.insert("reason".into(), json!(why));
            }
            Ok(k) => {
                o.insert("backend".into(), json!(k.name()));
                match session::check(k).await {
                    Err(why) => {
                        o.insert("available".into(), json!(false));
                        o.insert("reason".into(), json!(why));
                    }
                    Ok(()) => {
                        o.insert("available".into(), json!(true));
                    }
                }
                if k == Kind::Portal {
                    o.insert(
                        "approved_before".into(),
                        json!(session::load_token().is_some()),
                    );
                    o.insert(
                        "note".into(),
                        json!(
                            "the first real action asks the owner in the portal's dialog to share \
                             this window and allow input; later ones reuse that approval"
                        ),
                    );
                }
                if start
                    && o["available"] == json!(true)
                    && let Some(w) = &window
                {
                    session::reset_declined();
                    match session::session(w).await {
                        Ok(s) => {
                            if let Err(e) = session::stream(&s, w).await {
                                o.insert("stream_error".into(), json!(e.message));
                            }
                        }
                        Err(e) => {
                            o.insert("start_error".into(), json!(e.message));
                        }
                    }
                }
                o.insert("state".into(), json!(session::state_name()));
            }
        }
        done(Ok(o))
    });
}

/// Runs a real action and hands its outcome to `then` (which settles and answers).
pub fn act(action: String, target: Option<u64>, window: gtk::Window, r: Value, then: Then) {
    if BUSY.get() {
        return then(Err(error("busy", "a real action runs already")
            .hint("one at a time: there is one pointer and one keyboard")));
    }
    BUSY.set(true);
    glib::MainContext::default().spawn_local(async move {
        let did = run(&action, target, &window, &r).await;
        BUSY.set(false);
        then(did);
    });
}

async fn run(action: &str, target: Option<u64>, window: &gtk::Window, r: &Value) -> Did {
    let s = session::session(window).await?;
    let stream = match session::stream(&s, window).await {
        Ok(st) => st,
        Err(e) => {
            // (Mutter closes a window's stream when it is unmapped; one more try.)
            s.forget(window);
            return Err(e);
        }
    };
    let cx = Cx {
        s,
        stream,
        window: window.clone(),
        unseen: Cell::new(0),
        held_buttons: Default::default(),
        held_keys: Default::default(),
        touching: Cell::new(false),
    };
    let done = match action {
        "key" => cx.key(target, r).await,
        "type" => cx.type_text(target, r).await,
        "select" if r.get("from").is_some() || r.get("to").is_some() => match target {
            Some(id) => cx.rubberband(id, r).await,
            None => Err(bad_request("a rubber band needs a `target`, the container")),
        },
        _ => match target {
            Some(id) => cx.pointer(action, id, r).await,
            None => Err(bad_request(format!("`{action}` needs a `target`"))),
        },
    };
    // Nothing stays held after a failure (Mutter ignores a second press of a button
    // it thinks is down).
    cx.let_go().await;
    let mut o = done?;
    let via = o
        .get("via")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let backend = match cx.s.kind {
        Kind::Mutter => "Mutter's remote desktop",
        Kind::Portal => "the remote desktop portal",
    };
    o.insert(
        "via".into(),
        json!(format!("{via}, real, through {backend}")),
    );
    if cx.unseen.get() > 0 {
        o.insert("unseen".into(), json!(cx.unseen.get()));
        o.entry("warning").or_insert(json!(format!(
            "{} of the events sent didn't reach the app (as far as it saw): check the diff",
            cx.unseen.get()
        )));
    }
    let pending = match o.remove("pending_ms") {
        Some(Value::Number(ms)) => {
            Pending::later(Instant::now() + Duration::from_millis(ms.as_u64().unwrap_or(0)))
        }
        _ => Pending::default(),
    };
    Ok((o, pending))
}

/// One real action under way.
struct Cx {
    s: Rc<Session>,
    stream: StreamId,
    window: gtk::Window,
    /// Events sent that the app didn't get (a key an input method took, say).
    unseen: Cell<u32>,
    /// What is held down now: let go of if the action fails half way.
    held_buttons: std::cell::RefCell<Vec<i32>>,
    held_keys: std::cell::RefCell<Vec<u32>>,
    touching: Cell<bool>,
}

fn pause(ms: u64) -> impl std::future::Future<Output = ()> {
    glib::timeout_future(Duration::from_millis(ms))
}

fn point_arg(r: &Value, key: &str) -> Result<Option<(f64, f64)>, Error> {
    match r.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(o)) => match (
            o.get("x").and_then(Value::as_f64),
            o.get("y").and_then(Value::as_f64),
        ) {
            (Some(x), Some(y)) => Ok(Some((x, y))),
            _ => Err(bad_request(format!("`{key}` is {{\"x\":…,\"y\":…}}"))),
        },
        Some(_) => Err(bad_request(format!("`{key}` is {{\"x\":…,\"y\":…}}"))),
    }
}

fn arg_f64(r: &Value, key: &str) -> Result<Option<f64>, Error> {
    match r.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| bad_request(format!("`{key}` is a number"))),
    }
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

fn rect(b: &graphene::Rect) -> [f64; 4] {
    [
        b.x() as f64,
        b.y() as f64,
        b.width() as f64,
        b.height() as f64,
    ]
}

/// The part of `p` that shows: its box cut by its native (the window, or its popover)
/// and by every scrolled view it is in.
fn visible(window: &gtk::Window, p: &Picked) -> [f64; 4] {
    let mut v = p.rect;
    let Some(w) = &p.widget else {
        return intersect(v, [0.0, 0.0, window.width() as f64, window.height() as f64]);
    };
    if let Some(native) = w.native()
        && let Some(b) = tree::bounds_in(native.upcast_ref(), window.upcast_ref())
    {
        v = intersect(v, rect(&b));
    }
    let mut a = w.parent();
    while let Some(x) = a {
        if (x.is::<gtk::ScrolledWindow>() || x.is::<gtk::Viewport>())
            && let Some(b) = tree::bounds_in(&x, window.upcast_ref())
        {
            v = intersect(v, rect(&b));
        }
        if x.is::<gtk::Native>() {
            break;
        }
        a = x.parent();
    }
    v
}

/// Waits (on the main loop) until `window` has settled, at most `ms`.
async fn settled(window: &gtk::Window, ms: u64) {
    // (Something changed just now, which may not have painted yet.)
    crate::settle::touch(window, Instant::now());
    let done = Rc::new(Cell::new(false));
    let d = done.clone();
    crate::commands::wait_until(
        window,
        Until::Settled,
        QUIET_MS,
        ms,
        Box::new(move |_end: WaitEnd| d.set(true)),
    );
    while !done.get() {
        pause(8).await;
    }
}

/// GTK's double-click time (`gtk-double-click-time`, 400 ms by default).
fn double_click_ms() -> u64 {
    gtk::Settings::default().map_or(400, |s| s.gtk_double_click_time().max(0) as u64)
}

impl Cx {
    /// Before the first press of a click (or a press of a drag): a click is one click,
    /// not taken with the one before into a double click.
    async fn apart(&self) {
        if let Some(t) = self.s.last_release.get() {
            let wait = Duration::from_millis(double_click_ms() + 40);
            let since = t.elapsed();
            if since < wait {
                pause((wait - since).as_millis() as u64).await;
            }
        }
    }

    /// Lets go of whatever is still held: buttons, keys, a touch.
    async fn let_go(&self) {
        let buttons: Vec<i32> = self.held_buttons.borrow_mut().drain(..).collect();
        for b in buttons {
            let _ = self.s.button(b, false).await;
        }
        let keys: Vec<u32> = self.held_keys.borrow_mut().drain(..).collect();
        for k in keys.into_iter().rev() {
            let _ = self.s.keysym(k, false).await;
        }
        if self.touching.replace(false) {
            let _ = self.s.touch_up(0).await;
        }
    }

    async fn key_down(&self, keysym: u32) -> Result<(), Error> {
        self.s.keysym(keysym, true).await?;
        self.held_keys.borrow_mut().push(keysym);
        Ok(())
    }

    async fn key_up(&self, keysym: u32) -> Result<(), Error> {
        self.s.keysym(keysym, false).await?;
        self.held_keys.borrow_mut().retain(|k| *k != keysym);
        Ok(())
    }

    /// Puts a finger down at `(x, y)` in the window and waits until the app has it (the
    /// first touch of a session can be lost: tried again).
    async fn touch_down(&self, x: f64, y: f64) -> Result<(), Error> {
        let (sx, sy) = self.stream_point(x, y);
        // (A touch takes the pointer's place: the next pointer action moves it again.)
        self.s.last.set(None);
        for _ in 0..4 {
            let mark = events::mark();
            self.s.touch_down(&self.stream, 0, sx, sy).await?;
            self.touching.set(true);
            let got = events::wait_for(mark, Duration::from_millis(300), |s| {
                s.kind == gdk::EventType::TouchBegin && events::of_window(s, &self.window)
            })
            .await;
            if got.is_some() {
                return Ok(());
            }
            self.s.touch_up(0).await?;
            self.touching.set(false);
            // (Mutter makes its virtual touchscreen with the first touch, and GTK takes
            // touches only once the seat says it has one: wait for that.)
            let seat = WidgetExt::display(&self.window).default_seat();
            for _ in 0..40 {
                if seat
                    .as_ref()
                    .is_some_and(|s| s.capabilities().contains(gdk::SeatCapabilities::TOUCH))
                {
                    break;
                }
                pause(50).await;
            }
            pause(50).await;
        }
        Err(error("real-input-missed", "the app didn't get the touch")
            .hint("is another window over it?"))
    }

    async fn touch_up(&self) -> Result<(), Error> {
        let mark = events::mark();
        self.s.touch_up(0).await?;
        self.touching.set(false);
        self.expect(mark, gdk::EventType::TouchEnd).await;
        Ok(())
    }

    /// The node with its point to act at, in view: scrolled into view first if it
    /// isn't, refused if it can't be or if something else covers that point.
    async fn aim(&self, id: u64, at: Option<(f64, f64)>) -> Result<(Picked, (f64, f64)), Error> {
        let mut p = act::pick(&self.window, &Target::Id(id))?;
        let mut vis = visible(&self.window, &p);
        if vis[2] < 2.0 || vis[3] < 2.0 || p.states.contains(&"offscreen") {
            act::scroll_into_view(&p).map_err(|e| {
                error(
                    "offscreen",
                    format!(
                        "{} is out of view, and scrolling to it failed: {}",
                        p.line, e.message
                    ),
                )
            })?;
            settled(&self.window, 3000).await;
            p = act::pick(&self.window, &Target::Id(id))?;
            vis = visible(&self.window, &p);
            if vis[2] < 2.0 || vis[3] < 2.0 {
                return Err(error("offscreen", format!("{} is out of view", p.line))
                    .hint("its scrollable didn't bring it into view; `scroll` first"));
            }
        }
        let point = match at {
            Some((ax, ay)) => (p.rect[0] + ax, p.rect[1] + ay),
            None => (vis[0] + vis[2] / 2.0, vis[1] + vis[3] / 2.0),
        };
        let inside = point.0 >= vis[0]
            && point.0 <= vis[0] + vis[2]
            && point.1 >= vis[1]
            && point.1 <= vis[1] + vis[3];
        if !inside {
            return Err(error(
                "offscreen",
                format!(
                    "({}, {}) isn't in the part of {} that shows (@{},{} {}×{})",
                    point.0.round(),
                    point.1.round(),
                    p.line,
                    vis[0].round(),
                    vis[1].round(),
                    vis[2].round(),
                    vis[3].round()
                ),
            )
            .hint("`at` is a point in the node's box, from its top left corner"));
        }
        self.hit(&p, point)?;
        Ok((p, point))
    }

    /// Refuses a point where something other than `p` (or what is inside it) takes the
    /// pointer.
    fn hit(&self, p: &Picked, (x, y): (f64, f64)) -> Result<(), Error> {
        let Some(w) = &p.widget else {
            return Ok(());
        };
        let Some(native) = w.native() else {
            return Ok(());
        };
        let nw = native.upcast_ref::<gtk::Widget>();
        let Some(b) = tree::bounds_in(nw, self.window.upcast_ref()) else {
            return Ok(());
        };
        let Some(hit) = nw.pick(x - b.x() as f64, y - b.y() as f64, gtk::PickFlags::DEFAULT) else {
            return Err(error(
                "covered",
                format!(
                    "nothing takes the pointer at ({}, {}) on {}",
                    x.round(),
                    y.round(),
                    p.line
                ),
            ));
        };
        if &hit == w || hit.is_ancestor(w) {
            return Ok(());
        }
        let by = crate::ids::id_of(&hit);
        Err(error(
            "covered",
            format!(
                "{} is under [{by}] {} at ({}, {})",
                p.line,
                hit.type_().name(),
                x.round(),
                y.round()
            ),
        )
        .hint("act on what covers it, or close it first"))
    }

    /// Moves the pointer to `(x, y)` in the window. A point outside the window's
    /// surface is reached by relative motion from its edge. With `check`, waits until
    /// the app has the pointer there (`real-input-missed` if it comes elsewhere).
    async fn move_to(&self, x: f64, y: f64, check: bool) -> Result<(), Error> {
        let key = self.window.as_ptr() as usize;
        if let Some((k, lx, ly)) = self.s.last.get()
            && k == key
            && (lx - x).abs() < 0.01
            && (ly - y).abs() < 0.01
        {
            return Ok(());
        }
        let (tx, ty) = self.window.surface_transform();
        let (sw, sh) = self
            .window
            .surface()
            .map_or((0.0, 0.0), |s| (s.width() as f64, s.height() as f64));
        let (sx, sy) = (x + tx, y + ty);
        let outside = sx < 0.0 || sy < 0.0 || sx > sw - 1.0 || sy > sh - 1.0;
        let mark = events::mark();
        match self.s.last.get() {
            // Out of the window from a known place: relative motion all the way.
            Some((k, lx, ly)) if outside && k == key => {
                self.s.motion_rel(x - lx, y - ly).await?;
            }
            _ => {
                let (cx, cy) = (
                    sx.clamp(0.0, (sw - 1.0).max(0.0)),
                    sy.clamp(0.0, (sh - 1.0).max(0.0)),
                );
                self.s.motion_abs(&self.stream, cx, cy).await?;
                if outside {
                    self.s.motion_rel(sx - cx, sy - cy).await?;
                }
            }
        }
        self.s.last.set(Some((key, x, y)));
        if !check || outside {
            return Ok(());
        }
        let near = |s: &events::Seen| {
            matches!(
                s.kind,
                gdk::EventType::MotionNotify
                    | gdk::EventType::EnterNotify
                    | gdk::EventType::DragEnter
                    | gdk::EventType::DragMotion
            ) && events::in_window(s, &self.window)
                .is_some_and(|(ex, ey)| (ex - x).abs() <= 1.5 && (ey - y).abs() <= 1.5)
        };
        if events::wait_for(mark, Duration::from_millis(400), near)
            .await
            .is_some()
        {
            return Ok(());
        }
        // (The first motions of a session can be lost: once more, from a pixel off.)
        let mark = events::mark();
        self.s.motion_abs(&self.stream, sx + 1.0, sy).await?;
        self.s.motion_abs(&self.stream, sx, sy).await?;
        if events::wait_for(mark, Duration::from_millis(600), near)
            .await
            .is_some()
        {
            return Ok(());
        }
        let got = events::since(mark, |s| {
            matches!(
                s.kind,
                gdk::EventType::MotionNotify | gdk::EventType::EnterNotify
            )
        })
        .last()
        .and_then(|s| events::in_window(s, &self.window));
        Err(error(
            "real-input-missed",
            match got {
                Some((gx, gy)) => format!(
                    "the pointer was sent to ({}, {}) in the window, and the app got it at ({}, {})",
                    x.round(),
                    y.round(),
                    gx.round(),
                    gy.round()
                ),
                None => format!(
                    "the pointer was sent to ({}, {}) in the window, and the app didn't get it there",
                    x.round(),
                    y.round()
                ),
            },
        )
        .hint("is another window over it?"))
    }

    /// Presses or lets go of `code`, and (`check`) waits until the app has the press.
    async fn button(&self, code: i32, down: bool, check: bool) -> Result<(), Error> {
        let mark = events::mark();
        self.s.button(code, down).await?;
        if down {
            self.held_buttons.borrow_mut().push(code);
        } else {
            self.held_buttons.borrow_mut().retain(|b| *b != code);
            self.s.last_release.set(Some(Instant::now()));
        }
        if check {
            let kind = if down {
                gdk::EventType::ButtonPress
            } else {
                gdk::EventType::ButtonRelease
            };
            let got = events::wait_for(
                mark,
                Duration::from_millis(if down { 600 } else { 250 }),
                |s| s.kind == kind && events::of_window(s, &self.window),
            )
            .await;
            // (A release can go elsewhere: a popover opened by the press.)
            if got.is_none() && down {
                return Err(
                    error("real-input-missed", "the app didn't get the button press")
                        .hint("is another window over it?"),
                );
            }
        }
        Ok(())
    }

    /// The pointer actions: click (any button, several times), long press, hover, tap,
    /// swipe, scroll, drag, and the two-state ones as a click.
    async fn pointer(&self, action: &str, id: u64, r: &Value) -> Result<Map<String, Value>, Error> {
        let at = point_arg(r, "at")?;
        let (p, (x, y)) = self.aim(id, at).await?;
        let mut o = Map::new();
        o.insert("at".into(), json!([x.round(), y.round()]));
        match action {
            "click" | "activate" | "toggle" | "check" | "uncheck" | "expand" | "collapse"
            | "select" | "unselect" => {
                // The two-state actions click only when the state isn't the one asked.
                let already = match action {
                    "check" => p.states.iter().any(|s| *s == "checked" || *s == "pressed"),
                    "uncheck" => !p.states.iter().any(|s| *s == "checked" || *s == "pressed"),
                    "expand" => p.states.contains(&"expanded"),
                    "collapse" => p.states.contains(&"collapsed"),
                    "select" => p.states.contains(&"selected") && !arg_bool(r, "extend")?,
                    "unselect" => !p.states.contains(&"selected"),
                    _ => false,
                };
                if already {
                    o.insert("via".into(), json!("nothing to do: it is so already"));
                    o.insert("already".into(), json!(true));
                    return Ok(o);
                }
                let (code, name) = match arg_str(r, "button")?.unwrap_or("left") {
                    "left" | "1" => (BTN_LEFT, "left"),
                    "right" | "3" => (BTN_RIGHT, "right"),
                    "middle" | "2" => (BTN_MIDDLE, "middle"),
                    b => {
                        return Err(bad_request(format!("unknown `button` {b:?}"))
                            .hint("left, right or middle"));
                    }
                };
                let count = arg_u64(r, "count")?.unwrap_or(1).clamp(1, 3);
                // (`select` with `extend`, or `unselect`: Control held, as for a user.)
                let ctrl =
                    matches!(action, "unselect") || (action == "select" && arg_bool(r, "extend")?);
                self.move_to(x, y, true).await?;
                if ctrl {
                    self.ensure_keyboard().await?;
                    self.key_down(0xffe3).await?;
                }
                self.apart().await;
                for k in 0..count {
                    if k > 0 {
                        pause(60).await;
                    }
                    self.button(code, true, true).await?;
                    pause(30).await;
                    self.button(code, false, true).await?;
                }
                if ctrl {
                    self.key_up(0xffe3).await?;
                }
                let what = match count {
                    1 => "click",
                    2 => "double click",
                    _ => "triple click",
                };
                o.insert("via".into(), json!(format!("{name} {what}")));
            }
            "long_press" => {
                let ms = arg_u64(r, "ms")?.unwrap_or(800).clamp(1, 10_000);
                if arg_str(r, "source")? == Some("touch") {
                    self.touch_down(x, y).await?;
                    pause(ms).await;
                    self.touch_up().await?;
                    o.insert("via".into(), json!(format!("touch held {ms} ms")));
                } else {
                    self.move_to(x, y, true).await?;
                    self.apart().await;
                    self.button(BTN_LEFT, true, true).await?;
                    pause(ms).await;
                    self.button(BTN_LEFT, false, true).await?;
                    o.insert("via".into(), json!(format!("left button held {ms} ms")));
                }
            }
            "hover" => {
                self.move_to(x, y, true).await?;
                let ms = arg_u64(r, "ms")?.unwrap_or(0).min(10_000);
                if ms > 0 {
                    pause(ms).await;
                }
                o.insert("via".into(), json!("pointer moved there"));
            }
            "tap" => {
                self.touch_down(x, y).await?;
                pause(40).await;
                self.touch_up().await?;
                o.insert("via".into(), json!("touch tap"));
            }
            "swipe" => {
                let dx = arg_f64(r, "dx")?.unwrap_or(0.0);
                let dy = arg_f64(r, "dy")?.unwrap_or(0.0);
                if dx == 0.0 && dy == 0.0 {
                    return Err(bad_request(
                        "`swipe` needs `dx` or `dy` (pixels the fingers move)",
                    ));
                }
                let ms = arg_u64(r, "ms")?.unwrap_or(250).clamp(16, 5000);
                let steps = (ms / 16).max(4);
                let release_ms = arg_u64(r, "release_ms")?.unwrap_or(0).min(2000);
                match arg_str(r, "source")?.unwrap_or("touch") {
                    "touch" => {
                        self.touch_down(x, y).await?;
                        for k in 1..=steps {
                            pause(ms / steps).await;
                            let t = k as f64 / steps as f64;
                            let (px, py) = self.stream_point(x + dx * t, y + dy * t);
                            self.s.touch_motion(&self.stream, 0, px, py).await?;
                        }
                        if release_ms > 0 {
                            pause(release_ms).await;
                        }
                        self.touch_up().await?;
                        o.insert("via".into(), json!(format!("touch swipe by {dx},{dy}")));
                    }
                    "touchpad" => {
                        self.move_to(x, y, true).await?;
                        // (Natural scrolling: the scroll deltas run against the fingers.)
                        for _ in 0..steps {
                            self.s
                                .axis(-dx / steps as f64, -dy / steps as f64, false)
                                .await?;
                            pause(ms / steps).await;
                        }
                        if release_ms > 0 {
                            pause(release_ms).await;
                        }
                        self.s.axis(0.0, 0.0, true).await?;
                        o.insert("via".into(), json!(format!("touchpad swipe by {dx},{dy}")));
                    }
                    s => {
                        return Err(bad_request(format!("unknown `source` {s:?}"))
                            .hint("touch or touchpad"));
                    }
                }
            }
            "scroll" => {
                self.move_to(x, y, true).await?;
                let dx = arg_f64(r, "dx")?.unwrap_or(0.0);
                let dy = arg_f64(r, "dy")?.unwrap_or(0.0);
                if arg_bool(r, "wheel")? {
                    // Wheel clicks.
                    let mark = events::mark();
                    let mut n = 0;
                    if dy != 0.0 {
                        self.s.axis_discrete(0, dy.round() as i32).await?;
                        n += 1;
                    }
                    if dx != 0.0 {
                        self.s.axis_discrete(1, dx.round() as i32).await?;
                        n += 1;
                    }
                    let got = events::wait_count(mark, n, Duration::from_millis(500), |s| {
                        s.kind == gdk::EventType::Scroll && events::of_window(s, &self.window)
                    })
                    .await;
                    self.unseen.set(self.unseen.get() + (n - got.min(n)) as u32);
                    o.insert("via".into(), json!(format!("wheel {dx},{dy} clicks")));
                } else {
                    if dx == 0.0 && dy == 0.0 {
                        return Err(bad_request("`scroll` needs `dx` or `dy`"));
                    }
                    // Smooth scrolling from a touchpad, in steps of at most 20 pixels;
                    // the fingers lift a moment later, so nothing scrolls on by itself.
                    let n = ((dx.abs().max(dy.abs())) / 20.0).ceil().max(1.0) as u32;
                    let mark = events::mark();
                    for _ in 0..n {
                        self.s
                            .axis(dx / n as f64 / AXIS_PX, dy / n as f64 / AXIS_PX, false)
                            .await?;
                        pause(16).await;
                    }
                    events::wait_count(mark, n as usize, Duration::from_millis(500), |s| {
                        s.kind == gdk::EventType::Scroll && events::of_window(s, &self.window)
                    })
                    .await;
                    pause(200).await;
                    self.s.axis(0.0, 0.0, true).await?;
                    o.insert("via".into(), json!(format!("touchpad scroll by {dx},{dy}")));
                }
                o.insert("pending_ms".into(), json!(100));
            }
            "drag" => {
                let to = match r.get("to") {
                    Some(Value::Object(_)) => point_arg(r, "to")?.unwrap_or_default(),
                    Some(_) => {
                        let t = arg_target(r, "to")?
                            .ok_or_else(|| bad_request("`to` is a target or {\"x\":…,\"y\":…}"))?;
                        let q = act::pick(&self.window, &t)?;
                        let v = visible(&self.window, &q);
                        match point_arg(r, "to_at")? {
                            Some((ax, ay)) => (q.rect[0] + ax, q.rect[1] + ay),
                            None => (v[0] + v[2] / 2.0, v[1] + v[3] / 2.0),
                        }
                    }
                    None => {
                        return Err(bad_request("`drag` needs `to`")
                            .hint(r#""to":23 or "to":{"x":400,"y":30} (window pixels; outside the window too)"#));
                    }
                };
                let steps = arg_u64(r, "steps")?.unwrap_or(24).clamp(2, 600);
                let hold = arg_u64(r, "hold_ms")?.unwrap_or(0).min(5000);
                let drop = match r.get("drop") {
                    None | Some(Value::Null) => true,
                    Some(Value::Bool(b)) => *b,
                    Some(_) => return Err(bad_request("`drop` is true or false")),
                };
                if !drop {
                    self.ensure_keyboard().await?;
                }
                self.move_to(x, y, true).await?;
                self.apart().await;
                self.button(BTN_LEFT, true, true).await?;
                if hold > 0 {
                    pause(hold).await;
                }
                // Like a hand: a few small moves to start the drag, then the way there,
                // a frame at a time, a moment over the place, then let go.
                let (ux, uy) = {
                    let (ddx, ddy) = (to.0 - x, to.1 - y);
                    let d = (ddx * ddx + ddy * ddy).sqrt().max(1.0);
                    (ddx / d, ddy / d)
                };
                for k in 1..=3 {
                    self.move_to(x + ux * 4.0 * k as f64, y + uy * 4.0 * k as f64, false)
                        .await?;
                    pause(16).await;
                }
                let (fx, fy) = (x + ux * 12.0, y + uy * 12.0);
                for k in 1..=steps {
                    let t = k as f64 / steps as f64;
                    self.move_to(fx + (to.0 - fx) * t, fy + (to.1 - fy) * t, false)
                        .await?;
                    pause(16).await;
                }
                for d in [1.0, -1.0, 1.0, -1.0] {
                    self.move_to(to.0 + d, to.1, false).await?;
                    pause(30).await;
                }
                self.move_to(to.0, to.1, false).await?;
                pause(150).await;
                if !drop {
                    self.key_down(0xff1b).await?;
                    pause(60).await;
                    self.key_up(0xff1b).await?;
                    pause(100).await;
                }
                self.button(BTN_LEFT, false, false).await?;
                pause(60).await;
                o.insert("to".into(), json!([to.0.round(), to.1.round()]));
                o.insert(
                    "via".into(),
                    json!(if drop {
                        "left button drag, dropped"
                    } else {
                        "left button drag, cancelled with Escape"
                    }),
                );
            }
            other => {
                return Err(bad_request(format!("`{other}` has no real form")));
            }
        }
        Ok(o)
    }

    /// `select` with `from` and `to`: a rubber band, drawn with the left button from
    /// `from` to `to` (window pixels; `from` on the target, in view), Control held
    /// with `extend`.
    async fn rubberband(&self, id: u64, r: &Value) -> Result<Map<String, Value>, Error> {
        let (Some(from), Some(to)) = (point_arg(r, "from")?, point_arg(r, "to")?) else {
            return Err(bad_request(
                "a rubber band needs `from` and `to`, {\"x\":…,\"y\":…} in window pixels",
            ));
        };
        let p = act::pick(&self.window, &Target::Id(id))?;
        let vis = visible(&self.window, &p);
        let inside = |(x, y): (f64, f64)| {
            x >= vis[0] && x <= vis[0] + vis[2] && y >= vis[1] && y <= vis[1] + vis[3]
        };
        if !inside(from) {
            return Err(error(
                "offscreen",
                format!(
                    "`from` ({}, {}) isn't in the part of {} that shows",
                    from.0.round(),
                    from.1.round(),
                    p.line
                ),
            )
            .hint("start the band on the container's free space, in view"));
        }
        self.hit(&p, from)?;
        let steps = arg_u64(r, "steps")?.unwrap_or(12).clamp(2, 600);
        let extend = arg_bool(r, "extend")?;
        self.move_to(from.0, from.1, true).await?;
        if extend {
            self.ensure_keyboard().await?;
            self.key_down(0xffe3).await?;
        }
        self.apart().await;
        self.button(BTN_LEFT, true, true).await?;
        for k in 1..=steps {
            let t = k as f64 / steps as f64;
            self.move_to(
                from.0 + (to.0 - from.0) * t,
                from.1 + (to.1 - from.1) * t,
                false,
            )
            .await?;
            pause(16).await;
        }
        pause(60).await;
        self.button(BTN_LEFT, false, false).await?;
        if extend {
            self.key_up(0xffe3).await?;
        }
        let mut o = Map::new();
        o.insert("at".into(), json!([from.0.round(), from.1.round()]));
        o.insert("to".into(), json!([to.0.round(), to.1.round()]));
        o.insert(
            "via".into(),
            json!(if extend {
                "left button rubber band, Control held"
            } else {
                "left button rubber band"
            }),
        );
        Ok(o)
    }

    /// The stream's point for a window point (no clamping: touch stays on the window).
    fn stream_point(&self, x: f64, y: f64) -> (f64, f64) {
        let (tx, ty) = self.window.surface_transform();
        (x + tx, y + ty)
    }

    /// Waits for an event of `kind` on the window after `mark`; counts it unseen if
    /// none comes.
    async fn expect(&self, mark: u64, kind: gdk::EventType) -> bool {
        let got = events::wait_for(mark, Duration::from_millis(500), |s| {
            s.kind == kind && events::of_window(s, &self.window)
        })
        .await
        .is_some();
        if !got {
            self.unseen.set(self.unseen.get() + 1);
        }
        got
    }

    /// Makes sure real keys reach this window: it has the keyboard (it is active, or
    /// its surface was told so), and a key sent reaches it (the first one of a session
    /// can be lost). Refuses otherwise: the keys would go to another program's window.
    async fn ensure_keyboard(&self) -> Result<(), Error> {
        let has = self.window.is_active() || events::keyboard_seen(&self.window) == Some(true);
        // (In a test session the shell may not tell GTK the window is active while it
        // has the keyboard; a Shift tells.)
        if !has && self.s.kind != Kind::Mutter {
            return Err(no_keyboard(&self.window));
        }
        if self.s.keys_arrive.get() && has {
            return Ok(());
        }
        for _ in 0..10 {
            let mark = events::mark();
            self.s.keysym(0xffe1, true).await?;
            self.s.keysym(0xffe1, false).await?;
            let got = events::wait_for(mark, Duration::from_millis(80), |s| {
                s.kind == gdk::EventType::KeyPress && events::of_window(s, &self.window)
            })
            .await;
            if got.is_some() {
                // (And its release, so no Shift is held for what comes.)
                events::wait_for(mark, Duration::from_millis(200), |s| {
                    s.kind == gdk::EventType::KeyRelease && events::of_window(s, &self.window)
                })
                .await;
                self.s.keys_arrive.set(true);
                return Ok(());
            }
        }
        Err(no_keyboard(&self.window))
    }

    /// A key pressed and let go with `mods` held, waiting until the app has the key.
    /// (`counted`: a key the app should get as a key event; an input method may take
    /// those typed by their code.)
    async fn press(&self, keyval: u32, mods: &[u32]) -> Result<(), Error> {
        self.press_counted(keyval, mods, true).await
    }

    async fn press_counted(&self, keyval: u32, mods: &[u32], counted: bool) -> Result<(), Error> {
        let mark = events::mark();
        for m in mods {
            self.key_down(*m).await?;
        }
        self.key_down(keyval).await?;
        pause(12).await;
        self.key_up(keyval).await?;
        for m in mods.iter().rev() {
            self.key_up(*m).await?;
        }
        let want = 1 + mods.len();
        let got = events::wait_count(
            mark,
            want,
            Duration::from_millis(if counted { 500 } else { 60 }),
            |s| s.kind == gdk::EventType::KeyPress,
        )
        .await;
        if got < want && counted {
            self.unseen.set(self.unseen.get() + (want - got) as u32);
        }
        // (Its release too, before the next key.)
        events::wait_count(mark, want, Duration::from_millis(150), |s| {
            s.kind == gdk::EventType::KeyRelease
        })
        .await;
        Ok(())
    }

    /// `key`: each key of the sequence through the real keyboard, its modifiers held.
    async fn key(&self, target: Option<u64>, r: &Value) -> Result<Map<String, Value>, Error> {
        let text = arg_str(r, "key")?.or(arg_str(r, "keys")?).ok_or_else(|| {
            bad_request("`key` needs a `key`")
                .hint(r#""key":"ctrl+a", or several: "Tab Tab Return""#)
        })?;
        let keys: Vec<Key> = text
            .split_whitespace()
            .map(|k| {
                Key::parse(k).map_err(|e| {
                    bad_request(e).hint("\"Escape\", \"ctrl+a\", \"shift+Tab\", \"alt+Left\"")
                })
            })
            .collect::<Result<_, _>>()?;
        if keys.is_empty() {
            return Err(bad_request("no key in `key`"));
        }
        if let Some(id) = target {
            let p = act::pick(&self.window, &Target::Id(id))?;
            act::focus_for_keys(&p, &self.window)?;
        }
        self.ensure_keyboard().await?;
        for k in &keys {
            let mut mods = Vec::new();
            for (m, sym) in [
                (gdk::ModifierType::CONTROL_MASK, 0xffe3u32),
                (gdk::ModifierType::SHIFT_MASK, 0xffe1),
                (gdk::ModifierType::ALT_MASK, 0xffe9),
                (gdk::ModifierType::SUPER_MASK, 0xffeb),
                (gdk::ModifierType::META_MASK, 0xffe7),
                (gdk::ModifierType::HYPER_MASK, 0xffed),
            ] {
                if k.modifiers.contains(m) {
                    mods.push(sym);
                }
            }
            let keyval = if k.modifiers.contains(gdk::ModifierType::SHIFT_MASK) {
                k.keyval.to_lower().into_glib()
            } else {
                k.keyval.into_glib()
            };
            self.press(keyval, &mods).await?;
        }
        let mut o = Map::new();
        o.insert(
            "via".into(),
            json!(format!(
                "keys {}",
                keys.iter().map(Key::label).collect::<Vec<_>>().join(" ")
            )),
        );
        Ok(o)
    }

    /// `type`: the text through the real keyboard. A character the keyboard's layout
    /// has is its key (Mutter adds Shift or AltGr for its level); any other is typed as
    /// its code (Ctrl+Shift+U, the hex digits, space), which GTK's input method and
    /// IBus both take.
    async fn type_text(&self, target: Option<u64>, r: &Value) -> Result<Map<String, Value>, Error> {
        let id = target.ok_or_else(|| bad_request("`type` needs a `target`"))?;
        let text = arg_str(r, "text")?
            .ok_or_else(|| bad_request("`type` needs a `text`").hint(r#""text":"hello""#))?
            .to_string();
        let replace = arg_bool(r, "replace")?;
        let p = act::pick(&self.window, &Target::Id(id))?;
        let editable = act::focus_for_typing(&p)?;
        self.ensure_keyboard().await?;
        if replace {
            self.press(gdk::Key::a.into_glib(), &[0xffe3]).await?;
            if text.is_empty() {
                self.press(gdk::Key::Delete.into_glib(), &[]).await?;
            }
        }
        // What the text should be around what is typed: before the cursor (or the
        // selection) and after it; all of it is replaced with `replace`.
        let around: Option<(String, String)> =
            editable.dynamic_cast_ref::<gtk::Editable>().map(|e| {
                if replace {
                    (String::new(), String::new())
                } else {
                    let now: Vec<char> = e.text().chars().collect();
                    let (a, b) = e.selection_bounds().unwrap_or((e.position(), e.position()));
                    let (a, b) = (a.max(0) as usize, b.max(0) as usize);
                    let (a, b) = (a.min(b).min(now.len()), a.max(b).min(now.len()));
                    (now[..a].iter().collect(), now[b..].iter().collect())
                }
            });
        let expected = around
            .as_ref()
            .map(|(pre, post)| format!("{pre}{text}{post}"));
        let display = WidgetExt::display(&self.window);
        // What the text box holds now (a text view's buffer, or the editable's text).
        let current = || -> Option<String> {
            if let Some(e) = editable.dynamic_cast_ref::<gtk::Editable>() {
                return Some(e.text().to_string());
            }
            editable.downcast_ref::<gtk::TextView>().map(|t| {
                let b = t.buffer();
                let (a, z) = b.bounds();
                b.text(&a, &z, true).to_string()
            })
        };
        let mut by_code = 0;
        for (i, c) in text.chars().enumerate() {
            let keyval = match c {
                '\n' => gdk::Key::Return.into_glib(),
                '\t' => gdk::Key::Tab.into_glib(),
                c => gdk::unicode_to_keyval(c as u32),
            };
            let on_keyboard = display
                .map_keyval(unsafe { gdk::Key::from_glib(keyval) })
                .is_some_and(|k| !k.is_empty());
            if on_keyboard {
                self.press(keyval, &[]).await?;
                continue;
            }
            // By its code. An input method (IBus, as GNOME runs it) takes these keys and
            // answers each in its own time: they go one at a time, and the next
            // character waits until this one is in the text.
            if by_code == 0 {
                pause(150).await;
            }
            by_code += 1;
            let before = current();
            self.press_counted(gdk::Key::u.into_glib(), &[0xffe3, 0xffe1], false)
                .await?;
            pause(80).await;
            for h in format!("{:x}", c as u32).chars() {
                self.press_counted(gdk::unicode_to_keyval(h as u32), &[], false)
                    .await?;
                pause(40).await;
            }
            self.press_counted(gdk::Key::space.into_glib(), &[], false)
                .await?;
            let want: Option<String> = around.as_ref().map(|(pre, post)| {
                let typed: String = text.chars().take(i + 1).collect();
                format!("{pre}{typed}{post}")
            });
            let end = Instant::now() + Duration::from_millis(1500);
            loop {
                let now = current();
                let done = match (&want, &now) {
                    (Some(w), Some(n)) => n == w,
                    _ => now != before && now.as_ref().is_some_and(|n| n.contains(c)),
                };
                if done || Instant::now() >= end {
                    break;
                }
                pause(10).await;
            }
            pause(40).await;
        }
        let mut o = Map::new();
        o.insert(
            "via".into(),
            json!(if by_code > 0 {
                format!("keys typed ({by_code} by their code: Ctrl+Shift+U)")
            } else {
                "keys typed".to_string()
            }),
        );
        if let (Some(want), Some(e)) = (expected, editable.dynamic_cast_ref::<gtk::Editable>()) {
            // (A key controller of the app may change the text as keys come: only said.)
            pause(30).await;
            let got = e.text().to_string();
            if got != want && !text.contains(['\n', '\t']) {
                // (A password's text is never read out.)
                let warning = if crate::tree::hides_text(&editable) {
                    "typed into a password field, and its text isn't what was expected".to_string()
                } else {
                    format!("typed {text:?}, and the text is {got:?} (expected {want:?})")
                };
                o.insert("warning".into(), json!(warning));
            }
        }
        if let Some(s) = editable
            .downcast_ref::<gtk::SearchEntry>()
            .cloned()
            .or_else(|| {
                editable
                    .ancestor(gtk::SearchEntry::static_type())
                    .and_downcast()
            })
        {
            o.insert("pending_ms".into(), json!(s.search_delay()));
        }
        Ok(o)
    }
}

/// Pixels a GTK scrolled window moves per unit of Mutter's finger axis (measured: 2.5
/// at scales 1 and 2, the same for the portal, which passes the value on).
const AXIS_PX: f64 = 2.5;

fn no_keyboard(window: &gtk::Window) -> Error {
    error(
        "no-keyboard",
        format!(
            "[{}] {:?} doesn't have the keyboard: real keys would go to another window",
            crate::ids::id_of(window),
            window.title().unwrap_or_default()
        ),
    )
    .hint("a real click in it first gives it the keyboard (`click` with `real: true`)")
}
