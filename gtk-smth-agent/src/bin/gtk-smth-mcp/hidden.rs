//! Hidden sessions: a program started in a private, invisible GNOME session of its own,
//! where real input reaches it through Mutter's remote desktop with no dialog and never
//! touches the owner's pointer, keyboard or focus.
//!
//! A session is `session.sh` (the core `demos/scripts/headless.sh` runs too) with a
//! D-Bus session bus of its own, a headless GNOME Shell in its unsafe mode with a virtual
//! monitor, and the program. Everything of it lives in one directory,
//! `$XDG_RUNTIME_DIR/gtk-smth-agent/hidden-<server pid>-<n>/` (mode 0700): the bus's
//! socket, the shell's logs, and the session's own configuration, data, cache, state and
//! runtime directories (`XDG_*`). So the services its bus starts (Evolution's data
//! server, the keyring, gvfs's metadata, the document portal's file system, the shell's
//! crash guard) never work on the owner's files; only PipeWire is the owner's
//! (`PIPEWIRE_RUNTIME_DIR`), for the screen casts, and the owner's fonts, icons and
//! themes are linked in. The session ends when
//! the program ends, when it is stopped (SIGTERM to the session), and when the process
//! that started it dies (`PR_SET_PDEATHSIG`): the shell and the bus are stopped, every
//! process that still has the session's mark in its environment is stopped, and the
//! directory is removed.
//!
//! The look is the owner's: the owner's values of the settings GTK and libadwaita draw
//! with (`SEEDED`: fonts, theme, color scheme, accent color, text scale, contrast, the
//! title bar's buttons) are read with `dconf dump` (read only) into the session's own
//! settings file (`GSETTINGS_BACKEND=keyfile` in its private configuration directory),
//! which every process of the session reads, the settings portal included. Nothing is
//! ever written to the owner's settings.

use std::fmt::Write as _;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The core, run with `sh -c`.
pub const CORE: &str = include_str!("session.sh");

/// The owner's settings a session starts with: those GTK and libadwaita draw with.
pub const SEEDED: [&str; 4] = [
    "/org/gnome/desktop/interface/",
    "/org/gnome/desktop/a11y/interface/",
    "/org/gnome/desktop/wm/preferences/",
    "/org/gtk/gtk4/settings/",
];

/// The viewer, if none is named by `GTK_SMTH_MDK`.
const MDK: &str = "/usr/libexec/mutter-devkit";

/// What a session looks like.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    /// The monitor's size in logical pixels.
    pub size: (u32, u32),
    /// The monitor's scale.
    pub scale: f64,
    /// Shown in a viewer window on the owner's desktop (`mutter-devkit`); the viewer's
    /// window then gives the session its monitor (size and scale).
    pub view: bool,
}

impl Default for Spec {
    fn default() -> Spec {
        Spec {
            size: (1280, 800),
            scale: 1.0,
            view: false,
        }
    }
}

/// `WIDTHxHEIGHT` (`x` or `×`).
pub fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let bad = || format!("a size is WIDTHxHEIGHT in logical pixels, like 1280x800, not {s:?}");
    let (w, h) = s.split_once(['x', '×']).ok_or_else(bad)?;
    let w: u32 = w.trim().parse().map_err(|_| bad())?;
    let h: u32 = h.trim().parse().map_err(|_| bad())?;
    if !(320..=8192).contains(&w) || !(240..=8192).contains(&h) {
        return Err(format!("{w}x{h} is out of range (320x240 to 8192x8192)"));
    }
    Ok((w, h))
}

pub fn check_scale(scale: f64) -> Result<f64, String> {
    if !(1.0..=4.0).contains(&scale) {
        return Err(format!("`scale` is between 1 and 4, not {scale}"));
    }
    Ok(scale)
}

impl Spec {
    /// The monitor's mode in physical pixels.
    pub fn physical(&self) -> (u32, u32) {
        (
            (self.size.0 as f64 * self.scale).round() as u32,
            (self.size.1 as f64 * self.scale).round() as u32,
        )
    }

    /// `1280×800 at scale 2`, `in a viewer`.
    pub fn describe(&self) -> String {
        if self.view {
            "shown in a viewer window".into()
        } else {
            format!("{}×{} at scale {}", self.size.0, self.size.1, self.scale)
        }
    }
}

/// A session made for one program.
#[derive(Clone, Debug)]
pub struct Session {
    /// The Wayland display's name, and the mark every process of the session carries
    /// (`SMTH_HEADLESS_NAME`).
    pub name: String,
    pub dir: PathBuf,
    pub spec: Spec,
    /// How many of the owner's settings it started with.
    pub seeded: usize,
}

impl Session {
    /// A line for `smth_apps` and `smth_launch`.
    pub fn line(&self) -> String {
        format!(
            "hidden session {} ({}; the owner's look: {} settings)",
            self.name,
            self.spec.describe(),
            self.seeded
        )
    }

    /// Removes what is left of the session once it has ended: its directory (the core
    /// removes it itself; this is for a session that was killed), and any process still
    /// marked with its name.
    pub fn clean_up(&self) {
        let left = marked(&self.name);
        for &pid in &left {
            // SAFETY: kill() touches no memory.
            unsafe { kill(pid, SIGKILL) };
        }
        unmount_inside(&self.dir);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
}

/// The processes of this user marked with `name` (`SMTH_HEADLESS_NAME=name` in their
/// environment), this one left out.
pub fn marked(name: &str) -> Vec<i32> {
    let mark = format!("SMTH_HEADLESS_NAME={name}");
    let me = std::process::id() as i32;
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
        .filter(|&pid| pid != me)
        .filter(|pid| {
            std::fs::read(format!("/proc/{pid}/environ"))
                .is_ok_and(|env| env.split(|&b| b == 0).any(|v| v == mark.as_bytes()))
        })
        .collect()
}

/// Whether `key`, given in `smth_launch`'s `env`, would undo the session's isolation:
/// its bus, its displays, its settings, its directories or the session core's own
/// variables (`SMTH_HEADLESS_TMP` names the directory removed at the end). These are
/// refused rather than applied first: the core and every process of the session inherit
/// what the session doesn't set itself (`HOME`, `DBUS_SYSTEM_BUS_ADDRESS`), so applying
/// them first would still let some through.
pub fn breaks_isolation(key: &str) -> bool {
    const PREFIXES: [&str; 4] = ["SMTH_HEADLESS_", "XDG_", "DBUS_", "GSETTINGS_"];
    const NAMES: [&str; 11] = [
        "HOME",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "WAYLAND_SOCKET",
        "XAUTHORITY",
        "AT_SPI_BUS_ADDRESS",
        "DCONF_PROFILE",
        "PIPEWIRE_RUNTIME_DIR",
        "GDK_BACKEND",
        "SMTH_TEST_SESSION",
        "GTK_SMTH_AGENT",
    ];
    PREFIXES.iter().any(|p| key.starts_with(p)) || NAMES.contains(&key)
}

/// Makes the session's directory and the command that runs `command` in a new session.
/// `tag` makes the name unique within this process.
pub fn prepare(
    base: &Path,
    tag: &str,
    spec: &Spec,
    command: &[String],
) -> Result<(Command, Session), String> {
    if command.is_empty() {
        return Err("no program to run".into());
    }
    runtime_dir().ok_or("a hidden session needs XDG_RUNTIME_DIR")?;
    let name = format!("smth-hidden-{}-{tag}", std::process::id());
    let dir = base.join(format!("hidden-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)
        .map_err(|e| format!("can't make {}: {e}", dir.display()))?;
    let session = Session {
        name: name.clone(),
        dir: dir.clone(),
        spec: spec.clone(),
        seeded: 0,
    };
    match fill(&session, spec) {
        Ok((mut cmd, seeded)) => {
            cmd.arg("-c")
                .arg(CORE)
                .arg("gtk-smth-session")
                .args(command);
            Ok((cmd, Session { seeded, ..session }))
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

/// The session's configuration (settings, monitor, the owner's GTK files) and its
/// environment.
fn fill(session: &Session, spec: &Spec) -> Result<(Command, usize), String> {
    let config = session.dir.join("config");
    let settings = config.join("glib-2.0/settings");
    std::fs::create_dir_all(&settings)
        .map_err(|e| format!("can't make {}: {e}", settings.display()))?;
    let (keyfile, seeded) = owner_settings();
    std::fs::write(settings.join("keyfile"), keyfile)
        .map_err(|e| format!("can't write the session's settings: {e}"))?;
    let owner_config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    if let Some(owner) = owner_config {
        for file in ["gtk-4.0/settings.ini", "gtk-4.0/gtk.css"] {
            copy(&owner.join(file), &config.join(file));
        }
        copy_tree(&owner.join("fontconfig"), &config.join("fontconfig"), 3);
    }
    let owner_rt = runtime_dir().ok_or("a hidden session needs XDG_RUNTIME_DIR")?;
    let owner_data = std::env::var_os("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let [data, cache, state, run] = ["data", "cache", "state", "run"].map(|d| session.dir.join(d));
    for d in [&data, &cache, &state, &run] {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(d)
            .map_err(|e| format!("can't make {}: {e}", d.display()))?;
    }
    // (The owner's own fonts, icons and themes, for the look: read where they are.)
    if let Some(owner) = &owner_data {
        for d in ["fonts", "icons", "themes"] {
            if owner.join(d).is_dir() {
                let _ = std::os::unix::fs::symlink(owner.join(d), data.join(d));
            }
        }
    }
    let mut cmd = Command::new("sh");
    if spec.view {
        let viewer = std::env::var_os("GTK_SMTH_MDK")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(MDK));
        if !viewer.is_file() {
            return Err(format!(
                "the viewer, {}, isn't installed (it is GNOME's Mutter development kit: \
                 the package mutter-dev-bin on Debian and Ubuntu; GTK_SMTH_MDK names \
                 another path)",
                viewer.display()
            ));
        }
        let display = std::env::var("WAYLAND_DISPLAY")
            .ok()
            .filter(|d| !d.is_empty())
            .ok_or("`view` shows the session on this desktop's Wayland display, and there is none (WAYLAND_DISPLAY)")?;
        // (By its path: the session's runtime directory is another.)
        let display = if display.starts_with('/') {
            PathBuf::from(display)
        } else {
            owner_rt.join(display)
        };
        cmd.env("SMTH_HEADLESS_VIEW", viewer)
            .env("SMTH_HEADLESS_VIEW_DISPLAY", display)
            .env("SMTH_HEADLESS_SIZE", "");
    } else {
        let (w, h) = spec.physical();
        std::fs::write(config.join("monitors.xml"), monitors_xml(w, h, spec.scale))
            .map_err(|e| format!("can't write the session's monitor: {e}"))?;
        cmd.env("SMTH_HEADLESS_SIZE", format!("{w}x{h}"))
            .env_remove("SMTH_HEADLESS_VIEW")
            .env_remove("SMTH_HEADLESS_VIEW_DISPLAY");
    }
    // Nothing of the session this server runs in: not its displays, its bus, its
    // settings or its activation tokens.
    for k in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "WAYLAND_SOCKET",
        "XAUTHORITY",
        "DBUS_SESSION_BUS_ADDRESS",
        "DBUS_STARTER_ADDRESS",
        "DBUS_STARTER_BUS_TYPE",
        "AT_SPI_BUS_ADDRESS",
        "DCONF_PROFILE",
        "XDG_ACTIVATION_TOKEN",
        "DESKTOP_STARTUP_ID",
        "GNOME_SETUP_DISPLAY",
        "SMTH_TEST_SESSION",
        "GTK_SMTH_AGENT",
    ] {
        cmd.env_remove(k);
    }
    if std::env::var_os("XDG_CURRENT_DESKTOP").is_none_or(|d| d.is_empty()) {
        cmd.env("XDG_CURRENT_DESKTOP", "GNOME");
    }
    // PipeWire, which Mutter's screen casts (and so real input) need, is the owner's.
    if std::env::var_os("PIPEWIRE_RUNTIME_DIR").is_none() {
        cmd.env("PIPEWIRE_RUNTIME_DIR", &owner_rt);
    }
    cmd.env("GSETTINGS_BACKEND", "keyfile")
        .env("GVFS_DISABLE_FUSE", "1")
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_DATA_HOME", &data)
        .env("XDG_CACHE_HOME", &cache)
        .env("XDG_STATE_HOME", &state)
        .env("XDG_RUNTIME_DIR", &run)
        .env("XDG_SESSION_TYPE", "wayland")
        .env("GDK_BACKEND", "wayland")
        .env("SMTH_HEADLESS_NAME", &session.name)
        .env("SMTH_HEADLESS_TMP", &session.dir)
        .env("SMTH_HEADLESS_X11", "")
        .env("SMTH_HEADLESS_BUS", "own")
        .env("SMTH_HEADLESS_CLEAN", "1")
        .env("SMTH_HEADLESS_WHO", "gtk-smth-mcp hidden session");
    Ok((cmd, seeded))
}

/// Unmounts (lazily) what is mounted inside `dir`: a document portal that was killed
/// leaves its file system there.
fn unmount_inside(dir: &Path) {
    let Ok(info) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return;
    };
    let prefix = format!("{}/", dir.display());
    for point in info.lines().filter_map(|l| l.split(' ').nth(4)) {
        if point.starts_with(&prefix) {
            for tool in ["fusermount3", "fusermount"] {
                let done = Command::new(tool)
                    .args(["-u", "-z", point])
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
                if done {
                    break;
                }
            }
        }
    }
}

/// The owner's values of `SEEDED` as a GSettings key file, and how many there are.
/// Read with `dconf dump`, which only reads; nothing (an empty file) without dconf.
fn owner_settings() -> (String, usize) {
    let mut out = String::new();
    let mut count = 0;
    for path in SEEDED {
        let Ok(dump) = Command::new("dconf")
            .arg("dump")
            .arg(path)
            .env_remove("DCONF_PROFILE")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        else {
            continue;
        };
        if !dump.status.success() {
            continue;
        }
        let (text, n) = rebase(path, &String::from_utf8_lossy(&dump.stdout));
        out.push_str(&text);
        count += n;
    }
    (out, count)
}

/// `dconf dump`'s groups (`[/]`, `[sub]`) as the key file's (`[org/gnome/…]`), and how
/// many keys there are. Only `SEEDED`'s own dirs are kept, not those below them.
fn rebase(path: &str, dump: &str) -> (String, usize) {
    let root = path.trim_matches('/');
    let mut out = String::new();
    let mut count = 0;
    let mut keep = false;
    for line in dump.lines() {
        if let Some(group) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            keep = group == "/";
            if keep {
                let _ = writeln!(out, "\n[{root}]");
            }
        } else if keep && line.contains('=') {
            out.push_str(line);
            out.push('\n');
            count += 1;
        }
    }
    (out, count)
}

fn copy(from: &Path, to: &Path) {
    if from.is_file() {
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::copy(from, to);
    }
}

fn copy_tree(from: &Path, to: &Path, depth: u32) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() && depth > 0 {
            copy_tree(&p, &to.join(e.file_name()), depth - 1);
        } else {
            copy(&p, &to.join(e.file_name()));
        }
    }
}

/// The virtual monitor's configuration, so the shell starts at `scale` (Mutter reads it
/// from the session's own configuration directory). The monitor is the one
/// `--virtual-monitor` makes: `Meta-0`, `MetaVendor`, `MetaVirtualMonitor`, `0x00`.
fn monitors_xml(w: u32, h: u32, scale: f64) -> String {
    format!(
        "<monitors version=\"2\">
  <configuration>
    <layoutmode>logical</layoutmode>
    <logicalmonitor>
      <x>0</x>
      <y>0</y>
      <scale>{scale}</scale>
      <primary>yes</primary>
      <monitor>
        <monitorspec>
          <connector>Meta-0</connector>
          <vendor>MetaVendor</vendor>
          <product>MetaVirtualMonitor</product>
          <serial>0x00</serial>
        </monitorspec>
        <mode>
          <width>{w}</width>
          <height>{h}</height>
          <rate>60.000</rate>
        </mode>
      </monitor>
    </logicalmonitor>
  </configuration>
</monitors>
"
    )
}

/// Asks a session to end (SIGTERM to its core, which stops the program, the shell and
/// the bus, and removes its directory).
pub fn terminate(pid: u32) {
    // SAFETY: kill() touches no memory.
    unsafe { kill(pid as i32, SIGTERM) };
}

/// A status of the core that stands for the program's signal (`128 + n`).
pub fn signal_of(code: i32) -> Option<i32> {
    (129..=192).contains(&code).then_some(code - 128)
}

const SIGTERM: i32 = 15;
const SIGKILL: i32 = 9;

unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("1280x800"), Ok((1280, 800)));
        assert_eq!(parse_size("1024×768"), Ok((1024, 768)));
        assert!(parse_size("1280").is_err());
        assert!(parse_size("10x10").is_err());
        let s = Spec {
            size: (1280, 800),
            scale: 1.25,
            view: false,
        };
        assert_eq!(s.physical(), (1600, 1000));
        assert!(check_scale(0.5).is_err());
    }

    #[test]
    fn dumps_become_key_files() {
        let dump = "[/]\ncolor-scheme='prefer-dark'\nfont-name='Sans 12'\n\n[sub]\nx=1\n";
        let (text, n) = rebase("/org/gnome/desktop/interface/", dump);
        assert_eq!(n, 2);
        assert_eq!(
            text,
            "\n[org/gnome/desktop/interface]\ncolor-scheme='prefer-dark'\nfont-name='Sans 12'\n"
        );
    }

    #[test]
    fn isolating_variables() {
        for k in [
            "SMTH_HEADLESS_TMP",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
            "DBUS_SESSION_BUS_ADDRESS",
            "DBUS_SYSTEM_BUS_ADDRESS",
            "GSETTINGS_BACKEND",
            "WAYLAND_DISPLAY",
            "DISPLAY",
            "HOME",
        ] {
            assert!(breaks_isolation(k), "{k}");
        }
        for k in ["RUST_LOG", "SMTH_MAIL", "GTK_DEBUG", "LANG", "G_MESSAGES_DEBUG"] {
            assert!(!breaks_isolation(k), "{k}");
        }
    }

    #[test]
    fn signals() {
        assert_eq!(signal_of(139), Some(11));
        assert_eq!(signal_of(1), None);
    }
}
