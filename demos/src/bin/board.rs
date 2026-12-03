//! A board of three columns (To do, Doing, Done), each an `AnimatedContainer` in its own
//! scrolled window, under one `TransitionLayer`: a card moved to another column flies
//! there from where it was, above both columns (not cut off by their scrolled windows),
//! and keeps its speed if it is sent on mid-flight.
//!
//! Move a card with its ← → buttons, with Ctrl+← / Ctrl+→ on a focused card (focus goes
//! with it), or drag it: over a column the cards there make room where it would land
//! (`begin_drop`), and it settles from where it is let go. Alt+Shift+↑/↓ moves it within
//! its column. **Done** is narrower: with **Scale** on, a card moving there keeps its
//! line breaks and is scaled (`SizeMode::Scale`, laid out once) instead of re-wrapping
//! every frame. **+** adds a card.
//!
//! `SMTH_BOARD_MODEL=1` binds each column to a `GListStore`: moves remove the item from
//! one store and insert the same item into the other, and the containers match it by
//! identity. `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` (crossfade) and `SMTH_TIMED` work as in
//! the other demos.
//!
//! `SMTH_BOARD=<file.mp4>` (or `-` for no video) runs a scripted tour and prints what it
//! checks; `SMTH_CAPTURE=<dir>` saves PNGs of each step.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib, graphene};
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, ListLayout, SizeMode, TransitionLayer};

const CARDS: [(&str, &str); 12] = [
    ("Plan the garden", "Beds, paths and what goes where; ask about the soil first."),
    ("Fix the bike", "Rear brake rubs."),
    ("Book train tickets", "Two returns, window seats if there are any, and a table for the laptop."),
    ("Read chapter 4", "Notes on the second half."),
    ("Call the plumber", "Kitchen tap drips again. Mornings are best."),
    ("Write the newsletter", "Spring issue: the new members, the open day, the photos from the walk, and a reminder about the fees."),
    ("Water the plants", "The big ones on Thursday."),
    ("Sort old photos", "Scan the album from the attic and put the scans in folders by year."),
    ("Bake bread", "Rye, overnight."),
    ("Clean the gutters", "Before the autumn storms."),
    ("Renew passport", "Photo, form, and the old one."),
    ("Practise guitar", "Twenty minutes: scales, then the new song, slowly, with the metronome."),
];

const CSS: &str = "
.board-column { background: alpha(currentColor, 0.04); border-radius: 12px; }
.board-column animatedcontainer { padding: 8px; }
.board-card { padding: 10px 12px; }
.drag-card { background: @card_bg_color; border-radius: 12px; box-shadow: 0 6px 18px alpha(black, 0.25); margin: 12px; padding: 10px 12px; }
";

/// One column: a heading and a container in a scrolled window, and with
/// `SMTH_BOARD_MODEL` the store it is bound to.
struct Column {
    container: AnimatedContainer,
    scrolled: gtk::ScrolledWindow,
    heading: gtk::Label,
    name: &'static str,
    store: Option<gtk::gio::ListStore>,
}

/// A card being dragged: what it shows, the widget and column it came from, and where it
/// was held.
struct Drag {
    object: glib::Object,
    widget: gtk::Widget,
    from: usize,
    hotspot: (f64, f64),
    /// The column making room for it now.
    over: Option<usize>,
}

struct Board {
    window: adw::ApplicationWindow,
    layer: TransitionLayer,
    columns: Vec<Column>,
    /// Card widget → the object it shows ("title\ndescription").
    objects: RefCell<Vec<(glib::WeakRef<gtk::Widget>, glib::Object)>>,
    drag: RefCell<Option<Drag>>,
    scale: Cell<bool>,
    next: Cell<usize>,
}

fn card_text(object: &glib::Object) -> (String, String) {
    let text = object.downcast_ref::<gtk::StringObject>().map(|s| s.string().to_string()).unwrap_or_default();
    let (t, d) = text.split_once('\n').unwrap_or((&text, ""));
    (t.to_string(), d.to_string())
}

fn card_content(title: &str, description: &str) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    b.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).css_classes(["heading"]).build());
    if !description.is_empty() {
        b.append(&gtk::Label::builder().label(description).xalign(0.0).wrap(true).css_classes(["dim-label"]).build());
    }
    b
}

impl Board {
    fn object_of(&self, widget: &gtk::Widget) -> Option<glib::Object> {
        self.objects.borrow().iter().find(|(w, _)| w.upgrade().as_ref() == Some(widget)).map(|(_, o)| o.clone())
    }

    /// The column and position of a card widget.
    fn place_of(&self, widget: &gtk::Widget) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(k, c)| c.container.layout_children().iter().position(|w| w == widget).map(|n| (k, n)))
    }

    /// The card widget holding `w` (a button in it, a label, the card).
    fn card_of(&self, w: &gtk::Widget) -> Option<gtk::Widget> {
        self.columns
            .iter()
            .flat_map(|c| c.container.layout_children())
            .find(|card| w == card || w.is_ancestor(card) || card.parent().as_ref() == Some(w))
    }

    fn build_card(self: &Rc<Self>, object: &glib::Object) -> gtk::Widget {
        let (title, description) = card_text(object);
        let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).css_classes(["card", "board-card"]).build();
        card.append(&card_content(&title, &description));
        let buttons = gtk::Box::builder().spacing(4).halign(gtk::Align::End).build();
        let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Move to the previous column (Ctrl+←)").css_classes(["flat", "circular"]).build();
        let on = gtk::Button::builder().icon_name("go-next-symbolic").tooltip_text("Move to the next column (Ctrl+→)").css_classes(["flat", "circular"]).build();
        buttons.append(&back);
        buttons.append(&on);
        card.append(&buttons);
        for (button, by) in [(&back, -1), (&on, 1)] {
            let (me, c) = (Rc::downgrade(self), card.clone());
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.move_card(c.upcast_ref(), by);
                }
            });
        }
        // Drag it to another column (or elsewhere in this one).
        let source = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
        let (me, c) = (Rc::downgrade(self), card.clone());
        source.connect_prepare(move |_, x, y| {
            let me = me.upgrade()?;
            me.drag_prepare(c.upcast_ref(), x, y)
        });
        let (me, c) = (Rc::downgrade(self), card.clone());
        source.connect_drag_begin(move |source, _| {
            if let Some(me) = me.upgrade() {
                me.drag_begin(source, c.upcast_ref());
            }
        });
        let me = Rc::downgrade(self);
        source.connect_drag_end(move |_, _, deleted| {
            if let Some(me) = me.upgrade() {
                me.drag_end(deleted);
            }
        });
        card.add_controller(source);
        self.objects.borrow_mut().push((card.clone().upcast::<gtk::Widget>().downgrade(), object.clone()));
        card.upcast()
    }

    fn new_object(&self) -> glib::Object {
        let n = self.next.get();
        self.next.set(n + 1);
        let (t, d) = CARDS[n % CARDS.len()];
        let title = if n >= CARDS.len() { format!("{t} ({})", n / CARDS.len() + 1) } else { t.to_string() };
        gtk::StringObject::new(&format!("{title}\n{d}")).upcast()
    }

    fn add_card(self: &Rc<Self>, column: usize) {
        let object = self.new_object();
        let c = &self.columns[column];
        match &c.store {
            Some(store) => store.append(&object),
            None => {
                let card = self.build_card(&object);
                c.container.append(&card, ChildLayout::default());
            }
        }
        self.update_headings();
    }

    /// Move a card `by` columns (−1: back, +1: on), to the same position there (or the
    /// end). It flies from where it is; focus in it goes with it.
    fn move_card(self: &Rc<Self>, card: &gtk::Widget, by: i32) -> Option<gtk::Widget> {
        let (from, n) = self.place_of(card)?;
        let to = usize::try_from(from as i32 + by).ok().filter(|&t| t < self.columns.len())?;
        let (a, b) = (&self.columns[from], &self.columns[to]);
        let at = n.min(b.container.layout_children().len());
        let moved = match (&a.store, &b.store) {
            (Some(sa), Some(sb)) => {
                // The same item out of one store and into the other: the receiving
                // container matches it by identity and flies the new widget from the old
                // one's place.
                let had_focus = gtk::prelude::RootExt::focus(&self.window).is_some_and(|f| &f == card || f.is_ancestor(card) || card.parent().as_ref() == Some(&f));
                let object = self.object_of(card)?;
                sa.remove(n as u32);
                sb.insert(at as u32, &object);
                let new = b.container.layout_children().get(at).cloned()?;
                if had_focus && let Some(item) = b.container.item_for(&new) {
                    item.grab_focus();
                }
                Some(new)
            }
            _ => a.container.move_child_to(card, &b.container, at as i32).and_then(|i| i.child()),
        };
        self.update_headings();
        moved
    }

    /// Ctrl+← / Ctrl+→: the focused card, to the column on that side.
    fn move_focused(self: &Rc<Self>, visual: i32) {
        let Some(card) = gtk::prelude::RootExt::focus(&self.window).and_then(|f| self.card_of(&f)) else { return };
        let rtl = self.window.direction() == gtk::TextDirection::Rtl;
        self.move_card(&card, if rtl { -visual } else { visual });
    }

    fn update_headings(&self) {
        for c in &self.columns {
            c.heading.set_label(&format!("{} · {}", c.name, c.container.layout_children().len()));
        }
    }

    fn set_scale(&self, on: bool) {
        self.scale.set(on);
        for c in &self.columns {
            c.container.set_size_mode(if on { SizeMode::Scale } else { SizeMode::ReflowAll });
        }
    }

    // Drag and drop between columns. The card stays in its column, transparent, while it
    // is dragged (like libadwaita's tabs); the column under the pointer makes room for a
    // stand-in; on the drop the card leaves its column and a card takes the stand-in's
    // place, settling from where it was let go.

    fn drag_prepare(&self, card: &gtk::Widget, x: f64, y: f64) -> Option<gdk::ContentProvider> {
        let (from, _) = self.place_of(card)?;
        let object = self.object_of(card)?;
        let item = self.columns[from].container.item_for(card)?;
        // The hotspot in the item (the card has the item's size).
        let p = card.compute_point(&item, &graphene::Point::new(x as f32, y as f32))?;
        self.drag.replace(Some(Drag { object, widget: card.clone(), from, hotspot: (p.x() as f64, p.y() as f64), over: None }));
        Some(gdk::ContentProvider::for_value(&"board-card".to_value()))
    }

    fn drag_begin(&self, source: &gtk::DragSource, card: &gtk::Widget) {
        let Some((title, description)) = self.object_of(card).map(|o| card_text(&o)) else { return };
        // The picture under the pointer: a card like this one, as wide.
        let picture = card_content(&title, &description);
        picture.add_css_class("drag-card");
        picture.set_size_request(card.width(), -1);
        if let Some(drag) = source.drag() {
            let icon = gtk::DragIcon::for_drag(&drag);
            icon.set_child(Some(&picture));
            if let Some(d) = self.drag.borrow().as_ref() {
                drag.set_hotspot(d.hotspot.0 as i32 + 12, d.hotspot.1 as i32 + 12);
            }
        }
        if let Some(item) = card.parent() {
            item.set_opacity(0.0);
        }
    }

    fn drag_end(&self, _deleted: bool) {
        // Cancelled (or dropped nowhere): the card shows where it was.
        if let Some(d) = self.drag.take() {
            if let Some(c) = d.over {
                self.columns[c].container.cancel_drop();
            }
            if let Some(item) = d.widget.parent() {
                item.set_opacity(1.0);
            }
        }
    }

    /// The dragged card enters column `k` at (x, y) (container coordinates): a stand-in
    /// makes room where it would land.
    fn drop_enter(self: &Rc<Self>, k: usize, x: f64, y: f64) -> bool {
        let Some((object, hotspot)) = self.drag.borrow().as_ref().map(|d| (d.object.clone(), d.hotspot)) else { return false };
        let stand_in = self.build_card(&object);
        if self.columns[k].container.begin_drop(&stand_in, x, y, hotspot).is_none() {
            return false;
        }
        if let Some(d) = self.drag.borrow_mut().as_mut() {
            d.over = Some(k);
        }
        true
    }

    fn drop_motion(&self, k: usize, x: f64, y: f64) {
        self.columns[k].container.drop_motion(x, y);
    }

    fn drop_leave(&self, k: usize) {
        let mut drag = self.drag.borrow_mut();
        if let Some(d) = drag.as_mut().filter(|d| d.over == Some(k)) {
            d.over = None;
            drop(drag);
            self.columns[k].container.cancel_drop();
        }
    }

    /// Dropped on column `k`: the card leaves its column, the stand-in stays.
    fn drop_done(self: &Rc<Self>, k: usize) -> bool {
        let Some(d) = self.drag.take() else { return false };
        let (a, b) = (&self.columns[d.from], &self.columns[k]);
        let dropped = match (&a.store, &b.store) {
            (Some(sa), Some(sb)) => {
                if let Some(n) = sa.find(&d.object) {
                    sa.remove(n);
                }
                b.container.finish_drop_with(|position| sb.insert(position, &d.object))
            }
            _ => {
                a.container.remove(&d.widget);
                b.container.finish_drop()
            }
        };
        self.update_headings();
        dropped.is_some()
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
    let model = std::env::var_os("SMTH_BOARD_MODEL").is_some();
    let timed = gtk_smth_demos::toggles::timed_from_env();
    let row = gtk::Box::builder().spacing(12).margin_start(12).margin_end(12).margin_top(12).margin_bottom(12).build();
    let mut columns = Vec::new();
    for (k, name) in ["To do", "Doing", "Done"].into_iter().enumerate() {
        let container = AnimatedContainer::new();
        container.set_layout(ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
        container.set_selection_mode(gtk::SelectionMode::None);
        if let Some(t) = timed {
            container.set_timed(Some(t));
        }
        let scrolled = gtk::ScrolledWindow::builder().child(&container).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
        let heading = gtk::Label::builder().xalign(0.0).css_classes(["title-4"]).margin_start(12).margin_top(8).build();
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).css_classes(["board-column"]).build();
        column.append(&heading);
        column.append(&scrolled);
        // Done is narrower: cards moving there change width.
        if k == 2 {
            column.set_width_request(230);
        } else {
            column.set_hexpand(true);
        }
        row.append(&column);
        let store = model.then(gtk::gio::ListStore::new::<gtk::StringObject>);
        columns.push(Column { container, scrolled, heading, name, store });
    }
    let layer = TransitionLayer::new();
    let header = adw::HeaderBar::new();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&row));
    // The layer above everything a card flies across: both scrolled windows and the
    // toolbar view clip.
    layer.set_child(Some(&view));
    let window = adw::ApplicationWindow::builder().application(app).title("Board").default_width(1000).default_height(640).content(&layer).build();
    let board = Rc::new(Board {
        window: window.clone(),
        layer: layer.clone(),
        columns,
        objects: RefCell::default(),
        drag: RefCell::default(),
        scale: Cell::new(false),
        next: Cell::new(0),
    });
    for (k, c) in board.columns.iter().enumerate() {
        if let Some(store) = &c.store {
            let me = Rc::downgrade(&board);
            c.container.bind_model(Some(store), move |object| match me.upgrade() {
                Some(me) => me.build_card(object),
                None => gtk::Label::new(None).upcast(),
            });
        }
        // Drops.
        let drop = gtk::DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
        let me = Rc::downgrade(&board);
        let to_container = move |me: &Board, x: f64, y: f64| {
            let c = &me.columns[k];
            c.scrolled.compute_point(&c.container, &graphene::Point::new(x as f32, y as f32)).map_or((x, y), |p| (p.x() as f64, p.y() as f64))
        };
        let tc = to_container;
        drop.connect_enter(move |_, x, y| match me.upgrade() {
            Some(me) => {
                let (x, y) = tc(&me, x, y);
                if me.drop_enter(k, x, y) { gdk::DragAction::MOVE } else { gdk::DragAction::empty() }
            }
            None => gdk::DragAction::empty(),
        });
        let me = Rc::downgrade(&board);
        let tc = to_container;
        drop.connect_motion(move |_, x, y| {
            if let Some(me) = me.upgrade() {
                let (x, y) = tc(&me, x, y);
                me.drop_motion(k, x, y);
            }
            gdk::DragAction::MOVE
        });
        let me = Rc::downgrade(&board);
        drop.connect_leave(move |_| {
            if let Some(me) = me.upgrade() {
                me.drop_leave(k);
            }
        });
        let me = Rc::downgrade(&board);
        drop.connect_drop(move |_, _, _, _| me.upgrade().is_some_and(|me| me.drop_done(k)));
        c.scrolled.add_controller(drop);
    }
    for k in 0..7 {
        board.add_card(if k < 5 { 0 } else { 1 });
    }

    let add = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("Add a card").build();
    let me = Rc::downgrade(&board);
    add.connect_clicked(move |_| {
        if let Some(me) = me.upgrade() {
            me.add_card(0);
        }
    });
    let scale = gtk::ToggleButton::builder().label("Scale").tooltip_text("Cards keep their line breaks while they move (laid out once, scaled)").build();
    let me = Rc::downgrade(&board);
    scale.connect_toggled(move |t| {
        if let Some(me) = me.upgrade() {
            me.set_scale(t.is_active());
        }
    });
    header.pack_start(&add);
    header.pack_start(&scale);

    let shortcuts = gtk::ShortcutController::new();
    shortcuts.set_scope(gtk::ShortcutScope::Global);
    for (key, by) in [(gdk::Key::Left, -1), (gdk::Key::Right, 1)] {
        let me = Rc::downgrade(&board);
        shortcuts.add_shortcut(gtk::Shortcut::new(
            Some(gtk::KeyvalTrigger::new(key, gdk::ModifierType::CONTROL_MASK)),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(me) = me.upgrade() {
                    me.move_focused(by);
                }
                glib::Propagation::Stop
            })),
        ));
    }
    window.add_controller(shortcuts);

    if let Some(path) = std::env::var_os("SMTH_BOARD") {
        script(app, &board, path.into());
    }
    window.present();
}

fn main() -> glib::ExitCode {
    let scripted = std::env::var_os("SMTH_BOARD").is_some();
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Board").flags(flags).build();
    app.connect_activate(build);
    app.run_with_args::<&str>(&[])
}

/// Where `card` is drawn, in the window.
fn on_screen(board: &Board, card: &gtk::Widget) -> Option<(f64, f64)> {
    let (k, _) = board.place_of(card)?;
    let c = &board.columns[k].container;
    let r = c.drawn_placement(card)?.rect;
    let p = c.compute_point(&board.window, &graphene::Point::new(r.x as f32, r.y as f32))?;
    Some((p.x() as f64, p.y() as f64))
}

/// A check in the tour.
type Check = Box<dyn Fn(&Rc<Board>) -> bool>;
/// The card moved last, and where it was drawn before.
type Moved = Rc<RefCell<Option<(gtk::Widget, (f64, f64))>>>;

/// Run `f` after the first frame that has laid out `card` in its new column (the first
/// frame of its flight).
fn on_first_frame(board: &Rc<Board>, card: &gtk::Widget, f: impl Fn(&Rc<Board>, &gtk::Widget) + 'static) {
    let Some(clock) = board.window.frame_clock() else { return };
    let id: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let (i, b, card) = (id.clone(), board.clone(), card.clone());
    *id.borrow_mut() = Some(clock.connect_after_paint(move |clock| {
        let Some((k, _)) = b.place_of(&card) else { return };
        let placed = b.columns[k].container.drawn_placement(&card).is_some_and(|p| p.rect.w > 0.0);
        if placed {
            if let Some(id) = i.borrow_mut().take() {
                clock.disconnect(id);
            }
            f(&b, &card);
        }
    }));
    board.window.queue_draw();
}

/// The scripted tour: moves by button, by keyboard (focus follows), on mid-flight, out of
/// a scrolled column, a drag and drop, and with Scale on into the narrow column, checking
/// each step.
fn script(app: &adw::Application, board: &Rc<Board>, path: std::path::PathBuf) {
    use gtk_smth::motion::{MotionLevel, level};
    use gtk_smth_demos::record::Recorder;
    let at = |ms: u64, f: Box<dyn Fn()>| {
        glib::timeout_add_local_once(Duration::from_millis(1500 + ms), f);
    };
    let shot = |ms: u64, name: &'static str| {
        let w = board.window.clone();
        at(ms, Box::new(move || {
            if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join(name));
            }
        }));
    };
    let check = |ms: u64, what: &'static str, f: Check| {
        let b = board.clone();
        at(ms, Box::new(move || println!("check {what}: {}", if f(&b) { "ok" } else { "FAILED" })));
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path.as_os_str() != "-" {
        let (r, window) = (recorder.clone(), board.window.clone());
        at(0, Box::new(move || match Recorder::start(&window, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        }));
    }
    let full = || level(&gtk::Label::new(None)) == MotionLevel::Full;
    let report = |ms: u64, what: &'static str| {
        let b = board.clone();
        at(ms, Box::new(move || {
            let counts: Vec<String> = b.columns.iter().map(|c| format!("{} {}", c.name, c.container.layout_children().len())).collect();
            println!("{what}: {}, flights {}", counts.join(", "), b.layer.n_flights());
        }));
    };
    report(100, "start");
    shot(100, "01-board.png");
    // A card on by its button: it flies, above both columns, and lands.
    let moved: Moved = Rc::default();
    let (b, m) = (board.clone(), moved.clone());
    at(300, Box::new(move || {
        let card = b.columns[0].container.layout_children()[1].clone();
        let from = on_screen(&b, &card).unwrap_or_default();
        let new = b.move_card(&card, 1);
        *m.borrow_mut() = new.clone().map(|n| (n, from));
        let Some(new) = new else { return };
        on_first_frame(&b, &new, move |b, card| {
            let c = &b.columns[1].container;
            let ok = if full() { c.is_flying(card) } else { c.shown_fraction(card).is_some_and(|f| f < 1.0) && !c.is_flying(card) };
            println!("check the card flies (or fades in at reduced motion): {}", if ok { "ok" } else { "FAILED" });
            // Reduced motion: in its new place at once.
            let now = on_screen(b, card).unwrap_or_default();
            let ok = !full() || ((now.0 - from.0).abs() < 60.0 && (now.1 - from.1).abs() < 60.0);
            println!("check it starts where it was ({now:?}, was {from:?}): {}", if ok { "ok" } else { "FAILED" });
            let ok = !full() || b.layer.n_flights() == 1;
            println!("check drawn by the layer while it flies: {}", if ok { "ok" } else { "FAILED" });
        });
    }));
    shot(420, "02-flying.png");
    let m = moved.clone();
    check(1800, "it landed in Doing", Box::new(move |b| {
        let Some((card, _)) = m.borrow().clone() else { return false };
        b.place_of(&card).is_some_and(|(k, _)| k == 1) && !b.columns[1].container.is_animating() && b.layer.n_flights() == 0
    }));
    report(1850, "after the button");

    // By keyboard: focus a card in Doing, Ctrl+→ (focus goes with it).
    let b = board.clone();
    at(2000, Box::new(move || {
        let card = b.columns[1].container.layout_children()[0].clone();
        if let Some(item) = b.columns[1].container.item_for(&card) {
            item.grab_focus();
        }
        b.move_focused(if b.window.direction() == gtk::TextDirection::Rtl { -1 } else { 1 });
    }));
    check(2020, "focus followed the card to Done", Box::new(|b| {
        let done = &b.columns[2].container;
        gtk::prelude::RootExt::focus(&b.window).is_some_and(|f| done.layout_children().iter().any(|c| f.is_ancestor(c) || c.parent().as_ref() == Some(&f)))
    }));
    shot(2100, "03-keyboard.png");

    // On mid-flight: To do → Doing, then after 150 ms on to Done.
    let (b, m) = (board.clone(), moved.clone());
    at(3100, Box::new(move || {
        let card = b.columns[0].container.layout_children()[0].clone();
        *m.borrow_mut() = b.move_card(&card, 1).map(|n| (n, (0.0, 0.0)));
    }));
    let (b, m) = (board.clone(), moved.clone());
    at(3300, Box::new(move || {
        let Some((card, _)) = m.borrow().clone() else { return };
        let before = on_screen(&b, &card).unwrap_or_default();
        let new = b.move_card(&card, 1);
        *m.borrow_mut() = new.clone().map(|n| (n, before));
        let Some(new) = new else { return };
        on_first_frame(&b, &new, move |b, card| {
            let now = on_screen(b, card).unwrap_or_default();
            let ok = !full() || ((now.0 - before.0).abs() < 60.0 && (now.1 - before.1).abs() < 60.0);
            println!("check sent on mid-flight without a jump ({now:?}, was {before:?}): {}", if ok { "ok" } else { "FAILED" });
        });
    }));
    shot(3300, "04-on-mid-flight.png");
    let m = moved.clone();
    check(4400, "and landed in Done", Box::new(move |b| {
        let Some((card, _)) = m.borrow().clone() else { return false };
        b.place_of(&card).is_some_and(|(k, _)| k == 2) && b.layer.n_flights() == 0
    }));

    // Out of a scrolled column: fill To do, scroll it down, move a card in view.
    let b = board.clone();
    at(4500, Box::new(move || {
        for _ in 0..8 {
            b.add_card(0);
        }
    }));
    let b = board.clone();
    at(5500, Box::new(move || {
        let adj = b.columns[0].scrolled.vadjustment();
        adj.set_value(adj.upper() - adj.page_size());
    }));
    let (b, m) = (board.clone(), moved.clone());
    at(5800, Box::new(move || {
        let c = &b.columns[0];
        let visible = c.container.layout_children().into_iter().rev().find(|w| {
            w.compute_bounds(&c.scrolled).is_some_and(|r| r.y() > 0.0 && r.y() + r.height() < c.scrolled.height() as f32)
        });
        if let Some(card) = visible {
            let from = on_screen(&b, &card).unwrap_or_default();
            let new = b.move_card(&card, 1);
            *m.borrow_mut() = new.clone().map(|n| (n, from));
            let Some(new) = new else { return };
            on_first_frame(&b, &new, move |b, card| {
                let now = on_screen(b, card).unwrap_or_default();
                let ok = !full() || ((now.0 - from.0).abs() < 60.0 && (now.1 - from.1).abs() < 60.0);
                println!("check from a scrolled column it starts where it was shown ({now:?}, was {from:?}): {}", if ok { "ok" } else { "FAILED" });
            });
        }
    }));
    shot(5880, "05-from-scrolled.png");

    // A drag and drop from Doing into To do (what the drop target does, without a
    // pointer): the column makes room, the card settles from where it is let go.
    let counts: Rc<RefCell<Vec<usize>>> = Rc::default();
    let (b, n) = (board.clone(), counts.clone());
    at(7000, Box::new(move || {
        *n.borrow_mut() = b.columns.iter().map(|c| c.container.layout_children().len()).collect();
        let card = b.columns[1].container.layout_children()[0].clone();
        if let Some(provider) = b.drag_prepare(&card, 20.0, 20.0) {
            drop(provider);
            if let Some(item) = card.parent() {
                item.set_opacity(0.0);
            }
            b.columns[0].scrolled.vadjustment().set_value(0.0);
            b.drop_enter(0, 120.0, 40.0);
        }
    }));
    let b = board.clone();
    at(7200, Box::new(move || b.drop_motion(0, 120.0, 140.0)));
    shot(7400, "06-dragging.png");
    let b = board.clone();
    at(7600, Box::new(move || {
        let ok = b.drop_done(0);
        println!("check the drop was taken: {}", if ok { "ok" } else { "FAILED" });
    }));
    let n = counts.clone();
    check(8700, "the dropped card is in To do and Doing has one less", Box::new(move |b| {
        let now: Vec<usize> = b.columns.iter().map(|c| c.container.layout_children().len()).collect();
        let before = n.borrow();
        before.len() == 3 && now[0] == before[0] + 1 && now[1] + 1 == before[1] && !b.columns[0].container.is_animating()
    }));
    report(8750, "after the drop");

    // Scale on: into the narrow column, laid out once at its final width.
    let b = board.clone();
    at(8900, Box::new(move || b.set_scale(true)));
    let (b, m) = (board.clone(), moved.clone());
    at(9000, Box::new(move || {
        let card = b.columns[1].container.layout_children()[0].clone();
        *m.borrow_mut() = b.move_card(&card, 1).map(|n| (n, (0.0, 0.0)));
    }));
    let m = moved.clone();
    check(9100, "scaled: laid out at its final width while it flies", Box::new(move |b| {
        let Some((card, _)) = m.borrow().clone() else { return false };
        let c = &b.columns[2].container;
        let Some(n) = c.layout_children().iter().position(|w| w == &card) else { return false };
        let final_w = c.final_rects()[n].map_or(0.0, |r| r.w);
        let item = c.item_for(&card).unwrap();
        (item.width() as f64 - final_w.ceil()).abs() < 1.0
    }));
    shot(9120, "07-scaled.png");
    report(10300, "end");
    let (a, r, w) = (app.clone(), recorder.clone(), board.window.clone());
    at(10500, Box::new(move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        a.quit();
    }));
}
