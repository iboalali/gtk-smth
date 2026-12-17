//! The container transform: a mail list. A row opens into the message's page and the
//! **Compose** button into the editor: one rounded box grows from the row (or the
//! button) to the page with both contents in it, the one fading into the other, above a
//! scrim, with a shadow around it. Each end is a `SharedElement` in `Bounds` mode with
//! the same key on both screens, under one `TransitionLayer`.
//!
//! The pages are in an `AdwNavigationView` that the layer follows (`navigation-view`):
//! the app only pushes and pops, and the box opens as far as the page is in.
//!
//! - Click a row (or Enter on it) to open it; the back button, Escape or Alt+← go back.
//!   Do either in the middle of the other: the box turns around from the look it has.
//! - **Swipe back** (two fingers on a touchpad, or a drag from the edge on a
//!   touchscreen): the box closes with the fingers; let go early and it opens again.
//! - **Compose** opens the editor out of the button; **Send** (or back) closes it into
//!   the button again.
//!
//! `SMTH_MAIL_EXPLICIT=1` shows the pages above the list without a navigation view: the
//! app begins each transition itself (`begin_transition_for`, then it shows or hides the
//! page), on Material's motion (300 ms, emphasized). The list stays where it is under
//! the scrim. Escape or the page's back button close it.
//!
//! `SMTH_MAIL=<file.mp4>` (or `-` for no video) runs a scripted tour and prints what it
//! checks; it ends with `checks: N ok, M failed` and the exit status is 1 if any failed.
//! `SMTH_CAPTURE=<dir>` saves PNGs of its steps. `SMTH_RTL=1` and `SMTH_REDUCED_MOTION=1`
//! work with it. The tour has no real pointer: `demos/scripts/drive-mail.py` swipes back
//! with the headless shell's remote desktop (`SMTH_MAIL_PROBE=1` opens a message, says
//! when it is ready and checks every swipe it sees).
//!
//! `SMTH_BENCH=<seconds>` opens and closes a message every 700 ms for that long, prints
//! the frame stats and quits. `SMTH_MAIL_SHARED=0` is the same navigation without shared
//! elements; `SMTH_MAIL_FADE=in|out|cross|through` sets the fade mode of both transforms
//! (default: `through` for a message, `in` for the editor), `SMTH_MAIL_PICTURE=always`
//! flies both ends as pictures and `never` live (the default, `auto`: text from a
//! picture taken in the first frame), `SMTH_MAIL_PLAIN=1` leaves out the scrim and
//! the shadow (`scrim` or `shadow`: only that one). `SMTH_RENDER_PROFILE=1` splits the Cairo rendering of the bench by node
//! type (see `gtk_smth_demos::render_profile`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, glib};
use gtk_smth::__private::FlightInfo;
use gtk_smth::motion::{MotionLevel, level};
use gtk_smth::{ContainerTransform, FadeMode, Rect, SharedElement, SharedMode, SharedPicture, TransitionLayer};
use gtk_smth_demos::stats::FrameStats;
use gtk_smth_demos::tour::Tour;

/// Sender, subject, when, and what it says.
const MESSAGES: [(&str, &str, &str, &str); 14] = [
    ("Mara Lind", "Saturday at the lake", "09:12", "The forecast looks good after all. We could take the early train, walk around the north shore and be back before dark. I'll bring the thermos and the big blanket; could you bring the map we used last time?"),
    ("Community garden", "Watering plan for July", "08:47", "Thank you all for signing up. The plan is on the board by the shed: two people each evening, the tomatoes and the beans first. If you can't make your day, swap with a neighbour and write it on the board."),
    ("Tomás Ortega", "Re: The bookshelf", "Yesterday", "It fits! I measured twice and it still only just went through the door. The middle shelf is a little crooked, but with books on it nobody will ever know. Come and see it on Sunday."),
    ("City library", "Your reservation is ready", "Yesterday", "The book you reserved is waiting for you at the front desk. We keep it for seven days. Opening hours are Monday to Saturday from ten to seven."),
    ("Ines Varga", "Recipe, as promised", "Tuesday", "Two cups of flour, one of buttermilk, an egg, a spoon of sugar and a pinch of salt. Let the batter rest for half an hour; that is the whole secret. Blueberries go in once it is in the pan, not before."),
    ("Jonas Feld", "Choir practice moved", "Tuesday", "The hall is taken on Thursday, so we sing on Wednesday at seven instead, same place. Please bring the green folder; we start with the new piece."),
    ("Bike workshop", "Your bike is done", "Monday", "New brake pads front and back, the chain cleaned and the rear wheel trued. You can pick it up any afternoon this week. The bell was beyond saving, we put a new one on."),
    ("Lena Aziz", "Photos from the hike", "Monday", "I finally sorted them. The one at the summit with the clouds below is my favourite; the one where you fell into the stream is everyone else's. Tell me which ones you want printed."),
    ("Neighbourhood list", "Lost: one grey cat", "Sunday", "He answers to Pepper, when he answers at all. Last seen on the garage roof behind number twelve. He is friendly and very fond of cheese."),
    ("Paul Renner", "Chess on Friday?", "Sunday", "Same café, same table, and this time I open with something sensible. Loser pays for the cake. Six o'clock?"),
    ("Evening classes", "Pottery course: place confirmed", "Saturday", "You have a place in the beginners' course starting next month. Eight evenings, clay and firing included. Wear something that may get dirty."),
    ("Nora Blum", "The move", "Friday", "We have the van from nine to four. If everyone who promised comes, we are done by lunch and the rest of the day is pizza. Boxes are at my place if you still need some."),
    ("Swimming pool", "Summer opening hours", "Friday", "From June on the outdoor pool opens at seven in the morning. The early lanes are for swimmers only until nine; the slide opens at ten."),
    ("Ravi Menon", "Thank you!", "Thursday", "The plant survived two weeks in your care and even has a new leaf. I owe you a dinner. Name the day."),
];

/// The corner radius of a row's card and of the Compose button (px), as in the CSS.
const ROW_RADIUS: f64 = 12.0;
const BUTTON_RADIUS: f64 = 23.0;

const CSS: &str = "
.mail-list { background: none; }
.mail-list > row { padding: 0; margin: 4px 12px; background: none; border-radius: 12px; }
.mail-card { border-radius: 12px; padding: 12px 16px; }
.mail-list > row:hover .mail-card { background-image: image(alpha(currentColor, 0.04)); }
.mail-compose { margin: 18px; }
.mail-compose button { border-radius: 23px; min-height: 46px; padding: 0 20px; }
.mail-body { line-height: 1.5; }
";

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

/// The colour behind a page (the window's): what the box of a message's transform has
/// under its contents while one fades out and the other hasn't come yet.
fn page_color() -> gdk::RGBA {
    if adw::StyleManager::default().is_dark() { gdk::RGBA::new(0.133, 0.133, 0.149, 1.0) } else { gdk::RGBA::new(0.98, 0.98, 0.984, 1.0) }
}

fn page_css() -> String {
    format!(".mail-page {{ background: {}; }}", page_color())
}

/// `SMTH_MAIL_FADE`, if set.
fn fade_from_env() -> Option<FadeMode> {
    match std::env::var("SMTH_MAIL_FADE").as_deref() {
        Ok("in") => Some(FadeMode::In),
        Ok("out") => Some(FadeMode::Out),
        Ok("cross") => Some(FadeMode::Cross),
        Ok("through") => Some(FadeMode::Through),
        _ => None,
    }
}

/// `SMTH_MAIL_PICTURE`: `always`, `never`, or the default, `auto`.
fn picture_policy() -> SharedPicture {
    match std::env::var("SMTH_MAIL_PICTURE").as_deref() {
        Ok("always") | Ok("1") => SharedPicture::Always,
        Ok("never") => SharedPicture::Never,
        _ => SharedPicture::Auto,
    }
}

fn message_key(n: usize) -> String {
    format!("message-{n}")
}

const COMPOSE: &str = "compose";

/// What is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Message(usize),
    Editor,
}

enum Pages {
    /// In a navigation view the layer follows.
    Nav { view: adw::NavigationView, inbox: adw::NavigationPage, message: adw::NavigationPage, editor: adw::NavigationPage },
    /// Above the list, with transitions the app begins itself (`SMTH_MAIL_EXPLICIT`).
    Explicit { inbox: gtk::Widget },
}

struct Mail {
    window: adw::ApplicationWindow,
    layer: TransitionLayer,
    pages: Pages,
    scroll: gtk::ScrolledWindow,
    list: gtk::ListBox,
    /// The rows' ends, the Compose button's, and the two pages'.
    rows: Vec<SharedElement>,
    compose: SharedElement,
    message: SharedElement,
    editor: SharedElement,
    subject: gtk::Label,
    sender: gtk::Label,
    body: gtk::Label,
    open: Cell<Option<Open>>,
    /// The elements have keys (`SMTH_MAIL_SHARED=0`: they don't, nothing flies).
    shared: bool,
    finished: Cell<(u32, u32)>,
}

impl Mail {
    fn is_explicit(&self) -> bool {
        matches!(self.pages, Pages::Explicit { .. })
    }

    /// The two ends of what is (or was last) open: the small one and the page.
    fn ends(&self, open: Open) -> (&SharedElement, &SharedElement) {
        match open {
            Open::Message(n) => (&self.rows[n], &self.message),
            Open::Editor => (&self.compose, &self.editor),
        }
    }

    fn key(open: Open) -> String {
        match open {
            Open::Message(n) => message_key(n),
            Open::Editor => COMPOSE.to_string(),
        }
    }

    /// Whether a page is shown (or on its way in).
    fn on_page(&self) -> bool {
        match &self.pages {
            Pages::Nav { view, inbox, .. } => view.visible_page().as_ref() != Some(inbox),
            Pages::Explicit { .. } => self.message.is_visible() || self.editor.is_visible(),
        }
    }

    /// Whether the navigation view is between two pages.
    fn pages_busy(&self) -> bool {
        match &self.pages {
            Pages::Nav { inbox, message, editor, .. } => inbox.is_mapped() && (message.is_mapped() || editor.is_mapped()),
            Pages::Explicit { .. } => false,
        }
    }

    /// How much of the open page the navigation view shows (1: all of it).
    fn page_shown(&self) -> Option<f64> {
        let Pages::Nav { view, message, editor, .. } = &self.pages else { return None };
        let page = [message, editor].into_iter().find(|p| p.is_mapped())?;
        let offset = page.compute_point(view, &gtk::graphene::Point::zero())?.x() as f64;
        Some((1.0 - offset.abs() / view.width().max(1) as f64).clamp(0.0, 1.0))
    }

    /// How far the open page is drawn from its resting place (a navigation view slides
    /// it).
    fn page_slide(&self) -> f64 {
        let Pages::Nav { view, message, editor, .. } = &self.pages else { return 0.0 };
        [message, editor].into_iter().find(|p| p.is_mapped()).and_then(|page| page.compute_point(view, &gtk::graphene::Point::zero())).map_or(0.0, |p| p.x() as f64)
    }

    /// Open message `n`: fill its page, and show it.
    fn open_message(self: &Rc<Self>, n: usize) {
        if self.on_page() {
            return;
        }
        let (sender, subject, when, body) = MESSAGES[n];
        self.subject.set_label(subject);
        self.sender.set_label(&format!("{sender} · {when}"));
        self.body.set_label(body);
        // The page is the same thing as the row: the same key.
        if self.shared {
            self.message.set_shared_key(Some(message_key(n)));
        }
        self.show(Open::Message(n));
    }

    fn open_editor(self: &Rc<Self>) {
        if !self.on_page() {
            self.show(Open::Editor);
        }
    }

    fn show(self: &Rc<Self>, open: Open) {
        self.open.set(Some(open));
        let (_, page_end) = self.ends(open);
        match &self.pages {
            // Pushing the page is all it takes: the layer follows the view.
            Pages::Nav { view, message, editor, .. } => {
                view.push(if open == Open::Editor { editor } else { message });
            }
            // Without one: say what changes, then change it.
            Pages::Explicit { inbox } => {
                let transition = self.layer.begin_transition_for([Self::key(open)]);
                transition.set_curve(ContainerTransform::material_curve());
                page_end.set_visible(true);
                // (The list under the page is out of reach meanwhile.)
                inbox.set_can_target(false);
                inbox.set_can_focus(false);
                page_end.grab_focus();
            }
        }
    }

    /// Back to the list.
    fn close(self: &Rc<Self>) {
        if !self.on_page() {
            return;
        }
        match &self.pages {
            Pages::Nav { view, .. } => {
                view.pop();
            }
            Pages::Explicit { inbox } => {
                let Some(open) = self.open.get() else { return };
                let (small, page_end) = self.ends(open);
                let transition = self.layer.begin_transition_for([Self::key(open)]);
                transition.set_curve(ContainerTransform::material_curve());
                page_end.set_visible(false);
                inbox.set_can_target(true);
                inbox.set_can_focus(true);
                // The focus goes back to where the page came from.
                match small.parent().filter(|p| p.is::<gtk::ListBoxRow>()) {
                    Some(row) => row.grab_focus(),
                    None => small.child().is_some_and(|c| c.grab_focus()),
                };
            }
        }
    }

    /// Where `widget` is, in the layer.
    fn rect(&self, widget: &impl IsA<gtk::Widget>) -> Rect {
        let b = widget.as_ref().compute_bounds(&self.layer).unwrap_or_else(gtk::graphene::Rect::zero);
        Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
    }

    /// The flight of what is open, if it flies.
    fn flight(&self) -> Option<FlightInfo> {
        let key = Self::key(self.open.get()?);
        self.layer.shared_flights().into_iter().find(|f| f.key.as_name() == Some(key.as_str()))
    }

    fn calm(&self) -> bool {
        self.layer.shared_flights().is_empty() && !self.pages_busy()
    }
}

/// One row's card: who, what, when, and how it begins.
fn card(n: usize) -> gtk::Box {
    let (sender, subject, when, body) = MESSAGES[n];
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let who = gtk::Label::builder().label(sender).xalign(0.0).hexpand(true).css_classes(["heading"]).ellipsize(gtk::pango::EllipsizeMode::End).build();
    let at = gtk::Label::builder().label(when).css_classes(["dim-label", "caption"]).build();
    top.append(&who);
    top.append(&at);
    let what = gtk::Label::builder().label(subject).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
    let begins = gtk::Label::builder().label(body).xalign(0.0).css_classes(["dim-label", "caption"]).ellipsize(gtk::pango::EllipsizeMode::End).build();
    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).css_classes(["card", "mail-card"]).build();
    card.append(&top);
    card.append(&what);
    card.append(&begins);
    card
}

/// A page end: `content` under a header bar, as one element in `Bounds` mode. On a
/// navigation view the header's back button is the view's; without one it gets its own.
fn page_end(title: &str, content: &impl IsA<gtk::Widget>, back: Option<&gtk::Button>, end: Option<&gtk::Button>) -> SharedElement {
    let header = adw::HeaderBar::builder().title_widget(&adw::WindowTitle::new(title, "")).build();
    if let Some(back) = back {
        header.pack_start(back);
    }
    if let Some(end) = end {
        header.pack_end(end);
    }
    let view = adw::ToolbarView::builder().css_classes(["mail-page"]).build();
    view.add_top_bar(&header);
    view.set_content(Some(content));
    let element = SharedElement::unkeyed();
    element.set_child(Some(view));
    element.set_mode(SharedMode::Bounds);
    element.set_picture(picture_policy());
    // (`1`: neither; `scrim` or `shadow`: without that one.)
    match std::env::var("SMTH_MAIL_PLAIN").as_deref() {
        Ok("scrim") => element.set_container(element.container().with_scrim(None)),
        Ok("shadow") => element.set_container(element.container().with_elevation(false)),
        Ok(_) => element.set_container(element.container().with_scrim(None).with_elevation(false)),
        Err(_) => {}
    }
    element
}

fn build(app: &adw::Application) {
    gtk_smth_demos::toggles::reduced_motion_from_env();
    if std::env::var_os("SMTH_RTL").is_some() {
        gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    }
    let colors = gtk::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        colors.load_from_string(&page_css());
        gtk::style_context_add_provider_for_display(&display, &colors, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    let shared = std::env::var("SMTH_MAIL_SHARED").map_or(true, |v| v != "0");
    let explicit = std::env::var_os("SMTH_MAIL_EXPLICIT").is_some();

    // The list: a card per message, each one end of a transform.
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["mail-list"]).margin_top(8).margin_bottom(84).build();
    let mut rows = Vec::new();
    for n in 0..MESSAGES.len() {
        let element = if shared { SharedElement::new(message_key(n)) } else { SharedElement::unkeyed() };
        element.set_child(Some(card(n)));
        element.set_mode(SharedMode::Bounds);
        element.set_radius(ROW_RADIUS);
        element.set_picture(picture_policy());
        list.append(&element);
        rows.push(element);
    }
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&adw::Clamp::builder().child(&list).maximum_size(720).build()).build();
    // The Compose button, above the list in its corner.
    let button = gtk::Button::builder().css_classes(["suggested-action"]).child(&adw::ButtonContent::builder().icon_name("document-edit-symbolic").label("Compose").build()).build();
    let compose = if shared { SharedElement::new(COMPOSE) } else { SharedElement::unkeyed() };
    compose.set_child(Some(button.clone()));
    compose.set_mode(SharedMode::Bounds);
    compose.set_radius(BUTTON_RADIUS);
    compose.set_picture(picture_policy());
    compose.set_halign(gtk::Align::End);
    compose.set_valign(gtk::Align::End);
    compose.add_css_class("mail-compose");
    let over_list = gtk::Overlay::builder().child(&scroll).build();
    over_list.add_overlay(&compose);
    let inbox_view = adw::ToolbarView::new();
    inbox_view.add_top_bar(&adw::HeaderBar::builder().title_widget(&adw::WindowTitle::new("Inbox", "")).build());
    inbox_view.set_content(Some(&over_list));

    // The message's page: one element, the whole page with its header.
    let subject = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["title-2"]).build();
    let sender = gtk::Label::builder().xalign(0.0).css_classes(["dim-label"]).build();
    let body = gtk::Label::builder().xalign(0.0).yalign(0.0).wrap(true).vexpand(true).css_classes(["mail-body"]).build();
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).margin_top(24).margin_bottom(24).margin_start(24).margin_end(24).build();
    text.append(&subject);
    text.append(&sender);
    text.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    text.append(&body);
    let message_scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&adw::Clamp::builder().child(&text).maximum_size(720).build()).build();
    let own_back = || explicit.then(|| gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Back").build());
    let (message_back, editor_back) = (own_back(), own_back());
    let message = page_end("Message", &message_scroll, message_back.as_ref(), None);
    // One content after the other, on the page's colour: two blocks of text don't mix.
    message.set_fade_mode(fade_from_env().unwrap_or(FadeMode::Through));
    message.set_container_color(Some(page_color()));

    // The editor's page.
    let fields = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    fields.append(&adw::EntryRow::builder().title("To").build());
    fields.append(&adw::EntryRow::builder().title("Subject").build());
    let words = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).top_margin(12).bottom_margin(12).left_margin(12).right_margin(12).vexpand(true).build();
    let words_frame = gtk::ScrolledWindow::builder().child(&words).vexpand(true).css_classes(["card"]).build();
    let form = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(18).margin_bottom(18).margin_start(18).margin_end(18).build();
    form.append(&fields);
    form.append(&words_frame);
    let send = gtk::Button::builder().label("Send").css_classes(["suggested-action"]).build();
    let editor = page_end("New message", &adw::Clamp::builder().child(&form).maximum_size(720).build(), editor_back.as_ref(), Some(&send));
    if let Some(fade) = fade_from_env() {
        editor.set_fade_mode(fade);
        editor.set_container_color(Some(page_color()));
    }
    if shared {
        editor.set_shared_key(Some(COMPOSE));
    }

    // The layer: around everything, so the box can be drawn above either screen.
    let layer = TransitionLayer::new();
    gtk_smth_demos::toggles::software_effects_from_env(&layer);
    gtk_smth_demos::toggles::raster_cache_from_env();
    let pages = if explicit {
        message.set_visible(false);
        editor.set_visible(false);
        let over = gtk::Overlay::builder().child(&inbox_view).build();
        over.add_overlay(&message);
        over.add_overlay(&editor);
        layer.set_child(Some(&over));
        Pages::Explicit { inbox: inbox_view.clone().upcast() }
    } else {
        let inbox = adw::NavigationPage::builder().title("Inbox").tag("inbox").child(&inbox_view).build();
        let message_page = adw::NavigationPage::builder().title("Message").tag("message").child(&message).build();
        let editor_page = adw::NavigationPage::builder().title("New message").tag("editor").child(&editor).build();
        let view = adw::NavigationView::new();
        view.add(&inbox);
        layer.set_child(Some(&view));
        // All the layer needs to know: which view's pages to follow.
        layer.set_navigation_view(Some(&view));
        Pages::Nav { view, inbox, message: message_page, editor: editor_page }
    };
    let window = adw::ApplicationWindow::builder().application(app).title("Mail").default_width(760).default_height(720).content(&layer).build();

    let mail = Rc::new(Mail {
        window: window.clone(),
        layer: layer.clone(),
        pages,
        scroll,
        list: list.clone(),
        rows,
        compose,
        message,
        editor,
        subject,
        sender,
        body,
        open: Cell::new(None),
        shared,
        finished: Cell::new((0, 0)),
    });
    let m = mail.clone();
    list.connect_row_activated(move |_, row| m.open_message(row.index() as usize));
    let m = mail.clone();
    button.connect_clicked(move |_| m.open_editor());
    for close in [Some(send), message_back, editor_back].into_iter().flatten() {
        let m = mail.clone();
        close.connect_clicked(move |_| m.close());
    }
    if explicit {
        // (A navigation view brings these along.)
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let m = mail.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            let back = key == gdk::Key::Escape || (key == gdk::Key::Left && state.contains(gdk::ModifierType::ALT_MASK));
            if back && m.on_page() {
                m.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
    }
    // The page's colour goes with the colour scheme.
    let m = Rc::downgrade(&mail);
    adw::StyleManager::default().connect_dark_notify(move |_| {
        colors.load_from_string(&page_css());
        if let Some(m) = m.upgrade() {
            for page in [&m.message, &m.editor] {
                if page.container().color.is_some() {
                    page.set_container_color(Some(page_color()));
                }
            }
        }
    });
    let m = Rc::downgrade(&mail);
    layer.connect_transition_finished(move |_, _, committed| {
        if let Some(m) = m.upgrade() {
            let (yes, no) = m.finished.get();
            m.finished.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
        }
    });

    let stats = {
        let m = Rc::downgrade(&mail);
        FrameStats::attach(&layer, move || m.upgrade().is_some_and(|m| !m.calm()))
    };
    if let Some(path) = std::env::var_os("SMTH_MAIL") {
        script(app, &mail, path.into());
    } else if let Some(seconds) = std::env::var("SMTH_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        if std::env::var_os("SMTH_RENDER_PROFILE").is_some() {
            // (Measured from the layer down: the frames' render nodes are kept for the
            // render profile.)
            window.set_content(None::<&gtk::Widget>);
            window.set_content(Some(&stats.meter(&layer)));
        }
        bench(app, &mail, &stats, seconds);
    } else if std::env::var_os("SMTH_MAIL_PROBE").is_some() {
        probe(&mail);
    }
    window.present();
}

fn bench(app: &adw::Application, mail: &Rc<Mail>, stats: &Rc<FrameStats>, seconds: u64) {
    let (m, s, a) = (mail.clone(), stats.clone(), app.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        s.reset();
        if std::env::var_os("SMTH_RENDER_PROFILE").is_some() {
            let m = m.clone();
            s.sample_nodes_when(3, 12, move || !m.calm());
        }
        let switches = Rc::new(Cell::new(0_u32));
        let (m2, n) = (m.clone(), switches.clone());
        let pictures = m.layer.shared_picture_counts();
        glib::timeout_add_local(Duration::from_millis(700), move || {
            if m2.on_page() { m2.close() } else { m2.open_message(2) }
            n.set(n.get() + 1);
            glib::ControlFlow::Continue
        });
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = m.window.clone();
            glib::timeout_add_local_once(Duration::from_millis(790), move || {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join("mail-bench.png"));
            });
        }
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            let st = s.get();
            let (takes, hits) = m.layer.shared_picture_counts();
            println!(
                "container transform {} ({:?}, {}{}): {} · {} page switches · finished {:?} · pictures: {} taken, {} frames drawn from one",
                if m.shared { "on" } else { "off" },
                m.message.fade_mode(),
                match picture_policy() {
                    SharedPicture::Always => "always pictures",
                    SharedPicture::Never => "always live",
                    _ => "auto",
                },
                if std::env::var_os("SMTH_MAIL_PLAIN").is_some() { ", no scrim or shadow" } else { "" },
                st.summary(),
                switches.get(),
                m.finished.get(),
                takes - pictures.0,
                hits - pictures.1,
            );
            println!("{}", st.phases_summary());
            println!("{}", st.presented_summary());
            if let Some(line) = gtk_smth_demos::toggles::kept_shadows_line() {
                println!("{line}");
            }
            if let Some(line) = gtk_smth_demos::toggles::occlusion_line() {
                println!("{line}");
            }
            if std::env::var_os("SMTH_RENDER_PROFILE").is_some() {
                println!("{}", gtk_smth_demos::render_profile::report(&s.take_samples(), None));
            }
            a.quit();
        });
    });
}

/// What one painted frame showed of what is open.
#[derive(Clone, Copy, Debug)]
struct Sample {
    /// The flight: its box, how far open, whether it is a container transform.
    flight: Option<(Rect, f64, bool)>,
    /// One of the two ends draws itself in its place.
    in_place: bool,
    /// How much of the page the navigation view showed.
    shown: Option<f64>,
    /// The frame's time (seconds).
    time: f64,
}

/// The fastest the openness changed from one frame to the next (per second): a late
/// frame makes a larger step, not a faster one.
fn fastest(samples: &[Sample]) -> f64 {
    let open: Vec<(f64, f64)> = samples.iter().filter_map(|s| s.flight.map(|f| (f.1, s.time))).collect();
    open.windows(2).filter(|w| w[1].1 > w[0].1).map(|w| (w[1].0 - w[0].0).abs() / (w[1].1 - w[0].1)).fold(0.0, f64::max)
}

/// The scripted tour: open a message and close it, turn around in the middle, the
/// editor out of the Compose button and back, and a row far down the scrolled list.
/// Checks wait for their condition (`Tour`), so slow frames make the tour longer, not
/// wrong.
fn script(app: &adw::Application, mail: &Rc<Mail>, path_out: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let tour = Tour::new(1500);
    let moving = level(&mail.layer) == MotionLevel::Full;
    let explicit = mail.is_explicit();
    // With reduced motion a navigation view crossfades its pages and nothing flies (the
    // elements fade with their pages); the app's own transitions crossfade in the layer.
    let flies = mail.shared && (moving || explicit);
    let shot = |ms: u64, name: &'static str| {
        let w = mail.window.clone();
        tour.at(ms, move || {
            if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join(name));
            }
        });
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path_out.as_os_str() != "-" {
        let (r, window) = (recorder.clone(), mail.window.clone());
        tour.at(0, move || match Recorder::start(&window, &path_out) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    // Every painted frame: where what is open is drawn.
    let samples: Rc<RefCell<Vec<Sample>>> = Rc::default();
    let (m, s) = (mail.clone(), samples.clone());
    mail.window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (m, s) = (m.clone(), s.clone());
        clock.connect_after_paint(move |clock| {
            let Some(open) = m.open.get() else { return };
            let (small, page) = m.ends(open);
            let shows = |e: &SharedElement| e.is_mapped() && !e.is_hidden_in_place();
            let time = clock.frame_time() as f64 / 1e6;
            s.borrow_mut().push(Sample { time, flight: m.flight().map(|f| (f.rect, f.openness, f.bounds)), in_place: shows(small) || shows(page), shown: m.page_shown().filter(|_| m.pages_busy()) });
        });
    });
    // The small end's and the page's resting places, measured when each is shown.
    let small_rect: Rc<Cell<Rect>> = Rc::default();
    let page_rect: Rc<Cell<Rect>> = Rc::default();
    // (The list scrolls to a row smoothly: wait until it has stopped.)
    let note_small = |ms: u64, open: Open| {
        let (m, r, s) = (mail.clone(), small_rect.clone(), samples.clone());
        let seen: Cell<(f64, Option<Instant>)> = Cell::new((f64::NAN, None));
        let m2 = mail.clone();
        let still = move || {
            let value = m2.scroll.vadjustment().value();
            match seen.get() {
                (v, Some(since)) if v == value => since.elapsed() > Duration::from_millis(120),
                _ => {
                    seen.set((value, Some(Instant::now())));
                    false
                }
            }
        };
        tour.wait_then(ms, "the list has stopped scrolling", still, move || {
            r.set(m.rect(m.ends(open).0));
            s.borrow_mut().clear();
        });
    };
    let open = |ms: u64, what: Open| {
        let m = mail.clone();
        tour.at(ms, move || match what {
            Open::Message(n) => m.open_message(n),
            Open::Editor => m.open_editor(),
        });
    };
    let close = |ms: u64| {
        let (m, s) = (mail.clone(), samples.clone());
        tour.at(ms, move || {
            s.borrow_mut().clear();
            m.close();
        });
    };
    let landed = |ms: u64, what: &'static str, on_page: bool| {
        let (m, p) = (mail.clone(), page_rect.clone());
        tour.check(ms, what, move || {
            let done = m.calm() && m.on_page() == on_page;
            if done
                && on_page
                && let Some(open) = m.open.get()
            {
                p.set(m.rect(m.ends(open).1));
            }
            done
        });
    };
    // The frames seen were a container transform between the two resting places:
    // `opening` or closing, steadily, each box the transform's for how far open it was,
    // and (on a navigation view) as far open as the page was in.
    let transformed = |ms: u64, what: &'static str, opening: bool, open: Open| {
        let (m, t, s, sr, pr) = (mail.clone(), tour.clone(), samples.clone(), small_rect.clone(), page_rect.clone());
        tour.at(ms, move || {
            if !flies || !moving {
                return;
            }
            let s = s.borrow();
            let flown: Vec<(Rect, f64, bool, Option<f64>)> = s.iter().filter_map(|s| s.flight.map(|(r, o, b)| (r, o, b, s.shown))).collect();
            let look = m.ends(open).1.container();
            // (Under load, software rendering gets three frames out of a navigation.)
            let all = flown.len() >= 2 && flown.iter().all(|f| f.2);
            let steady = flown.windows(2).all(|w| if opening { w[1].1 >= w[0].1 - 1e-9 } else { w[1].1 <= w[0].1 + 1e-9 });
            let (first, last) = (flown.first().map_or(f64::NAN, |f| f.1), flown.last().map_or(f64::NAN, |f| f.1));
            // (Where it starts depends on how long the first frame took.)
            let ends = if opening { last > 0.95 && first <= last } else { last < 0.05 && first >= last };
            let off = flown.iter().map(|(r, o, ..)| {
                let want = look.bounds(sr.get(), pr.get(), *o);
                [(r.x - want.x).abs(), (r.y - want.y).abs(), (r.w - want.w).abs(), (r.h - want.h).abs()].into_iter().fold(0.0, f64::max)
            });
            // (An app's own transition starts in the small end's box and catches up.)
            let off = if explicit { off.skip(8).fold(0.0, f64::max) } else { off.fold(0.0, f64::max) };
            let in_step = flown.iter().filter_map(|(_, o, _, shown)| shown.map(|s| (o - s).abs())).fold(0.0, f64::max);
            let ok = all && steady && ends && off < 1.5 && in_step < 1e-6;
            if !ok {
                println!("  {} frames, all transforms {all}, steady {steady}, open {first:.3} → {last:.3}, {off:.2} px off its box, {in_step:.4} out of step with the page", flown.len());
            }
            t.report(what, ok);
        });
    };
    // No frame showed what is open nowhere, or twice.
    let seamless = |ms: u64, what: &'static str| {
        let (t, s, m) = (tour.clone(), samples.clone(), mail.clone());
        tour.at(ms, move || {
            let s = s.borrow();
            let gaps = s.iter().filter(|s| s.flight.is_none() && !s.in_place).count();
            let twice = s.iter().filter(|s| s.flight.is_some() && s.in_place).count();
            let ok = !m.shared || (gaps == 0 && twice == 0 && !s.is_empty());
            if !ok {
                println!("  {} frames: {gaps} without it, {twice} with it twice", s.len());
            }
            t.report(what, ok);
        });
    };

    let (m, t) = (mail.clone(), tour.clone());
    tour.at(200, move || {
        let registered: usize = (0..MESSAGES.len()).map(|n| m.layer.n_shared_elements(message_key(n).as_str())).sum();
        t.report("every row and the Compose button are registered with the layer", registered + m.layer.n_shared_elements(COMPOSE) == if m.shared { MESSAGES.len() + 1 } else { 0 });
    });
    shot(300, "1-inbox.png");

    // A message: the row opens into its page.
    note_small(400, Open::Message(2));
    open(500, Open::Message(2));
    let (m, t) = (mail.clone(), tour.clone());
    tour.wait_then(
        520,
        "the row is on its way",
        {
            let m = mail.clone();
            move || !flies || m.flight().is_some()
        },
        move || {
            if flies {
                let f = m.flight();
                let (small, page) = m.ends(Open::Message(2));
                t.report("the row and the page are drawn by the layer, not in place", f.is_some() && small.is_hidden_in_place() && page.is_hidden_in_place());
                t.report("as a container transform", f.is_some_and(|f| f.bounds || !moving));
            }
        },
    );
    {
        let (m, w) = (mail.clone(), mail.window.clone());
        tour.wait_then(
            540,
            "the box is half open",
            {
                let m = mail.clone();
                move || !flies || !moving || m.flight().is_none_or(|f| f.openness > 0.45)
            },
            move || {
                let _ = &m;
                if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
                    gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join("2-opening.png"));
                }
            },
        );
    }
    landed(1100, "the message's page is shown", true);
    transformed(1120, "the row opened into the page: one box, steadily, in step", true, Open::Message(2));
    seamless(1130, "opening: no frame without it, none with two");
    let (m, t) = (mail.clone(), tour.clone());
    tour.at(1140, move || {
        t.report("the page shows the message", m.subject.label() == MESSAGES[2].1 && m.message.is_mapped() && !m.message.is_hidden_in_place());
    });
    shot(1200, "3-message.png");
    close(1400);
    landed(2000, "back on the list", false);
    transformed(2020, "the page closed into its row: the way back is the way there", false, Open::Message(2));
    seamless(2030, "closing: no frame without it, none with two");

    // Turned around in the middle: back while it opens.
    note_small(2200, Open::Message(5));
    open(2300, Open::Message(5));
    let turned: Rc<Cell<usize>> = Rc::default();
    {
        let (m, s, at) = (mail.clone(), samples.clone(), turned.clone());
        let m2 = mail.clone();
        tour.wait_then(
            2320,
            "the box is well open",
            move || !flies || !moving || m2.flight().is_some_and(|f| f.openness > 0.4),
            move || {
                at.set(s.borrow().len());
                m.close();
            },
        );
    }
    landed(3000, "turned around: back on the list", false);
    let (t, s, at) = (tour.clone(), samples.clone(), turned.clone());
    tour.at(3020, move || {
        if !flies || !moving {
            return;
        }
        let s = s.borrow();
        let at = at.get().clamp(1, s.len());
        // (It goes on at its speed for a moment, then closes. So the frame after the
        // turn is no further from the one before it than that speed takes it, and
        // nothing later is faster than the way there and the page's own transition
        // together. Speeds, not steps: a frame at the turn that takes long makes a
        // long step.)
        let before = fastest(&s[..at]);
        let after = fastest(&s[at - 1..]);
        let flown: Vec<(f64, f64)> = s[at - 1..].iter().filter_map(|s| s.flight.map(|f| (f.1, s.time))).take(2).collect();
        let turn = flown.windows(2).map(|w| ((w[1].0 - w[0].0).abs(), w[1].1 - w[0].1)).next();
        let ok = turn.is_none_or(|(step, time)| step <= 1.5 * before * time + 0.05) && after < 2.0 * before + 12.0;
        if !ok {
            println!("  up to {before:.2} of the way a second before the turn, {after:.2} after; the turn: {turn:?}");
        }
        t.report("turned around: the look goes on from where it was, no jump", ok);
    });
    seamless(3030, "turned around: no frame without it, none with two");

    // The editor, out of the Compose button.
    note_small(3200, Open::Editor);
    open(3300, Open::Editor);
    {
        let (m, w) = (mail.clone(), mail.window.clone());
        tour.wait_then(
            3320,
            "the button is half open",
            {
                let m = mail.clone();
                move || !flies || !moving || m.flight().is_none_or(|f| f.openness > 0.45)
            },
            move || {
                let _ = &m;
                if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
                    gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join("4-composing.png"));
                }
            },
        );
    }
    landed(3900, "the editor is shown", true);
    transformed(3920, "the button opened into the editor", true, Open::Editor);
    seamless(3930, "composing: no frame without it, none with two");
    shot(4000, "5-editor.png");
    close(4200);
    landed(4800, "the editor closed", false);
    transformed(4820, "and into the button again", false, Open::Editor);
    seamless(4830, "closing the editor: no frame without it, none with two");

    // A row far down the list: scrolled to, opened, and back into where it is now.
    let last = MESSAGES.len() - 1;
    let m = mail.clone();
    tour.at(5000, move || {
        if let Some(row) = m.list.row_at_index(last as i32) {
            row.grab_focus();
        }
    });
    note_small(5200, Open::Message(last));
    open(5300, Open::Message(last));
    landed(5900, "scrolled: the last message opens", true);
    transformed(5920, "scrolled: out of its row where the list is scrolled to", true, Open::Message(last));
    close(6200);
    landed(6800, "scrolled: and back into its row", false);
    transformed(6820, "scrolled: closing", false, Open::Message(last));
    seamless(6830, "scrolled: no frame without it, none with two");
    let (m, t) = (mail.clone(), tour.clone());
    tour.at(6850, move || {
        let all = m.rows.iter().chain([&m.compose, &m.message, &m.editor]);
        t.report("nothing is left hidden", all.into_iter().all(|e| !e.is_hidden_in_place() && !e.is_in_flight()));
        // Every transition ended where it was heading, but the one turned around (an
        // app's own is two then: the first never got there).
        let want = match (flies, explicit) {
            (false, _) => (0, 0),
            (true, false) => (6, 1),
            (true, true) => (7, 1),
        };
        // (Without shared elements the layer still follows the view: nothing to count.)
        let ok = !m.shared || m.finished.get() == want;
        if !ok {
            println!("  ended {:?}, expected {want:?}", m.finished.get());
        }
        t.report("every transition ended where it should", ok);
    });
    shot(6900, "6-end.png");

    let (a, r, w, t) = (app.clone(), recorder.clone(), mail.window.clone(), tour.clone());
    tour.at(7100, move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        t.summary();
        FAILED.set(t.results().1 > 0);
        a.quit();
    });
    tour.start();
}

/// `SMTH_MAIL_PROBE`: for swiping back with real (simulated) fingers from outside
/// (`demos/scripts/drive-mail.py`; the navigation view only). Maximized, it opens a
/// message and prints `probe: ready` when that is shown; from then on it checks every
/// transition the layer follows, frame by frame, and prints how it ended.
fn probe(mail: &Rc<Mail>) {
    /// One painted frame of a transition.
    struct Frame {
        /// The flight: how far open, whether it is a container transform, and how far
        /// its box is from the transform's at that openness (px).
        flight: Option<(f64, bool, f64)>,
        /// How much of the page was in, if it was shown.
        shown: Option<f64>,
        in_place: bool,
    }
    const N: usize = 3;
    mail.window.maximize();
    let frames: Rc<RefCell<Vec<Frame>>> = Rc::default();
    let ready = Rc::new(Cell::new(false));
    let (m, f) = (mail.clone(), frames.clone());
    mail.window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (m, f) = (m.clone(), f.clone());
        clock.connect_after_paint(move |_| {
            let (row, page) = m.ends(Open::Message(N));
            let shows = |e: &SharedElement| e.is_mapped() && !e.is_hidden_in_place();
            let shown = page.is_mapped().then(|| m.page_shown()).flatten();
            let flight = m.flight().map(|flight| {
                let off = if page.is_mapped() && row.is_mapped() {
                    // The page's resting place: where it is, without its slide.
                    let mut rest = m.rect(page);
                    rest.x -= m.page_slide();
                    let want = page.container().bounds(m.rect(row), rest, flight.openness);
                    [want.x - flight.rect.x, want.y - flight.rect.y, want.w - flight.rect.w, want.h - flight.rect.h].into_iter().map(f64::abs).fold(0.0, f64::max)
                } else {
                    0.0
                };
                (flight.openness, flight.bounds, off)
            });
            f.borrow_mut().push(Frame { flight, shown, in_place: shows(row) || shows(page) });
        });
    });
    let (f, r) = (frames.clone(), ready.clone());
    mail.layer.connect_transition_started(move |_, transition| {
        if r.get() && transition.follows_navigation() {
            f.borrow_mut().clear();
            println!("probe: started");
        }
    });
    let (m, f, r) = (mail.clone(), frames.clone(), ready.clone());
    mail.layer.connect_transition_finished(move |_, transition, committed| {
        if !r.get() || !transition.follows_navigation() {
            return;
        }
        let frames = f.borrow();
        let check = |what: &str, ok: bool| println!("check swipe: {what}: {}", if ok { "ok" } else { "FAILED" });
        let flown: Vec<(f64, bool, f64, Option<f64>)> = frames.iter().filter_map(|f| f.flight.map(|(o, b, off)| (o, b, off, f.shown))).collect();
        check("a container transform in every frame", !flown.is_empty() && flown.iter().all(|f| f.1));
        check("as far open as the page is in, in every frame", flown.iter().all(|(o, _, _, shown)| shown.is_none_or(|s| (o - s).abs() < 1e-6)));
        check("its box is the transform's for how far open it is", flown.iter().all(|(_, _, off, _)| *off < 1.0));
        let mut between: Vec<i64> = flown.iter().filter(|(o, ..)| *o > 0.02 && *o < 0.98).map(|(o, ..)| (o * 1000.0) as i64).collect();
        between.dedup();
        check("it moved with the page", between.len() >= 5);
        let gaps = frames.iter().filter(|f| f.flight.is_none() && !f.in_place).count();
        let twice = frames.iter().filter(|f| f.flight.is_some() && f.in_place).count();
        check("no frame without it, none with two", gaps == 0 && twice == 0);
        // (How far it closed: a swipe back closes the page.)
        let furthest = flown.iter().map(|(o, ..)| 1.0 - *o).fold(0.0, f64::max);
        println!("probe: finished committed={committed} on_page={} frames={} furthest={furthest:.2}", m.on_page(), frames.len());
    });
    let m = mail.clone();
    glib::timeout_add_local_once(Duration::from_millis(1000), move || {
        m.open_message(N);
        let m = m.clone();
        glib::timeout_add_local(Duration::from_millis(20), move || {
            if m.on_page() && m.calm() {
                ready.set(true);
                println!("probe: ready");
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    });
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = std::env::var_os("SMTH_MAIL").is_some() || std::env::var_os("SMTH_BENCH").is_some() || std::env::var_os("SMTH_MAIL_PROBE").is_some();
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Mail").flags(flags).build();
    app.connect_activate(build);
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}
