//! Children with expensive layout in an `AnimatedContainer`: a few long documents, each
//! hundreds of wrapped labels (a stand-in for markdown rendered into labels, or a big grid
//! of labels), and a small card. **Columns** switches the grid between two and three
//! columns, so every document changes width; the drop-down picks how they move:
//!
//! - **Exact** (the container's default): laid out at every in-between size; the text
//!   re-wraps every frame.
//! - **Reflow width**: the in-between width in steps, the height as a clip.
//! - **Clip**: laid out once at the final size (or the old one while shrinking) and
//!   clipped.
//! - **Scale**: laid out once at the final size and scaled into the moving box (fit from
//!   the second drop-down; Compose's `ScaleToBounds`).
//! - **Scale as picture**: the same, drawn as a texture taken once (`move-as-picture`).
//! - **Scale documents only**: the small card stays exact, the documents scale (the
//!   item's own `size-mode`).
//!
//! The line under the grid shows, for the last animation, the CPU time per frame and how
//! often each document was laid out per frame.
//!
//! `SMTH_BENCH=<seconds>` switches the columns every 700 ms for that long, prints the
//! frame stats and the layouts per frame, and quits; `SMTH_SIZE_MODE=exact|text|clip|scale|picture`
//! picks the mode (default exact), `SMTH_LABELS=<n>` the labels per document (default
//! 150). `SMTH_CAPTURE=<dir>` saves a frame mid-animation. `SMTH_TICK=<n>` puts a bar at
//! the top of each document that is drawn anew every `n` frames (content that keeps
//! changing while it moves; no layout).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::*;
use gtk_smth::prelude::*;
use gtk_smth::{AnimatedContainer, ChildLayout, GridLayout, ScaleFit, SizeMode};
use gtk_smth_demos::stats::FrameStats;

const MODES: [&str; 6] = ["Exact", "Reflow width", "Clip", "Scale", "Scale as picture", "Scale documents only"];
const FITS: [(&str, ScaleFit); 5] = [
    ("Fill width", ScaleFit::FillWidth),
    ("Fill height", ScaleFit::FillHeight),
    ("Contain", ScaleFit::Contain),
    ("Cover", ScaleFit::Cover),
    ("Fill", ScaleFit::Fill),
];

const WORDS: [&str; 16] = [
    "layout", "spring", "glyph", "shaping", "paragraph", "markdown", "render", "node", "texture", "frame", "clock", "column", "width",
    "wrap", "label", "motion",
];

mod counted {
    use super::*;

    /// A bin that counts how often GTK lays it out (and measures it).
    #[derive(Default)]
    pub struct Counted {
        pub allocs: Cell<u64>,
        pub measures: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Counted {
        const NAME: &'static str = "ExpensiveCounted";
        type Type = super::Counted;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Counted {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Counted {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.measures.set(self.measures.get() + 1);
            self.obj().first_child().map_or((0, 0, -1, -1), |c| c.measure(orientation, for_size))
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.allocs.set(self.allocs.get() + 1);
            if let Some(c) = self.obj().first_child() {
                c.allocate(width, height, baseline, None);
            }
        }
    }
}

glib::wrapper! {
    pub struct Counted(ObjectSubclass<counted::Counted>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Counted {
    fn wrapping(child: &impl IsA<gtk::Widget>) -> Self {
        let this: Self = glib::Object::new();
        child.set_parent(&this);
        this
    }
}

/// A long document: a title and `n` wrapped paragraphs, each its own label (as a markdown
/// view would make them), some bold, some lists.
fn document(title: &str, n: usize, seed: &mut u64, bar: Option<&gtk::DrawingArea>) -> Counted {
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_top(12).margin_bottom(12).margin_start(12).margin_end(12).build();
    if let Some(bar) = bar {
        body.append(bar);
    }
    body.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["title-3"]).wrap(true).build());
    for k in 0..n {
        let mut words = Vec::new();
        let len = 6 + (next(seed) % 18) as usize;
        for _ in 0..len {
            words.push(WORDS[(next(seed) % WORDS.len() as u64) as usize]);
        }
        let text = words.join(" ");
        let label = gtk::Label::builder().wrap(true).xalign(0.0).natural_wrap_mode(gtk::NaturalWrapMode::None).build();
        match k % 7 {
            0 => label.set_markup(&format!("<b>{}.</b> {text}", k / 7 + 1)),
            3 => label.set_label(&format!("• {text}")),
            _ => label.set_label(&text),
        }
        body.append(&label);
    }
    let card = Counted::wrapping(&body);
    card.add_css_class("card");
    card
}

fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

struct Page {
    container: AnimatedContainer,
    grid: GridLayout,
    docs: Vec<Counted>,
    small: gtk::Widget,
}

impl Page {
    fn set_mode(&self, mode: usize) {
        let c = &self.container;
        c.set_move_as_picture(false);
        for d in &self.docs {
            if let Some(item) = c.item_for(d) {
                item.set_size_mode_set(false);
            }
        }
        match mode {
            1 => c.set_size_mode(SizeMode::ReflowWidth),
            2 => c.set_size_mode(SizeMode::Clip),
            3 => c.set_size_mode(SizeMode::Scale),
            4 => {
                c.set_size_mode(SizeMode::Scale);
                c.set_move_as_picture(true);
            }
            5 => {
                c.set_size_mode(SizeMode::ReflowAll);
                for d in &self.docs {
                    if let Some(item) = c.item_for(d) {
                        item.set_size_mode(SizeMode::Scale);
                    }
                }
            }
            _ => c.set_size_mode(SizeMode::ReflowAll),
        }
    }

    fn toggle_columns(&self) {
        self.grid.set_columns(if self.grid.columns() == 2 { 3 } else { 2 });
    }

    fn layouts(&self) -> u64 {
        self.docs.iter().map(|d| d.imp().allocs.get()).sum()
    }

    fn measures(&self) -> u64 {
        self.docs.iter().map(|d| d.imp().measures.get()).sum()
    }
}

fn mode_from_env() -> usize {
    match std::env::var("SMTH_SIZE_MODE").as_deref() {
        Ok("text") | Ok("reflow-width") => 1,
        Ok("clip") => 2,
        Ok("scale") => 3,
        Ok("picture") => 4,
        Ok("documents") => 5,
        _ => 0,
    }
}

fn build(app: &adw::Application) {
    gtk_smth_demos::toggles::reduced_motion_from_env();
    gtk_smth_demos::toggles::raster_cache_from_env();
    let n_labels: usize = std::env::var("SMTH_LABELS").ok().and_then(|v| v.parse().ok()).unwrap_or(150);
    let container = AnimatedContainer::new();
    let grid = GridLayout::new();
    grid.set_columns(2);
    container.set_layout(grid.upcast_ref::<gtk_smth::AnimatedLayoutManager>());
    container.set_selection_mode(gtk::SelectionMode::None);
    if let Some(timed) = gtk_smth_demos::toggles::timed_from_env() {
        container.set_timed(Some(timed));
    }
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let titles = ["Release notes", "Field guide", "Meeting minutes", "Reading list"];
    // `SMTH_TICK`: a bar in each document, drawn anew every `tick` frames.
    let tick: Option<i64> = std::env::var("SMTH_TICK").ok().and_then(|v| v.parse().ok()).filter(|&n| n > 0);
    let bars: Vec<gtk::DrawingArea> = titles
        .iter()
        .filter(|_| tick.is_some())
        .map(|_| {
            let bar = gtk::DrawingArea::builder().content_height(6).hexpand(true).build();
            bar.set_draw_func(|area, cr, w, h| {
                let t = area.frame_clock().map_or(0, |c| c.frame_counter()) % 60;
                cr.set_source_rgb(0.21, 0.52, 0.89);
                cr.rectangle(0.0, 0.0, w as f64 * (t + 1) as f64 / 60.0, h as f64);
                let _ = cr.fill();
            });
            bar
        })
        .collect();
    let docs: Vec<Counted> = titles.iter().enumerate().map(|(k, t)| document(t, n_labels, &mut seed, bars.get(k))).collect();
    if let Some(n) = tick {
        container.add_tick_callback(move |_, clock| {
            if clock.frame_counter() % n == 0 {
                bars.iter().for_each(|b| b.queue_draw());
            }
            glib::ControlFlow::Continue
        });
    }
    for d in &docs {
        container.append(d, ChildLayout::default());
    }
    let small = gtk::Label::builder().label("A small card\n(exact)").css_classes(["card"]).height_request(120).build();
    container.append(&small, ChildLayout::default());
    let page = Rc::new(Page { container: container.clone(), grid, docs, small: small.upcast() });

    let mode = gtk::DropDown::from_strings(&MODES);
    let fit = gtk::DropDown::from_strings(&FITS.map(|(n, _)| n));
    let columns = gtk::Button::with_label("Columns");
    let header = adw::HeaderBar::new();
    header.pack_start(&columns);
    header.pack_end(&fit);
    header.pack_end(&mode);
    let p = page.clone();
    columns.connect_clicked(move |_| p.toggle_columns());
    let p = page.clone();
    mode.connect_selected_notify(move |d| p.set_mode(d.selected() as usize));
    let p = page.clone();
    fit.connect_selected_notify(move |d| p.container.set_scale_fit(FITS[d.selected() as usize].1));
    mode.set_selected(mode_from_env() as u32);
    page.set_mode(mode_from_env());

    let scrolled = gtk::ScrolledWindow::builder().child(&container).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    let stats_label = gtk::Label::builder().xalign(0.0).css_classes(["caption", "numeric"]).margin_start(12).margin_end(12).margin_top(6).margin_bottom(6).build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&scrolled);
    body.append(&stats_label);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&body));
    let window = adw::ApplicationWindow::builder().application(app).title("Expensive children").default_width(1100).default_height(800).content(&view).build();

    let c = container.clone();
    let stats = FrameStats::attach(&container, move || c.is_animating());
    // After each animation: what it cost.
    let (p, s, l) = (page.clone(), stats.clone(), stats_label.clone());
    let was = Cell::new(false);
    let start = Cell::new((0_u64, 0_u64));
    glib::timeout_add_local(Duration::from_millis(50), move || {
        let now = p.container.is_animating();
        if now && !was.get() {
            s.reset();
            start.set((p.layouts(), p.measures()));
        }
        if !now && was.get() {
            let st = s.get();
            let frames = st.frames.max(1) as f64;
            let (l0, m0) = start.get();
            l.set_label(&format!(
                "{} · {:.2} document layouts/frame · {:.1} measures/frame",
                st.summary(),
                (p.layouts() - l0) as f64 / frames,
                (p.measures() - m0) as f64 / frames
            ));
        }
        was.set(now);
        glib::ControlFlow::Continue
    });
    let _ = &page.small;

    if let Some(seconds) = std::env::var("SMTH_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        bench(app, &window, &page, &stats, seconds);
    }
    window.present();
}

/// Switch the columns every 700 ms for `seconds`, then print the numbers and quit.
fn bench(app: &adw::Application, window: &adw::ApplicationWindow, page: &Rc<Page>, stats: &Rc<FrameStats>, seconds: u64) {
    let (p, s, a, w) = (page.clone(), stats.clone(), app.clone(), window.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        s.reset();
        let start = (p.layouts(), p.measures());
        let toggles = Rc::new(Cell::new(0_u32));
        let (p2, t) = (p.clone(), toggles.clone());
        glib::timeout_add_local(Duration::from_millis(700), move || {
            p2.toggle_columns();
            t.set(t.get() + 1);
            glib::ControlFlow::Continue
        });
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = w.clone();
            glib::timeout_add_local_once(Duration::from_millis(850), move || {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join(format!("expensive-{}.png", mode_from_env())));
            });
        }
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            let st = s.get();
            let frames = st.frames.max(1) as f64;
            println!(
                "mode {:?} labels {}: {} · {:.2} document layouts/frame · {:.1} measures/frame · {} column switches",
                MODES[mode_from_env()],
                std::env::var("SMTH_LABELS").unwrap_or_else(|_| "150".into()),
                st.summary(),
                (p.layouts() - start.0) as f64 / frames,
                (p.measures() - start.1) as f64 / frames,
                toggles.get()
            );
            println!("{}", st.phases_summary());
            println!("{}", st.presented_summary());
            println!("{}", s.tail_summary());
            let (kept, rendered, live) = p.container.scaled_cache_counts();
            let (ahead, ahead_us, put_off) = gtk_smth::__private::scaled_cache_ahead();
            let (in_frame, in_frame_us) = gtk_smth::__private::scaled_cache_cairo_in_frame();
            let (gpu_renders, gpu_textures, gpu_off) = gtk_smth::__private::scaled_cache_gpu();
            let (shadows, shadowed) = gtk_smth::__private::scaled_shadows();
            println!("scaled children: {kept} drawn from a texture kept, {rendered} rendered, {live} live (shadows from images {shadowed}, {shadows} rendered) · between frames (Cairo): {ahead} rendered in {:.1} ms, put off {put_off} times, inside a frame after waiting {in_frame} in {:.1} ms · GPU: {gpu_textures} textures in {gpu_renders} renders, {gpu_off} times drawn another way waiting for one", ahead_us as f64 / 1000.0, in_frame_us as f64 / 1000.0);
            a.quit();
        });
    });
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = std::env::var_os("SMTH_BENCH").is_some();
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Expensive").flags(flags).build();
    app.connect_activate(build);
    app.run_with_args::<&str>(&[])
}
