//! A list and a detail pane beside it, in a `GtkPaned`: each row of an
//! `AnimatedContainer` opens into the pane as a container transform, and the parts in it
//! (its number, title, status and type) fly to the pane's header above the box that
//! grows. With an item open, a click on another row does both at once: the pane closes
//! into the old item's row while the new row opens into it.
//!
//! How it is built (what an app with a list and a detail pane does):
//!
//! - each row is a `SharedElement` in `Bounds` mode keyed `row:<id>` (no scrim, the
//!   contents fading through), with `Element`-mode parts inside it keyed `key:<id>`,
//!   `title:<id>`, `status:<id>` and `type:<id>`, and `leave-gap`: while its item is
//!   open (the pane has its key) the row keeps its place but draws nothing, as it flew
//!   into the pane;
//! - the pane is one unkeyed `SharedElement` in `Bounds` mode that takes the key
//!   `row:<id>` of the item it shows, with the same parts in its header;
//! - the rows open as a stock list's activatable rows do: the list's `child-activated`
//!   (a click, or Enter, Space or keypad Enter on the focused row) opens one. Each row
//!   is one focusable item of the list (no button inside), its selection off: the open
//!   row is marked by its gap and the pane;
//! - opening begins a transition for the keys of the old and the new item
//!   (`begin_transition_for`, 300 ms on an ease-in-out curve), then rekeys the pane and
//!   builds it again for the new item. The pane is the source of the old key (from the
//!   picture taken at the click) and the target of the new one (drawn live).
//!
//! With nothing open the pane shows an empty page ("Nothing open") and has no key. A
//! row that opens into it grows over that page, which the layer draws where it was
//! (from the click) until the box covers it; closing, the empty page is drawn in place
//! under the box that shrinks. The app does nothing for that.
//!
//! The open item's row is an empty gap in the list (`leave-gap`). Closing, the pane
//! flies back into the gap and the row is drawn again when it lands; switching, the old
//! pane flies back into its row's gap while the new row becomes one. The row stays in
//! the list for the keyboard and a screen reader: the focus stays on it after a click or
//! Enter, as in a stock list beside a detail pane, and its focus ring isn't drawn while
//! it is a gap (the pane shows what it is). The window is built in `view.rs`, which
//! `demos/tests/split_keys.rs` drives with real keys.
//!
//! The titles are one ellipsized line in a row and wrap in the pane. They fly as a
//! container transform of their own (`SMTH_SPLIT_TITLE=bounds`, the default): both
//! looks scaled by height, the one fading through the other, so each is legible while
//! it shows. `scale` flies one content scaled to the box's width (the default for an
//! element: the pane's two lines start at a fraction of their size), `clip` one content
//! cut off by the box.
//!
//! `SMTH_SPLIT=<file.mp4>` (or `-` for no video) runs a scripted tour: it opens an item,
//! switches to another, switches again mid-way and closes, checking in every frame that
//! nothing is held back (every flight on its way from the first frame), the empty page is
//! drawn under the box that opens from it, the open item's row is a gap in every frame
//! (and only it), and each transition takes its 300 ms; it ends with `checks: N ok, M failed` and the exit status
//! is 1 if any failed. `SMTH_CAPTURE=<dir>` saves PNGs mid-way. `SMTH_REDUCED_MOTION=1`
//! and `SMTH_RTL=1` work with it.

mod view;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk::glib;
use gtk_smth::{SharedKey, SharedTransition};
use gtk_smth_demos::tour::Tour;
use view::{Split, ITEMS};

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

fn build(app: &adw::Application) {
    gtk_smth_demos::toggles::reduced_motion_from_env();
    if std::env::var_os("SMTH_RTL").is_some() {
        gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    }
    let split = Split::new(Some(app), view::title_flight());
    if let Some(path) = std::env::var_os("SMTH_SPLIT") {
        script(app, &split, path.into());
    }
    split.window.present();
}

/// What the tour saw of one transition, frame by frame.
#[derive(Default)]
struct Seen {
    frames: u32,
    /// Frames in which a flight was held at its source.
    held: u32,
    /// Frames in which the closing box and the opening box were both on their way.
    both: u32,
    /// Frames in which what the pane showed before it took a key was drawn under a box.
    beneath: u32,
    /// Frames in which the row of the item that opens drew something in place.
    row_drawn: u32,
}

/// The transition the tour watches: when it began, and the closing and opening rows'
/// keys of a switch.
type Running = (SharedTransition, Instant, Option<(SharedKey, SharedKey)>, Option<usize>);

fn script(app: &adw::Application, split: &Rc<Split>, path_out: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let tour = Tour::new(1200);
    let moving = gtk_smth::motion::level(&split.layer) == gtk_smth::motion::MotionLevel::Full;
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path_out.as_os_str() != "-" {
        let (r, window) = (recorder.clone(), split.window.clone());
        tour.at(0, move || match Recorder::start(&window, &path_out) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    // Every painted frame of the transition that runs: is anything held back?
    let seen: Rc<RefCell<Seen>> = Rc::default();
    let running: Rc<RefCell<Option<Running>>> = Rc::default();
    let took: Rc<Cell<Option<f64>>> = Rc::default();
    {
        let (s, seen, running, took) = (split.clone(), seen.clone(), running.clone(), took.clone());
        split.window.connect_realize(move |window| {
            let Some(clock) = window.frame_clock() else { return };
            let (s, seen, running, took) = (s.clone(), seen.clone(), running.clone(), took.clone());
            clock.connect_after_paint(move |_| {
                let Some((t, begun, pair, opens)) = running.borrow().clone() else { return };
                if t.is_finished() {
                    took.set(Some(begun.elapsed().as_secs_f64()));
                    running.replace(None);
                    return;
                }
                let flights = s.layer.shared_flights();
                let mut seen = seen.borrow_mut();
                seen.frames += 1;
                if flights.iter().any(|f| f.stage == "waiting") {
                    seen.held += 1;
                }
                if flights.iter().any(|f| f.beneath) {
                    seen.beneath += 1;
                }
                if let Some(row) = opens.map(|n| &s.rows[n])
                    && !row.is_gap()
                    && !row.is_hidden_in_place()
                {
                    seen.row_drawn += 1;
                }
                if let Some((old, new)) = pair {
                    let on_way = |k: &SharedKey| flights.iter().any(|f| &f.key == k && f.stage == "flying" && f.progress > 0.0 && f.progress < 1.0);
                    if on_way(&old) && on_way(&new) {
                        seen.both += 1;
                    }
                }
            });
        });
    }
    let watch = {
        let (seen, running, took) = (seen.clone(), running.clone(), took.clone());
        move |t: SharedTransition, pair: Option<(SharedKey, SharedKey)>, opens: Option<usize>| {
            seen.replace(Seen::default());
            took.set(None);
            running.replace(Some((t, Instant::now(), pair, opens)));
        }
    };
    let check_run = |ms: u64, what: &'static str, switching: bool, from_empty: bool| {
        let (seen, took, t, done) = (seen.clone(), took.clone(), tour.clone(), took.clone());
        tour.wait_then(ms, what, move || done.get().is_some(), move || {
            let seen = seen.borrow();
            let took = took.get().unwrap_or_default();
            println!("{what}: {} frames, {} with a flight held, {} with both boxes on their way, {} over the empty page, {} with the opening row drawn, {took:.3} s", seen.frames, seen.held, seen.both, seen.beneath, seen.row_drawn);
            t.report(&format!("{what}: nothing held back"), seen.held == 0);
            t.report(&format!("{what}: the opening row draws nothing in place"), seen.row_drawn == 0);
            if from_empty {
                t.report(&format!("{what}: the empty page is drawn under the box"), seen.frames > 0 && seen.beneath == seen.frames);
            }
            // (300 ms, and some for the first frame and a busy machine.)
            t.report(&format!("{what}: done in its time"), !moving || took < 0.6);
            if switching && moving {
                t.report(&format!("{what}: the pane closes while the row opens"), seen.both * 2 >= seen.frames);
            }
        });
    };
    let shot = |ms: u64, name: &'static str| {
        let w = split.window.clone();
        tour.at(ms, move || {
            if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join(name));
            }
        });
    };

    // Open the first item.
    let (s, w) = (split.clone(), watch.clone());
    tour.at(0, move || w(s.open(0), None, Some(0)));
    shot(150, "1-opening.png");
    check_run(400, "open", false, true);
    // Another item: the pane closes into the first row while the third opens into it.
    let (s, w) = (split.clone(), watch.clone());
    tour.at(900, move || {
        let pair = (SharedKey::from(format!("row:{}", ITEMS[0].id)), SharedKey::from(format!("row:{}", ITEMS[2].id)));
        w(s.open(2), Some(pair), Some(2));
    });
    {
        let s = split.clone();
        tour.check(850, "the open item's row is a gap, the only one", move || s.rows.iter().enumerate().all(|(n, r)| r.is_gap() == (n == 0)));
    }
    shot(1050, "2-switching.png");
    check_run(1300, "switch", true, false);
    {
        let s = split.clone();
        tour.check(1400, "the pane shows the third item, drawn in place", move || s.pane.shared_key() == Some(SharedKey::from(format!("row:{}", ITEMS[2].id))) && !s.pane.is_hidden_in_place() && s.rows.iter().all(|r| !r.is_hidden_in_place()));
    }
    {
        let s = split.clone();
        tour.check(1400, "the first row is drawn again, the third is the gap", move || s.rows.iter().enumerate().all(|(n, r)| r.is_gap() == (n == 2)));
    }
    // Switch, and switch again mid-way: everything turns around.
    let s = split.clone();
    tour.at(1800, move || {
        s.open(4);
    });
    let (s, w) = (split.clone(), watch.clone());
    tour.at(1900, move || {
        let pair = (SharedKey::from(format!("row:{}", ITEMS[4].id)), SharedKey::from(format!("row:{}", ITEMS[6].id)));
        w(s.open(6), Some(pair), Some(6));
    });
    check_run(2300, "switch mid-way", false, false);
    {
        let s = split.clone();
        tour.check(2800, "after switching mid-way only the seventh row is a gap", move || s.rows.iter().enumerate().all(|(n, r)| r.is_gap() == (n == 6) && !r.is_hidden_in_place()));
    }
    // Close.
    let (s, w) = (split.clone(), watch.clone());
    tour.at(2900, move || {
        if let Some(t) = s.close() {
            w(t, None, None);
        }
    });
    check_run(3300, "close", false, false);
    {
        let s = split.clone();
        tour.check(3400, "everything drawn in place", move || s.layer.shared_flights().is_empty() && s.rows.iter().all(|r| !r.is_hidden_in_place() && !r.is_gap()) && !s.pane.is_hidden_in_place());
    }

    let (a, r, w, t) = (app.clone(), recorder.clone(), split.window.clone(), tour.clone());
    tour.at(3700, move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        t.summary();
        FAILED.set(t.results().1 > 0);
        a.quit();
    });
    tour.start();
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = std::env::var_os("SMTH_SPLIT").is_some();
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Split").flags(flags).build();
    app.connect_activate(build);
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}
