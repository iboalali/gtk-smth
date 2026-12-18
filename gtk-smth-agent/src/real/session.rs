//! The remote desktop session real input goes through, and the screen cast streams that
//! place it: one stream per window of the app, so a point is given in the window's own
//! surface coordinates and needs no knowledge of where the window is on the screen.
//!
//! Two ways to the same Mutter API:
//!
//! - **Mutter directly** (`org.gnome.Mutter.RemoteDesktop` and `.ScreenCast` on the
//!   session bus), only in a private session of its own (`SMTH_TEST_SESSION` naming the
//!   Wayland display, as `demos/scripts/headless.sh` and gtk-smth-mcp's hidden sessions
//!   set it): never on a desktop a person uses. The window's stream is `RecordWindow` with the window's id from the
//!   shell's `org.gnome.Shell.Introspect` (`GetWindows`, which the shell answers in its
//!   unsafe mode; `headless.sh` runs it so), else the focused window; either is checked
//!   by moving the pointer there and seeing the app get it.
//! - **The portal** (`org.freedesktop.portal.RemoteDesktop` with a window source of
//!   `org.freedesktop.portal.ScreenCast`), anywhere else. The owner picks the window and
//!   approves in the portal's own dialog; nothing here answers it. The restore token it
//!   gives (`persist_mode` 2, until revoked) is kept in the agent's state directory with
//!   user-only permissions, so the dialog comes once, not every session.
//!
//! Mutter maps a point on a window stream through the window's surface actor
//! (`meta_window_actor_transform_relative_position` in `meta-window-actor.c`, clamped
//! to the surface's buffer size): the point is in the surface's logical pixels, from its
//! corner, the client-side shadow included, at any scale (the stream's EIS viewport says
//! scale 1.0 for the same reason, `meta-screen-cast-window-stream.c`).

use std::cell::{Cell, RefCell};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gdk, gio, glib, prelude::*};

use super::events;
use crate::commands::{Error, error};

const MUTTER_RD: &str = "org.gnome.Mutter.RemoteDesktop";
const MUTTER_SC: &str = "org.gnome.Mutter.ScreenCast";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

/// How real input is reached, from the switch (`GTK_SMTH_AGENT=…,real=portal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Mutter directly in a test session, else the portal.
    Auto,
    Mutter,
    Portal,
    Off,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        Some(match s {
            "auto" => Mode::Auto,
            "mutter" => Mode::Mutter,
            "portal" => Mode::Portal,
            "off" => Mode::Off,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mutter,
    Portal,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Mutter => "mutter",
            Kind::Portal => "portal",
        }
    }
}

/// A stream: Mutter's object path, or the portal's PipeWire node id.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamId {
    Path(String),
    Node(u32),
}

thread_local! {
    static MODE: Cell<Mode> = const { Cell::new(Mode::Auto) };
    static STATE: RefCell<State> = const { RefCell::new(State::Idle) };
}

enum State {
    Idle,
    Starting,
    Ready(Rc<Session>),
    /// The owner declined (or closed) the portal's dialog: not asked again until a
    /// `real` command with `start: true`.
    Declined(String),
}

pub fn set_mode(m: Mode) {
    MODE.set(m);
}

/// In a private session of its own: `SMTH_TEST_SESSION` names this process's Wayland
/// display (`demos/scripts/headless.sh` and gtk-smth-mcp's hidden sessions set both).
pub fn in_test_session() -> bool {
    let session = std::env::var("SMTH_TEST_SESSION").unwrap_or_default();
    !session.is_empty() && std::env::var("WAYLAND_DISPLAY").ok().as_deref() == Some(&session)
}

fn wayland() -> bool {
    gdk::Display::default().is_some_and(|d| d.type_().name() == "GdkWaylandDisplay")
}

/// The way real input goes here, or why there is none.
pub fn kind() -> Result<Kind, String> {
    if !wayland() {
        return Err("real input is for Wayland sessions (this display isn't one)".into());
    }
    match MODE.get() {
        Mode::Off => Err("switched off (`real=off` in GTK_SMTH_AGENT)".into()),
        Mode::Mutter if !in_test_session() => Err(
            "`real=mutter` drives the pointer of the whole session: only in a private session \
             of its own (SMTH_TEST_SESSION naming WAYLAND_DISPLAY, as headless.sh and \
             gtk-smth-mcp's hidden sessions set it)"
                .into(),
        ),
        Mode::Mutter => Ok(Kind::Mutter),
        Mode::Portal => Ok(Kind::Portal),
        Mode::Auto if in_test_session() => Ok(Kind::Mutter),
        Mode::Auto => Ok(Kind::Portal),
    }
}

fn unavailable(why: impl Into<String>) -> Error {
    error("real-unavailable", why).hint("leave `real` out: the app does the action itself")
}

fn dbus_err(what: &str, e: glib::Error) -> Error {
    unavailable(format!("{what}: {}", e.message()))
}

fn bus() -> Result<gio::DBusConnection, Error> {
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| dbus_err("no session bus", e))
}

async fn call(
    conn: &gio::DBusConnection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    args: Option<glib::Variant>,
    timeout_ms: i32,
) -> Result<glib::Variant, glib::Error> {
    conn.call_future(
        Some(dest),
        path,
        iface,
        method,
        args.as_ref(),
        None,
        gio::DBusCallFlags::NONE,
        timeout_ms,
    )
    .await
}

fn opath(s: &str) -> glib::Variant {
    glib::variant::ObjectPath::try_from(s.to_string())
        .map(|p| p.to_variant())
        .unwrap_or_else(|_| s.to_variant())
}

fn tuple(items: impl IntoIterator<Item = glib::Variant>) -> glib::Variant {
    glib::Variant::tuple_from_iter(items)
}

fn dict(items: &[(&str, glib::Variant)]) -> glib::Variant {
    let d = glib::VariantDict::new(None);
    for (k, v) in items {
        d.insert_value(k, v);
    }
    d.end()
}

/// The open session.
pub struct Session {
    pub kind: Kind,
    conn: gio::DBusConnection,
    /// Mutter: the remote desktop session's path; the portal: the session handle.
    handle: String,
    /// Mutter: the screen cast session's path.
    screen_cast: Option<String>,
    /// The windows' streams.
    streams: RefCell<Vec<(glib::WeakRef<gtk::Window>, StreamId)>>,
    /// The portal's streams no window is known for yet.
    unmatched: RefCell<Vec<StreamId>>,
    /// A key has reached the app in this session (the first one can be lost).
    pub keys_arrive: Cell<bool>,
    /// Where the pointer was last sent: the window (by address) and the point in it.
    pub last: Cell<Option<(usize, f64, f64)>>,
    /// When a button was last let go (a click right after is kept apart from it).
    pub last_release: Cell<Option<std::time::Instant>>,
    closed: Rc<Cell<bool>>,
    _closed_sub: Option<gio::SignalSubscription>,
}

impl Session {
    async fn input(
        &self,
        mutter: (&str, glib::Variant),
        portal: (&str, Vec<glib::Variant>),
    ) -> Result<(), Error> {
        if self.closed.get() {
            STATE.with_borrow_mut(|s| *s = State::Idle);
            return Err(unavailable("the remote desktop session was closed")
                .hint("try again: a new session is made"));
        }
        let r = match self.kind {
            Kind::Mutter => {
                call(
                    &self.conn,
                    MUTTER_RD,
                    &self.handle,
                    "org.gnome.Mutter.RemoteDesktop.Session",
                    mutter.0,
                    Some(mutter.1),
                    5000,
                )
                .await
            }
            Kind::Portal => {
                let mut args = vec![opath(&self.handle), dict(&[])];
                args.extend(portal.1);
                call(
                    &self.conn,
                    PORTAL,
                    PORTAL_PATH,
                    "org.freedesktop.portal.RemoteDesktop",
                    portal.0,
                    Some(tuple(args)),
                    5000,
                )
                .await
            }
        };
        r.map(|_| ()).map_err(|e| {
            error(
                "real-input-failed",
                format!("{}: {}", mutter.0, e.message()),
            )
        })
    }

    pub async fn motion_abs(&self, stream: &StreamId, x: f64, y: f64) -> Result<(), Error> {
        match stream {
            StreamId::Path(p) => {
                self.input(
                    (
                        "NotifyPointerMotionAbsolute",
                        (p.as_str(), x, y).to_variant(),
                    ),
                    ("", vec![]),
                )
                .await
            }
            StreamId::Node(n) => {
                self.input(
                    ("", ().to_variant()),
                    (
                        "NotifyPointerMotionAbsolute",
                        vec![n.to_variant(), x.to_variant(), y.to_variant()],
                    ),
                )
                .await
            }
        }
    }

    pub async fn motion_rel(&self, dx: f64, dy: f64) -> Result<(), Error> {
        self.input(
            ("NotifyPointerMotionRelative", (dx, dy).to_variant()),
            (
                "NotifyPointerMotion",
                vec![dx.to_variant(), dy.to_variant()],
            ),
        )
        .await
    }

    /// `code`: evdev's (`BTN_LEFT` 0x110, `BTN_RIGHT` 0x111, `BTN_MIDDLE` 0x112).
    pub async fn button(&self, code: i32, down: bool) -> Result<(), Error> {
        self.input(
            ("NotifyPointerButton", (code, down).to_variant()),
            (
                "NotifyPointerButton",
                vec![code.to_variant(), (down as u32).to_variant()],
            ),
        )
        .await
    }

    /// Smooth scrolling as from a touchpad (`finish`: the fingers lift).
    pub async fn axis(&self, dx: f64, dy: f64, finish: bool) -> Result<(), Error> {
        // (Mutter's flags: 1 finish, 4 the finger source; the portal assumes fingers.)
        let flags: u32 = 4 | finish as u32;
        match self.kind {
            Kind::Mutter => {
                self.input(
                    ("NotifyPointerAxis", (dx, dy, flags).to_variant()),
                    ("", vec![]),
                )
                .await
            }
            Kind::Portal => {
                let r = call(
                    &self.conn,
                    PORTAL,
                    PORTAL_PATH,
                    "org.freedesktop.portal.RemoteDesktop",
                    "NotifyPointerAxis",
                    Some(tuple([
                        opath(&self.handle),
                        dict(&[("finish", finish.to_variant())]),
                        dx.to_variant(),
                        dy.to_variant(),
                    ])),
                    5000,
                )
                .await;
                r.map(|_| ()).map_err(|e| {
                    error(
                        "real-input-failed",
                        format!("NotifyPointerAxis: {}", e.message()),
                    )
                })
            }
        }
    }

    /// Wheel clicks: `axis` 0 vertical, 1 horizontal.
    pub async fn axis_discrete(&self, axis: u32, steps: i32) -> Result<(), Error> {
        self.input(
            ("NotifyPointerAxisDiscrete", (axis, steps).to_variant()),
            (
                "NotifyPointerAxisDiscrete",
                vec![axis.to_variant(), steps.to_variant()],
            ),
        )
        .await
    }

    pub async fn keysym(&self, keysym: u32, down: bool) -> Result<(), Error> {
        self.input(
            ("NotifyKeyboardKeysym", (keysym, down).to_variant()),
            (
                "NotifyKeyboardKeysym",
                vec![(keysym as i32).to_variant(), (down as u32).to_variant()],
            ),
        )
        .await
    }

    pub async fn touch_down(
        &self,
        stream: &StreamId,
        slot: u32,
        x: f64,
        y: f64,
    ) -> Result<(), Error> {
        self.touch("NotifyTouchDown", stream, slot, x, y).await
    }

    pub async fn touch_motion(
        &self,
        stream: &StreamId,
        slot: u32,
        x: f64,
        y: f64,
    ) -> Result<(), Error> {
        self.touch("NotifyTouchMotion", stream, slot, x, y).await
    }

    async fn touch(
        &self,
        method: &str,
        stream: &StreamId,
        slot: u32,
        x: f64,
        y: f64,
    ) -> Result<(), Error> {
        match stream {
            StreamId::Path(p) => {
                self.input(
                    (method, (p.as_str(), slot, x, y).to_variant()),
                    ("", vec![]),
                )
                .await
            }
            StreamId::Node(n) => {
                self.input(
                    ("", ().to_variant()),
                    (
                        method,
                        vec![
                            n.to_variant(),
                            slot.to_variant(),
                            x.to_variant(),
                            y.to_variant(),
                        ],
                    ),
                )
                .await
            }
        }
    }

    pub async fn touch_up(&self, slot: u32) -> Result<(), Error> {
        self.input(
            ("NotifyTouchUp", (slot,).to_variant()),
            ("NotifyTouchUp", vec![slot.to_variant()]),
        )
        .await
    }

    /// The stream already known for `window`.
    fn known(&self, window: &gtk::Window) -> Option<StreamId> {
        let mut streams = self.streams.borrow_mut();
        streams.retain(|(w, _)| w.upgrade().is_some());
        streams
            .iter()
            .find(|(w, _)| w.upgrade().as_ref() == Some(window))
            .map(|(_, s)| s.clone())
    }

    /// Forgets `window`'s stream (Mutter closed it: the window was unmapped).
    pub fn forget(&self, window: &gtk::Window) {
        self.streams
            .borrow_mut()
            .retain(|(w, _)| w.upgrade().is_some_and(|w| &w != window));
    }

    /// Moves the pointer onto `window` through `stream` and sees whether the app gets
    /// it there.
    async fn probe(&self, stream: &StreamId, window: &gtk::Window) -> bool {
        let (w, h) = (window.width() as f64, window.height() as f64);
        let (tx, ty) = window.surface_transform();
        // A few places in it (a dialog may sit over its middle), each tried a few times:
        // the first motions of a new session can be lost.
        let points = [
            ((w / 2.0).min(37.0), (h / 2.0).min(11.0)),
            (w / 2.0, h / 2.0),
            ((w - 37.0).max(w / 2.0), (h - 11.0).max(h / 2.0)),
        ];
        for (x, y) in points {
            for t in 0..4 {
                // (A point a little off, then the point: a motion even if the pointer
                // is there already.)
                let jitter = if t % 2 == 0 { 0.0 } else { 1.0 };
                let mark = events::mark();
                if self
                    .motion_abs(stream, x + tx + jitter, y + ty + jitter)
                    .await
                    .is_err()
                {
                    return false;
                }
                let want = (x + jitter, y + jitter);
                let got = events::wait_for(mark, Duration::from_millis(150), |s| {
                    events::in_window(s, window).is_some_and(|(ex, ey)| {
                        (ex - want.0).abs() <= 1.5 && (ey - want.1).abs() <= 1.5
                    })
                })
                .await;
                if got.is_some() {
                    self.last
                        .set(Some((window.as_ptr() as usize, want.0, want.1)));
                    return true;
                }
            }
        }
        false
    }
}

/// The session, made if there is none (the portal asks the owner the first time).
pub async fn session(window: &gtk::Window) -> Result<Rc<Session>, Error> {
    // (Another action may be starting it: wait for that one.)
    loop {
        let now = STATE.with_borrow(|s| match s {
            State::Ready(s) if !s.closed.get() => Some(Ok(Some(s.clone()))),
            State::Starting => None,
            State::Declined(why) => Some(Err(unavailable(why.clone()).hint(
                "the owner declined real input; the `real` command with `start: true` asks again",
            ))),
            _ => Some(Ok(None)),
        });
        match now {
            Some(Ok(Some(s))) => return Ok(s),
            Some(Ok(None)) => break,
            Some(Err(e)) => return Err(e),
            None => glib::timeout_future(Duration::from_millis(20)).await,
        }
    }
    let kind = kind().map_err(unavailable)?;
    STATE.with_borrow_mut(|s| *s = State::Starting);
    let started = match kind {
        Kind::Mutter => start_mutter(window).await,
        Kind::Portal => start_portal(window).await,
    };
    match started {
        Ok(s) => {
            let s = Rc::new(s);
            STATE.with_borrow_mut(|st| *st = State::Ready(s.clone()));
            Ok(s)
        }
        Err((e, declined)) => {
            STATE.with_borrow_mut(|st| {
                *st = if declined {
                    State::Declined(e.message.clone())
                } else {
                    State::Idle
                }
            });
            Err(e)
        }
    }
}

/// Forgets a declined portal session, so the next real action asks again.
pub fn reset_declined() {
    STATE.with_borrow_mut(|s| {
        if matches!(s, State::Declined(_)) {
            *s = State::Idle;
        }
    });
}

/// `window`'s stream in the session: known, or recorded now (Mutter), or one of the
/// portal's streams that turns out to be it.
pub async fn stream(s: &Session, window: &gtk::Window) -> Result<StreamId, Error> {
    events::watch();
    if let Some(id) = s.known(window) {
        return Ok(id);
    }
    match s.kind {
        Kind::Mutter => {
            let mut last_error = None;
            for id in candidates(s, window).await {
                match record(s, id).await {
                    Ok(c) => {
                        if s.probe(&c, window).await {
                            s.streams.borrow_mut().push((window.downgrade(), c.clone()));
                            return Ok(c);
                        }
                    }
                    Err(e) => last_error = Some(e),
                }
            }
            Err(last_error.unwrap_or_else(|| {
                error(
                    "real-input-failed",
                    "the pointer never reached the window through its screen cast stream",
                )
                .hint("is the window shown, and not covered?")
            }))
        }
        Kind::Portal => {
            let unmatched: Vec<StreamId> = s.unmatched.borrow().clone();
            for c in unmatched {
                if s.probe(&c, window).await {
                    s.unmatched.borrow_mut().retain(|u| u != &c);
                    s.streams.borrow_mut().push((window.downgrade(), c.clone()));
                    return Ok(c);
                }
            }
            Err(unavailable(format!(
                "this window ({:?}) isn't the one shared in the remote desktop session",
                window.title().unwrap_or_default()
            ))
            .hint("the owner shares one window when approving; the `real` command with `start: true` asks again for this one"))
        }
    }
}

// Mutter, directly (a test session only).

async fn start_mutter(window: &gtk::Window) -> Result<Session, (Error, bool)> {
    let fail = |what: &str, e: glib::Error| (dbus_err(what, e), false);
    let conn = bus().map_err(|e| (e, false))?;
    let rd = call(
        &conn,
        MUTTER_RD,
        "/org/gnome/Mutter/RemoteDesktop",
        MUTTER_RD,
        "CreateSession",
        None,
        5000,
    )
    .await
    .map_err(|e| fail("Mutter's remote desktop", e))?;
    let rd: String = rd.child_value(0).str().unwrap_or_default().to_string();
    let id = call(
        &conn,
        MUTTER_RD,
        &rd,
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(("org.gnome.Mutter.RemoteDesktop.Session", "SessionId").to_variant()),
        5000,
    )
    .await
    .map_err(|e| fail("the remote desktop session's id", e))?;
    let id = id
        .child_value(0)
        .as_variant()
        .and_then(|v| v.str().map(str::to_string))
        .unwrap_or_default();
    let sc = call(
        &conn,
        MUTTER_SC,
        "/org/gnome/Mutter/ScreenCast",
        MUTTER_SC,
        "CreateSession",
        Some(tuple([dict(&[(
            "remote-desktop-session-id",
            id.to_variant(),
        )])])),
        5000,
    )
    .await
    .map_err(|e| fail("Mutter's screen cast", e))?;
    let sc: String = sc.child_value(0).str().unwrap_or_default().to_string();
    let closed = Rc::new(Cell::new(false));
    let c = closed.clone();
    let sub = conn.subscribe_to_signal(
        Some(MUTTER_RD),
        Some("org.gnome.Mutter.RemoteDesktop.Session"),
        Some("Closed"),
        Some(&rd),
        None,
        gio::DBusSignalFlags::NONE,
        move |_| c.set(true),
    );
    let session = Session {
        kind: Kind::Mutter,
        conn,
        handle: rd,
        screen_cast: Some(sc),
        streams: RefCell::default(),
        unmatched: RefCell::default(),
        keys_arrive: Cell::new(false),
        last: Cell::new(None),
        last_release: Cell::new(None),
        closed,
        _closed_sub: Some(sub),
    };
    call(
        &session.conn,
        MUTTER_RD,
        &session.handle,
        "org.gnome.Mutter.RemoteDesktop.Session",
        "Start",
        None,
        5000,
    )
    .await
    .map_err(|e| fail("starting the remote desktop session", e))?;
    // (The windows' streams come after: Mutter maps input through a stream it made
    // after the start as well.)
    let _ = window;
    Ok(session)
}

/// The shell's ids of the windows that may be `window`, best first: from
/// `org.gnome.Shell.Introspect` (its app id or program name, title and size alike),
/// and last `None`, the focused window (all there is when the shell isn't in its unsafe
/// mode and doesn't answer).
async fn candidates(s: &Session, window: &gtk::Window) -> Vec<Option<u64>> {
    // (GTK gives a window of the application its id as the Wayland app id, any other
    // window the program's name.)
    let names: Vec<String> = [
        gio::Application::default()
            .and_then(|a| a.application_id())
            .map(|s| s.to_string()),
        glib::prgname().map(|s| s.to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let title = window.title().map(|t| t.to_string()).unwrap_or_default();
    let (w, h) = (window.width() as u32, window.height() as u32);
    let mut ids: Vec<Option<u64>> = Vec::new();
    if let Ok(v) = call(
        &s.conn,
        "org.gnome.Shell.Introspect",
        "/org/gnome/Shell/Introspect",
        "org.gnome.Shell.Introspect",
        "GetWindows",
        None,
        5000,
    )
    .await
    {
        let all = v.child_value(0);
        let mut scored: Vec<(u32, u64)> = Vec::new();
        for k in 0..all.n_children() {
            let entry = all.child_value(k);
            let Some(id) = entry.child_value(0).get::<u64>() else {
                continue;
            };
            let props = glib::VariantDict::new(Some(&entry.child_value(1)));
            let get_s = |key: &str| props.lookup::<String>(key).ok().flatten();
            let get_u = |key: &str| props.lookup::<u32>(key).ok().flatten();
            let class_ok =
                get_s("wm-class").is_some_and(|c| names.iter().any(|n| c.eq_ignore_ascii_case(n)));
            if !class_ok {
                continue;
            }
            let mut score = 0;
            if get_s("title").as_deref() == Some(title.as_str()) {
                score += 2;
            }
            if get_u("width") == Some(w) && get_u("height") == Some(h) {
                score += 1;
            }
            scored.push((score, id));
        }
        scored.sort_by_key(|s| std::cmp::Reverse(s.0));
        ids = scored.into_iter().map(|(_, id)| Some(id)).collect();
    }
    ids.push(None);
    ids
}

/// `RecordWindow`: a stream of the shell's window `id` (`None`: the focused one).
async fn record(s: &Session, id: Option<u64>) -> Result<StreamId, Error> {
    let sc = s.screen_cast.clone().unwrap_or_default();
    let props = match id {
        Some(id) => dict(&[
            ("window-id", id.to_variant()),
            ("cursor-mode", 0u32.to_variant()),
        ]),
        None => dict(&[("cursor-mode", 0u32.to_variant())]),
    };
    let v = call(
        &s.conn,
        MUTTER_SC,
        &sc,
        "org.gnome.Mutter.ScreenCast.Session",
        "RecordWindow",
        Some(tuple([props])),
        5000,
    )
    .await
    .map_err(|e| dbus_err("RecordWindow", e))?;
    Ok(StreamId::Path(
        v.child_value(0).str().unwrap_or_default().to_string(),
    ))
}

// The portal.

/// Calls a portal method that answers through a `Request`'s `Response` signal, and
/// waits for that (as long as `wait`: the owner may take a while to answer).
async fn portal_request(
    conn: &gio::DBusConnection,
    iface: &str,
    method: &str,
    mut args: Vec<glib::Variant>,
    options: &[(&str, glib::Variant)],
    wait: Duration,
) -> Result<glib::VariantDict, (Error, bool)> {
    thread_local! {
        static N: Cell<u32> = const { Cell::new(0) };
    }
    N.set(N.get() + 1);
    let token = format!("gtk_smth_agent_{}_{}", std::process::id(), N.get());
    let sender = conn
        .unique_name()
        .map(|n| n.trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let answer: Rc<RefCell<Option<(u32, glib::Variant)>>> = Rc::default();
    let a = answer.clone();
    let _sub = conn.subscribe_to_signal(
        Some(PORTAL),
        Some("org.freedesktop.portal.Request"),
        Some("Response"),
        Some(&path),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let p = signal.parameters;
            let code = p.child_value(0).get::<u32>().unwrap_or(2);
            a.replace(Some((code, p.child_value(1))));
        },
    );
    let mut opts: Vec<(&str, glib::Variant)> = vec![("handle_token", token.to_variant())];
    opts.extend(options.iter().cloned());
    args.push(dict(&opts));
    call(
        conn,
        PORTAL,
        PORTAL_PATH,
        iface,
        method,
        Some(tuple(args)),
        -1,
    )
    .await
    .map_err(|e| (dbus_err(&format!("the portal's {method}"), e), false))?;
    let end = std::time::Instant::now() + wait;
    loop {
        if let Some((code, results)) = answer.borrow_mut().take() {
            return match code {
                0 => Ok(glib::VariantDict::new(Some(&results))),
                1 => Err((
                    unavailable(format!("the owner declined real input ({method})")),
                    true,
                )),
                _ => Err((
                    unavailable(format!("the portal ended {method} without an answer")),
                    true,
                )),
            };
        }
        if std::time::Instant::now() >= end {
            return Err((
                unavailable(format!("no answer to {method} in {} s", wait.as_secs())),
                false,
            ));
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
}

async fn start_portal(window: &gtk::Window) -> Result<Session, (Error, bool)> {
    let conn = bus().map_err(|e| (e, false))?;
    let short = Duration::from_secs(30);
    let session_token = format!("gtk_smth_agent_session_{}", std::process::id());
    let created = portal_request(
        &conn,
        "org.freedesktop.portal.RemoteDesktop",
        "CreateSession",
        vec![],
        &[("session_handle_token", session_token.to_variant())],
        short,
    )
    .await?;
    let handle = created
        .lookup::<String>("session_handle")
        .ok()
        .flatten()
        .ok_or_else(|| (unavailable("the portal gave no session handle"), false))?;
    // A window, which the owner picks in the portal's dialog.
    portal_request(
        &conn,
        "org.freedesktop.portal.ScreenCast",
        "SelectSources",
        vec![opath(&handle)],
        &[
            ("types", 2u32.to_variant()),
            ("multiple", false.to_variant()),
        ],
        short,
    )
    .await?;
    let saved = load_token();
    let mut options: Vec<(&str, glib::Variant)> = vec![
        // (Keyboard, pointer, touchscreen.)
        ("types", 7u32.to_variant()),
        ("persist_mode", 2u32.to_variant()),
    ];
    if let Some(t) = &saved {
        options.push(("restore_token", t.to_variant()));
    }
    portal_request(
        &conn,
        "org.freedesktop.portal.RemoteDesktop",
        "SelectDevices",
        vec![opath(&handle)],
        &options,
        short,
    )
    .await?;
    // The dialog (unless the token restores the last approval): the owner's answer.
    let started = portal_request(
        &conn,
        "org.freedesktop.portal.RemoteDesktop",
        "Start",
        vec![opath(&handle), "".to_variant()],
        &[],
        Duration::from_secs(180),
    )
    .await?;
    if let Some(t) = started.lookup::<String>("restore_token").ok().flatten()
        && let Err(e) = save_token(&t)
    {
        eprintln!("gtk-smth-agent: can't keep the remote desktop restore token: {e}");
    }
    let mut unmatched = Vec::new();
    if let Some(streams) = started.lookup_value("streams", None) {
        for k in 0..streams.n_children() {
            if let Some(node) = streams.child_value(k).child_value(0).get::<u32>() {
                unmatched.push(StreamId::Node(node));
            }
        }
    }
    let closed = Rc::new(Cell::new(false));
    let c = closed.clone();
    let sub = conn.subscribe_to_signal(
        Some(PORTAL),
        Some("org.freedesktop.portal.Session"),
        Some("Closed"),
        Some(&handle),
        None,
        gio::DBusSignalFlags::NONE,
        move |_| c.set(true),
    );
    let session = Session {
        kind: Kind::Portal,
        conn,
        handle,
        screen_cast: None,
        streams: RefCell::default(),
        unmatched: RefCell::new(unmatched),
        keys_arrive: Cell::new(false),
        last: Cell::new(None),
        last_release: Cell::new(None),
        closed,
        _closed_sub: Some(sub),
    };
    let _ = window;
    Ok(session)
}

// The restore token: in the agent's state directory, readable by the user only.

/// `$XDG_STATE_HOME/gtk-smth-agent/` (made 0700; refused if it isn't the user's or
/// others may read it).
fn state_dir() -> Result<PathBuf, String> {
    // (`$XDG_STATE_HOME`, else `~/.local/state`, as the XDG base directories say.)
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| glib::home_dir().join(".local/state"));
    private_dir(&base.join("gtk-smth-agent"))
}

/// `dir`, made 0700 if it isn't there; refused if it isn't the user's or others may
/// read it.
fn private_dir(dir: &Path) -> Result<PathBuf, String> {
    match std::fs::metadata(dir) {
        Ok(m) => {
            let uid = gio::Credentials::new()
                .unix_user()
                .map_err(|e| e.to_string())?;
            if !m.is_dir() || m.uid() != uid {
                return Err(format!("{} isn't the user's", dir.display()));
            }
            if m.permissions().mode() & 0o077 != 0 {
                return Err(format!(
                    "{} is open to others (mode {:o})",
                    dir.display(),
                    m.permissions().mode() & 0o777
                ));
            }
        }
        Err(_) => {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    }
    Ok(dir.to_path_buf())
}

/// The token's file: one per app (its id, else the program's name).
pub fn token_path() -> Result<PathBuf, String> {
    let app = gio::Application::default()
        .and_then(|a| a.application_id())
        .map(|s| s.to_string())
        .or_else(|| glib::prgname().map(|s| s.to_string()))
        .unwrap_or_else(|| "app".into());
    Ok(state_dir()?.join(token_name(&app)))
}

/// `remote-desktop-<app>.token`, the app's name kept to letters, digits, `.`, `_`, `-`.
fn token_name(app: &str) -> String {
    let safe: String = app
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("remote-desktop-{safe}.token")
}

pub fn load_token() -> Option<String> {
    read_token(&token_path().ok()?)
}

/// The token in `path`; none if others may read the file.
fn read_token(path: &Path) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    if !m.is_file() || m.permissions().mode() & 0o077 != 0 {
        return None;
    }
    let t = std::fs::read_to_string(path).ok()?;
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn save_token(token: &str) -> Result<(), String> {
    write_token(&token_path()?, token)
}

/// Writes `token` to `path`, readable by the user only (a new file renamed over it).
fn write_token(path: &Path, token: &str) -> Result<(), String> {
    use std::io::Write;
    let tmp = path.with_extension("token.new");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(token.as_bytes())
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// What the session is now, in a few words, for `real`.
pub fn state_name() -> &'static str {
    STATE.with_borrow(|s| match s {
        State::Idle => "idle",
        State::Starting => "starting",
        State::Ready(s) if s.closed.get() => "closed",
        State::Ready(_) => "ready",
        State::Declined(_) => "declined",
    })
}

/// Whether the service real input needs is there: Mutter's remote desktop, or the
/// portal with window screen casts and persistent remote desktop sessions.
pub async fn check(kind: Kind) -> Result<(), String> {
    let conn = bus().map_err(|e| e.message)?;
    match kind {
        Kind::Mutter => {
            let r = call(
                &conn,
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "NameHasOwner",
                Some((MUTTER_RD,).to_variant()),
                5000,
            )
            .await
            .map_err(|e| e.message().to_string())?;
            if r.child_value(0).get::<bool>() != Some(true) {
                return Err("no Mutter remote desktop on the session bus".into());
            }
            Ok(())
        }
        Kind::Portal => {
            let get = |iface: &'static str, prop: &'static str| {
                let conn = conn.clone();
                async move {
                    call(
                        &conn,
                        PORTAL,
                        PORTAL_PATH,
                        "org.freedesktop.DBus.Properties",
                        "Get",
                        Some((iface, prop).to_variant()),
                        5000,
                    )
                    .await
                    .ok()
                    .and_then(|v| v.child_value(0).as_variant())
                    .and_then(|v| v.get::<u32>())
                }
            };
            let version = get("org.freedesktop.portal.RemoteDesktop", "version")
                .await
                .ok_or("no remote desktop portal (xdg-desktop-portal) on the session bus")?;
            if version < 2 {
                return Err(format!(
                    "the remote desktop portal is version {version}; restore tokens need 2"
                ));
            }
            let devices = get(
                "org.freedesktop.portal.RemoteDesktop",
                "AvailableDeviceTypes",
            )
            .await
            .unwrap_or(0);
            if devices & 3 != 3 {
                return Err("the remote desktop portal offers no pointer and keyboard".into());
            }
            let sources = get("org.freedesktop.portal.ScreenCast", "AvailableSourceTypes")
                .await
                .unwrap_or(0);
            if sources & 2 == 0 {
                return Err("the screen cast portal can't share a window".into());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes() {
        assert_eq!(Mode::parse("auto"), Some(Mode::Auto));
        assert_eq!(Mode::parse("mutter"), Some(Mode::Mutter));
        assert_eq!(Mode::parse("portal"), Some(Mode::Portal));
        assert_eq!(Mode::parse("off"), Some(Mode::Off));
        assert_eq!(Mode::parse("uinput"), None);
    }

    #[test]
    fn token_names() {
        assert_eq!(
            token_name("org.example.App"),
            "remote-desktop-org.example.App.token"
        );
        assert_eq!(token_name("../a b/c"), "remote-desktop-.._a_b_c.token");
    }

    #[test]
    fn tokens_stay_private() {
        let base =
            std::env::temp_dir().join(format!("gtk-smth-agent-token-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = private_dir(&base.join("state")).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        let file = dir.join(token_name("org.example.App"));
        assert_eq!(read_token(&file), None);
        write_token(&file, "abc\n").unwrap();
        assert_eq!(mode(&file), 0o600);
        assert_eq!(read_token(&file).as_deref(), Some("abc"));
        write_token(&file, "def").unwrap();
        assert_eq!(read_token(&file).as_deref(), Some("def"));
        // Open to others: not read; a directory open to others: refused.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(read_token(&file), None);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_dir(&dir).is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
