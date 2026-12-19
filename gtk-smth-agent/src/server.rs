//! The switch, and the socket: a Unix socket served by `gio::SocketService` on the GTK
//! main loop (no thread, no async runtime), one JSON request per line, one reply per
//! line.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk::{gio, glib, prelude::*};
use serde_json::{Value, json};

use crate::commands;

/// What `GTK_SMTH_AGENT` says.
#[derive(Debug, PartialEq)]
struct Switch {
    /// The socket's path (`None`: the default one).
    path: Option<PathBuf>,
    quiet: bool,
    /// How real input goes (`real=auto|mutter|portal|off`).
    real: crate::real::Mode,
}

impl Switch {
    fn parse(value: &str) -> Result<Option<Switch>, String> {
        let mut parts = value.split(',');
        let first = parts.next().unwrap_or("").trim();
        let path = match first {
            "" | "0" => return Ok(None),
            "1" => None,
            p if p.starts_with('/') => Some(PathBuf::from(p)),
            p => return Err(format!("{p:?} is neither 1 nor an absolute path")),
        };
        let mut switch = Switch {
            path,
            quiet: false,
            real: crate::real::Mode::Auto,
        };
        for option in parts {
            match option.trim() {
                "quiet" => switch.quiet = true,
                "" => {}
                o if o.starts_with("real=") => {
                    switch.real = crate::real::Mode::parse(&o[5..]).ok_or_else(|| {
                        format!("unknown {o:?} (real=auto, real=mutter, real=portal or real=off)")
                    })?;
                }
                o => return Err(format!("unknown option {o:?} (known: quiet, real=…)")),
            }
        }
        Ok(Some(switch))
    }
}

thread_local! {
    static SERVICE: RefCell<Option<(gio::SocketService, PathBuf)>> = const { RefCell::new(None) };
}

/// Reads the switch and, if it is on, starts the server once the main loop runs.
pub fn start() {
    let Some(value) = std::env::var_os("GTK_SMTH_AGENT") else {
        return;
    };
    let switch = match Switch::parse(&value.to_string_lossy()) {
        Ok(Some(s)) => s,
        Ok(None) => return,
        Err(e) => {
            eprintln!("gtk-smth-agent: GTK_SMTH_AGENT: {e}; staying off");
            return;
        }
    };
    if SERVICE.with_borrow(|s| s.is_some()) {
        return;
    }
    let context = glib::MainContext::default();
    let Ok(_owner) = context.acquire() else {
        eprintln!("gtk-smth-agent: start() must be called on the thread GTK runs on; staying off");
        return;
    };
    glib::idle_add_local_once(move || begin(switch));
}

/// Starts once GTK is up (an app calls `start()` before `run`).
fn begin(switch: Switch) {
    if !gtk::is_initialized_main_thread() {
        glib::timeout_add_local_once(Duration::from_millis(20), move || begin(switch));
        return;
    }
    crate::real::set_mode(switch.real);
    if switch.quiet
        && let Some(settings) = gtk::Settings::default()
    {
        settings.set_gtk_cursor_blink(false);
    }
    let path = match switch.path {
        Some(p) => p,
        None => match default_path() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("gtk-smth-agent: {e}; staying off");
                return;
            }
        },
    };
    match listen(&path) {
        Ok(service) => {
            eprintln!("gtk-smth-agent: listening on {}", path.display());
            SERVICE.with_borrow_mut(|s| *s = Some((service, path.clone())));
        }
        Err(e) => {
            eprintln!(
                "gtk-smth-agent: can't listen on {}: {e}; staying off",
                path.display()
            );
            return;
        }
    }
    // The socket goes when the app shuts down. (One left by a process that was killed is
    // cleared by the next agent that starts: see `default_path`.)
    if let Some(app) = gio::Application::default() {
        app.connect_shutdown(|_| stop());
    }
    // Watch every window's paints from the start, so `settled` knows when each last drew.
    let watch = |model: &gio::ListModel, from: u32, n: u32| {
        for k in from..from + n {
            if let Some(w) = model.item(k).and_downcast::<gtk::Window>() {
                crate::settle::hook(&w);
            }
        }
    };
    let toplevels = gtk::Window::toplevels();
    watch(&toplevels, 0, toplevels.n_items());
    toplevels.connect_items_changed(move |model, position, _, added| watch(model, position, added));
}

/// Stops listening and takes the socket away.
fn stop() {
    if let Some((service, path)) = SERVICE.with_borrow_mut(|s| s.take()) {
        service.stop();
        service.close();
        let _ = std::fs::remove_file(path);
    }
}

/// `$XDG_RUNTIME_DIR/gtk-smth-agent/<app id or program>-<pid>.sock`, the directory made
/// (0700) or checked (ours, no access for others).
fn default_path() -> Result<PathBuf, String> {
    let runtime = glib::user_runtime_dir();
    let dir = runtime.join("gtk-smth-agent");
    match std::fs::metadata(&dir) {
        Ok(m) => {
            let uid = gio::Credentials::new()
                .unix_user()
                .map_err(|e| e.to_string())?;
            if !m.is_dir() || m.uid() != uid || m.mode() & 0o077 != 0 {
                return Err(format!(
                    "{} isn't a directory of this user's with mode 0700",
                    dir.display()
                ));
            }
        }
        Err(_) => std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| format!("can't make {}: {e}", dir.display()))?,
    }
    // Sockets of processes that are gone (killed before they could take theirs away).
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|e| e == "sock") && probe(&p) == Probe::Stale {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    let name = gio::Application::default()
        .and_then(|a| a.application_id())
        .map(|s| s.to_string())
        .or_else(|| glib::prgname().map(|s| s.to_string()))
        .unwrap_or_else(|| "app".into());
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    Ok(dir.join(format!("{name}-{}.sock", std::process::id())))
}

/// What is at a socket's path.
#[derive(Debug, PartialEq)]
enum Probe {
    /// Nothing.
    Free,
    /// A socket nobody listens on any more: its process is gone.
    Stale,
    /// A socket a process listens on (it took the connection, or its backlog is full).
    Live,
    /// Something else (a file, a directory, a link), or a socket that can't be tried:
    /// never removed.
    Other(String),
}

/// What is at `path`, without blocking: the connection is tried without waiting, so a
/// socket whose owner doesn't accept (its backlog full) can't hold up the app's start.
fn probe(path: &std::path::Path) -> Probe {
    use std::os::unix::fs::FileTypeExt;
    let kind = match std::fs::symlink_metadata(path) {
        Ok(m) => m.file_type(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Probe::Free,
        Err(e) => return Probe::Other(e.to_string()),
    };
    if !kind.is_socket() {
        return Probe::Other("it isn't a socket".into());
    }
    let socket = match gio::Socket::new(
        gio::SocketFamily::Unix,
        gio::SocketType::Stream,
        gio::SocketProtocol::Default,
    ) {
        Ok(s) => s,
        Err(e) => return Probe::Other(e.to_string()),
    };
    socket.set_blocking(false);
    let result = SocketExt::connect(
        &socket,
        &gio::UnixSocketAddress::new(path),
        gio::Cancellable::NONE,
    );
    let _ = socket.close();
    match result {
        Ok(()) => Probe::Live,
        // (Connecting would wait: someone listens and hasn't accepted yet.)
        Err(e)
            if e.matches(gio::IOErrorEnum::Pending) || e.matches(gio::IOErrorEnum::WouldBlock) =>
        {
            Probe::Live
        }
        Err(e) if e.matches(gio::IOErrorEnum::ConnectionRefused) => Probe::Stale,
        Err(e) if e.matches(gio::IOErrorEnum::NotFound) => Probe::Free,
        Err(e) => Probe::Other(e.to_string()),
    }
}

fn listen(path: &PathBuf) -> Result<gio::SocketService, String> {
    // A socket left by a process that is gone is taken over; a live one is not, and
    // nothing that isn't a socket is ever replaced.
    match probe(path) {
        Probe::Free => {}
        Probe::Stale => std::fs::remove_file(path).map_err(|e| e.to_string())?,
        Probe::Live => return Err("another process is listening there".into()),
        Probe::Other(why) => return Err(format!("something is there and {why}; not replacing it")),
    }
    let service = gio::SocketService::new();
    service
        .add_address(
            &gio::UnixSocketAddress::new(path),
            gio::SocketType::Stream,
            gio::SocketProtocol::Default,
            None::<&glib::Object>,
        )
        .map_err(|e| e.to_string())?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| e.to_string())?;
    service.connect_incoming(|_, connection, _| {
        serve(connection);
        true
    });
    service.start();
    Ok(service)
}

/// Replies go out in order, one write at a time, without blocking the main loop.
/// The priority requests are read, run and answered at: below GTK's layout and redraw
/// (`GDK_PRIORITY_REDRAW` is 120), so a client that sends request after request (a test
/// polling `motion`) never holds back a frame. At `DEFAULT` it did: GLib runs only the
/// highest priority that is ready, and the next request was always ready before the
/// frame's paint, so the frames of a flight's start came hundreds of milliseconds late.
const REQUESTS: glib::Priority = glib::Priority::DEFAULT_IDLE;

struct Writer {
    connection: gio::SocketConnection,
    queue: RefCell<VecDeque<Vec<u8>>>,
    busy: Cell<bool>,
}

impl Writer {
    fn send(self: &Rc<Self>, reply: Value) {
        let mut line = serde_json::to_vec(&reply).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
        line.push(b'\n');
        self.queue.borrow_mut().push_back(line);
        self.pump();
    }

    fn pump(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let Some(line) = self.queue.borrow_mut().pop_front() else {
            return;
        };
        self.busy.set(true);
        let this = self.clone();
        self.connection.output_stream().write_all_async(
            line,
            REQUESTS,
            gio::Cancellable::NONE,
            move |result| {
                this.busy.set(false);
                if result.is_ok() {
                    this.pump();
                } else {
                    this.queue.borrow_mut().clear();
                }
            },
        );
    }
}

fn serve(connection: &gio::SocketConnection) {
    // Only processes of this user (SO_PEERCRED).
    let ours = gio::Credentials::new().unix_user().ok();
    let peer = connection
        .socket()
        .credentials()
        .ok()
        .and_then(|c| c.unix_user().ok());
    if ours.is_none() || peer != ours {
        let _ = connection.close(gio::Cancellable::NONE);
        return;
    }
    crate::picture::warm_up();
    let writer = Rc::new(Writer {
        connection: connection.clone(),
        queue: RefCell::default(),
        busy: Cell::new(false),
    });
    let input = gio::DataInputStream::new(&connection.input_stream());
    // (Cleared when the client goes: the waits it started stop.)
    let connected = Rc::new(Cell::new(true));
    glib::MainContext::default().spawn_local_with_priority(REQUESTS, async move {
        loop {
            let line = match input.read_line_utf8_future(REQUESTS).await {
                Ok(Some(line)) => line,
                _ => break,
            };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let request: Value = match serde_json::from_str(line) {
                Ok(v @ Value::Object(_)) => v,
                Ok(_) | Err(_) => {
                    writer.send(commands::bad_request("each line is one JSON object").to_json());
                    continue;
                }
            };
            let id = request.get("id").cloned().unwrap_or(Value::Null);
            let w = writer.clone();
            commands::for_client(Some(&connected), || {
                commands::dispatch(
                    &request,
                    Box::new(move |result| {
                        let mut reply = match result {
                            Ok(mut o) => {
                                o.insert("ok".into(), json!(true));
                                Value::Object(o)
                            }
                            Err(e) => e.to_json(),
                        };
                        if let Value::Object(o) = &mut reply {
                            o.insert("id".into(), id);
                        }
                        w.send(reply);
                    }),
                )
            });
        }
        connected.set(false);
        let _ = writer.connection.close_future(REQUESTS).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch() {
        assert_eq!(Switch::parse(""), Ok(None));
        assert_eq!(Switch::parse("0"), Ok(None));
        assert_eq!(
            Switch::parse("1"),
            Ok(Some(Switch {
                path: None,
                quiet: false,
                real: crate::real::Mode::Auto,
            }))
        );
        assert_eq!(
            Switch::parse("1,quiet"),
            Ok(Some(Switch {
                path: None,
                quiet: true,
                real: crate::real::Mode::Auto,
            }))
        );
        assert_eq!(
            Switch::parse("/tmp/x.sock,quiet"),
            Ok(Some(Switch {
                path: Some("/tmp/x.sock".into()),
                quiet: true,
                real: crate::real::Mode::Auto,
            }))
        );
        assert_eq!(
            Switch::parse("/tmp/x.sock,real=portal"),
            Ok(Some(Switch {
                path: Some("/tmp/x.sock".into()),
                quiet: false,
                real: crate::real::Mode::Portal,
            }))
        );
        assert!(Switch::parse("1,real=uinput").is_err());
        assert!(Switch::parse("yes").is_err());
        assert!(Switch::parse("1,loud").is_err());
    }

    /// A directory of its own under the temporary one, removed at the end.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let d = std::env::temp_dir().join(format!(
                "gtk-smth-agent-server-{}-{tag}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_a_stale_socket_is_replaced() {
        let dir = Dir::new("replace");
        // A file given as the path is left as it is.
        let file = dir.0.join("notes.txt");
        std::fs::write(&file, "mine").unwrap();
        let e = listen(&file).err().expect("refused");
        assert!(e.contains("isn't a socket"), "{e}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
        // So is a directory, and a link to the file.
        let sub = dir.0.join("sub.sock");
        std::fs::create_dir(&sub).unwrap();
        assert!(listen(&sub).is_err() && sub.is_dir());
        let link = dir.0.join("link.sock");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(listen(&link).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
        // A socket nobody listens on is taken over; a live one is not.
        let stale = dir.0.join("stale.sock");
        drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
        assert_eq!(probe(&stale), Probe::Stale);
        let service = listen(&stale).expect("taken over");
        service.stop();
        service.close();
        let live = dir.0.join("live.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&live).unwrap();
        assert_eq!(probe(&live), Probe::Live);
        assert!(listen(&live).is_err());
        assert_eq!(probe(&dir.0.join("none.sock")), Probe::Free);
    }

    #[test]
    fn a_socket_that_never_accepts_holds_nothing_up() {
        let dir = Dir::new("backlog");
        let path = dir.0.join("busy.sock");
        // A process that listens and never accepts, its backlog full.
        let socket = gio::Socket::new(
            gio::SocketFamily::Unix,
            gio::SocketType::Stream,
            gio::SocketProtocol::Default,
        )
        .unwrap();
        socket.set_listen_backlog(1);
        socket
            .bind(&gio::UnixSocketAddress::new(&path), false)
            .unwrap();
        socket.listen().unwrap();
        let mut waiting = Vec::new();
        loop {
            let c = gio::Socket::new(
                gio::SocketFamily::Unix,
                gio::SocketType::Stream,
                gio::SocketProtocol::Default,
            )
            .unwrap();
            c.set_blocking(false);
            let full = SocketExt::connect(
                &c,
                &gio::UnixSocketAddress::new(&path),
                gio::Cancellable::NONE,
            )
            .is_err();
            waiting.push(c);
            if full {
                break;
            }
            assert!(waiting.len() < 64, "the backlog never fills");
        }
        let start = std::time::Instant::now();
        assert_eq!(probe(&path), Probe::Live);
        assert!(listen(&path).is_err());
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "{:?}",
            start.elapsed()
        );
        assert!(path.exists());
    }
}
