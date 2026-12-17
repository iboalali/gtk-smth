//! Shared element transitions: a photo gallery. A grid of tiles; a tile opens into a
//! detail page, and its photo, title, star, date and author fly from the tile to their
//! places on the page (and back): each is a `SharedElement` with the same key on both
//! pages, under one `TransitionLayer`.
//!
//! The pages are in an `AdwNavigationView` that the layer follows (`navigation-view`):
//! the app only pushes and pops, and the elements fly in step with the page sliding in.
//!
//! - Click a tile (or Enter on it) to open it; the back button, Escape or Alt+← go back.
//!   Do either in the middle of the other: the elements turn around with the page.
//! - **Swipe back** (two fingers on a touchpad, or a drag from the edge on a touchscreen):
//!   the elements follow the fingers; let go early and they run back to the page.
//! - **Slow photos** makes the large photo take a moment to load (`postponed`): the
//!   element waits at the tile, then catches up.
//! - **Details** (the photo page's button, or a right click or a long press on a tile)
//!   opens the photo's details in an `AdwDialog`: the photo flies into the dialog as it
//!   opens and back as it closes (its close button, Escape, a swipe down on a bottom
//!   sheet), drawn above the dialog by the window's hook (the window is a
//!   `SmthApplicationWindow`). `SMTH_DIALOG=floating|sheet|alert` picks the dialog.
//!   `SMTH_DIALOG_CURVE=expressive|expressive-slow|material` flies it on that curve
//!   instead of in step with the dialog's sheet (`TransitionLayer::set_dialog_curve`),
//!   and `SMTH_DIALOG_CONTAINER=1` makes the dialog's whole content a container
//!   transform from the photo (not with `alert`).
//!   `SMTH_GALLERY_DIALOG=<file.mp4>` (or `-`) is its tour, `SMTH_GALLERY_DIALOG_PROBE=1`
//!   is for `demos/scripts/drive-dialog.py`, `SMTH_DIALOG_BENCH=<seconds>` its benchmark.
//!
//! `SMTH_GALLERY_STACK=1` holds the pages in a `GtkStack` instead, and the app begins
//! each transition itself (`begin_transition_for`, then it switches the page). There,
//! **drag the photo down** to close it: the transition follows the pointer (`seek`); let
//! go early and it runs back (`finish(false, …)`).
//!
//! `SMTH_GALLERY=<file.mp4>` (or `-` for no video) runs a scripted tour and prints what it
//! checks; it ends with `checks: N ok, M failed` and the exit status is 1 if any failed.
//! `SMTH_CAPTURE=<dir>` saves PNGs of its steps. `SMTH_RTL=1` and `SMTH_REDUCED_MOTION=1`
//! work with it. The tour has no real pointer: `demos/scripts/drive-gallery.py` swipes
//! back with the headless shell's remote desktop (`SMTH_GALLERY_PROBE=1` opens a photo,
//! says when it is ready and checks every swipe it sees).
//!
//! `SMTH_BENCH=<seconds>` opens and closes a photo every 700 ms for that long, prints the
//! frame stats and how often the photo was laid out per frame, and quits.
//! `SMTH_GALLERY_ELEMENTS=<0..5>` sets how many of the five elements are shared (default
//! 5; 0 is the same navigation without shared elements), `SMTH_GALLERY_PICTURE=always`
//! flies them as pictures and `never` live (the default, `auto`: live, and text from a
//! picture when the layer has one), `SMTH_GALLERY_RESIZE=clip` clips instead of scaling.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib};
use gtk_smth::motion::{Curve, MotionLevel, Preset, level};
use gtk_smth::{ContainerTransform, FadeMode, Rect, ScaleFit, SharedElement, SharedMode, SharedPicture, SharedResize, SharedTransition, TransitionLayer};
use gtk_smth_demos::stats::FrameStats;
use gtk_smth_demos::tour::Tour;

const PHOTOS: [(&str, &str, &str); 18] = [
    ("Harbour at dusk", "3 May", "Ada"),
    ("Old bridge", "7 May", "Noor"),
    ("Market street", "12 May", "Lin"),
    ("Pine ridge", "20 May", "Ada"),
    ("Salt flats", "1 June", "Omar"),
    ("Lighthouse", "4 June", "Lin"),
    ("Tram stop", "9 June", "Noor"),
    ("Tea fields", "15 June", "Omar"),
    ("Quiet lake", "21 June", "Ada"),
    ("Clock tower", "2 July", "Lin"),
    ("Dunes", "8 July", "Omar"),
    ("Orchard", "13 July", "Noor"),
    ("Ferry", "19 July", "Ada"),
    ("Stone steps", "25 July", "Lin"),
    ("Night market", "1 August", "Omar"),
    ("Glacier", "6 August", "Noor"),
    ("Rooftops", "11 August", "Ada"),
    ("Coast road", "17 August", "Lin"),
];

/// What can be shared between a tile and the detail page, in the order
/// `SMTH_GALLERY_ELEMENTS` counts them.
const PARTS: [&str; 5] = ["photo", "title", "star", "date", "author"];

/// How far the photo is dragged down for the whole way back to its tile.
const DRAG_FULL: f64 = 320.0;

/// libadwaita's corner radius for a dialog's sheet (`$dialog_radius`).
const DIALOG_RADIUS: f64 = 15.0;

const CSS: &str = "
.gallery-tile { padding: 6px; }
.gallery-hero { background: alpha(currentColor, 0.06); }
.gallery-card { background-color: var(--window-bg-color); }
";

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

mod counted {
    use super::*;

    /// A bin that counts how often it is laid out.
    #[derive(Default)]
    pub struct Counted {
        pub allocs: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Counted {
        const NAME: &'static str = "GalleryCounted";
        type Type = super::Counted;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for Counted {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Counted {
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.allocs.set(self.allocs.get() + 1);
            self.parent_size_allocate(width, height, baseline);
        }
    }
}

glib::wrapper! {
    pub struct Counted(ObjectSubclass<counted::Counted>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Counted {
    fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let this: Self = glib::Object::new();
        child.set_parent(&this);
        this
    }

    fn allocs(&self) -> u64 {
        self.imp().allocs.get()
    }
}

/// A stand-in for a photo: a gradient with a sun and hills, different for every `n`.
fn photo(n: usize) -> gdk::Texture {
    let (w, h) = (640_usize, 480_usize);
    let hue = (n as f64 * 47.0) % 360.0;
    let rgb = |hue: f64, light: f64| -> [f64; 3] {
        let f = |k: f64| {
            let k = (k + hue / 30.0) % 12.0;
            light - 0.45 * light.min(1.0 - light) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0) * 2.0
        };
        [f(0.0), f(8.0), f(4.0)]
    };
    let (sky_top, sky_low, hill, sun) = (rgb(hue, 0.35), rgb(hue + 40.0, 0.7), rgb(hue + 150.0, 0.3), rgb(hue + 60.0, 0.9));
    let (sx, sy) = (120.0 + (n * 83 % 400) as f64, 110.0 + (n * 31 % 120) as f64);
    let mut data = vec![0_u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let t = y as f64 / h as f64;
            let mut c = [0.0; 3];
            for k in 0..3 {
                c[k] = sky_top[k] + (sky_low[k] - sky_top[k]) * t;
            }
            let d = ((x as f64 - sx).powi(2) + (y as f64 - sy).powi(2)).sqrt();
            if d < 46.0 {
                c = sun;
            }
            let ridge = 330.0 + 46.0 * ((x as f64 / 90.0) + n as f64).sin() + 18.0 * ((x as f64 / 31.0) + 2.0 * n as f64).sin();
            if y as f64 > ridge {
                let shade = 1.0 - 0.35 * ((y as f64 - ridge) / 150.0).min(1.0);
                c = [hill[0] * shade, hill[1] * shade, hill[2] * shade];
            }
            let p = (y * w + x) * 4;
            data[p] = (c[0].clamp(0.0, 1.0) * 255.0) as u8;
            data[p + 1] = (c[1].clamp(0.0, 1.0) * 255.0) as u8;
            data[p + 2] = (c[2].clamp(0.0, 1.0) * 255.0) as u8;
            data[p + 3] = 255;
        }
    }
    gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(data), w * 4).upcast()
}

/// The five elements of one end (a tile, or the detail page), in the order of [`PARTS`].
struct Parts {
    elements: [SharedElement; 5],
    picture: gtk::Picture,
    title: gtk::Label,
    star: gtk::Image,
    date: gtk::Label,
    author: gtk::Label,
}

impl Parts {
    fn new(large: bool) -> Parts {
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        let title = gtk::Label::builder().xalign(0.0).css_classes([if large { "title-1" } else { "heading" }]).build();
        let star = gtk::Image::builder().pixel_size(if large { 32 } else { 16 }).build();
        let date = gtk::Label::builder().xalign(0.0).css_classes(if large { vec!["title-4"] } else { vec!["caption", "dim-label"] }).build();
        let author = gtk::Label::builder().xalign(0.0).css_classes(if large { vec!["title-4"] } else { vec!["caption"] }).build();
        let elements: [SharedElement; 5] = std::array::from_fn(|_| SharedElement::unkeyed());
        for element in &elements {
            // Text and icons keep their proportions on the way; the photo has the same
            // shape on both pages.
            element.set_scale_fit(ScaleFit::Contain);
            element.set_scale_xalign(0.0);
            element.set_picture(picture_policy());
            if std::env::var("SMTH_GALLERY_RESIZE").is_ok_and(|v| v == "clip") {
                element.set_resize(SharedResize::Clip);
            }
        }
        // The photo covers its box, cropped around its centre like the tile's picture.
        elements[0].set_scale_fit(ScaleFit::Cover);
        elements[0].set_scale_xalign(0.5);
        elements[0].set_scale_yalign(0.5);
        elements[1].set_child(Some(title.clone()));
        elements[2].set_child(Some(star.clone()));
        elements[3].set_child(Some(date.clone()));
        elements[4].set_child(Some(author.clone()));
        Parts { elements, picture, title, star, date, author }
    }

    /// Show photo `n`, with the first `shared` elements keyed to it.
    fn show(&self, n: usize, texture: &gdk::Texture, starred: bool, shared: usize) {
        let (title, date, author) = PHOTOS[n];
        self.picture.set_paintable(Some(texture));
        self.picture.set_alternative_text(Some(title));
        self.title.set_label(title);
        self.star.set_icon_name(Some(if starred { "starred-symbolic" } else { "non-starred-symbolic" }));
        self.date.set_label(date);
        self.author.set_label(author);
        for (k, element) in self.elements.iter().enumerate() {
            element.set_key((k < shared).then(|| key(k, n)));
        }
    }
}

/// `SMTH_GALLERY_PICTURE`: `always` (or `1`), `never`, or the default, `auto`.
fn picture_policy() -> SharedPicture {
    match std::env::var("SMTH_GALLERY_PICTURE").as_deref() {
        Ok("never") => SharedPicture::Never,
        Ok("auto") | Err(_) => SharedPicture::Auto,
        Ok(_) => SharedPicture::Always,
    }
}

fn key(part: usize, n: usize) -> String {
    format!("{}-{n}", PARTS[part])
}

/// The drag that closes a photo: its transition, and the last two points (progress,
/// time) for its speed.
struct Drag {
    transition: SharedTransition,
    points: [(f64, Instant); 2],
}

/// How the two pages are held.
enum Pages {
    /// In an `AdwNavigationView` that the layer follows (the default).
    Nav { view: adw::NavigationView, root: adw::NavigationPage, detail: adw::NavigationPage },
    /// In a `GtkStack`, with transitions the app begins itself (`SMTH_GALLERY_STACK`).
    Stack { stack: gtk::Stack, back: gtk::Button, title: adw::WindowTitle },
}

/// How the details dialog is shown (`SMTH_DIALOG`).
#[derive(Clone, Copy, PartialEq)]
enum DialogKind {
    /// libadwaita's choice: floating, or a bottom sheet in a narrow window.
    Auto,
    Floating,
    Sheet,
    /// An `AdwAlertDialog` with the photo as its extra child.
    Alert,
}

impl DialogKind {
    fn from_env() -> Self {
        match std::env::var("SMTH_DIALOG").as_deref() {
            Ok("floating") => Self::Floating,
            Ok("sheet") | Ok("bottom") => Self::Sheet,
            Ok("alert") => Self::Alert,
            _ => Self::Auto,
        }
    }
}

/// `SMTH_DIALOG_CURVE`: the curve the photo flies into and out of the details dialog on,
/// instead of in step with the dialog's sheet: `expressive` (Material's expressive
/// spatial spring), `expressive-slow`, or `material` (300 ms on the emphasized curve).
fn dialog_curve() -> Option<Curve> {
    match std::env::var("SMTH_DIALOG_CURVE").as_deref() {
        Ok("expressive") => Some(Preset::ExpressiveSpatialDefault.into()),
        Ok("expressive-slow") => Some(Preset::ExpressiveSpatialSlow.into()),
        Ok("material") => Some(ContainerTransform::material_curve()),
        Ok(other) => {
            eprintln!("SMTH_DIALOG_CURVE={other}: expected expressive, expressive-slow or material; following the sheet");
            None
        }
        Err(_) => None,
    }
}

/// How far along `curve` a flight that started from rest is `t` seconds in.
fn curve_progress(curve: Curve, t: f64) -> f64 {
    match curve {
        Curve::Spring(p) => gtk_smth::spring::Spring::moving(p, 0.0, 1.0, 0.0, 0.0).value(t),
        Curve::Timed(p) => gtk_smth::timed::Timed::moving(p, 0.0, 1.0, 0.0, 0.0).value(t),
    }
}

/// The details dialog: the photo (its element keyed like the photo's on the grid and the
/// page, so it flies into the dialog and back), its title and credits. With
/// `SMTH_DIALOG_CONTAINER`, the dialog's whole content is the element instead, a
/// container transform from the photo.
struct Details {
    dialog: adw::Dialog,
    parts: Parts,
    whole: Option<SharedElement>,
}

impl Details {
    /// The element that flies: the photo's, or the whole content's.
    fn flying(&self) -> &SharedElement {
        self.whole.as_ref().unwrap_or(&self.parts.elements[0])
    }

    fn new(kind: DialogKind) -> Details {
        let parts = Parts::new(false);
        parts.picture.set_size_request(320, 240);
        parts.elements[0].set_child(Some(parts.picture.clone()));
        let credits = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
        credits.append(&parts.elements[3]);
        credits.append(&parts.elements[4]);
        let dialog: adw::Dialog = if kind == DialogKind::Alert {
            let alert = adw::AlertDialog::new(None, None);
            alert.add_response("close", "Close");
            let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
            column.append(&parts.elements[0]);
            column.append(&credits);
            alert.set_extra_child(Some(&column));
            alert.upcast()
        } else {
            let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(24).margin_end(24).margin_bottom(24).build();
            parts.elements[0].set_halign(gtk::Align::Center);
            column.append(&parts.elements[0]);
            parts.elements[1].set_halign(gtk::Align::Center);
            column.append(&parts.elements[1]);
            column.append(&credits);
            let view = adw::ToolbarView::new();
            view.add_top_bar(&adw::HeaderBar::new());
            view.set_content(Some(&column));
            let dialog = adw::Dialog::builder().title("Details").build();
            if std::env::var_os("SMTH_DIALOG_CONTAINER").is_some() {
                // (The sheet draws the dialog's background; flying without it, the
                // content brings its own, with the sheet's corners.)
                view.add_css_class("gallery-card");
                let whole = SharedElement::unkeyed();
                whole.set_radius(DIALOG_RADIUS);
                whole.set_child(Some(view));
                whole.set_mode(SharedMode::Bounds);
                whole.set_fade_mode(FadeMode::Through);
                whole.clear_scrim();
                dialog.set_child(Some(&whole));
            } else {
                dialog.set_child(Some(&view));
            }
            match kind {
                DialogKind::Floating => dialog.set_presentation_mode(adw::DialogPresentationMode::Floating),
                DialogKind::Sheet => dialog.set_presentation_mode(adw::DialogPresentationMode::BottomSheet),
                _ => {}
            }
            dialog
        };
        let whole = dialog.child().and_downcast::<SharedElement>();
        Details { dialog, parts, whole }
    }
}

struct Gallery {
    window: adw::ApplicationWindow,
    layer: TransitionLayer,
    pages: Pages,
    grid: gtk::FlowBox,
    grid_scroll: gtk::ScrolledWindow,
    textures: Vec<gdk::Texture>,
    tiles: Vec<Parts>,
    detail: Parts,
    /// Counts the large photo's layouts.
    hero: Counted,
    /// The photo on the detail page (or the one being closed).
    current: Cell<Option<usize>>,
    /// How many of the five elements are shared.
    shared: usize,
    /// How long the large photo takes to load.
    slow: Cell<Duration>,
    /// The drag that closes the photo, while it lasts.
    drag: RefCell<Option<Drag>>,
    /// Transitions that ended at their targets, and back at their sources.
    finished: Cell<(u32, u32)>,
    details: Details,
}

impl Gallery {
    fn keys(&self, n: usize) -> Vec<String> {
        (0..self.shared).map(|k| key(k, n)).collect()
    }

    fn is_stack(&self) -> bool {
        matches!(self.pages, Pages::Stack { .. })
    }

    fn on_detail(&self) -> bool {
        match &self.pages {
            Pages::Nav { view, detail, .. } => view.visible_page().as_ref() == Some(detail),
            Pages::Stack { stack, .. } => stack.visible_child_name().as_deref() == Some("detail"),
        }
    }

    /// Whether the pages are in a transition of their own.
    fn pages_busy(&self) -> bool {
        match &self.pages {
            Pages::Nav { root, detail, .. } => root.is_mapped() && detail.is_mapped(),
            Pages::Stack { stack, .. } => stack.is_transition_running(),
        }
    }

    /// How much of the detail page the navigation view shows (1: all of it).
    fn detail_shown(&self) -> Option<f64> {
        let Pages::Nav { view, detail, .. } = &self.pages else { return None };
        let offset = detail.compute_point(view, &gtk::graphene::Point::zero())?.x() as f64;
        Some((1.0 - offset.abs() / view.width().max(1) as f64).clamp(0.0, 1.0))
    }

    /// The stack's page (the navigation view switches its own).
    fn show_page(&self, detail: bool, transition: gtk::StackTransitionType) {
        let Pages::Stack { stack, back, title } = &self.pages else { return };
        stack.set_visible_child_full(if detail { "detail" } else { "grid" }, transition);
        back.set_visible(detail);
        title.set_title(self.current.get().filter(|_| detail).map_or("Gallery", |n| PHOTOS[n].0));
    }

    /// Open photo `n`: fill the detail page, begin the transition, switch the page.
    fn open(self: &Rc<Self>, n: usize) {
        if self.drag.borrow().is_some() {
            return;
        }
        self.detail.show(n, &self.textures[n], n.is_multiple_of(3), self.shared);
        self.current.set(Some(n));
        let slow = self.slow.get();
        if !slow.is_zero() {
            // The photo "loads": its element isn't ready until it has.
            let hero = self.detail.elements[0].clone();
            hero.set_postponed(true);
            glib::timeout_add_local_once(slow, move || hero.set_postponed(false));
        }
        match &self.pages {
            // Pushing the page is all it takes: the layer follows the view.
            Pages::Nav { view, detail, .. } => {
                detail.set_title(PHOTOS[n].0);
                if view.visible_page().as_ref() != Some(detail) {
                    view.push(detail);
                }
            }
            Pages::Stack { .. } => {
                self.layer.begin_transition_for(self.keys(n));
                self.show_page(true, gtk::StackTransitionType::Crossfade);
            }
        }
    }

    /// Back to the grid.
    fn close(self: &Rc<Self>) {
        let Some(n) = self.current.get() else { return };
        if !self.on_detail() || self.drag.borrow().is_some() {
            return;
        }
        match &self.pages {
            Pages::Nav { view, .. } => {
                view.pop();
            }
            Pages::Stack { .. } => {
                self.layer.begin_transition_for(self.keys(n));
                self.show_page(false, gtk::StackTransitionType::Crossfade);
            }
        }
    }

    /// The photo is dragged down by `dy`: the transition back to the grid follows it.
    fn drag_to(self: &Rc<Self>, dy: f64) {
        if !self.is_stack() {
            return;
        }
        let Some(n) = self.current.get() else { return };
        let progress = (dy / DRAG_FULL).clamp(0.0, 1.0);
        let now = Instant::now();
        let mut drag = self.drag.borrow_mut();
        match drag.as_mut() {
            Some(drag) => {
                drag.transition.seek(progress);
                drag.points = [drag.points[1], (progress, now)];
            }
            None if dy > 8.0 && self.on_detail() => {
                let transition = self.layer.begin_transition_for(self.keys(n));
                transition.seek(progress);
                // Back at the sources (let go early): the detail page again.
                let me = Rc::downgrade(self);
                transition.connect_finished(move |_, committed| {
                    if let Some(me) = me.upgrade()
                        && !committed
                    {
                        me.show_page(true, gtk::StackTransitionType::None);
                    }
                });
                *drag = Some(Drag { transition, points: [(progress, now), (progress, now)] });
                drop(drag);
                // The grid shows at once under the photo: the drag is the transition.
                self.show_page(false, gtk::StackTransitionType::None);
            }
            None => {}
        }
    }

    /// The drag ended: on to the tile if it went far or fast enough, else back.
    fn drag_end(&self, cancelled: bool) {
        let Some(Drag { transition, points: [(p0, t0), (p1, t1)] }) = self.drag.borrow_mut().take() else { return };
        let dt = t1.duration_since(t0).as_secs_f64();
        let velocity = if dt > 0.0 && t1.elapsed() < Duration::from_millis(100) { (p1 - p0) / dt } else { 0.0 };
        let commit = !cancelled && (p1 + 0.15 * velocity > 0.35);
        transition.finish(commit, velocity);
    }

    /// Show photo `n`'s details in a dialog: its photo flies into the dialog (from the
    /// tile, or from the page if that is open) and back when the dialog closes.
    fn show_details(self: &Rc<Self>, n: usize) {
        if self.details.dialog.parent().is_some() {
            return;
        }
        // (The photo only: the title and the credits are the dialog's own. Or the whole
        // content, keyed like the photo.)
        let whole = self.details.whole.as_ref();
        self.details.parts.show(n, &self.textures[n], n.is_multiple_of(3), if whole.is_some() { 0 } else { self.shared.min(1) });
        if let Some(whole) = whole {
            whole.set_key((self.shared > 0).then(|| key(0, n)));
        }
        if let Some(alert) = self.details.dialog.downcast_ref::<adw::AlertDialog>() {
            alert.set_heading(Some(PHOTOS[n].0));
        }
        self.details.dialog.set_title(PHOTOS[n].0);
        self.details.dialog.present(Some(&self.window));
    }

    /// The details dialog's sheet: how far open it is (its dimming's opacity, which
    /// libadwaita sets to that), 0 when it isn't shown.
    fn details_open(&self) -> f64 {
        fn find(w: &gtk::Widget) -> Option<gtk::Widget> {
            let mut c = w.first_child();
            while let Some(child) = c {
                if child.css_name() == "dimming" && child.parent().is_some_and(|p| matches!(p.css_name().as_str(), "floating-sheet" | "bottom-sheet")) {
                    return Some(child);
                }
                if let Some(found) = find(&child) {
                    return Some(found);
                }
                c = child.next_sibling();
            }
            None
        }
        if self.details.dialog.parent().is_none() {
            return 0.0;
        }
        find(self.details.dialog.upcast_ref()).map_or(0.0, |d| if d.is_child_visible() { d.opacity() } else { 0.0 })
    }

    /// Where `widget` is, in the layer.
    fn rect(&self, widget: &impl IsA<gtk::Widget>) -> Rect {
        let b = widget.as_ref().compute_bounds(&self.layer).unwrap_or_else(gtk::graphene::Rect::zero);
        Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
    }

    /// The photo's flight, if it flies.
    fn photo_flight(&self) -> Option<gtk_smth::__private::FlightInfo> {
        let n = self.current.get()?;
        self.layer.shared_flights().into_iter().find(|f| f.key.as_name() == Some(key(0, n).as_str()))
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
    let shared = std::env::var("SMTH_GALLERY_ELEMENTS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(PARTS.len()).min(PARTS.len());
    let textures: Vec<gdk::Texture> = (0..PHOTOS.len()).map(photo).collect();

    // The grid: a tile per photo.
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .activate_on_single_click(true)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(6)
        .row_spacing(6)
        .column_spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .valign(gtk::Align::Start)
        .build();
    let mut tiles = Vec::new();
    for (n, texture) in textures.iter().enumerate() {
        let parts = Parts::new(false);
        // The tile's photo fills the tile's width at a fixed height (cropped: `Cover`).
        parts.picture.set_size_request(150, 120);
        parts.elements[0].set_child(Some(parts.picture.clone()));
        let line = gtk::Box::builder().spacing(6).build();
        parts.elements[1].set_hexpand(true);
        parts.elements[1].set_halign(gtk::Align::Start);
        line.append(&parts.elements[1]);
        line.append(&parts.elements[2]);
        let credits = gtk::Box::builder().spacing(6).build();
        credits.append(&parts.elements[3]);
        credits.append(&parts.elements[4]);
        let tile = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).css_classes(["gallery-tile"]).build();
        tile.append(&parts.elements[0]);
        tile.append(&line);
        tile.append(&credits);
        parts.show(n, texture, n.is_multiple_of(3), shared);
        grid.append(&tile);
        tiles.push(parts);
    }
    let grid_scroll = gtk::ScrolledWindow::builder().child(&grid).hscrollbar_policy(gtk::PolicyType::Never).build();

    // The detail page: the photo large, its title and credits under it, some text.
    let detail = Parts::new(true);
    let hero = Counted::new(&gtk::AspectFrame::builder().ratio(4.0 / 3.0).obey_child(false).child(&detail.picture).css_classes(["gallery-hero"]).build());
    detail.elements[0].set_child(Some(hero.clone()));
    let line = gtk::Box::builder().spacing(12).build();
    detail.elements[1].set_hexpand(true);
    detail.elements[1].set_halign(gtk::Align::Start);
    line.append(&detail.elements[1]);
    detail.elements[2].set_valign(gtk::Align::Center);
    line.append(&detail.elements[2]);
    let credits = gtk::Box::builder().spacing(12).build();
    credits.append(&detail.elements[3]);
    credits.append(&detail.elements[4]);
    let text = gtk::Label::builder()
        .label("Drag the photo down to put it back in the grid, or go back with the button, Escape or Alt+←. Open another one while this one is still on its way: the photo, the title, the star and the credits turn around from where they are.")
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(12).margin_end(12).margin_top(12).margin_bottom(12).build();
    column.append(&detail.elements[0]);
    column.append(&line);
    column.append(&credits);
    column.append(&text);
    let detail_page = gtk::ScrolledWindow::builder()
        .child(&adw::Clamp::builder().child(&column).maximum_size(560).build())
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();

    // The layer: around both pages, so an element can be drawn above either on its way.
    let layer = TransitionLayer::new();
    gtk_smth_demos::toggles::software_effects_from_env(&layer);
    if let Some(curve) = dialog_curve() {
        layer.set_dialog_curve(curve);
    }
    let slow = gtk::ToggleButton::builder().label("Slow photos").tooltip_text("The large photo takes a moment to load: its element waits at the tile").build();
    let stack_mode = std::env::var_os("SMTH_GALLERY_STACK").is_some();
    let info = gtk::Button::builder().icon_name("dialog-information-symbolic").tooltip_text("Details").build();
    let (pages, content): (Pages, gtk::Widget) = if stack_mode {
        let stack = gtk::Stack::builder().transition_duration(200).vexpand(true).build();
        stack.add_named(&grid_scroll, Some("grid"));
        stack.add_named(&detail_page, Some("detail"));
        layer.set_child(Some(&stack));
        let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Back").visible(false).build();
        let title = adw::WindowTitle::new("Gallery", "");
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        header.pack_start(&back);
        header.pack_end(&slow);
        header.pack_end(&info);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&layer));
        (Pages::Stack { stack, back, title }, view.upcast())
    } else {
        let page = |title: &str, tag: &str, header: adw::HeaderBar, content: &gtk::ScrolledWindow| {
            let view = adw::ToolbarView::new();
            view.add_top_bar(&header);
            view.set_content(Some(content));
            adw::NavigationPage::builder().title(title).tag(tag).child(&view).build()
        };
        let header = adw::HeaderBar::new();
        header.pack_end(&slow);
        let root = page("Gallery", "grid", header, &grid_scroll);
        let detail_header = adw::HeaderBar::new();
        detail_header.pack_end(&info);
        let detail = page("Photo", "detail", detail_header, &detail_page);
        let view = adw::NavigationView::new();
        view.add(&root);
        layer.set_child(Some(&view));
        // All the layer needs to know: which view's pages to follow.
        layer.set_navigation_view(Some(&view));
        (Pages::Nav { view, root, detail }, layer.clone().upcast())
    };
    // A window with the hook that draws the photo flying into the details dialog above
    // the dialog (it is an `AdwApplicationWindow`).
    let window = gtk_smth::SmthApplicationWindow::new(app).dynamic_cast::<adw::ApplicationWindow>().expect("libadwaita's window");
    window.set_title(Some("Gallery"));
    window.set_default_size(900, 700);
    window.set_content(Some(&content));

    let gallery = Rc::new(Gallery {
        window: window.clone(),
        layer: layer.clone(),
        pages,
        grid: grid.clone(),
        grid_scroll,
        textures,
        tiles,
        detail,
        hero,
        current: Cell::new(None),
        shared,
        slow: Cell::new(Duration::ZERO),
        drag: RefCell::default(),
        finished: Cell::new((0, 0)),
        details: Details::new(DialogKind::from_env()),
    });
    // The details of the open photo, or of a tile (right click, or a long press).
    let g = gallery.clone();
    info.connect_clicked(move |_| {
        if let Some(n) = g.current.get().filter(|_| g.on_detail()) {
            g.show_details(n);
        }
    });
    for (n, tile) in gallery.tiles.iter().enumerate() {
        let Some(tile) = tile.elements[0].parent() else { continue };
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let g = gallery.clone();
        click.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            g.show_details(n);
        });
        tile.add_controller(click);
        let press = gtk::GestureLongPress::builder().touch_only(true).build();
        let g = gallery.clone();
        press.connect_pressed(move |gesture, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            g.show_details(n);
        });
        tile.add_controller(press);
    }
    let g = gallery.clone();
    grid.connect_child_activated(move |_, child| g.open(child.index() as usize));
    if let Pages::Stack { back, .. } = &gallery.pages {
        let g = gallery.clone();
        back.connect_clicked(move |_| g.close());
    }
    let g = gallery.clone();
    slow.connect_toggled(move |b| g.slow.set(Duration::from_millis(if b.is_active() { 220 } else { 0 })));
    let g = Rc::downgrade(&gallery);
    layer.connect_transition_finished(move |_, _, committed| {
        if let Some(g) = g.upgrade() {
            let (yes, no) = g.finished.get();
            g.finished.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
        }
    });
    if stack_mode {
        stack_input(&gallery);
    }

    let stats = {
        let g = Rc::downgrade(&gallery);
        FrameStats::attach(&layer, move || g.upgrade().is_some_and(|g| g.pages_busy() || !g.layer.shared_flights().is_empty()))
    };
    if let Some(path) = std::env::var_os("SMTH_GALLERY") {
        script(app, &gallery, path.into());
    } else if let Some(seconds) = std::env::var("SMTH_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        bench(app, &gallery, &stats, seconds);
    } else if std::env::var_os("SMTH_GALLERY_PROBE").is_some() {
        probe(&gallery);
    } else if let Some(seconds) = std::env::var("SMTH_DIALOG_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        dialog_bench(app, &gallery, seconds);
    } else if let Some(path) = std::env::var_os("SMTH_GALLERY_DIALOG") {
        dialog_script(app, &gallery, path.into());
    } else if std::env::var_os("SMTH_GALLERY_DIALOG_PROBE").is_some() {
        dialog_probe(&gallery);
    }
    window.present();
}

/// The stack's own input (a navigation view brings its own): Escape and Alt+← go back,
/// and dragging the photo down closes it.
fn stack_input(gallery: &Rc<Gallery>) {
    let (window, layer) = (&gallery.window, &gallery.layer);
    let keys = gtk::ShortcutController::new();
    keys.set_scope(gtk::ShortcutScope::Managed);
    for trigger in ["Escape", "<Alt>Left"] {
        let g = gallery.clone();
        keys.add_shortcut(gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string(trigger), Some(gtk::CallbackAction::new(move |_, _| {
            g.close();
            glib::Propagation::Stop
        }))));
    }
    window.add_controller(keys);
    // Dragging the photo down closes it.
    let drag = gtk::GestureDrag::new();
    let g = gallery.clone();
    drag.connect_drag_update(move |gesture, _, dy| {
        if g.drag.borrow().is_none() && dy > 8.0 {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
        g.drag_to(dy);
    });
    let g = gallery.clone();
    drag.connect_drag_end(move |_, _, _| g.drag_end(false));
    let g = gallery.clone();
    drag.connect_cancel(move |_, _| g.drag_end(true));
    // On the layer: the photo's own page is gone while it is dragged.
    layer.add_controller(drag);
}

fn bench(app: &adw::Application, gallery: &Rc<Gallery>, stats: &Rc<FrameStats>, seconds: u64) {
    let (g, s, a) = (gallery.clone(), stats.clone(), app.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        s.reset();
        let start = g.hero.allocs();
        let switches = Rc::new(Cell::new(0_u32));
        let (g2, n) = (g.clone(), switches.clone());
        let pictures = g.layer.shared_picture_counts();
        glib::timeout_add_local(Duration::from_millis(700), move || {
            if g2.on_detail() {
                g2.close()
            } else {
                g2.open(7)
            }
            n.set(n.get() + 1);
            glib::ControlFlow::Continue
        });
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = g.window.clone();
            glib::timeout_add_local_once(Duration::from_millis(790), move || {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join("gallery-bench.png"));
            });
        }
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            let st = s.get();
            let frames = st.frames.max(1) as f64;
            let (takes, hits) = g.layer.shared_picture_counts();
            println!(
                "shared {} of 5 ({}){}: {} · {:.2} photo layouts/frame · {} page switches · finished {:?} · pictures: {} taken, {} frames drawn from one",
                g.shared,
                match picture_policy() {
                    SharedPicture::Always => "always pictures",
                    SharedPicture::Never => "always live",
                    _ => "auto",
                },
                if std::env::var("SMTH_GALLERY_RESIZE").is_ok_and(|v| v == "clip") { " (clip)" } else { "" },
                st.summary(),
                (g.hero.allocs() - start) as f64 / frames,
                switches.get(),
                g.finished.get(),
                takes - pictures.0,
                hits - pictures.1,
            );
            println!("{}", st.phases_summary());
            println!("{}", st.presented_summary());
            a.quit();
        });
    });
}

/// `SMTH_DIALOG_BENCH=<seconds>`: opens photo 7's details dialog from the grid and closes
/// it every 700 ms for that long, and prints the frame stats of the frames in which the
/// dialog moves. With `SMTH_GALLERY_ELEMENTS=0` the photo isn't shared: the same dialog
/// without a flight.
fn dialog_bench(app: &adw::Application, gallery: &Rc<Gallery>, seconds: u64) {
    let g = Rc::downgrade(gallery);
    let stats = FrameStats::attach(&gallery.window, move || g.upgrade().is_some_and(|g| (0.02..0.98).contains(&g.details_open())));
    // (`SMTH_DIALOG_METER=1`: the window's content's snapshot apart from the rest.)
    if std::env::var_os("SMTH_DIALOG_METER").is_some()
        && let Some(content) = gallery.window.content()
    {
        gallery.window.set_content(None::<&gtk::Widget>);
        gallery.window.set_content(Some(&stats.meter(&content)));
    }
    let (g, s, a) = (gallery.clone(), stats.clone(), app.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        s.reset();
        let g2 = g.clone();
        let opened = Rc::new(Cell::new(0_u32));
        let o = opened.clone();
        glib::timeout_add_local(Duration::from_millis(700), move || {
            if g2.details.dialog.parent().is_some() {
                g2.details.dialog.close();
            } else {
                g2.show_details(7);
                o.set(o.get() + 1);
            }
            glib::ControlFlow::Continue
        });
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            let st = s.get();
            println!("dialog, shared {}: {} · {} openings · finished {:?}", g.shared.min(1), st.summary(), opened.get(), g.finished.get());
            println!("{}", st.phases_summary());
            println!("{}", st.presented_summary());
            a.quit();
        });
    });
}

/// What one painted frame showed of the current photo.
#[derive(Clone, Copy, Debug)]
struct Sample {
    /// The flight's box, if the photo flies.
    flight: Option<Rect>,
    /// The photo is drawn in place somewhere (on the detail page or in its tile).
    in_place: bool,
    /// How much of the detail page the navigation view showed.
    shown: Option<f64>,
}

fn close_to(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

fn lerp(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w + (b.w - a.w) * t, a.h + (b.h - a.h) * t)
}

/// The largest change of the box's width from one frame to the next.
fn largest_step(samples: &[Sample]) -> f64 {
    let widths: Vec<f64> = samples.iter().filter_map(|s| s.flight.map(|r| r.w)).collect();
    widths.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max)
}

/// The scripted tour: open and close a photo, turn around mid-flight (both ways), a
/// photo that loads slowly, the drag that closes (let go early, then all the way), and a
/// tile far down the scrolled grid. Checks wait for their condition (`Tour`), so slow
/// frames make the tour longer, not wrong.
fn script(app: &adw::Application, gallery: &Rc<Gallery>, path_out: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let tour = Tour::new(1500);
    let g = gallery.clone();
    let full = move || level(&g.layer) == MotionLevel::Full;
    let moving = full();
    let shot = |ms: u64, name: &'static str| {
        let w = gallery.window.clone();
        tour.at(ms, move || {
            if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join(name));
            }
        });
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path_out.as_os_str() != "-" {
        let (r, window) = (recorder.clone(), gallery.window.clone());
        tour.at(0, move || match Recorder::start(&window, &path_out) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    // Every painted frame: where the photo is drawn.
    let samples: Rc<RefCell<Vec<Sample>>> = Rc::default();
    let (g, s) = (gallery.clone(), samples.clone());
    gallery.window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (g, s) = (g.clone(), s.clone());
        clock.connect_after_paint(move |_| {
            let Some(n) = g.current.get() else { return };
            let shown = |e: &SharedElement| e.is_mapped() && !e.is_hidden_in_place();
            let page = g.detail.elements[0].is_mapped().then(|| g.detail_shown()).flatten();
            s.borrow_mut().push(Sample { flight: g.photo_flight().map(|f| f.rect), in_place: shown(&g.detail.elements[0]) || shown(&g.tiles[n].elements[0]), shown: page });
        });
    });
    let calm = |g: &Gallery| g.layer.shared_flights().is_empty() && !g.pages_busy();
    let stack_mode = gallery.is_stack();
    // With reduced motion a navigation view crossfades its pages and nothing flies (the
    // elements fade with their pages); the stack's elements crossfade in the layer.
    let flies = moving || stack_mode;
    // How the transitions so far must have ended: (at their targets, at their sources).
    let ended: Rc<Cell<(u32, u32)>> = Rc::default();
    let expect = |targets: u32, sources: u32| {
        let (a, b) = ended.get();
        ended.set(if flies { (a + targets, b + sources) } else { (0, 0) });
        ended.get()
    };
    // The tile's and the hero's resting places, measured when each is shown.
    let tile_rect: Rc<Cell<Rect>> = Rc::default();
    let hero_rect: Rc<Cell<Rect>> = Rc::default();
    let note_tile = |ms: u64, n: usize| {
        // As a click would: the tile has the focus first (the grid scrolls to what has
        // the focus, and the navigation view gives the focus back on the way back).
        let g = gallery.clone();
        tour.at(ms - 150, move || {
            if let Some(child) = g.grid.child_at_index(n as i32) {
                child.grab_focus();
            }
        });
        // (The grid scrolls there smoothly: wait until it has stopped.)
        let (g, t, s) = (gallery.clone(), tile_rect.clone(), samples.clone());
        let seen: Cell<(f64, Option<Instant>)> = Cell::new((f64::NAN, None));
        let g2 = gallery.clone();
        let still = move || {
            let value = g2.grid_scroll.vadjustment().value();
            match seen.get() {
                (v, Some(since)) if v == value => since.elapsed() > Duration::from_millis(120),
                _ => {
                    seen.set((value, Some(Instant::now())));
                    false
                }
            }
        };
        tour.wait_then(ms, "the grid has stopped scrolling", still, move || {
            t.set(g.rect(&g.tiles[n].elements[0]));
            s.borrow_mut().clear();
        });
    };
    // On a navigation view: the largest distance, over the frames seen, of the photo's
    // box from where the page's progress puts it between `tile` and `hero`.
    let off_path = |samples: &[Sample], tile: Rect, hero: Rect| -> f64 {
        samples
            .iter()
            .filter_map(|s| Some((s.flight?, s.shown?)))
            .map(|(r, shown)| {
                let want = lerp(tile, hero, shown);
                [(r.w - want.w).abs(), (r.h - want.h).abs(), (r.y - want.y).abs()].into_iter().fold(0.0, f64::max)
            })
            .fold(0.0, f64::max)
    };
    let open = |ms: u64, n: usize| {
        let g = gallery.clone();
        tour.at(ms, move || g.open(n));
    };
    let close = |ms: u64| {
        let (g, s) = (gallery.clone(), samples.clone());
        tour.at(ms, move || {
            s.borrow_mut().clear();
            g.close();
        });
    };
    let landed = |ms: u64, what: &'static str, detail: bool| {
        let (g, h) = (gallery.clone(), hero_rect.clone());
        tour.check(ms, what, move || {
            let done = calm(&g) && g.on_detail() == detail;
            if done && detail {
                h.set(g.rect(&g.detail.elements[0]));
            }
            done
        });
    };
    // No frame showed the photo nowhere, or twice.
    let seamless = |ms: u64, what: &'static str| {
        let (t, s, g) = (tour.clone(), samples.clone(), gallery.clone());
        tour.at(ms, move || {
            let s = s.borrow();
            let gaps = s.iter().filter(|s| s.flight.is_none() && !s.in_place).count();
            let twice = s.iter().filter(|s| s.flight.is_some() && s.in_place).count();
            let ok = g.shared == 0 || (gaps == 0 && twice == 0 && !s.is_empty());
            if !ok {
                println!("  {} frames: {gaps} without the photo, {twice} with it twice", s.len());
            }
            t.report(what, ok);
        });
    };

    let (g, t) = (gallery.clone(), tour.clone());
    tour.at(200, move || {
        let registered: usize = (0..PHOTOS.len()).map(|n| g.layer.n_shared_elements(key(0, n).as_str())).sum();
        t.report("every tile's photo is registered with the layer", registered == if g.shared > 0 { PHOTOS.len() } else { 0 });
    });
    shot(300, "1-grid.png");

    // Open a photo.
    note_tile(500, 4);
    open(520, 4);
    let (g, t, tr) = (gallery.clone(), tour.clone(), tile_rect.clone());
    if flies {
    tour.wait_then(540, "the elements take off", { let g = gallery.clone(); move || g.layer.shared_flights().len() == g.shared && g.photo_flight().is_some_and(|f| f.stage == "flying") }, move || {
        let flight = g.photo_flight().expect("flying");
        if let Some(shown) = g.detail_shown() {
            t.report("the progress is how far the page is in", (flight.progress - shown).abs() < 1e-6);
        }
        t.report("open: every shared element flies", g.layer.shared_flights().len() == g.shared);
        t.report("the photo flies from its tile", close_to(flight.source, tr.get(), 1.0));
        if moving {
            t.report("it is drawn by the layer, not in place", g.detail.elements[0].is_hidden_in_place() && g.detail.elements[0].is_in_flight());
        } else {
            t.report("reduced motion: it crossfades in place", flight.crossfade);
        }
    });
    }
    shot(600, "2-opening.png");
    landed(700, "the photo lands on the detail page", true);
    let (g, t, s, tr, hr) = (gallery.clone(), tour.clone(), samples.clone(), tile_rect.clone(), hero_rect.clone());
    let want = expect(1, 0);
    tour.at(720, move || {
        let s = s.borrow();
        let boxes: Vec<Rect> = s.iter().filter_map(|s| s.flight).collect();
        if moving && !stack_mode {
            t.report("open: in step with the page in every frame", off_path(&s, tr.get(), hr.get()) < 1.5);
        }
        if moving {
            // (A navigation view's first frame is already a step in.)
            if stack_mode {
                t.report("the first frame draws it in the tile's box", boxes.first().is_some_and(|r| close_to(*r, tr.get(), 2.0)));
            }
            t.report("the last frame draws it in the hero's box", boxes.last().is_some_and(|r| close_to(*r, hr.get(), 2.0)));
            t.report("it grows all the way", boxes.windows(2).all(|w| w[1].w >= w[0].w - 0.01));
        }
        t.report("the transition ended at its targets", g.finished.get() == want);
        t.report("the large photo is drawn in place again", !g.detail.elements[0].is_hidden_in_place() && !g.detail.elements[0].is_in_flight());
    });
    seamless(730, "open: no frame without the photo, none with two");
    shot(800, "3-detail.png");

    // And back.
    expect(1, 0);
    close(1100);
    shot(1180, "4-closing.png");
    landed(1200, "back: the photo lands in its tile", false);
    let (t, s, tr, hr) = (tour.clone(), samples.clone(), tile_rect.clone(), hero_rect.clone());
    tour.at(1220, move || {
        let boxes: Vec<Rect> = s.borrow().iter().filter_map(|s| s.flight).collect();
        if moving && !stack_mode {
            t.report("back: in step with the page in every frame", off_path(&s.borrow(), tr.get(), hr.get()) < 1.5);
        }
        if moving && stack_mode {
            t.report("back: from the hero's box", boxes.first().is_some_and(|r| close_to(*r, hr.get(), 2.0)));
        }
        if moving {
            t.report("back: to the tile's box", boxes.last().is_some_and(|r| close_to(*r, tr.get(), 2.0)));
        }
    });
    seamless(1230, "back: no frame without the photo, none with two");

    // Turn around mid-flight: back while it opens.
    note_tile(1500, 7);
    open(1520, 7);
    // At the turn: how many frames were seen, the largest step so far, the progress.
    let turn: Rc<Cell<(usize, f64, f64)>> = Rc::default();
    let (g, s, tn) = (gallery.clone(), samples.clone(), turn.clone());
    tour.wait_then(1560, "the photo is on its way", { let (g, s) = (gallery.clone(), samples.clone()); move || !moving || (g.photo_flight().is_some_and(|f| f.progress > 0.3) && s.borrow().iter().filter(|s| s.flight.is_some()).count() >= 3) }, move || {
        let s = s.borrow();
        tn.set((s.len(), largest_step(&s), g.photo_flight().map_or(1.0, |f| f.progress)));
        drop(s);
        g.close();
    });
    landed(1700, "turned around: it lands back in its tile", false);
    let (g, t, s, tn, tr) = (gallery.clone(), tour.clone(), samples.clone(), turn.clone(), tile_rect.clone());
    // The stack's turn is a second transition taking over; the navigation view turns
    // its one transition around.
    let want = if stack_mode { expect(1, 1) } else { expect(0, 1) };
    tour.at(1720, move || {
        let s = s.borrow();
        let (at, before, progress) = tn.get();
        if moving {
            // (A navigation view's page jumps in when it is turned around; the photo
            // doesn't jump with it.)
            let after = largest_step(&s[at.saturating_sub(1).min(s.len())..]);
            let ok = after <= 2.5 * before + 3.0;
            if !ok {
                println!("  largest step {before:.1} px before the turn, {after:.1} px after");
            }
            // (Its speed before the turn is the measure: that takes a few frames.)
            if s[..at.min(s.len())].iter().filter(|s| s.flight.is_some()).count() >= 3 {
                t.report("no jump at the turn (it carries on with its speed)", ok);
            } else {
                println!("  (the turn came after fewer than three frames: no speed to compare with)");
            }
            let biggest = s.iter().filter_map(|s| s.flight.map(|r| r.w)).fold(0.0, f64::max);
            // (Only if the turn came in time: on a machine too busy to draw a frame
            // before the photo is nearly there, there is nothing left to turn.)
            // (On a navigation view how far the page gets before it turns is the
            // view's business; the photo is in step with it, checked above.)
            if !stack_mode {
            } else if progress < 0.7 {
                t.report("it never reached the hero's box", biggest < 0.95 * (g.layer.width() as f64 - 24.0).min(560.0));
            } else {
                println!("  (the turn came late, at {:.0} %: not checking how far it got)", progress * 100.0);
            }
            t.report("it ends in the tile's box", s.iter().rev().find_map(|s| s.flight).is_some_and(|r| close_to(r, tr.get(), 2.0)));
        }
        t.report("the interrupted transition ended away from its targets", g.finished.get() == want);
    });
    seamless(1730, "turn: no frame without the photo, none with two");

    // A photo that loads slowly: the element waits at the tile.
    let g = gallery.clone();
    tour.at(2000, move || g.slow.set(Duration::from_millis(220)));
    note_tile(2010, 9);
    open(2020, 9);
    if moving {
        let (g, t, tr) = (gallery.clone(), tour.clone(), tile_rect.clone());
        tour.wait_then(2060, "the photo waits", { let g = gallery.clone(); move || g.photo_flight().is_some_and(|f| f.stage == "waiting") }, move || {
            let flight = g.photo_flight().expect("waiting");
            t.report("slow photo: held at the tile while it loads", close_to(flight.rect, tr.get(), 1.0) && g.detail.elements[0].is_hidden_in_place());
        });
        shot(2100, "5-waiting.png");
        let g = gallery.clone();
        tour.check(2120, "slow photo: it takes off when the photo is there", move || g.photo_flight().is_some_and(|f| f.stage == "flying"));
    }
    landed(2400, "slow photo: it lands", true);
    expect(1, 0);
    let (t, s) = (tour.clone(), samples.clone());
    tour.at(2420, move || {
        if moving {
            let step = largest_step(&s.borrow());
            t.report("slow photo: it catches up without a jump", step < 120.0);
        }
    });
    seamless(2430, "slow photo: no frame without the photo, none with two");
    let g = gallery.clone();
    tour.at(2440, move || g.slow.set(Duration::ZERO));

    if stack_mode {
    // Drag the photo down a little and let go: back to the detail page.
    let (g, s) = (gallery.clone(), samples.clone());
    tour.at(2700, move || {
        s.borrow_mut().clear();
        g.drag_to(0.1 * DRAG_FULL);
    });
    for (k, p) in [0.15, 0.2, 0.25, 0.3].into_iter().enumerate() {
        let g = gallery.clone();
        tour.at(2740 + 40 * k as u64, move || g.drag_to(p * DRAG_FULL));
    }
    let (g, t, hr) = (gallery.clone(), tour.clone(), hero_rect.clone());
    let tile9: Rc<Cell<Rect>> = Rc::default();
    let t9 = tile9.clone();
    tour.wait_then(2900, "the photo follows the drag", { let g = gallery.clone(); move || g.photo_flight().is_some_and(|f| (f.progress - 0.3).abs() < 1e-6) && g.tiles[9].elements[0].is_mapped() }, move || {
        let tile = g.rect(&g.tiles[9].elements[0]);
        t9.set(tile);
        let want = lerp(hr.get(), tile, 0.3);
        let (g2, t2) = (g.clone(), t.clone());
        // (It moves there from where it was: wait for the frame that shows it.)
        glib::timeout_add_local(Duration::from_millis(10), {
            let begun = Instant::now();
            move || {
                let at = g2.photo_flight().map(|f| f.rect);
                let ok = at.is_some_and(|r| close_to(r, want, 1.0));
                if ok || begun.elapsed() > Duration::from_secs(5) {
                    t2.report("dragged: the photo is where the drag put it (30 % of the way)", ok);
                    t2.report("dragged: the grid is shown under it", !g2.on_detail());
                    return glib::ControlFlow::Break;
                }
                g2.layer.queue_draw();
                glib::ControlFlow::Continue
            }
        });
    });
    shot(3000, "6-dragging.png");
    let g = gallery.clone();
    tour.at(3200, move || g.drag_end(false));
    landed(3300, "let go early: back on the detail page", true);
    let (g, t) = (gallery.clone(), tour.clone());
    let want = expect(0, 1);
    tour.at(3320, move || t.report("let go early: the transition ended at its sources", g.finished.get() == want));
    seamless(3330, "let go early: no frame without the photo, none with two");

    // Drag it far and let go: it closes.
    let (g, s) = (gallery.clone(), samples.clone());
    tour.at(3600, move || {
        s.borrow_mut().clear();
        g.drag_to(0.1 * DRAG_FULL);
    });
    for (k, p) in [0.2, 0.3, 0.4, 0.5, 0.6].into_iter().enumerate() {
        let g = gallery.clone();
        tour.at(3640 + 40 * k as u64, move || g.drag_to(p * DRAG_FULL));
    }
    let g = gallery.clone();
    tour.at(3860, move || g.drag_end(false));
    landed(3900, "dragged far: it closes", false);
    let (g, t, s, t9) = (gallery.clone(), tour.clone(), samples.clone(), tile9.clone());
    let want = expect(1, 0);
    tour.at(3920, move || {
        t.report("dragged far: the transition ended at its targets", g.finished.get() == want);
        t.report("dragged far: it ends in the tile's box", s.borrow().iter().rev().find_map(|s| s.flight).is_some_and(|r| close_to(r, t9.get(), 2.0)));
    });
    seamless(3930, "dragged far: no frame without the photo, none with two");

    } else {
        // (The navigation view's swipe back needs a real pointer: drive-gallery.py.)
        close(3600);
        landed(3900, "back from the slow photo", false);
    }

    // A tile far down the scrolled grid.
    let g = gallery.clone();
    tour.at(4200, move || {
        let adjustment = g.grid_scroll.vadjustment();
        adjustment.set_value(adjustment.upper() - adjustment.page_size());
    });
    let last = PHOTOS.len() - 1;
    {
        let g = gallery.clone();
        tour.check(4300, "the grid is scrolled to its end", move || g.rect(&g.tiles[last].elements[0]).y + g.rect(&g.tiles[last].elements[0]).h <= g.layer.height() as f64);
    }
    note_tile(4320, last);
    open(4340, last);
    landed(4400, "scrolled: the last photo opens", true);
    close(4700);
    landed(4800, "scrolled: and lands back in its tile", false);
    let (g, t, s, tr) = (gallery.clone(), tour.clone(), samples.clone(), tile_rect.clone());
    tour.at(4820, move || {
        if moving {
            let last_box = s.borrow().iter().rev().find_map(|s| s.flight);
            let ok = last_box.is_some_and(|r| close_to(r, tr.get(), 2.0));
            if !ok {
                println!("  last drawn in {last_box:?}, the tile was at {:?} and is at {:?}", tr.get(), g.rect(&g.tiles[PHOTOS.len() - 1].elements[0]));
            }
            t.report("scrolled: it ends in the tile's box, where the grid is scrolled to", ok);
        }
        t.report("nothing is left hidden", g.tiles.iter().chain([&g.detail]).flat_map(|p| p.elements.iter()).all(|e| !e.is_hidden_in_place() && !e.is_in_flight()));
        let _ = &g.grid;
    });
    seamless(4830, "scrolled: no frame without the photo, none with two");
    shot(4900, "7-end.png");

    let (a, r, w, t) = (app.clone(), recorder.clone(), gallery.window.clone(), tour.clone());
    tour.at(5100, move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        t.summary();
        FAILED.set(t.results().1 > 0);
        a.quit();
    });
    tour.start();
}

/// `SMTH_GALLERY_PROBE`: for swiping back with real (simulated) fingers from outside
/// (`demos/scripts/drive-gallery.py`; the navigation view only). Maximized, it opens a
/// photo and prints `probe: ready` when that is shown; from then on it checks every
/// transition the layer follows, frame by frame, and prints how it ended.
fn probe(gallery: &Rc<Gallery>) {
    /// One painted frame of a transition.
    struct Frame {
        /// The photo's flight: its progress, and how far its box is from the straight
        /// path between its two resting places at that progress (px).
        flight: Option<(f64, f64)>,
        /// How much of the detail page was in, if it was shown.
        shown: Option<f64>,
        in_place: bool,
    }
    const N: usize = 4;
    gallery.window.maximize();
    let frames: Rc<RefCell<Vec<Frame>>> = Rc::default();
    let ready = Rc::new(Cell::new(false));
    let (g, f) = (gallery.clone(), frames.clone());
    gallery.window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (g, f) = (g.clone(), f.clone());
        clock.connect_after_paint(move |_| {
            let Pages::Nav { view, detail, .. } = &g.pages else { return };
            let (hero, tile) = (&g.detail.elements[0], &g.tiles[N].elements[0]);
            let shows = |e: &SharedElement| e.is_mapped() && !e.is_hidden_in_place();
            let shown = detail.is_mapped().then(|| g.detail_shown()).flatten();
            let flight = g.photo_flight().map(|flight| {
                let off_path = if hero.is_mapped() && tile.is_mapped() {
                    // The hero's resting place: where it is, without its page's slide.
                    let slide = detail.compute_point(view, &gtk::graphene::Point::zero()).map_or(0.0, |p| p.x() as f64);
                    let mut rest = g.rect(hero);
                    rest.x -= slide;
                    let want = lerp(rest, g.rect(tile), flight.progress);
                    [want.x - flight.rect.x, want.y - flight.rect.y, want.w - flight.rect.w, want.h - flight.rect.h].into_iter().map(f64::abs).fold(0.0, f64::max)
                } else {
                    0.0
                };
                (flight.progress, off_path)
            });
            f.borrow_mut().push(Frame { flight, shown, in_place: shows(hero) || shows(tile) });
        });
    });
    let (f, r) = (frames.clone(), ready.clone());
    gallery.layer.connect_transition_started(move |_, transition| {
        if r.get() && transition.follows_navigation() {
            f.borrow_mut().clear();
            println!("probe: started");
        }
    });
    let (g, f, r) = (gallery.clone(), frames.clone(), ready.clone());
    gallery.layer.connect_transition_finished(move |_, transition, committed| {
        if !r.get() || !transition.follows_navigation() {
            return;
        }
        let frames = f.borrow();
        let check = |what: &str, ok: bool| println!("check swipe: {what}: {}", if ok { "ok" } else { "FAILED" });
        let flown: Vec<(f64, f64, Option<f64>)> = frames.iter().filter_map(|f| f.flight.map(|(p, off)| (p, off, f.shown))).collect();
        // Back from the detail page: the progress is how much of the page is out.
        check("the photo's progress is the page's, in every frame", flown.iter().all(|(p, _, shown)| shown.is_none_or(|s| (p - (1.0 - s)).abs() < 1e-6)));
        check("the photo is on the straight path between its two places", flown.iter().all(|(_, off, _)| *off < 1.0));
        let mut between: Vec<i64> = flown.iter().filter(|(p, ..)| *p > 0.02 && *p < 0.98).map(|(p, ..)| (p * 1000.0) as i64).collect();
        between.dedup();
        check("it moved with the page", between.len() >= 5);
        let gaps = frames.iter().filter(|f| f.flight.is_none() && !f.in_place).count();
        let twice = frames.iter().filter(|f| f.flight.is_some() && f.in_place).count();
        check("no frame without the photo, none with two", gaps == 0 && twice == 0);
        let furthest = flown.iter().map(|(p, ..)| *p).fold(0.0, f64::max);
        println!("probe: finished committed={committed} on_detail={} frames={} furthest={furthest:.2}", g.on_detail(), frames.len());
    });
    let g = gallery.clone();
    glib::timeout_add_local_once(Duration::from_millis(1000), move || {
        g.open(N);
        let g = g.clone();
        glib::timeout_add_local(Duration::from_millis(20), move || {
            if g.on_detail() && !g.pages_busy() && g.layer.shared_flights().is_empty() {
                ready.set(true);
                println!("probe: ready");
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    });
}

/// One painted frame around the details dialog: the photo's flight, how far open the
/// dialog's sheet was, and whether a photo was drawn in place (the tile's, the page's
/// or the dialog's).
#[derive(Clone)]
struct DialogFrame {
    flight: Option<gtk_smth::__private::FlightInfo>,
    open: f64,
    in_place: bool,
}

/// Record every painted frame around the dialog (for photo `n` as `current`).
fn record_dialog_frames(gallery: &Rc<Gallery>, current: Rc<Cell<usize>>) -> Rc<RefCell<Vec<DialogFrame>>> {
    let frames: Rc<RefCell<Vec<DialogFrame>>> = Rc::default();
    let (g, f) = (gallery.clone(), frames.clone());
    gallery.window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (g, f, current) = (g.clone(), f.clone(), current.clone());
        clock.connect_after_paint(move |_| {
            let n = current.get();
            let shows = |e: &SharedElement| e.is_mapped() && !e.is_hidden_in_place();
            let flight = g.layer.shared_flights().into_iter().find(|f| f.key.as_name() == Some(key(0, n).as_str()));
            let in_place = shows(&g.tiles[n].elements[0]) || shows(g.details.flying()) || (g.current.get() == Some(n) && shows(&g.detail.elements[0]));
            f.borrow_mut().push(DialogFrame { flight, open: g.details_open(), in_place });
        });
    });
    frames
}

/// What the frames of one opening or closing of the dialog show: (drawn by the window's
/// hook in every frame it flew, in step with the sheet in every frame (on `curve`, if
/// the dialog's flights run on one: each transition from its first frame), no frame
/// without the photo and none with two, how many frames it flew in the middle).
fn judge_dialog_frames(frames: &[DialogFrame], opening: bool, curve: Option<Curve>) -> (bool, bool, bool, usize) {
    let flown: Vec<&DialogFrame> = frames.iter().filter(|f| f.flight.as_ref().is_some_and(|f| f.stage == "flying")).collect();
    let above = flown.iter().all(|f| f.flight.as_ref().unwrap().in_window);
    let in_step = match curve {
        None => flown.iter().all(|f| {
            let want = if opening { f.open.clamp(0.0, 1.0) } else { 1.0 - f.open.clamp(0.0, 1.0) };
            (f.flight.as_ref().unwrap().progress - want).abs() < 0.02
        }),
        Some(curve) => {
            // (A transition starts at 0: one turned around is two.)
            let mut start = None;
            flown.iter().all(|f| {
                let f = f.flight.as_ref().unwrap();
                if f.progress == 0.0 {
                    start = Some(f.time);
                }
                start.is_some_and(|t0| (f.progress - curve_progress(curve, f.time - t0)).abs() < 1e-6)
            })
        }
    };
    let gaps = frames.iter().filter(|f| f.flight.is_none() && !f.in_place).count();
    let twice = frames.iter().filter(|f| f.flight.is_some() && f.in_place).count();
    let middle = flown.iter().filter(|f| (0.1..0.9).contains(&f.flight.as_ref().unwrap().progress)).count();
    (above, in_step, gaps == 0 && twice == 0, middle)
}

/// `SMTH_GALLERY_DIALOG`: the details dialog's tour. A photo opens into the dialog from
/// its tile and closes back into it, is closed while it opens (it turns around to the
/// tile), and opens from the photo's page (from the page's photo); every frame of each
/// is checked: the photo drawn by the window's hook above the dialog, in step with the
/// dialog's sheet, never missing and never twice. And the keyboard focus is where it was
/// before the dialog opened. `SMTH_DIALOG=floating|sheet|alert` picks the dialog,
/// `SMTH_REDUCED_MOTION=1` (nothing flies) and `SMTH_RTL=1` work with it; exit status 1
/// on a failure.
fn dialog_script(app: &adw::Application, gallery: &Rc<Gallery>, path_out: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let tour = Tour::new(1500);
    let flies = level(&gallery.layer) == MotionLevel::Full;
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path_out.as_os_str() != "-" {
        let (r, window) = (recorder.clone(), gallery.window.clone());
        tour.at(0, move || match Recorder::start(&window, &path_out) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    let current = Rc::new(Cell::new(2usize));
    let frames = record_dialog_frames(gallery, current.clone());
    let curve = gallery.layer.dialog_curve();
    // The dialog's transitions as they end: committed or not.
    let ended: Rc<RefCell<Vec<bool>>> = Rc::default();
    let e = ended.clone();
    gallery.layer.connect_transition_finished(move |_, t, committed| {
        if t.follows_dialog() {
            e.borrow_mut().push(committed);
        }
    });
    let calm = |g: &Gallery| g.layer.shared_flights().is_empty() && !g.pages_busy();
    // (Once the layer is idle: a transition on a dialog curve ends in the frame after its
    // elements land.)
    let open_done = |g: &Gallery| g.details_open() >= 1.0 - 1e-6 && g.layer.shared_flights().is_empty() && !g.layer.shared_ticking();
    let closed_done = |g: &Gallery| g.details.dialog.parent().is_none() && g.layer.shared_flights().is_empty() && !g.layer.shared_ticking();
    let judge = {
        let (t, f) = (tour.clone(), frames.clone());
        move |what: &'static str, opening: bool| {
            let frames = f.borrow().clone();
            let (above, in_step, seamless, middle) = judge_dialog_frames(&frames, opening, curve);
            if flies {
                t.report(&format!("{what}: the photo flies above the dialog (the window's hook) in every frame"), above && middle >= 1);
                let on = if curve.is_some() { "on the dialog curve" } else { "in step with the dialog's sheet" };
                t.report(&format!("{what}: {on} in every frame"), in_step);
            } else {
                t.report(&format!("{what}: nothing flies (reduced motion: the dialog fades)"), frames.iter().all(|f| f.flight.is_none()));
            }
            t.report(&format!("{what}: no frame without the photo, none with two"), seamless);
        }
    };

    // From a tile: open, close.
    let (g, f, c) = (gallery.clone(), frames.clone(), current.clone());
    tour.at(0, move || {
        c.set(2);
        if let Some(child) = g.grid.child_at_index(2) {
            child.grab_focus();
        }
        f.borrow_mut().clear();
        g.show_details(2);
    });
    let j = judge.clone();
    tour.wait_then(300, "the dialog is open", { let g = gallery.clone(); move || open_done(&g) }, move || j("from the tile, opening", true));
    let (g, t) = (gallery.clone(), tour.clone());
    tour.at(320, move || t.report("open: the dialog's photo is shown, the tile's too", !g.details.flying().is_hidden_in_place() && !g.tiles[2].elements[0].is_hidden_in_place()));
    let (g, f) = (gallery.clone(), frames.clone());
    tour.at(500, move || {
        f.borrow_mut().clear();
        g.details.dialog.close();
    });
    let (g, j, t, e) = (gallery.clone(), judge.clone(), tour.clone(), ended.clone());
    tour.wait_then(800, "the dialog is closed", { let g = gallery.clone(); move || closed_done(&g) }, move || {
        j("from the tile, closing", false);
        t.report("closed: the tile shows its photo", !g.tiles[2].elements[0].is_hidden_in_place());
        let focus = gtk::prelude::GtkWindowExt::focus(&g.window);
        t.report("closed: the focus is back on the tile", focus.is_some_and(|f| g.grid.child_at_index(2).is_some_and(|c| f == *c.upcast_ref::<gtk::Widget>() || f.is_ancestor(&c))));
        if flies {
            t.report("both ended where they were going", *e.borrow() == [true, true]);
        }
    });

    // Closed while it opens: it turns around to the tile.
    let (g, f, c) = (gallery.clone(), frames.clone(), current.clone());
    tour.at(1000, move || {
        c.set(5);
        f.borrow_mut().clear();
        g.show_details(5);
    });
    let g = gallery.clone();
    tour.wait_then(1100, "the dialog is on its way", { let g = gallery.clone(); move || !flies || g.layer.shared_flights().first().is_some_and(|f| f.stage == "flying" && f.progress > 0.3) || g.details_open() > 0.5 }, move || {
        g.details.dialog.close();
    });
    let (g, j, t, e) = (gallery.clone(), judge.clone(), tour.clone(), ended.clone());
    tour.wait_then(1400, "the dialog is closed again", { let g = gallery.clone(); move || closed_done(&g) }, move || {
        j("turned around", true);
        t.report("turned around: the tile shows its photo", !g.tiles[5].elements[0].is_hidden_in_place());
        if flies {
            // (On a curve, the closing is a transition of its own that takes over.)
            let back = if curve.is_some() { e.borrow().ends_with(&[false, true]) } else { e.borrow().last() == Some(&false) };
            t.report("turned around: ended back at the tile", back);
        }
    });

    // From the photo's page: the page's photo flies into the dialog.
    let (g, c) = (gallery.clone(), current.clone());
    tour.at(1700, move || {
        c.set(7);
        g.open(7);
    });
    let (g, f) = (gallery.clone(), frames.clone());
    let info: Rc<RefCell<Option<gtk::Widget>>> = Rc::default();
    let i = info.clone();
    tour.wait_then(1800, "the photo's page is open", { let g = gallery.clone(); move || g.on_detail() && calm(&g) }, move || {
        // The Details button has the focus, as when it is pressed.
        let button = find_button(g.window.upcast_ref(), "dialog-information-symbolic");
        if let Some(b) = &button {
            b.grab_focus();
        }
        *i.borrow_mut() = button.clone();
        f.borrow_mut().clear();
        if let Some(b) = button.and_downcast::<gtk::Button>() {
            b.emit_clicked();
        }
    });
    let (g, t, f) = (gallery.clone(), tour.clone(), frames.clone());
    tour.wait_then(1900, "the dialog is open over the page", { let g = gallery.clone(); move || open_done(&g) }, move || {
        // (It flew from the page's photo: where that is, the first frame drew it.)
        let page_photo = g.rect(&g.detail.elements[0]);
        let first = f.borrow().iter().find_map(|f| f.flight.as_ref().map(|f| f.source));
        t.report("from the page: it flew from the page's photo", !flies || first.is_some_and(|r| close_to(r, page_photo, 1.0)));
    });
    let j = judge.clone();
    tour.at(1950, move || j("from the page, opening", true));
    let (g, f) = (gallery.clone(), frames.clone());
    tour.at(2150, move || {
        f.borrow_mut().clear();
        g.details.dialog.close();
    });
    let (g, j, t, i) = (gallery.clone(), judge.clone(), tour.clone(), info.clone());
    tour.wait_then(2300, "the dialog over the page is closed", { let g = gallery.clone(); move || closed_done(&g) }, move || {
        j("from the page, closing", false);
        t.report("closed over the page: the page shows its photo", !g.detail.elements[0].is_hidden_in_place());
        let focus = gtk::prelude::GtkWindowExt::focus(&g.window);
        t.report("closed over the page: the focus is back on the Details button", focus.is_some() && focus == *i.borrow());
    });
    let (g, t) = (gallery.clone(), tour.clone());
    tour.at(2500, move || {
        t.report("nothing is left hidden", g.tiles.iter().chain([&g.detail, &g.details.parts]).flat_map(|p| p.elements.iter()).chain(g.details.whole.as_ref()).all(|e| !e.is_hidden_in_place() && !e.is_in_flight()));
    });
    let (a, r, w, t) = (app.clone(), recorder.clone(), gallery.window.clone(), tour.clone());
    tour.at(2700, move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        t.summary();
        FAILED.set(t.results().1 > 0);
        a.quit();
    });
    tour.start();
}

/// The first button under `widget` showing the icon `icon`.
fn find_button(widget: &gtk::Widget, icon: &str) -> Option<gtk::Widget> {
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(b) = c.downcast_ref::<gtk::Button>()
            && b.icon_name().as_deref() == Some(icon)
            && b.is_mapped()
        {
            return Some(c);
        }
        if let Some(found) = find_button(&c, icon) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

/// `SMTH_GALLERY_DIALOG_PROBE`: for closing the details dialog with real input from
/// outside (`demos/scripts/drive-dialog.py`: Escape, the close button, a bottom sheet
/// swiped down). Maximized, it opens photo 4's details from the grid and prints
/// `probe: ready close=X,Y photo=X,Y` (the close button's and the photo's centres in the
/// window) when the dialog is open, and `probe: pointer X,Y` as the pointer moves; it checks every frame of each opening and closing and prints how it ended, and
/// opens the dialog again a moment after it has closed.
fn dialog_probe(gallery: &Rc<Gallery>) {
    const N: usize = 4;
    gallery.window.maximize();
    // Where the pointer is in the window, for the script to find the window on screen.
    // (On the window, and on the dialog: a modal dialog's events don't pass the window.)
    for on in [gallery.window.upcast_ref::<gtk::Widget>(), gallery.details.dialog.upcast_ref()] {
        let motion = gtk::EventControllerMotion::new();
        motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        let window = gallery.window.clone();
        motion.connect_motion(move |m, x, y| {
            let p = m.widget().and_then(|w| w.compute_point(&window, &gtk::graphene::Point::new(x as f32, y as f32)));
            if let Some(p) = p {
                println!("probe: pointer {:.0},{:.0}", p.x(), p.y());
            }
        });
        on.add_controller(motion);
    }
    let current = Rc::new(Cell::new(N));
    let frames = record_dialog_frames(gallery, current);
    let f = frames.clone();
    gallery.layer.connect_transition_started(move |_, t| {
        if t.follows_dialog() {
            f.borrow_mut().clear();
            println!("probe: started");
        }
    });
    let ready = |g: &Rc<Gallery>| {
        let g = g.clone();
        glib::timeout_add_local(Duration::from_millis(20), move || {
            if g.details_open() >= 1.0 - 1e-6 && g.layer.shared_flights().is_empty() {
                // A bottom sheet is swiped down with a finger on a touchscreen; with its
                // drag handle shown (a dialog hides it) the mouse can drag it too, the same
                // swipe for libadwaita. The script has a mouse.
                if let Some(sheet) = g.details.parts.elements[0].ancestor(adw::BottomSheet::static_type()) {
                    sheet.set_property("show-drag-handle", true);
                }
                let close = Some(())
                    .and_then(|_| {
                        // (The header bar's close button, or an alert dialog's Close
                        // response.)
                        fn find(w: &gtk::Widget) -> Option<gtk::Widget> {
                            let mut c = w.first_child();
                            while let Some(child) = c {
                                if child.downcast_ref::<gtk::Button>().is_some_and(|b| b.label().as_deref() == Some("Close") || b.has_css_class("close")) && child.is_mapped() {
                                    return Some(child);
                                }
                                if let Some(f) = find(&child) {
                                    return Some(f);
                                }
                                c = child.next_sibling();
                            }
                            None
                        }
                        find(g.details.dialog.upcast_ref())
                    })
                    .and_then(|b| b.compute_bounds(&g.window));
                let (x, y) = close.map_or((-1.0, -1.0), |b| (b.x() + b.width() / 2.0, b.y() + b.height() / 2.0));
                let photo = g.details.flying().compute_bounds(&g.window);
                let (px, py) = photo.map_or((-1.0, -1.0), |b| (b.x() + b.width() / 2.0, b.y() + b.height() / 2.0));
                println!("probe: ready close={x:.0},{y:.0} photo={px:.0},{py:.0}");
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    };
    let (g, f) = (gallery.clone(), frames.clone());
    gallery.layer.connect_transition_finished(move |_, t, committed| {
        if !t.follows_dialog() {
            return;
        }
        let frames = f.borrow().clone();
        let open = g.details.dialog.parent().is_some();
        // (Closing, or a swipe let go early: from the dialog. Opening: to it.)
        let opening = t.keys().is_empty() || frames.first().is_some_and(|f| f.open < 0.5) && open;
        // (A swipe is followed, also with a dialog curve: a transition on the curve has
        // it as its own.)
        let curve = g.layer.dialog_curve().filter(|c| t.curve() == *c);
        let (above, in_step, seamless, middle) = judge_dialog_frames(&frames, opening, curve);
        let check = |what: &str, ok: bool| println!("check dialog: {what}: {}", if ok { "ok" } else { "FAILED" });
        let furthest = frames.iter().filter_map(|f| f.flight.as_ref()).map(|f| f.progress).fold(0.0, f64::max);
        // (A finger that hardly moves the sheet before it lets go is a short way too.)
        check("drawn above the dialog in every frame it flew", above && (middle >= 1 || furthest < 0.1));
        check(if curve.is_some() { "on the dialog curve in every frame" } else { "in step with the dialog's sheet in every frame" }, in_step);
        check("no frame without the photo, none with two", seamless);
        println!("probe: finished committed={committed} open={open} frames={} furthest={furthest:.2}", frames.len());
        if !open {
            let g = g.clone();
            glib::timeout_add_local_once(Duration::from_millis(600), move || {
                g.show_details(N);
                ready(&g);
            });
        }
    });
    let g = gallery.clone();
    glib::timeout_add_local_once(Duration::from_millis(1000), move || {
        if let Some(child) = g.grid.child_at_index(N as i32) {
            child.grab_focus();
        }
        g.show_details(N);
        ready(&g);
    });
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = ["SMTH_GALLERY", "SMTH_BENCH", "SMTH_DIALOG_BENCH", "SMTH_GALLERY_DIALOG", "SMTH_GALLERY_DIALOG_PROBE", "SMTH_GALLERY_PROBE"].iter().any(|v| std::env::var_os(v).is_some());
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Gallery").flags(flags).build();
    app.connect_activate(build);
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}
