//! The apps: finding their sockets, connections that match replies to requests by id,
//! launching an app with the switch, and which app a call is for.

use std::collections::HashMap;
use std::ffi::{c_int, c_ulong};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::hidden;

/// The directory apps started with `GTK_SMTH_AGENT=1` put their sockets in, as the agent
/// works it out (GLib's `g_get_user_runtime_dir()`, which falls back to the cache
/// directory).
pub fn default_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_CACHE_HOME")
                .filter(|d| !d.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("gtk-smth-agent")
}

/// A connection to an app's socket. A thread reads the replies and hands each to the
/// call waiting for its id, so calls from several MCP requests can be under way at once
/// (a `wait` doesn't hold up a `tree`).
pub struct Conn {
    writer: Mutex<UnixStream>,
    /// How long sending one request may take.
    write_timeout: Duration,
    pending: Pending,
    next: AtomicU64,
}

/// The calls waiting for their replies, by id; `None` once the app closed the
/// connection.
type Pending = Arc<Mutex<Option<HashMap<u64, Sender<Value>>>>>;

/// Why a call to an app failed.
#[derive(Debug)]
pub enum CallError {
    /// The app closed the connection (it quit or crashed), before or during the call.
    Closed,
    /// No reply in time.
    Timeout(Duration),
    /// The request couldn't be sent in time: the app doesn't read its socket (its main
    /// loop hangs, or it is stopped) and the socket's buffer is full. The connection is
    /// closed (part of the request may have gone out).
    NotReading(Duration),
}

/// How long sending one request may take. A request is small and the socket's buffer
/// holds many: a write waits only when the app has stopped reading.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

impl Conn {
    pub fn open(path: &Path) -> std::io::Result<Arc<Conn>> {
        Conn::open_with(path, WRITE_TIMEOUT)
    }

    /// `open`, with sending a request given up after `write_timeout`.
    fn open_with(path: &Path, write_timeout: Duration) -> std::io::Result<Arc<Conn>> {
        let stream = connect(path, Duration::from_secs(1))?;
        stream.set_write_timeout(Some(write_timeout))?;
        let reader = stream.try_clone()?;
        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
        let p = pending.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(reader);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let Ok(reply) = serde_json::from_slice::<Value>(&line) else {
                    eprintln!("gtk-smth-mcp: a reply that isn't JSON, dropped");
                    continue;
                };
                let Some(id) = reply.get("id").and_then(Value::as_u64) else {
                    continue;
                };
                let to = p.lock().unwrap().as_mut().and_then(|m| m.remove(&id));
                if let Some(to) = to {
                    let _ = to.send(reply);
                }
            }
            // Every call still waiting learns the app is gone (its sender is dropped).
            p.lock().unwrap().take();
        });
        Ok(Arc::new(Conn {
            writer: Mutex::new(stream),
            write_timeout,
            pending,
            next: AtomicU64::new(1),
        }))
    }

    pub fn is_closed(&self) -> bool {
        self.pending.lock().unwrap().is_none()
    }

    /// Sends one request (an object with `cmd`) and waits for its reply.
    pub fn call(&self, mut request: Value, timeout: Duration) -> Result<Value, CallError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        request["id"] = json!(id);
        let (tx, rx) = mpsc::channel();
        match self.pending.lock().unwrap().as_mut() {
            Some(m) => m.insert(id, tx),
            None => return Err(CallError::Closed),
        };
        let mut line = serde_json::to_vec(&request).expect("JSON");
        line.push(b'\n');
        {
            let mut w = self.writer.lock().unwrap();
            if let Err(e) = write_within(&mut w, &line, self.write_timeout) {
                self.forget(id);
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) {
                    // Part of the line may have gone out: nothing more can be sent on
                    // this connection. The calls waiting on it learn it is closed.
                    let _ = w.shutdown(std::net::Shutdown::Both);
                    self.pending.lock().unwrap().take();
                    return Err(CallError::NotReading(self.write_timeout));
                }
                return Err(CallError::Closed);
            }
        }
        match rx.recv_timeout(timeout) {
            Ok(reply) => Ok(reply),
            Err(RecvTimeoutError::Disconnected) => Err(CallError::Closed),
            Err(RecvTimeoutError::Timeout) => {
                self.forget(id);
                Err(CallError::Timeout(timeout))
            }
        }
    }

    fn forget(&self, id: u64) {
        if let Some(m) = self.pending.lock().unwrap().as_mut() {
            m.remove(&id);
        }
    }
}

/// Writes all of `buf` to `w` (whose write timeout is `within`) in `within` at most,
/// however many writes that takes; `TimedOut` (or `WouldBlock`) when it doesn't fit.
fn write_within(w: &mut UnixStream, mut buf: &[u8], within: Duration) -> std::io::Result<()> {
    let deadline = Instant::now() + within;
    let mut shortened = false;
    let result = loop {
        if buf.is_empty() {
            break Ok(());
        }
        match w.write(buf) {
            Ok(0) => break Err(std::io::ErrorKind::WriteZero.into()),
            Ok(n) => buf = &buf[n..],
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => break Err(e),
        }
        // (Part of it went: the rest gets what is left of the time.)
        if !buf.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break Err(std::io::ErrorKind::TimedOut.into());
            }
            if let Err(e) = w.set_write_timeout(Some(left)) {
                break Err(e);
            }
            shortened = true;
        }
    };
    if shortened {
        let _ = w.set_write_timeout(Some(within));
    }
    result
}

impl Drop for Conn {
    fn drop(&mut self) {
        if let Ok(w) = self.writer.lock() {
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// What `hello` says about an app.
#[derive(Clone, Debug, Default)]
pub struct Hello {
    pub app_id: Option<String>,
    pub pid: Option<u32>,
    pub windows: Vec<String>,
    /// How real input goes there, or why there is none (`mutter (idle)`, `off: …`).
    pub real: Option<String>,
    /// The private session it runs in (a hidden session's or `headless.sh`'s), if any.
    pub session: Option<String>,
}

impl Hello {
    fn from(reply: &Value) -> Hello {
        Hello {
            app_id: reply["app_id"].as_str().map(str::to_string),
            pid: reply["pid"].as_u64().map(|p| p as u32),
            windows: reply["windows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| w.as_str().map(str::to_string))
                .collect(),
            real: reply["real"].as_str().map(str::to_string),
            session: reply["session"].as_str().map(str::to_string),
        }
    }
}

/// A live socket found in the default directory.
pub struct Found {
    pub path: PathBuf,
    pub hello: Hello,
}

/// The live sockets in `dir`, each asked `hello` (dead ones, left by an app that was
/// killed, are skipped; the next app to start there clears them).
pub fn discover(dir: &Path) -> Vec<Found> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "sock"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let hello = quick_hello(&path)?;
            Some(Found { path, hello })
        })
        .collect()
}

/// `hello` on a connection of its own, with short timeouts.
fn quick_hello(path: &Path) -> Option<Hello> {
    let mut s = connect(path, Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    s.write_all(b"{\"id\":1,\"cmd\":\"hello\"}\n").ok()?;
    let mut line = Vec::new();
    BufReader::new(&s).read_until(b'\n', &mut line).ok()?;
    let reply: Value = serde_json::from_slice(&line).ok()?;
    (reply["ok"] == json!(true)).then(|| Hello::from(&reply))
}

/// Connects to the socket at `path`, giving up after `within`. `UnixStream::connect`
/// waits for good on a socket whose process listens but doesn't accept (its backlog
/// full: a stopped or hung app); this connects without waiting and tries again until
/// then.
fn connect(path: &Path, within: Duration) -> std::io::Result<UnixStream> {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    let mut addr = SockaddrUn {
        family: AF_UNIX as u16,
        path: [0; 108],
    };
    if bytes.len() >= addr.path.len() || bytes.contains(&0) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a socket's path",
        ));
    }
    addr.path[..bytes.len()].copy_from_slice(bytes);
    let len = (std::mem::size_of::<u16>() + bytes.len() + 1) as u32;
    // SAFETY: a plain system call; the descriptor is owned from here on.
    let fd = unsafe { socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a new descriptor nothing else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let end = Instant::now() + within;
    loop {
        // SAFETY: `addr` lives across the call and `len` is within it.
        let done = unsafe { connect_c(std::os::fd::AsRawFd::as_raw_fd(&fd), &addr, len) } == 0;
        let e = std::io::Error::last_os_error();
        match e.raw_os_error() {
            _ if done => break,
            // (Already connected: an earlier try went through.)
            Some(EISCONN) => break,
            // (The backlog is full; or a connection under way.)
            Some(EAGAIN | EINPROGRESS | EALREADY) if Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Some(EAGAIN | EINPROGRESS | EALREADY) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "the socket's process doesn't accept connections",
                ));
            }
            _ => return Err(e),
        }
    }
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(false)?;
    Ok(stream)
}

#[repr(C)]
struct SockaddrUn {
    family: u16,
    path: [u8; 108],
}

const AF_UNIX: c_int = 1;
const SOCK_STREAM: c_int = 1;
const SOCK_NONBLOCK: c_int = 0o4000;
const SOCK_CLOEXEC: c_int = 0o2000000;
const EAGAIN: i32 = 11;
const EINPROGRESS: i32 = 115;
const EALREADY: i32 = 114;
const EISCONN: i32 = 106;

/// How an app was picked, so a reconnect finds it again: an app attached by its app id
/// that was started again (a new pid, a new socket) is found by the id.
#[derive(Clone, Debug)]
enum Picked {
    Path,
    AppId(String),
    Launched,
}

/// An app this server attached to.
pub struct App {
    pub path: PathBuf,
    pub hello: Hello,
    picked: Picked,
    conn: Option<Arc<Conn>>,
    /// The app, if this server started it, and its command.
    child: Option<Child>,
    command: Vec<String>,
    /// How it ended, once it has.
    ended: Option<String>,
    /// The hidden session it runs in, if this server started it in one (`child` is then
    /// the session's core, whose status is the program's).
    hidden: Option<hidden::Session>,
}

impl App {
    /// The app's name in messages: its app id (or program), pid and socket.
    pub fn label(&self) -> String {
        let name = self
            .hello
            .app_id
            .clone()
            .or_else(|| self.command.first().map(|c| program(c)))
            .unwrap_or_else(|| "app".into());
        match self.hello.pid {
            Some(pid) => format!("{name} (pid {pid})"),
            None => name,
        }
    }

    fn matches(&self, key: &str) -> bool {
        matches_key(key, &self.path, &self.hello, self.command.first())
    }

    /// Whether the app this server started has ended (and how). A hidden session has
    /// ended with it: what may be left of it is removed.
    fn reap(&mut self) {
        if self.ended.is_none()
            && let Some(child) = &mut self.child
            && let Ok(Some(status)) = child.try_wait()
        {
            self.ended = Some(match &self.hidden {
                Some(h) => {
                    h.clean_up();
                    describe_hidden(status)
                }
                None => describe(status),
            });
        }
    }

    /// Stops the app this server started (a hidden session: the whole session, which
    /// stops the program first), and waits for it.
    fn kill(&mut self) {
        let Some(child) = &mut self.child else {
            return;
        };
        if matches!(child.try_wait(), Ok(None)) {
            match &self.hidden {
                Some(_) => hidden::terminate(child.id()),
                None => {
                    let _ = child.kill();
                }
            }
        }
        self.finish();
    }

    /// Waits for a stopped app (a hidden session at most 15 s, then it is killed) and
    /// removes what is left of it.
    fn finish(&mut self) {
        let Some(child) = &mut self.child else {
            return;
        };
        if self.hidden.is_some() {
            let until = Instant::now() + Duration::from_secs(15);
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
            }
        }
        let _ = child.wait();
        let _ = std::fs::remove_file(&self.path);
        if let Some(h) = &self.hidden {
            h.clean_up();
        }
    }
}

fn program(command: &str) -> String {
    Path::new(command)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| command.to_string())
}

/// `key` names an app: its socket's path, its pid, its app id, the app id's last part
/// (`LongList` for `org.example.LongList`, any case) or the program it runs.
fn matches_key(key: &str, path: &Path, hello: &Hello, command: Option<&String>) -> bool {
    let key = key.trim();
    if key.is_empty() {
        return false;
    }
    if Path::new(key) == path {
        return true;
    }
    if let Ok(pid) = key.parse::<u32>() {
        return hello.pid == Some(pid);
    }
    if let Some(id) = &hello.app_id
        && (id == key
            || id
                .rsplit('.')
                .next()
                .is_some_and(|l| l.eq_ignore_ascii_case(key)))
    {
        return true;
    }
    command.is_some_and(|c| program(c) == key)
}

fn describe(status: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exited with status {code}"),
        (_, Some(sig)) => format!("ended by signal {sig}{}", signal_name(sig)),
        _ => "ended".into(),
    }
}

/// A hidden session's core exits with the program's status, or 128 + its signal.
fn describe_hidden(status: ExitStatus) -> String {
    match status.code().and_then(hidden::signal_of) {
        Some(sig) => format!("ended by signal {sig}{}", signal_name(sig)),
        None => describe(status),
    }
}

fn signal_name(sig: i32) -> &'static str {
    match sig {
        6 => " (SIGABRT: it crashed)",
        9 => " (SIGKILL)",
        11 => " (SIGSEGV: it crashed)",
        15 => " (SIGTERM)",
        5 => " (SIGTRAP: it crashed)",
        _ => "",
    }
}

/// A failed tool call, as the agent reads it.
pub type ToolError = String;

/// The apps this server attached to, and the one calls go to by default.
pub struct Apps {
    dir: PathBuf,
    apps: Vec<App>,
    current: Option<usize>,
    launched: u64,
    /// The app `--app` or `--socket` named, if it wasn't running at start.
    preferred: Option<String>,
}

const START_ONE: &str = "Start one with `smth_launch` (a debug build of a gtk-smth \
app that calls `gtk_smth_agent::start()`), or start it with GTK_SMTH_AGENT=1 and call \
`smth_apps`";

impl Apps {
    pub fn new(dir: PathBuf) -> Apps {
        Apps {
            dir,
            apps: Vec::new(),
            current: None,
            launched: 0,
            preferred: None,
        }
    }

    /// The app calls go to once it runs, if none is current then.
    pub fn prefer(&mut self, key: &str) {
        self.preferred = Some(key.to_string());
    }

    /// The connection for a call: to the app `key` names, else the current one (with
    /// none yet, the only app running). Reconnects if the last connection closed.
    pub fn conn(&mut self, key: Option<&str>) -> Result<(Arc<Conn>, String), ToolError> {
        let k = match key {
            Some(key) => self.find_or_attach(key, false)?,
            None => match self.current {
                Some(k) => k,
                None if self.preferred.is_some() => {
                    let key = self.preferred.clone().unwrap();
                    let k = self.find_or_attach(&key, true)?;
                    self.preferred = None;
                    k
                }
                None => {
                    let found = discover(&self.dir);
                    match found.len() {
                        0 => {
                            return Err(format!("no app with the agent is running. {START_ONE}"));
                        }
                        1 => {
                            let f = found.into_iter().next().unwrap();
                            self.add(f.path, f.hello, Picked::Path, None, Vec::new(), true)
                        }
                        _ => {
                            let list: Vec<String> = found.iter().map(found_line).collect();
                            return Err(format!(
                                "several apps are running; pick one with `app` (or \
                                 `smth_apps` with `attach`):\n{}",
                                list.join("\n")
                            ));
                        }
                    }
                }
            },
        };
        self.connect(k)
    }

    fn connect(&mut self, k: usize) -> Result<(Arc<Conn>, String), ToolError> {
        let dir = self.dir.clone();
        let app = &mut self.apps[k];
        if let Some(c) = &app.conn
            && !c.is_closed()
        {
            return Ok((c.clone(), app.label()));
        }
        app.conn = None;
        app.reap();
        if let Some(ended) = &app.ended {
            return Err(format!(
                "{} {ended}. `smth_launch` starts it again; `smth_apps` lists what runs",
                app.label()
            ));
        }
        if let Ok(c) = Conn::open(&app.path) {
            eprintln!("gtk-smth-mcp: connected to {}", app.path.display());
            app.conn = Some(c.clone());
            return Ok((c, app.label()));
        }
        // An app this server started whose socket is closed: a killed app's socket
        // closes (and its main thread is a zombie) while its other threads still end,
        // and only then can it be waited for. A second at most, for how it ended.
        let soon = Instant::now() + Duration::from_secs(1);
        while app.child.is_some() && app.ended.is_none() && Instant::now() < soon {
            std::thread::sleep(Duration::from_millis(10));
            app.reap();
        }
        if let Some(ended) = &app.ended {
            return Err(format!(
                "{} {ended}. `smth_launch` starts it again; `smth_apps` lists what runs",
                app.label()
            ));
        }
        // Started again under the same app id: a new pid, a new socket.
        if let Picked::AppId(id) = &app.picked
            && let Some(f) = discover(&dir)
                .into_iter()
                .find(|f| f.hello.app_id.as_deref() == Some(id.as_str()))
            && let Ok(c) = Conn::open(&f.path)
        {
            eprintln!("gtk-smth-mcp: {id} runs again, on {}", f.path.display());
            app.path = f.path;
            app.hello = f.hello;
            app.conn = Some(c.clone());
            return Ok((c, app.label()));
        }
        Err(format!(
            "{} is gone (nothing listens on {} any more: it quit or crashed). \
             `smth_apps` lists what runs; `smth_launch` starts an app",
            app.label(),
            app.path.display()
        ))
    }

    /// The app `key` names among those attached, else among those running (attached
    /// then). `select`: it becomes the current app.
    fn find_or_attach(&mut self, key: &str, select: bool) -> Result<usize, ToolError> {
        let attached: Vec<usize> = (0..self.apps.len())
            .filter(|&k| self.apps[k].matches(key))
            .collect();
        // (An app attached by id that is gone and runs again: the live one wins.)
        let live: Vec<usize> = attached
            .iter()
            .copied()
            .filter(|&k| self.apps[k].ended.is_none())
            .collect();
        if live.len() == 1 || (live.is_empty() && attached.len() == 1) {
            let k = live.first().copied().unwrap_or(attached[0]);
            if select {
                self.current = Some(k);
            }
            return Ok(k);
        }
        // A socket anywhere (a launcher's own path), else those in the default directory.
        let found: Vec<Found> = if key.contains('/') {
            let path = PathBuf::from(key);
            match quick_hello(&path) {
                Some(hello) => vec![Found { path, hello }],
                None => {
                    return Err(format!(
                        "nothing answers on {key} (no such socket, or its app is gone)"
                    ));
                }
            }
        } else {
            discover(&self.dir)
                .into_iter()
                .filter(|f| matches_key(key, &f.path, &f.hello, None))
                .collect()
        };
        match found.len() {
            0 if live.len() > 1 => Err(format!("{key:?} names several apps; use a pid")),
            0 => Err(format!(
                "no running app matches {key:?} (an app id, pid or socket path). \
                 `smth_apps` lists them"
            )),
            1 => {
                let f = found.into_iter().next().unwrap();
                // Already attached under another path? (Matched by pid.)
                if let Some(k) = self.apps.iter().position(|a| a.path == f.path) {
                    if select {
                        self.current = Some(k);
                    }
                    return Ok(k);
                }
                let by_id = f.hello.app_id.as_deref() == Some(key)
                    || f.hello.app_id.as_deref().is_some_and(|id| {
                        id.rsplit('.')
                            .next()
                            .is_some_and(|l| l.eq_ignore_ascii_case(key))
                    });
                let picked = match (&f.hello.app_id, by_id) {
                    (Some(id), true) => Picked::AppId(id.clone()),
                    _ => Picked::Path,
                };
                Ok(self.add(f.path, f.hello, picked, None, Vec::new(), select))
            }
            _ => Err(format!(
                "{key:?} matches several running apps; use a pid or a path:\n{}",
                found.iter().map(found_line).collect::<Vec<_>>().join("\n")
            )),
        }
    }

    fn add(
        &mut self,
        path: PathBuf,
        hello: Hello,
        picked: Picked,
        child: Option<Child>,
        command: Vec<String>,
        select: bool,
    ) -> usize {
        // (A gone app of the same socket is replaced.)
        self.apps.retain(|a| a.path != path || a.child.is_some());
        self.apps.push(App {
            path,
            hello,
            picked,
            conn: None,
            child,
            command,
            ended: None,
            hidden: None,
        });
        let k = self.apps.len() - 1;
        if select || self.current.is_none() {
            self.current = Some(k);
        } else if let Some(c) = self.current
            && c >= self.apps.len()
        {
            self.current = None;
        }
        k
    }

    /// `smth_apps`: what runs, what is attached and which is current.
    pub fn list(&mut self, attach: Option<&str>, stop: Option<&str>) -> Result<String, ToolError> {
        let mut said = Vec::new();
        if let Some(key) = stop {
            said.push(self.stop(key)?);
        }
        if let Some(key) = attach {
            let k = self.find_or_attach(key, true)?;
            self.connect(k)?;
            said.push(format!("attached to {}", self.apps[k].label()));
        }
        for a in &mut self.apps {
            a.reap();
        }
        let found = discover(&self.dir);
        let mut lines = Vec::new();
        for f in &found {
            let k = self.apps.iter().position(|a| a.path == f.path);
            if let Some(k) = k {
                self.apps[k].hello = f.hello.clone();
            }
            let mark = if k.is_some() && k == self.current {
                "* "
            } else {
                "  "
            };
            let mut line = format!("{mark}{}", found_line(f));
            if let Some(k) = k {
                line.push_str(if self.apps[k].child.is_some() {
                    " (launched here)"
                } else {
                    " (attached)"
                });
                if let Some(h) = &self.apps[k].hidden {
                    line.push_str(&format!("\n    in a {}", h.line()));
                }
            }
            lines.push(line);
            for w in &f.hello.windows {
                lines.push(format!("    window {w}"));
            }
        }
        for (k, a) in self.apps.iter().enumerate() {
            if found.iter().any(|f| f.path == a.path) {
                continue;
            }
            let mark = if Some(k) == self.current { "* " } else { "  " };
            let how = a.ended.clone().unwrap_or_else(|| "gone".into());
            lines.push(format!("{mark}{} {} ({how})", a.label(), a.path.display()));
        }
        let mut out = said.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        if lines.is_empty() {
            out.push_str(&format!(
                "no app with the agent is running (looked in {}). {START_ONE}",
                self.dir.display()
            ));
        } else {
            out.push_str(&lines.join("\n"));
            out.push_str(
                "\n(* = current. Tools take `app`: an app id, its last part, a pid or a \
                 socket path)",
            );
        }
        Ok(out)
    }

    /// Stops an app this server launched.
    fn stop(&mut self, key: &str) -> Result<String, ToolError> {
        let Some(k) = self
            .apps
            .iter()
            .position(|a| a.child.is_some() && a.ended.is_none() && a.matches(key))
        else {
            return Err(format!(
                "no app this server launched matches {key:?} (only those can be stopped)"
            ));
        };
        let app = &mut self.apps[k];
        app.conn = None;
        app.kill();
        let label = app.label();
        self.apps.remove(k);
        self.current = match self.current {
            Some(c) if c == k => None,
            Some(c) if c > k => Some(c - 1),
            c => c,
        };
        Ok(format!("stopped {label}"))
    }

    /// `smth_launch`: starts `command` with the switch set to a fresh socket in the
    /// default directory (in a hidden session of its own with `hidden`), waits until it
    /// listens, and attaches (it becomes current).
    pub fn launch(
        &mut self,
        command: &[String],
        env: &[(String, String)],
        quiet: bool,
        timeout: Duration,
        hidden: Option<&hidden::Spec>,
    ) -> Result<String, ToolError> {
        let program_path = command.first().ok_or("`command` is empty")?;
        make_dir(&self.dir)?;
        self.launched += 1;
        let stem: String = program(program_path)
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = self.dir.join(format!(
            "{stem}-mcp{}-{}.sock",
            std::process::id(),
            self.launched
        ));
        let _ = std::fs::remove_file(&path);
        let (mut cmd, session) = match hidden {
            Some(spec) => {
                let (cmd, session) =
                    hidden::prepare(&self.dir, &self.launched.to_string(), spec, command)?;
                (cmd, Some(session))
            }
            None => {
                let mut cmd = Command::new(program_path);
                cmd.args(&command[1..]);
                (cmd, None)
            }
        };
        for (k, v) in env {
            cmd.env(k, v);
        }
        let switch = format!("{}{}", path.display(), if quiet { ",quiet" } else { "" });
        cmd.env("GTK_SMTH_AGENT", switch);
        // Nothing of the app's may reach this server's standard output (the protocol's):
        // what it prints goes to standard error, with this server's own logs.
        let out = std::io::stderr()
            .as_fd()
            .try_clone_to_owned()
            .map_err(|e| format!("can't pass on standard error: {e}"))?;
        cmd.stdin(Stdio::null()).stdout(Stdio::from(out));
        let child = match spawn(cmd) {
            Ok(c) => c,
            Err(e) => {
                if let Some(h) = &session {
                    h.clean_up();
                }
                return Err(format!("can't start {program_path:?}: {e}"));
            }
        };
        eprintln!(
            "gtk-smth-mcp: launched {program_path} (pid {}{}), socket {}",
            child.id(),
            session
                .as_ref()
                .map_or(String::new(), |h| format!(", in hidden session {}", h.name)),
            path.display()
        );
        // (Kept as an app from here on, so a failure below stops it the one way.)
        let mut starting = App {
            path: path.clone(),
            hello: Hello::default(),
            picked: Picked::Launched,
            conn: None,
            child: Some(child),
            command: command.to_vec(),
            ended: None,
            hidden: session,
        };
        let start = Instant::now();
        let conn = loop {
            starting.reap();
            if let Some(how) = &starting.ended {
                let why = match &starting.hidden {
                    // (The core says why the session didn't come up on standard error.)
                    Some(_) if how.ends_with("status 125") => {
                        "its hidden session didn't come up (the reason is in the server's \
                         log, standard error)"
                            .to_string()
                    }
                    _ => format!(
                        "{program_path} {how} before it listened. Only debug builds of \
                         gtk-smth apps that call `gtk_smth_agent::start()` open the socket"
                    ),
                };
                let _ = std::fs::remove_file(&path);
                return Err(why);
            }
            if let Ok(c) = Conn::open(&path) {
                break c;
            }
            if start.elapsed() > timeout {
                starting.kill();
                return Err(format!(
                    "{program_path} didn't open its socket in {} s (stopped it). Only \
                     debug builds of gtk-smth apps that call `gtk_smth_agent::start()` \
                     open one; a release build never does",
                    timeout.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let hello = conn
            .call(json!({"cmd": "hello"}), Duration::from_secs(10))
            .map(|r| Hello::from(&r))
            .unwrap_or_default();
        let session = starting.hidden.take();
        let k = self.add(
            path.clone(),
            hello,
            Picked::Launched,
            starting.child.take(),
            command.to_vec(),
            true,
        );
        self.apps[k].conn = Some(conn);
        self.apps[k].hidden = session;
        let a = &self.apps[k];
        let mut text = format!(
            "launched and attached: {} on {} (current app; it is stopped when this server \
             ends, or with `smth_apps` `stop`)",
            a.label(),
            a.path.display()
        );
        if let Some(h) = &a.hidden {
            text.push_str(&format!(
                "\nin a {}: invisible, real input (real=true) goes to its own pointer, \
                 keyboard and touchscreen with no dialog; it ends with the app",
                h.line()
            ));
        }
        if a.hello.windows.is_empty() {
            text.push_str("\nno window shown yet: `smth_wait` waits until one has settled");
        }
        for w in &a.hello.windows {
            text.push_str(&format!("\nwindow {w}"));
        }
        Ok(text)
    }

    /// Marks the app a call went to after the connection closed under it, and says how
    /// it ended if this server started it.
    pub fn closed(&mut self, conn: &Arc<Conn>) -> String {
        let Some(app) = self
            .apps
            .iter_mut()
            .find(|a| a.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn)))
        else {
            return "the app closed the connection".into();
        };
        app.conn = None;
        // (Its exit status may come a moment after the socket closed.)
        if app.child.is_some() {
            let until = Instant::now() + Duration::from_millis(500);
            while app.ended.is_none() && Instant::now() < until {
                app.reap();
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        match &app.ended {
            Some(how) => format!("{} {how}", app.label()),
            None => format!("{} closed the connection (it quit or crashed)", app.label()),
        }
    }

    /// Stops the apps this server launched (on exit): all are told at once, then each
    /// is waited for.
    pub fn stop_launched(&mut self) {
        for a in &mut self.apps {
            a.conn = None;
            if let Some(child) = &mut a.child
                && matches!(child.try_wait(), Ok(None))
            {
                match &a.hidden {
                    Some(_) => hidden::terminate(child.id()),
                    None => {
                        let _ = child.kill();
                    }
                }
            }
        }
        for a in &mut self.apps {
            a.finish();
        }
    }

    /// Notes the apps this server started that have ended, so none stays a zombie and
    /// what is left of a hidden session is removed at once.
    pub fn reap_all(&mut self) {
        for a in &mut self.apps {
            a.reap();
        }
    }

    /// Attaches at start (`--socket`, `--app`).
    pub fn attach_at_start(&mut self, key: &str) -> Result<String, ToolError> {
        let k = self.find_or_attach(key, true)?;
        self.connect(k)?;
        Ok(self.apps[k].label())
    }
}

fn found_line(f: &Found) -> String {
    format!(
        "{} pid {} {}{}{}",
        f.hello.app_id.as_deref().unwrap_or("(no app id)"),
        f.hello.pid.map_or("?".into(), |p| p.to_string()),
        f.path.display(),
        f.hello
            .session
            .as_deref()
            .map_or(String::new(), |s| format!(" · session {s}")),
        f.hello
            .real
            .as_deref()
            .map_or(String::new(), |r| format!(" · real input: {r}"))
    )
}

/// The default directory, made as the agent makes it (0700) or checked as it checks it.
pub fn make_dir(dir: &Path) -> Result<(), ToolError> {
    match std::fs::metadata(dir) {
        Ok(m) => {
            // SAFETY: getuid() can't fail and touches no memory.
            let uid = unsafe { getuid() };
            if !m.is_dir() || m.uid() != uid || m.mode() & 0o077 != 0 {
                return Err(format!(
                    "{} isn't a directory of this user's with mode 0700",
                    dir.display()
                ));
            }
            Ok(())
        }
        Err(_) => std::fs::DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .map_err(|e| format!("can't make {}: {e}", dir.display())),
    }
}

/// Starts a launched app from one thread that lives as long as this server, with
/// `PR_SET_PDEATHSIG`, so the app ends with this server even when the server is killed
/// rather than told to stop by its standard input closing. (The signal follows the
/// thread that forked, not the process: the calls run on threads that come and go.)
fn spawn(mut cmd: Command) -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    type Job = (Command, Sender<std::io::Result<Child>>);
    static SPAWNER: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    // SAFETY: the closure runs in the child between fork and exec and only calls prctl,
    // which is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            prctl(PR_SET_PDEATHSIG, SIGTERM as c_ulong);
            Ok(())
        });
    }
    let spawner = SPAWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            for (mut cmd, back) in rx {
                let _ = back.send(cmd.spawn());
            }
        });
        Mutex::new(tx)
    });
    let (back, result) = mpsc::channel();
    let gone = || std::io::Error::other("the launcher thread is gone");
    spawner
        .lock()
        .unwrap()
        .send((cmd, back))
        .map_err(|_| gone())?;
    result.recv().map_err(|_| gone())?
}

/// Makes this process get SIGTERM when the thread that started it ends (before
/// `exec`ing a hidden session in its place: `--run-hidden`).
pub fn end_with_parent() {
    // SAFETY: prctl with these arguments touches no memory.
    unsafe {
        prctl(PR_SET_PDEATHSIG, SIGTERM as c_ulong);
    }
}

const PR_SET_PDEATHSIG: c_int = 1;
const SIGTERM: c_int = 15;

unsafe extern "C" {
    fn getuid() -> u32;
    fn prctl(option: c_int, ...) -> c_int;
    fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
    #[link_name = "connect"]
    fn connect_c(fd: c_int, addr: *const SockaddrUn, len: u32) -> c_int;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    unsafe extern "C" {
        fn listen(fd: c_int, backlog: c_int) -> c_int;
    }

    #[test]
    fn a_socket_that_never_accepts_holds_nothing_up() {
        let dir = std::env::temp_dir().join(format!("gtk-smth-mcp-apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("busy.sock");
        // A process that listens and never accepts, its backlog full.
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        // SAFETY: a plain system call on a descriptor the listener owns.
        assert_eq!(unsafe { listen(listener.as_raw_fd(), 0) }, 0);
        let mut waiting = Vec::new();
        loop {
            match connect(&path, Duration::ZERO) {
                Ok(s) => waiting.push(s),
                Err(e) => {
                    assert_eq!(e.kind(), std::io::ErrorKind::TimedOut, "{e}");
                    break;
                }
            }
            assert!(waiting.len() < 64, "the backlog never fills");
        }
        // Discovery and attaching give up soon (in a thread: before, they never ended).
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            let hello = quick_hello(&p).is_some();
            let open = Conn::open(&p).is_ok();
            let _ = tx.send((hello, open, start.elapsed()));
        });
        let result = rx.recv_timeout(Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&dir);
        let (hello, open, took) = result.expect("discovery hangs on a socket that never accepts");
        assert!(!hello && !open && took < Duration::from_secs(3), "{took:?}");
        drop((listener, waiting));
    }

    /// An app that accepts the connection but never reads it (its main loop hangs): a
    /// call fills the socket's buffer, then gives up after the write timeout, and the
    /// connection is closed. Before, the write waited for good, and so did every other
    /// call to that app (they wait for the writer).
    #[test]
    fn an_app_that_never_reads_holds_nothing_up() {
        let dir = std::env::temp_dir().join(format!("gtk-smth-mcp-reads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("stuck.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        // Accepted, then never read (kept open until the end).
        let accepted = std::thread::spawn(move || listener.accept().map(|(s, _)| (s, listener)));
        let conn = Conn::open_with(&path, Duration::from_millis(300)).unwrap();
        let held = accepted.join().unwrap().unwrap();
        let (tx, rx) = mpsc::channel();
        let c = conn.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            // Far more than the socket's buffer: the write fills it and waits.
            let big = "x".repeat(16 << 20);
            let first = c.call(json!({"cmd": "act", "text": big}), Duration::from_secs(30));
            let second = c.call(json!({"cmd": "hello"}), Duration::from_secs(30));
            let _ = tx.send((first, second, start.elapsed()));
        });
        let result = rx.recv_timeout(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
        let (first, second, took) = result.expect("a call to an app that never reads hangs");
        assert!(matches!(first, Err(CallError::NotReading(t)) if t == Duration::from_millis(300)), "{first:?}");
        assert!(matches!(second, Err(CallError::Closed)), "{second:?}");
        assert!(conn.is_closed());
        assert!(took < Duration::from_secs(3), "{took:?}");
        drop(held);
    }

    #[test]
    fn connecting_to_what_isnt_there() {
        let e = connect(
            Path::new("/nonexistent/gtk-smth.sock"),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        let long = PathBuf::from(format!("/{}", "x".repeat(200)));
        assert_eq!(
            connect(&long, Duration::ZERO).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
}
