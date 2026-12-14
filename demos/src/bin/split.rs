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
//! - a click begins a transition for the keys of the old and the new item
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
//! Enter, as in a stock list beside a detail pane (the pane shows what it is).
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

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk::{gdk, glib};
use gtk_smth::timed::{Easing, TimedParams};
use gtk_smth::{AnimatedContainer, ChildLayout, ContainerTransform, FadeMode, FitMode, ProgressRange, ProgressRanges, SharedElement, SharedKey, SharedMode, SharedResize, SharedTransition, TransitionLayer};
use gtk_smth_demos::tour::Tour;

const CSS: &str = "
.split-row { border-radius: 12px; background: alpha(currentColor, 0.07); padding: 10px 12px; }
.split-row:hover { background: alpha(currentColor, 0.11); }
.split-pane { background: @view_bg_color; }
.split-key { font-family: monospace; opacity: 0.7; }
.split-status { border-radius: 99px; padding: 2px 10px; background: alpha(@accent_bg_color, 0.2); font-size: smaller; }
.split-pane-title { font-size: 20pt; font-weight: bold; }
";

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

/// An item of the list.
struct Item {
    id: u32,
    title: &'static str,
    status: &'static str,
    icon: &'static str,
}

const ITEMS: &[Item] = &[
    Item { id: 101, title: "Write the first draft of the introduction and send it round for comments", status: "Open", icon: "document-edit-symbolic" },
    Item { id: 102, title: "Order paper", status: "Done", icon: "emblem-ok-symbolic" },
    Item { id: 103, title: "The window forgets its size when it is closed while maximized", status: "In progress", icon: "dialog-warning-symbolic" },
    Item { id: 104, title: "Plan the next release", status: "Open", icon: "x-office-calendar-symbolic" },
    Item { id: 105, title: "Try the new search field on a small screen and note what doesn't fit", status: "Open", icon: "system-search-symbolic" },
    Item { id: 106, title: "Translations", status: "Waiting", icon: "preferences-desktop-locale-symbolic" },
    Item { id: 107, title: "Scrolling stutters in long lists with pictures", status: "In progress", icon: "dialog-warning-symbolic" },
    Item { id: 108, title: "Tidy up the settings page", status: "Done", icon: "emblem-ok-symbolic" },
    Item { id: 109, title: "Answer the questions from the last meeting", status: "Open", icon: "mail-unread-symbolic" },
    Item { id: 110, title: "Backups", status: "Waiting", icon: "drive-harddisk-symbolic" },
];

fn keys_of(id: u32) -> [String; 5] {
    [format!("row:{id}"), format!("key:{id}"), format!("title:{id}"), format!("status:{id}"), format!("type:{id}")]
}

/// How the titles fly (`SMTH_SPLIT_TITLE`).
#[derive(Clone, Copy, PartialEq)]
enum TitleFlight {
    /// A container transform of its own: each look scaled by height, fading through.
    Bounds,
    /// One content scaled to the box's width (an element's default).
    Scale,
    /// One content cut off by the box.
    Clip,
}

fn title_flight() -> TitleFlight {
    match std::env::var("SMTH_SPLIT_TITLE").as_deref() {
        Ok("scale") => TitleFlight::Scale,
        Ok("clip") => TitleFlight::Clip,
        _ => TitleFlight::Bounds,
    }
}

/// A part of a row or of the pane's header: an `Element`-mode shared element.
fn part(key: String, child: &impl IsA<gtk::Widget>) -> SharedElement {
    let element = SharedElement::new(key);
    element.set_child(Some(child.as_ref()));
    element.set_valign(gtk::Align::Center);
    element
}

/// A title part, flown as `how` says.
fn title_part(id: u32, label: &gtk::Label, how: TitleFlight) -> SharedElement {
    let element = part(format!("title:{id}"), label);
    match how {
        TitleFlight::Bounds => {
            element.set_mode(SharedMode::Bounds);
            let ranges = ProgressRanges { fade: ProgressRange::FULL, ..ProgressRanges::default() };
            element.set_container(ContainerTransform::default().with_fade(FadeMode::Through).with_fit(FitMode::Height).with_scrim(None).with_elevation(false).with_ranges(ranges));
        }
        TitleFlight::Scale => {}
        TitleFlight::Clip => element.set_resize(SharedResize::Clip),
    }
    element
}

struct Split {
    window: adw::ApplicationWindow,
    layer: TransitionLayer,
    rows: Vec<SharedElement>,
    pane: SharedElement,
    shown: Cell<Option<usize>>,
    titles: TitleFlight,
}

impl Split {
    /// Build the pane for `ITEMS[n]` (or the empty pane), keyed for it.
    fn show(&self, n: Option<usize>) {
        self.pane.set_shared_key(n.map(|n| format!("row:{}", ITEMS[n].id)));
        let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
        page.add_css_class("split-pane");
        match n.map(|n| &ITEMS[n]) {
            None => {
                let empty = adw::StatusPage::builder().icon_name("view-list-symbolic").title("Nothing open").description("Pick an item on the left").vexpand(true).build();
                page.append(&empty);
            }
            Some(item) => {
                page.set_margin_top(0);
                let header = gtk::Box::new(gtk::Orientation::Horizontal, 14);
                header.set_margin_start(28);
                header.set_margin_end(28);
                header.set_margin_top(28);
                let icon = gtk::Image::from_icon_name(item.icon);
                icon.set_pixel_size(40);
                header.append(&part(format!("type:{}", item.id), &icon));
                let titles = gtk::Box::new(gtk::Orientation::Vertical, 6);
                titles.set_hexpand(true);
                let key = gtk::Label::new(Some(&format!("#{}", item.id)));
                key.add_css_class("split-key");
                key.set_xalign(0.0);
                let key = part(format!("key:{}", item.id), &key);
                key.set_halign(gtk::Align::Start);
                titles.append(&key);
                let title = gtk::Label::builder().label(item.title).wrap(true).xalign(0.0).max_width_chars(34).build();
                title.add_css_class("split-pane-title");
                let title = title_part(item.id, &title, self.titles);
                title.set_halign(gtk::Align::Start);
                titles.append(&title);
                header.append(&titles);
                let status = gtk::Label::new(Some(item.status));
                status.add_css_class("split-status");
                let status = part(format!("status:{}", item.id), &status);
                status.set_valign(gtk::Align::Start);
                header.append(&status);
                page.append(&header);
                let body = gtk::Label::builder()
                    .label("Notes, links and the history of this item would be here. The pane is built again for every item it shows; its parts are new widgets with the item's keys.")
                    .wrap(true)
                    .xalign(0.0)
                    .margin_start(28)
                    .margin_end(28)
                    .build();
                page.append(&body);
            }
        }
        self.pane.set_child(Some(page.upcast_ref::<gtk::Widget>()));
        self.shown.set(n);
    }

    /// What a click on the row of `ITEMS[n]` does.
    fn open(&self, n: usize) -> SharedTransition {
        let mut keys: Vec<String> = keys_of(ITEMS[n].id).to_vec();
        if let Some(old) = self.shown.get() {
            keys.extend(keys_of(ITEMS[old].id));
        }
        let t = self.layer.begin_transition_for(keys);
        t.set_curve(TimedParams::new(0.3, Easing::CubicBezier(0.65, 0.0, 0.35, 1.0)));
        self.show(Some(n));
        t
    }

    /// Close the pane into its row.
    fn close(&self) -> Option<SharedTransition> {
        let old = self.shown.get()?;
        let t = self.layer.begin_transition_for(keys_of(ITEMS[old].id));
        t.set_curve(TimedParams::new(0.3, Easing::CubicBezier(0.65, 0.0, 0.35, 1.0)));
        self.show(None);
        Some(t)
    }
}

fn build(app: &adw::Application) {
    gtk_smth_demos::toggles::reduced_motion_from_env();
    if std::env::var_os("SMTH_RTL").is_some() {
        gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    }
    if let Some(display) = gdk::Display::default() {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    let titles = title_flight();
    let layer = TransitionLayer::new();
    let list = AnimatedContainer::new();
    // (One row per line, each as tall as it needs.)
    let flow = gtk_smth::FlowLayout::new();
    flow.set_max_children_per_line(1);
    flow.set_row_spacing(6);
    list.set_layout(flow.upcast_ref::<gtk_smth::AnimatedLayoutManager>());
    list.set_margin_start(10);
    list.set_margin_end(10);
    list.set_margin_top(10);
    list.set_margin_bottom(10);
    let look = ContainerTransform::default().with_fade(FadeMode::Through).with_scrim(None);
    let mut rows = Vec::new();
    let buttons: Vec<gtk::Button> = ITEMS
        .iter()
        .map(|item| {
            let row = SharedElement::new(format!("row:{}", item.id));
            row.set_mode(SharedMode::Bounds);
            row.set_radius(12.0);
            row.set_container(look);
            row.set_leave_gap(true);
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let icon = gtk::Image::from_icon_name(item.icon);
            line.append(&part(format!("type:{}", item.id), &icon));
            let key = gtk::Label::new(Some(&format!("#{}", item.id)));
            key.add_css_class("split-key");
            line.append(&part(format!("key:{}", item.id), &key));
            let title = gtk::Label::builder().label(item.title).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).width_chars(14).build();
            let title = title_part(item.id, &title, titles);
            title.set_hexpand(true);
            line.append(&title);
            let status = gtk::Label::new(Some(item.status));
            status.add_css_class("split-status");
            line.append(&part(format!("status:{}", item.id), &status));
            let button = gtk::Button::builder().child(&line).build();
            button.add_css_class("flat");
            button.add_css_class("split-row");
            row.set_child(Some(button.upcast_ref::<gtk::Widget>()));
            list.append(&row, ChildLayout::default());
            rows.push(row);
            button
        })
        .collect();
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).build();
    let pane = SharedElement::unkeyed();
    pane.set_mode(SharedMode::Bounds);
    pane.set_container(look);
    pane.set_hexpand(true);
    pane.set_vexpand(true);
    let paned = gtk::Paned::builder().orientation(gtk::Orientation::Horizontal).start_child(&scrolled).end_child(&pane).position(380).shrink_start_child(false).resize_start_child(false).build();
    layer.set_child(Some(&paned));
    let close = gtk::Button::from_icon_name("window-close-symbolic");
    close.set_tooltip_text(Some("Close the item"));
    let header = adw::HeaderBar::new();
    header.pack_start(&close);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&layer));
    let window = adw::ApplicationWindow::builder().application(app).title("Split").default_width(1000).default_height(640).content(&view).build();
    let split = Rc::new(Split { window: window.clone(), layer, rows, pane, shown: Cell::new(None), titles });
    split.show(None);
    for (n, button) in buttons.iter().enumerate() {
        let s = split.clone();
        button.connect_clicked(move |_| {
            if s.shown.get() != Some(n) {
                s.open(n);
            }
        });
    }
    let s = split.clone();
    close.connect_clicked(move |_| {
        s.close();
    });
    if let Some(path) = std::env::var_os("SMTH_SPLIT") {
        script(app, &split, path.into());
    }
    window.present();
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
    let scripted = std::env::var_os("SMTH_SPLIT").is_some();
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Split").flags(flags).build();
    app.connect_activate(build);
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}
