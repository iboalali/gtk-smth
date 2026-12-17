//! A board of three columns (To do, Doing, Done), each an `AnimatedContainer` in its own
//! scrolled window, under one `TransitionLayer`: a card moved to another column flies
//! there from where it was, above both columns (not cut off by their scrolled windows),
//! and keeps its speed if it is sent on mid-flight.
//!
//! On the left, a long **Backlog**: a stock `GtkListView` animated by a `ListAnimator`.
//! A row's → button moves it into To do, and To do's ← moves a card into the backlog:
//! it flies between the list's row and the column (the row widget is the list view's
//! own and recycled; the departure comes from the animator), the list's rows glide
//! apart or close the gap, and nothing is drawn twice. A card sent to a place in the
//! backlog that isn't shown (**Far down**: To do's first card to the backlog's 40th
//! place) flies over the list's edge to where its row is.
//!
//! Move a card with its ← → buttons, with Ctrl+← / Ctrl+→ on a focused card (focus goes
//! with it), or drag it. The drag is the container's own (`reorderable`): within a column
//! the others make room; dragged well out of its column (the container's `can-drag-out`) it
//! becomes a drag and drop (the container's `drag-out` signal): its column closes the gap,
//! and over a column, in this window or another one (**New window**), the cards there
//! glide apart where it would land (`begin_drop`); dropped there it settles from where it
//! is let go; dropped anywhere else, or with Escape, it flies back into its place from
//! where the pointer let it go (`DragReturn`). Over the backlog, the list's rows part
//! where it would land (`ListAnimator::begin_drop`, the card's picture as the drop icon:
//! `set_drop_icon`, the gap's row from a factory of its own: `set_stand_in_factory`);
//! the gap follows the pointer and closes when it leaves; dropped there, it flies from
//! the pointer into the gap, the card's picture turning into the row.
//! Alt+Shift+↑/↓ moves it within its column. **Done** is narrower: with **Scale** on, a
//! card moving there keeps its line breaks and is scaled (`SizeMode::Scale`, laid out
//! once) instead of re-wrapping every frame. **+** adds a card.
//!
//! A card is wider and taller than a backlog row and looks different (a title and a
//! description; the row has one line and a button). The **Backlog** menu says how a card
//! flying into the backlog is sized (the `ListAnimator`'s `size-mode`): **Clip** (the
//! default: the row at its own size, cut to the box shrinking from the card's), **Reflow**
//! (the row laid out at the box's size in every frame), **Scale** (laid out once and
//! scaled from the card's width) or **Picture** (scaled, from a texture of the row taken
//! once, `move-as-picture`) or **Per card** (each card its own way,
//! `set_arrival_options_func`: a card with a long description re-flows, its text
//! re-wrapping, and a short one is scaled from a picture). **Fade** crossfades the card's
//! look into the row's on the way (`content-fade`, and the columns' for the row's look
//! into the card's on the way out).
//! `SMTH_BACKLOG_MODE=clip|reflow|reflow-width|scale|picture|per-card` and
//! `SMTH_BACKLOG_FADE=none|in|out|cross|through` set them from the start.
//!
//! `SMTH_BACKLOG_BENCH=<seconds>` moves To do's first card into the backlog's top and back
//! every 700 ms for that long, prints the CPU per frame of the frames in which a card
//! flies into the backlog (in the mode set), and quits.
//!
//! `SMTH_BOARD_MODEL=1` binds each column to a `GListStore`: moves remove the item from
//! one store and insert the same item into the other, and the containers (and the
//! backlog) match it by identity; a drop goes through `finish_drop_with`. Without it, a
//! move into or out of the backlog hands the departure over explicitly
//! (`ListAnimator::arrive_with`, `ListAnimator::departure` and `insert_from`). `SMTH_RTL=1`,
//! `SMTH_REDUCED_MOTION=1` (crossfade) and `SMTH_TIMED` work as in the other demos.
//!
//! `SMTH_BOARD=<file.mp4>` (or `-` for no video) runs a scripted tour and prints what it
//! checks (each check waits for its condition, see `gtk_smth_demos::tour`), then
//! `checks: N ok, M failed`; the exit status is 1 if any failed. `SMTH_CAPTURE=<dir>`
//! saves PNGs of each step.
//!
//! `SMTH_BOARD_PROBE=1` is for driving the board with real (simulated) input from outside,
//! a headless GNOME Shell's remote desktop pointer, say: the window is maximized and it
//! prints `probe:` lines with where the cards are (window coordinates), where the backlog
//! is and where its drop gap is, where the pointer is, and what the drag and drop does; with `SMTH_CAPTURE` it saves a few frames after a
//! cancelled drag.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, glib, graphene, pango};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ArrivalOptions, ChildLayout, ContentFade, Departure, DragReturn, ListAnimator, ListLayout, Rect, SizeMode, TransitionLayer};
use gtk_smth_demos::tour::Tour;

/// What a dragged card carries: a type of this app's own, so only this app can take it.
/// It has no serializer, so it never becomes a mime type on the clipboard or the drag
/// offer: another app sees nothing it can accept (a text editor can't take a card away),
/// while a drop in this process, in any of its windows, gets the value directly (GDK
/// hands a local drag's content over without a round trip on Wayland and X11).
#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "BoardDemoCardDrag")]
struct CardDrag(glib::Object);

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
.backlog-row { padding: 4px 4px 4px 10px; min-height: 36px; }
.drag-card { border-radius: 12px; box-shadow: 0 6px 18px alpha(black, 0.25); margin: 24px; }
";

/// The margin around the drag picture, as in `.drag-card`: room for its shadow, which
/// reaches 24 px below the card (6 px down, 18 px of blur). The drag icon's surface ends
/// at the margin, so a smaller one cuts the shadow off.
const DRAG_MARGIN: f64 = 24.0;

/// One column: a heading and a container in a scrolled window, and with
/// `SMTH_BOARD_MODEL` the store it is bound to.
struct Column {
    container: AnimatedContainer,
    scrolled: gtk::ScrolledWindow,
    heading: gtk::Label,
    name: &'static str,
    store: Option<gtk::gio::ListStore>,
}

/// The backlog: a long stock list view, animated by a `ListAnimator`, always over a
/// store (a list view shows a model).
struct Backlog {
    animator: ListAnimator,
    list: gtk::ListView,
    store: gtk::gio::ListStore,
    heading: gtk::Label,
}

const IDEAS: [&str; 8] = ["Learn to sail", "Paint the fence", "Visit the coast", "Try the new bakery", "Make a herb box", "Fix the attic window", "Frame the posters", "Plan a picnic"];

fn backlog_object(n: usize) -> glib::Object {
    gtk::StringObject::new(&format!("{} ({})\nSomeday.", IDEAS[n % IDEAS.len()], n + 1)).upcast()
}

/// A backlog row: the title and a → button.
fn backlog_row() -> (gtk::Box, gtk::Button) {
    let row = gtk::Box::builder().spacing(6).css_classes(["backlog-row"]).build();
    let label = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(pango::EllipsizeMode::End).build();
    let on = gtk::Button::builder().icon_name("go-next-symbolic").tooltip_text("Move to To do").css_classes(["flat", "circular"]).valign(gtk::Align::Center).build();
    row.append(&label);
    row.append(&on);
    (row, on)
}

/// The row holding the gap of a drop over the backlog (`ListAnimator`'s stand-in
/// factory): kept empty while it does, but laid out as a row, so the gap is a row's
/// height. The backlog's own factory never sees the stand-in, so its → button never
/// points at one.
fn backlog_stand_in_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&backlog_row().0));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let label = item.child().and_then(|c| c.first_child()).and_downcast::<gtk::Label>().unwrap();
        label.set_label(&item.item().and_downcast::<gtk::StringObject>().map(|o| o.string().to_string()).unwrap_or_default());
    });
    factory
}

/// The backlog's rows: the title and a → button that moves it into To do.
fn backlog_factory(board: Rc<RefCell<Weak<Board>>>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let me_later = board.clone();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let (row, on) = backlog_row();
        item.set_child(Some(&row));
        let (me, weak) = (me_later.clone(), item.downgrade());
        on.connect_clicked(move |_| {
            if let (Some(me), Some(item)) = (me.borrow().upgrade(), weak.upgrade().and_then(|i| i.item())) {
                me.from_backlog(&item);
            }
        });
    });
    factory.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let label = item.child().and_then(|c| c.first_child()).and_downcast::<gtk::Label>().unwrap();
        label.set_label(&item.item().map(|o| card_text(&o).0).unwrap_or_default());
        // (For the tour: the stand-in factory takes the drop's stand-ins.)
        if let (Some(me), Some(shown)) = (board.borrow().upgrade(), item.item())
            && me.backlog.animator.drop_stand_ins().contains(&shown)
        {
            STAND_INS_BOUND.set(STAND_INS_BOUND.get() + 1);
        }
    });
    factory
}

/// A card in a drag and drop (it left its column when it was dragged out): what it
/// shows, where the pointer holds it, and where it came from, to go back on a cancel.
struct CurrentDrag {
    /// Which drag and drop this is: GDK may report a cancel after the drag ended (on
    /// Wayland a `cancel` follows `dnd-finished`), which must not end a later one.
    id: u64,
    object: glib::Object,
    hotspot: (f64, f64),
    /// Where the pointer last had it: a cancelled drag flies back from there.
    back: DragReturn,
    from: Weak<Board>,
    column: usize,
    index: usize,
    /// The card itself (without a model), to put back.
    widget: Option<gtk::Widget>,
    /// The board and column making room for it now ([`BACKLOG`]: the backlog).
    over: Option<(Weak<Board>, usize)>,
    /// The card's picture (the drag icon) and its size: over the backlog, what the list's
    /// gap opens for, and what flies into its row on a drop.
    icon: gdk::Paintable,
    size: (f64, f64),
}

/// "Column" `BACKLOG` in a drag and drop is the backlog.
const BACKLOG: usize = usize::MAX;

thread_local! {
    static DRAG: RefCell<Option<CurrentDrag>> = const { RefCell::new(None) };
    static DRAG_ID: Cell<u64> = const { Cell::new(0) };
    /// Stand-ins of a drop the backlog's own factory bound (none: the stand-in factory
    /// takes them).
    static STAND_INS_BOUND: Cell<u32> = const { Cell::new(0) };
    /// Every open board window.
    static BOARDS: RefCell<Vec<Rc<Board>>> = const { RefCell::new(Vec::new()) };
    /// The next card's number (shared by the windows).
    static NEXT: Cell<usize> = const { Cell::new(0) };
    /// The tour plays the drag and drop itself (no real pointer).
    static SCRIPTED: Cell<bool> = const { Cell::new(false) };
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

struct Board {
    app: adw::Application,
    window: adw::ApplicationWindow,
    layer: TransitionLayer,
    columns: Vec<Column>,
    backlog: Backlog,
    /// Card widget → the object it shows ("title\ndescription").
    objects: RefCell<Vec<(glib::WeakRef<gtk::Widget>, glib::Object)>>,
    scale: Cell<bool>,
}

fn card_text(object: &glib::Object) -> (String, String) {
    let text = object.downcast_ref::<gtk::StringObject>().map(|s| s.string().to_string()).unwrap_or_default();
    let (t, d) = text.split_once('\n').unwrap_or((&text, ""));
    (t.to_string(), d.to_string())
}

/// A card whose description wraps onto more lines in a card (the backlog's `per-card`
/// mode re-flows it).
fn long_card(object: &glib::Object) -> bool {
    card_text(object).1.chars().count() > 40
}

fn card_content(title: &str, description: &str) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    b.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).css_classes(["heading"]).build());
    if !description.is_empty() {
        b.append(&gtk::Label::builder().label(description).xalign(0.0).wrap(true).css_classes(["dim-label"]).build());
    }
    b
}

fn new_object() -> glib::Object {
    let n = NEXT.get();
    NEXT.set(n + 1);
    let (t, d) = CARDS[n % CARDS.len()];
    let title = if n >= CARDS.len() { format!("{t} ({})", n / CARDS.len() + 1) } else { t.to_string() };
    gtk::StringObject::new(&format!("{title}\n{d}")).upcast()
}

/// `SMTH_BOARD_PROBE`: print a line for whoever drives the board from outside.
fn probe(line: impl FnOnce() -> String) {
    use std::io::Write;
    if std::env::var_os("SMTH_BOARD_PROBE").is_some() {
        println!("probe: {}", line());
        let _ = std::io::stdout().flush();
    }
}

/// `SMTH_BOARD_PROBE`: the window maximized, where every card is and where the pointer
/// goes, printed as they change.
fn probe_board(board: &Rc<Board>) {
    if std::env::var_os("SMTH_BOARD_PROBE").is_none() {
        return;
    }
    board.window.maximize();
    let motion = gtk::EventControllerMotion::new();
    motion.connect_motion(|_, x, y| probe(|| format!("pointer {x:.0} {y:.0}")));
    board.window.add_controller(motion);
    let drop_motion = gtk::DropControllerMotion::new();
    drop_motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    drop_motion.connect_motion(|_, x, y| probe(|| format!("drag-pointer {x:.0} {y:.0}")));
    board.window.add_controller(drop_motion);
    let b = Rc::downgrade(board);
    let last = RefCell::new(String::new());
    glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
        let Some(b) = b.upgrade() else { return glib::ControlFlow::Break };
        let mut lines = vec![format!("window {} {} calm {}", b.window.width(), b.window.height(), calm(&b))];
        for (k, c) in b.columns.iter().enumerate() {
            for (n, (card, r)) in c.container.layout_children().iter().zip(c.container.final_rects()).enumerate() {
                let (Some(r), Some(title)) = (r, b.object_of(card).map(|o| card_text(&o).0)) else { continue };
                let p = point_in(&c.container, &b.window, (r.x, r.y));
                lines.push(format!("card {k} {n} {:.0} {:.0} {:.0} {:.0} {title}", p.0, p.1, r.w, r.h));
            }
        }
        // The backlog's box and where its drop gap is (`-`: none).
        let a = &b.backlog.animator;
        let p = point_in(a, &b.window, (0.0, 0.0));
        lines.push(format!("backlog {:.0} {:.0} {} {} gap {}", p.0, p.1, a.width(), a.height(), a.drop_position().map_or("-".to_string(), |p| p.to_string())));
        let text = lines.join("\n");
        if *last.borrow() != text {
            for l in &lines {
                probe(|| l.clone());
            }
            probe(|| "geometry end".into());
            last.replace(text);
        }
        glib::ControlFlow::Continue
    });
}

/// `SMTH_BOARD_PROBE` with `SMTH_CAPTURE`: a few frames of the card flying back.
fn probe_frames(window: &adw::ApplicationWindow, name: &'static str) {
    let (Some(dir), Some(_)) = (std::env::var_os("SMTH_CAPTURE"), std::env::var_os("SMTH_BOARD_PROBE")) else { return };
    for (k, ms) in [0u64, 60, 120, 200, 320, 600].into_iter().enumerate() {
        let (w, dir) = (window.clone(), dir.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || {
            gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join(format!("{name}-{k}-{ms}ms.png")));
        });
    }
}

/// Drag and drop `id` ended without a drop, if it is still the current one.
fn cancel_drag_of(id: u64) {
    if DRAG.with_borrow(|d| d.as_ref().is_some_and(|d| d.id == id)) {
        cancel_drag();
    }
}

/// The drag and drop ended without a drop (Escape, or dropped where nothing takes it):
/// the card flies back into its place from where the pointer let it go.
fn cancel_drag() {
    let Some(d) = DRAG.take() else { return };
    if let Some((board, k)) = d.over.as_ref().and_then(|(b, k)| Some((b.upgrade()?, *k))) {
        board.cancel_drop_on(k);
    }
    if let Some(board) = d.from.upgrade() {
        board.put_back(d.column, d.index, &d.object, d.widget, d.back.departure());
    }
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
        self.objects.borrow_mut().push((card.clone().upcast::<gtk::Widget>().downgrade(), object.clone()));
        card.upcast()
    }

    fn add_card(self: &Rc<Self>, column: usize) {
        let object = new_object();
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
        if from == 0 && by < 0 {
            return self.to_backlog(card, 0);
        }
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
        self.backlog.heading.set_label(&format!("Backlog · {}", self.backlog.store.n_items()));
    }

    /// A backlog row into To do (at the top): it flies from its row to the new card.
    /// Returns the card.
    fn from_backlog(self: &Rc<Self>, item: &glib::Object) -> Option<gtk::Widget> {
        let n = self.backlog.store.find(item)?;
        let c = &self.columns[0];
        let card = match &c.store {
            Some(store) => {
                // The same item out of the list's store and into the column's: the column
                // matches it by identity and flies it from the row.
                self.backlog.store.remove(n);
                store.insert(0, item);
                c.container.layout_children().first().cloned()
            }
            None => {
                // The column makes a new widget: the departure is the list's (its row
                // widget is the list view's, and is recycled).
                let departure = self.backlog.animator.departure(item);
                self.backlog.store.remove(n);
                let card = self.build_card(item);
                match departure {
                    Some(d) => c.container.insert_from(&card, 0, ChildLayout::default(), d),
                    None => c.container.insert(&card, 0, ChildLayout::default()),
                };
                Some(card)
            }
        };
        self.update_headings();
        card
    }

    /// A card of To do into the backlog at `at`: it flies to its row (or, if that row
    /// isn't shown, over the list's edge to where it is). Returns `None` (no card).
    fn to_backlog(self: &Rc<Self>, card: &gtk::Widget, at: u32) -> Option<gtk::Widget> {
        let object = self.object_of(card)?;
        let c = &self.columns[0];
        let n = c.container.layout_children().iter().position(|w| w == card)?;
        let at = at.min(self.backlog.store.n_items());
        match &c.store {
            Some(store) => {
                store.remove(n as u32);
                self.backlog.store.insert(at, &object);
            }
            None => {
                // Where the card is drawn, before it goes; the list starts its row there.
                let departure = Departure::capture(card);
                c.container.remove(card);
                match departure {
                    Some(d) => {
                        self.backlog.animator.arrive_with(d, || self.backlog.store.insert(at, &object));
                    }
                    None => self.backlog.store.insert(at, &object),
                }
            }
        }
        self.update_headings();
        None
    }

    /// How a card flying into the backlog is sized: `clip`, `reflow`, `reflow-width`,
    /// `scale`, `picture` (scaled, from a texture) or `per-card` (`long_card`s re-flow,
    /// the others are scaled from a texture).
    fn set_backlog_mode(&self, mode: &str) {
        let a = &self.backlog.animator;
        if mode == "per-card" {
            a.set_arrival_options_func(|_, item| match long_card(item) {
                true => ArrivalOptions::new().with_size_mode(SizeMode::ReflowAll),
                false => ArrivalOptions::new().with_size_mode(SizeMode::Scale).with_move_as_picture(true),
            });
        } else {
            a.unset_arrival_options_func();
        }
        let (size, picture) = match mode {
            "reflow" => (SizeMode::ReflowAll, false),
            "reflow-width" => (SizeMode::ReflowWidth, false),
            "scale" => (SizeMode::Scale, false),
            "picture" => (SizeMode::Scale, true),
            _ => (SizeMode::Clip, false),
        };
        a.set_size_mode(size);
        a.set_move_as_picture(picture);
    }

    /// The card's look crossfading into the row's on the way into the backlog, and the
    /// row's into the card's on the way out (the columns' `content-fade`).
    fn set_fade(&self, fade: ContentFade) {
        self.backlog.animator.set_content_fade(fade);
        for c in &self.columns {
            c.container.set_content_fade(fade);
        }
    }

    fn set_scale(&self, on: bool) {
        self.scale.set(on);
        for c in &self.columns {
            c.container.set_size_mode(if on { SizeMode::Scale } else { SizeMode::ReflowAll });
        }
    }

    // Drag and drop. A drag starts as the column's own (cards make room within it); well
    // out of the column the container emits `drag-out`: the card leaves its column (the
    // gap closes, no picture is left: the drag icon carries it) and a real drag and drop
    // starts. A column under the pointer makes room for a stand-in (`begin_drop`); on the
    // drop the stand-in (or, with a model, the item inserted there) stays and settles from
    // where it was let go. Over the backlog, the list's rows part around a stand-in row
    // (`ListAnimator::begin_drop`); dropped there, the card goes into the backlog's store
    // and flies into its row. Cancelled, the card goes back where it was.

    /// Card `item` of column `k` was dragged out at (x, y) (container coordinates).
    fn drag_out(self: &Rc<Self>, k: usize, item: &AnimatedContainerItem, x: f64, y: f64) {
        let Some(card) = item.child() else { return };
        let Some(object) = self.object_of(&card) else { return };
        let c = &self.columns[k];
        let Some(index) = c.container.layout_children().iter().position(|w| w == &card) else { return };
        let rect = c.container.drawn_placement(item).map(|p| p.rect).unwrap_or_default();
        let hotspot = c.container.drag_out_hotspot().unwrap_or((x - rect.x, y - rect.y));
        // What drags it (a touch drag has to start from the touch).
        let device = c.container.drag_out_device();
        // The picture under the pointer: the card as it is on screen (its size and line
        // breaks), taken before it goes.
        let image = gtk::WidgetPaintable::new(Some(&card)).current_image();
        // Taken away now: its place closes.
        let widget = match &c.store {
            Some(store) => {
                store.remove(index as u32);
                None
            }
            None => {
                c.container.remove(&card);
                Some(card.clone())
            }
        };
        let back = DragReturn::new(&c.container, x, y, hotspot, (rect.w, rect.h));
        let id = DRAG_ID.get() + 1;
        DRAG_ID.set(id);
        DRAG.set(Some(CurrentDrag {
            id,
            object: object.clone(),
            hotspot,
            back: back.clone(),
            from: Rc::downgrade(self),
            column: k,
            index,
            widget,
            over: None,
            icon: image.clone(),
            size: (rect.w, rect.h),
        }));
        self.update_headings();
        if SCRIPTED.get() {
            // The tour plays the drop target itself.
            return;
        }
        let device = device.or_else(|| WidgetExt::display(&self.window).default_seat().and_then(|s| s.pointer()));
        let (Some(surface), Some(device)) = (self.window.surface(), device) else {
            cancel_drag();
            return;
        };
        let Some(p) = c.container.compute_point(&self.window, &graphene::Point::new(x as f32, y as f32)) else {
            cancel_drag();
            return;
        };
        let (sx, sy) = self.window.surface_transform();
        let content = gdk::ContentProvider::for_value(&CardDrag(object.clone()).to_value());
        let Some(drag) = gdk::Drag::begin(&surface, &device, &content, gdk::DragAction::MOVE, p.x() as f64 + sx, p.y() as f64 + sy) else {
            probe(|| "drag-begin failed".into());
            cancel_drag();
            return;
        };
        probe(|| format!("drag-begin column {k} index {index} at {:.0} {:.0} hotspot {:.0} {:.0}", p.x(), p.y(), hotspot.0, hotspot.1));
        // What other apps are offered: only GDK's own marker for a drag within this app.
        probe(|| format!("drag-offer mime types {:?}", content.formats().union_serialize_mime_types().mime_types()));
        // The card's picture: not a new card measured by the drag icon, which takes its
        // natural size (as wide as its text on one line).
        let picture = gtk::Picture::for_paintable(&image);
        picture.set_can_shrink(false);
        picture.add_css_class("drag-card");
        gtk::DragIcon::for_drag(&drag).set_child(Some(&picture));
        drag.set_hotspot((hotspot.0 + DRAG_MARGIN) as i32, (hotspot.1 + DRAG_MARGIN) as i32);
        // Follows the pointer over this window, and on a cancel keeps GTK from sliding
        // its icon back while the card itself flies back.
        back.track(&drag);
        let window = self.window.clone();
        drag.connect_cancel(move |_, reason| {
            probe(|| format!("cancel {reason:?}"));
            probe_frames(&window, "cancel");
            cancel_drag_of(id);
        });
        // Not on `drop-performed`: GTK emits that before a drop target in this process
        // gets its `drop` (which needs the drag's state). A drop taken here clears it, a
        // refused one ends in `cancel`. Nothing else can take the card (its type is this
        // app's own), so a drag that ends here still holding it wasn't dropped: on X11 a
        // drop another app took and then failed (XdndFinished without success) ends
        // like this, with no `cancel`. Back where it was.
        drag.connect_drop_performed(|_| probe(|| "drop-performed".into()));
        drag.connect_dnd_finished(move |_| {
            let held = DRAG.with_borrow(|d| d.as_ref().is_some_and(|d| d.id == id));
            probe(|| format!("dnd-finished{}", if held { " not taken" } else { "" }));
            cancel_drag_of(id);
        });
    }

    /// Back at `index` in column `k`, after a cancelled drag and drop: flying from
    /// `departure` (where the pointer let it go), or growing in without one.
    fn put_back(self: &Rc<Self>, k: usize, index: usize, object: &glib::Object, widget: Option<gtk::Widget>, departure: Option<Departure>) {
        let c = &self.columns[k];
        let at = index.min(c.container.layout_children().len());
        let insert = || match (&c.store, widget) {
            (Some(store), _) => store.insert(at as u32, object),
            (None, Some(card)) => {
                c.container.insert(&card, at as i32, ChildLayout::default());
            }
            (None, None) => {
                let card = self.build_card(object);
                c.container.insert(&card, at as i32, ChildLayout::default());
            }
        };
        let from = departure.as_ref().map(|d| d.bounds());
        let item = match departure {
            Some(d) => c.container.arrive_with(d, insert),
            None => {
                insert();
                None
            }
        };
        probe(|| format!("put-back column {k} index {at} from {from:?} flying {}", item.and_then(|i| i.child()).is_some_and(|w| c.container.is_flying(&w))));
        self.update_headings();
    }

    /// What a drop on column `k` (or the backlog) is in: the container, or the animator.
    fn drop_widget(&self, k: usize) -> gtk::Widget {
        if k == BACKLOG { self.backlog.animator.clone().upcast() } else { self.columns[k].container.clone().upcast() }
    }

    fn cancel_drop_on(&self, k: usize) {
        if k == BACKLOG {
            self.backlog.animator.cancel_drop();
        } else {
            self.columns[k].container.cancel_drop();
        }
    }

    /// The dragged card enters column `k` (or the backlog) at (x, y) (the container's or
    /// the animator's coordinates): a stand-in makes room where it would land.
    fn drop_enter(self: &Rc<Self>, k: usize, x: f64, y: f64) -> bool {
        let Some((object, hotspot, icon, size)) = DRAG.with_borrow(|d| d.as_ref().map(|d| (d.object.clone(), d.hotspot, d.icon.clone(), d.size))) else { return false };
        if k == BACKLOG {
            // A row for the stand-in (kept empty while it holds the gap), as tall as the
            // card's would be: the stand-in factory's, not the backlog's own factory.
            let a = &self.backlog.animator;
            let stand_in = gtk::StringObject::new(&card_text(&object).0);
            if !a.begin_drop(&stand_in, x, y, hotspot) {
                return false;
            }
            // The pointer holds the card's picture, not a row: the gap opens where its
            // middle is, and a drop flies from it.
            a.set_drop_icon(&icon, size.0, size.1);
        } else {
            let stand_in = self.build_card(&object);
            if self.columns[k].container.begin_drop(&stand_in, x, y, hotspot).is_none() {
                return false;
            }
        }
        let widget = self.drop_widget(k);
        DRAG.with_borrow_mut(|d| {
            if let Some(d) = d.as_mut() {
                d.over = Some((Rc::downgrade(self), k));
                d.back.moved(&widget, x, y);
            }
        });
        true
    }

    fn drop_motion(&self, k: usize, x: f64, y: f64) {
        if k == BACKLOG {
            self.backlog.animator.drop_motion(x, y);
        } else {
            self.columns[k].container.drop_motion(x, y);
        }
        let widget = self.drop_widget(k);
        DRAG.with_borrow(|d| {
            if let Some(d) = d.as_ref() {
                d.back.moved(&widget, x, y);
            }
        });
    }

    fn is_over(self: &Rc<Self>, k: usize) -> bool {
        DRAG.with_borrow(|d| d.as_ref().and_then(|d| d.over.as_ref()).is_some_and(|(b, c)| *c == k && b.as_ptr() == Rc::as_ptr(self)))
    }

    fn drop_leave(self: &Rc<Self>, k: usize) {
        if self.is_over(k) {
            DRAG.with_borrow_mut(|d| {
                if let Some(d) = d.as_mut() {
                    d.over = None;
                }
            });
            self.cancel_drop_on(k);
        }
    }

    /// Dropped on the backlog: the card goes into the backlog's store where the gap is,
    /// and flies from where it was let go into its row. Whether it was taken.
    fn drop_on_backlog(self: &Rc<Self>) -> bool {
        let a = &self.backlog.animator;
        if !self.is_over(BACKLOG) {
            a.cancel_drop();
            return false;
        }
        let Some(d) = DRAG.take() else { return false };
        let taken = a.finish_drop_with(|position| self.backlog.store.insert(position, &d.object)).is_some();
        probe(|| format!("drop backlog taken {taken}"));
        self.update_headings();
        if !taken && let Some(board) = d.from.upgrade() {
            board.put_back(d.column, d.index, &d.object, d.widget, d.back.departure());
        }
        taken
    }

    /// Dropped on column `k`: the stand-in stays (with a model, the item goes into the
    /// store where the stand-in made room, and its new card takes over).
    fn drop_done(self: &Rc<Self>, k: usize) -> Option<AnimatedContainerItem> {
        if !self.is_over(k) {
            // Not ours to take (no drag of this app's, or over another column): no stand-in
            // stays behind.
            self.columns[k].container.cancel_drop();
            return None;
        }
        let d = DRAG.take()?;
        let c = &self.columns[k];
        let dropped = match &c.store {
            Some(store) => c.container.finish_drop_with(|position| store.insert(position, &d.object)),
            None => c.container.finish_drop(),
        };
        probe(|| format!("drop column {k} taken {}", dropped.is_some()));
        self.update_headings();
        if dropped.is_none() {
            // Nothing took it: back where it was, from where it was let go.
            if let Some(board) = d.from.upgrade() {
                board.put_back(d.column, d.index, &d.object, d.widget, d.back.departure());
            }
        }
        dropped
    }
}

/// A board window with its three columns; `cards` new cards in To do.
fn new_board(app: &adw::Application, cards: usize) -> Rc<Board> {
    let model = std::env::var_os("SMTH_BOARD_MODEL").is_some();
    let timed = gtk_smth_demos::toggles::timed_from_env();
    let row = gtk::Box::builder().spacing(12).margin_start(12).margin_end(12).margin_top(12).margin_bottom(12).build();
    // The backlog, on the left: a long stock list view, animated.
    let me_later: Rc<RefCell<Weak<Board>>> = Rc::default();
    let backlog_store = gtk::gio::ListStore::new::<gtk::StringObject>();
    for n in 0..60 {
        backlog_store.append(&backlog_object(n));
    }
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(backlog_store.clone()))), Some(backlog_factory(me_later.clone())));
    let animator = ListAnimator::new();
    animator.set_child(Some(&gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build()));
    animator.set_list(Some(&list));
    animator.set_stand_in_factory(Some(&backlog_stand_in_factory()));
    if let Some(t) = timed {
        animator.set_timed(Some(t));
    }
    let backlog_heading = gtk::Label::builder().xalign(0.0).css_classes(["title-4"]).margin_start(12).margin_top(8).build();
    let backlog_column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).width_request(220).css_classes(["board-column"]).build();
    backlog_column.append(&backlog_heading);
    backlog_column.append(&animator);
    row.append(&backlog_column);
    let backlog = Backlog { animator, list, store: backlog_store, heading: backlog_heading };
    let mut columns = Vec::new();
    for (k, name) in ["To do", "Doing", "Done"].into_iter().enumerate() {
        let container = AnimatedContainer::new();
        let layout = ListLayout::new();
        container.set_layout(layout.upcast_ref::<AnimatedLayoutManager>());
        container.set_reorderable(true);
        // Dragged well out of the column, a card becomes a drag and drop.
        container.set_can_drag_out(true);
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
    let window = adw::ApplicationWindow::builder().application(app).title("Board").default_width(1200).default_height(640).content(&layer).build();
    let board = Rc::new(Board { app: app.clone(), window: window.clone(), layer: layer.clone(), columns, backlog, objects: RefCell::default(), scale: Cell::new(false) });
    *me_later.borrow_mut() = Rc::downgrade(&board);
    for (k, c) in board.columns.iter().enumerate() {
        if let Some(store) = &c.store {
            let me = Rc::downgrade(&board);
            c.container.bind_model(Some(store), move |object| match me.upgrade() {
                Some(me) => me.build_card(object),
                None => gtk::Label::new(None).upcast(),
            });
        }
        let me = Rc::downgrade(&board);
        c.container.connect_drag_out(move |_, item, x, y| {
            if let Some(me) = me.upgrade() {
                me.drag_out(k, item, x, y);
            }
        });
        // Drops, from this window or another.
        // Only this app's own card type: text or files from elsewhere aren't cards.
        let drop = gtk::DropTarget::new(CardDrag::static_type(), gdk::DragAction::MOVE);
        let to_container = move |me: &Board, x: f64, y: f64| {
            let c = &me.columns[k];
            c.scrolled.compute_point(&c.container, &graphene::Point::new(x as f32, y as f32)).map_or((x, y), |p| (p.x() as f64, p.y() as f64))
        };
        let me = Rc::downgrade(&board);
        drop.connect_enter(move |_, x, y| match me.upgrade() {
            Some(me) => {
                probe(|| format!("drop-enter column {k}"));
                let (x, y) = to_container(&me, x, y);
                if me.drop_enter(k, x, y) { gdk::DragAction::MOVE } else { gdk::DragAction::empty() }
            }
            None => gdk::DragAction::empty(),
        });
        let me = Rc::downgrade(&board);
        drop.connect_motion(move |_, x, y| {
            let Some(me) = me.upgrade().filter(|me| me.is_over(k)) else { return gdk::DragAction::empty() };
            let (x, y) = to_container(&me, x, y);
            me.drop_motion(k, x, y);
            gdk::DragAction::MOVE
        });
        let me = Rc::downgrade(&board);
        drop.connect_leave(move |_| {
            probe(|| format!("drop-leave column {k}"));
            if let Some(me) = me.upgrade() {
                me.drop_leave(k);
            }
        });
        let me = Rc::downgrade(&board);
        drop.connect_drop(move |_, value, _, _| {
            let Ok(CardDrag(object)) = value.get::<CardDrag>() else { return false };
            probe(|| format!("drop-target drop column {k} card {:?}", card_text(&object).0));
            // The card dropped is the one this app is dragging (the drag state has it too).
            if DRAG.with_borrow(|d| d.as_ref().is_none_or(|d| d.object != object)) {
                return false;
            }
            me.upgrade().is_some_and(|me| me.drop_done(k).is_some())
        });
        c.scrolled.add_controller(drop);
    }
    // Drops on the backlog: its rows part where the card would land.
    let drop = gtk::DropTarget::new(CardDrag::static_type(), gdk::DragAction::MOVE);
    let me = Rc::downgrade(&board);
    drop.connect_enter(move |_, x, y| match me.upgrade() {
        Some(me) => {
            probe(|| "drop-enter backlog".into());
            if me.drop_enter(BACKLOG, x, y) { gdk::DragAction::MOVE } else { gdk::DragAction::empty() }
        }
        None => gdk::DragAction::empty(),
    });
    let me = Rc::downgrade(&board);
    drop.connect_motion(move |_, x, y| {
        let Some(me) = me.upgrade().filter(|me| me.is_over(BACKLOG)) else { return gdk::DragAction::empty() };
        me.drop_motion(BACKLOG, x, y);
        gdk::DragAction::MOVE
    });
    let me = Rc::downgrade(&board);
    drop.connect_leave(move |_| {
        probe(|| "drop-leave backlog".into());
        if let Some(me) = me.upgrade() {
            me.drop_leave(BACKLOG);
        }
    });
    let me = Rc::downgrade(&board);
    drop.connect_drop(move |_, value, _, _| {
        let Ok(CardDrag(object)) = value.get::<CardDrag>() else { return false };
        probe(|| format!("drop-target drop backlog card {:?}", card_text(&object).0));
        if DRAG.with_borrow(|d| d.as_ref().is_none_or(|d| d.object != object)) {
            return false;
        }
        me.upgrade().is_some_and(|me| me.drop_on_backlog())
    });
    board.backlog.animator.add_controller(drop);
    for _ in 0..cards {
        board.add_card(0);
    }
    board.update_headings();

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
    let another = gtk::Button::builder().label("New window").tooltip_text("Another board: drag cards between the windows").build();
    let me = Rc::downgrade(&board);
    another.connect_clicked(move |_| {
        if let Some(me) = me.upgrade() {
            new_board(&me.app, 2).window.present();
        }
    });
    let far = gtk::Button::builder().label("Far down").tooltip_text("To do's first card into the backlog, at a place further down than the list shows").build();
    let me = Rc::downgrade(&board);
    far.connect_clicked(move |_| {
        if let Some(me) = me.upgrade()
            && let Some(card) = me.columns[0].container.layout_children().first().cloned()
        {
            me.to_backlog(&card, 39);
        }
    });
    // How a card flying into the backlog is sized, and whether its look crossfades.
    const MODES: [(&str, &str); 5] = [("clip", "Clip"), ("reflow", "Reflow"), ("scale", "Scale"), ("picture", "Picture"), ("per-card", "Per card")];
    let mode = gtk::DropDown::from_strings(&MODES.map(|m| m.1));
    mode.set_tooltip_text(Some("How a card flying into the backlog is sized: its row cut to the box, laid out at the box's size, scaled, scaled from a picture, or per card (a long one laid out at the box's size, a short one scaled from a picture)"));
    let me = Rc::downgrade(&board);
    mode.connect_selected_notify(move |d| {
        if let (Some(me), Some(m)) = (me.upgrade(), MODES.get(d.selected() as usize)) {
            me.set_backlog_mode(m.0);
        }
    });
    let from_env = std::env::var("SMTH_BACKLOG_MODE").unwrap_or_default();
    match MODES.iter().position(|m| m.0 == from_env) {
        Some(n) => mode.set_selected(n as u32),
        None => board.set_backlog_mode(&from_env),
    }
    let fade = gtk::ToggleButton::builder().label("Fade").tooltip_text("A card's look crossfades into its backlog row's on the way, and back").build();
    let me = Rc::downgrade(&board);
    fade.connect_toggled(move |t| {
        if let Some(me) = me.upgrade() {
            me.set_fade(if t.is_active() { ContentFade::Cross } else { ContentFade::None });
        }
    });
    let fade_env = std::env::var("SMTH_BACKLOG_FADE").unwrap_or_default();
    let fade_mode = match fade_env.as_str() {
        "in" => ContentFade::In,
        "out" => ContentFade::Out,
        "cross" => ContentFade::Cross,
        "through" => ContentFade::Through,
        _ => ContentFade::None,
    };
    if fade_mode != ContentFade::None {
        fade.set_active(true);
        board.set_fade(fade_mode);
    }
    let backlog_box = gtk::Box::builder().spacing(4).build();
    backlog_box.append(&gtk::Label::new(Some("Backlog")));
    backlog_box.append(&mode);
    backlog_box.append(&fade);
    header.pack_start(&add);
    header.pack_start(&scale);
    header.pack_start(&far);
    header.pack_start(&backlog_box);
    header.pack_end(&another);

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
    let me = Rc::downgrade(&board);
    window.connect_close_request(move |_| {
        BOARDS.with_borrow_mut(|b| b.retain(|b| me.upgrade().is_none_or(|me| !Rc::ptr_eq(b, &me))));
        glib::Propagation::Proceed
    });
    BOARDS.with_borrow_mut(|b| b.push(board.clone()));
    board
}

fn build(app: &adw::Application) {
    gtk_smth_demos::toggles::reduced_motion_from_env();
    gtk_smth_demos::toggles::raster_cache_from_env();
    if std::env::var_os("SMTH_RTL").is_some() {
        gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    }
    if let Some(display) = gdk::Display::default() {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    let board = new_board(app, 5);
    for _ in 0..2 {
        board.add_card(1);
    }
    if let Some(path) = std::env::var_os("SMTH_BOARD") {
        SCRIPTED.set(true);
        script(app, &board, path.into());
    } else if let Some(seconds) = std::env::var("SMTH_BACKLOG_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        backlog_bench(app, &board, seconds);
    }
    probe_board(&board);
    board.window.present();
}

/// `SMTH_BACKLOG_BENCH`: To do's first card into the backlog's top and back every 700 ms
/// for `seconds`, and the frame stats of the frames in which it flies into the backlog.
fn backlog_bench(app: &adw::Application, board: &Rc<Board>, seconds: u64) {
    use gtk_smth_demos::stats::FrameStats;
    use std::time::Duration;
    let b = Rc::downgrade(board);
    let stats = FrameStats::attach(&board.window, move || b.upgrade().is_some_and(|b| b.backlog.animator.n_arrivals() > 0));
    let (b, s, a) = (board.clone(), stats.clone(), app.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        s.reset();
        let b2 = b.clone();
        let moved = Rc::new(Cell::new(0_u32));
        let (m, item) = (moved.clone(), Rc::new(RefCell::new(None::<glib::Object>)));
        glib::timeout_add_local(Duration::from_millis(700), move || {
            let taken = item.borrow_mut().take();
            match taken {
                Some(object) => {
                    b2.from_backlog(&object);
                }
                None => {
                    if let Some(card) = b2.columns[0].container.layout_children().first().cloned() {
                        let object = b2.object_of(&card);
                        b2.to_backlog(&card, 0);
                        *item.borrow_mut() = object;
                        m.set(m.get() + 1);
                    }
                }
            }
            glib::ControlFlow::Continue
        });
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            let st = s.get();
            let a8 = &b.backlog.animator;
            let mode = format!("{:?}{}", a8.size_mode(), if a8.moves_as_picture() { " as picture" } else { "" });
            println!("backlog {mode}, fade {:?}: {} · {} moves in", a8.content_fade(), st.summary(), moved.get());
            println!("{}", st.phases_summary());
            println!("{}", st.presented_summary());
            println!("{}", s.tail_summary());
            let (kept, rendered, live) = a8.scaled_cache_counts();
            let (ahead, ahead_us, put_off) = gtk_smth::__private::scaled_cache_ahead();
            let (in_frame, in_frame_us) = gtk_smth::__private::scaled_cache_cairo_in_frame();
            let (gpu_renders, gpu_textures, gpu_off) = gtk_smth::__private::scaled_cache_gpu();
            println!("scaled rows: {kept} drawn from a texture kept, {rendered} rendered, {live} live · between frames (Cairo): {ahead} rendered in {:.1} ms, put off {put_off} times, inside a frame after waiting {in_frame} in {:.1} ms · GPU: {gpu_textures} textures in {gpu_renders} renders, {gpu_off} times drawn another way waiting for one", ahead_us as f64 / 1000.0, in_frame_us as f64 / 1000.0);
            a.quit();
        });
    });
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = std::env::var_os("SMTH_BOARD").is_some() || std::env::var_os("SMTH_BACKLOG_BENCH").is_some();
    let flags = if scripted { gtk::gio::ApplicationFlags::NON_UNIQUE } else { gtk::gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Board").flags(flags).build();
    app.connect_activate(build);
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}

/// Where `card` is drawn, in the window.
fn on_screen(board: &Board, card: &gtk::Widget) -> Option<(f64, f64)> {
    let (k, _) = board.place_of(card)?;
    let c = &board.columns[k].container;
    let r = c.drawn_placement(card)?.rect;
    let p = c.compute_point(&board.window, &graphene::Point::new(r.x as f32, r.y as f32))?;
    Some((p.x() as f64, p.y() as f64))
}

/// The middle of `card`'s final place in its container.
fn middle(c: &AnimatedContainer, card: &gtk::Widget) -> Option<(f64, f64)> {
    let n = c.layout_children().iter().position(|w| w == card)?;
    let r = c.final_rects()[n]?;
    Some((r.x + r.w / 2.0, r.y + r.h / 2.0))
}

/// `p` in `from`'s coordinates, in `to`'s.
fn point_in(from: &impl IsA<gtk::Widget>, to: &impl IsA<gtk::Widget>, p: (f64, f64)) -> (f64, f64) {
    from.compute_point(to, &graphene::Point::new(p.0 as f32, p.1 as f32)).map_or(p, |q| (q.x() as f64, q.y() as f64))
}

/// Nothing moves on the board any more (no animation, no flight, no fading picture).
fn calm(board: &Board) -> bool {
    board.layer.n_flights() == 0
        && board.columns.iter().all(|c| !c.container.is_animating() && c.container.n_fading() == 0)
        && !board.backlog.animator.is_animating()
        && board.backlog.animator.n_ghosts() == 0
}

fn counts(board: &Board) -> Vec<usize> {
    board.columns.iter().map(|c| c.container.layout_children().len()).collect()
}

/// What one frame of a watched move showed.
enum Frame {
    Going,
    Done,
    Wrong(String),
}

/// Check every frame painted from now on with `frame` (given the frame's number, from 1)
/// until it says `Done` (reported as ok) or `Wrong` (reported as failed, with why).
fn every_frame(board: &Rc<Board>, tour: &Tour, what: &str, frame: impl FnMut(&Rc<Board>, u32) -> Frame + 'static) {
    let Some(clock) = board.window.frame_clock() else {
        tour.report(what, false);
        return;
    };
    let id: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let (i, b, t, what) = (id.clone(), board.clone(), tour.clone(), what.to_string());
    let (n, frame) = (Cell::new(0u32), RefCell::new(frame));
    *id.borrow_mut() = Some(clock.connect_after_paint(move |clock| {
        n.set(n.get() + 1);
        let result = if n.get() > 600 { Frame::Wrong("it never ended".into()) } else { (frame.borrow_mut())(&b, n.get()) };
        let end = |ok: bool, why: String| {
            if let Some(id) = i.borrow_mut().take() {
                clock.disconnect(id);
            }
            t.report(&if ok { format!("{what} ({} frames)", n.get()) } else { format!("{what}: {why}") }, ok);
        };
        match result {
            Frame::Going => b.window.queue_draw(),
            Frame::Done => end(true, String::new()),
            Frame::Wrong(why) => end(false, why),
        }
    }));
    board.window.queue_draw();
}

/// A box in `widget`'s coordinates, in the board's window.
fn rect_in_window(board: &Board, widget: &impl IsA<gtk::Widget>, r: Rect) -> Rect {
    let p = point_in(widget, &board.window, (r.x, r.y));
    Rect::new(p.0, p.1, r.w, r.h)
}

fn far(a: Rect, b: Rect) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

/// Whether the list view draws `item`'s backlog row at its place (not put aside while
/// the animator draws it in flight). True if it has no row.
fn backlog_row_in_place(board: &Board, item: &glib::Object) -> bool {
    board.backlog.animator.row_widget(item).and_then(|w| w.compute_point(&board.backlog.list, &graphene::Point::new(0.0, 0.0))).is_none_or(|p| p.x() > -1000.0)
}

/// Where the pointer goes (the backlog animator's coordinates) for the card it drags to
/// have its middle at `fy` down backlog item `n`'s row (as its row is laid out now).
fn over_backlog_row(board: &Board, n: u32, fy: f64) -> Option<(f64, f64)> {
    let (hotspot, size) = DRAG.with_borrow(|d| d.as_ref().map(|d| (d.hotspot, d.size)))?;
    let item = board.backlog.store.item(n)?;
    let (_, r) = board.backlog.animator.row_rects(&item)?;
    let middle = point_in(&board.backlog.list, &board.backlog.animator, (r.x + r.w / 2.0, r.y + r.h * fy));
    Some((middle.0 + hotspot.0 - size.0 / 2.0, middle.1 + hotspot.1 - size.1 / 2.0))
}

/// Watch every frame of the backlog's gap moving (opening, following, closing) until
/// `done` holds and the list is still: the stand-in's row stays empty, the rows glide
/// (none moves further than a glide does in a frame), and nothing flies (unless
/// `flights` are fine: a cancelled card flying back to its column).
fn watch_gap(board: &Rc<Board>, tour: &Tour, what: &str, flights: bool, done: impl Fn(&Board) -> bool + 'static) {
    let full = gtk_smth::motion::level(&gtk::Label::new(None)) == gtk_smth::motion::MotionLevel::Full;
    let last: RefCell<Vec<Option<Rect>>> = RefCell::default();
    let (moved, largest) = (Cell::new(false), Cell::new(0.0f64));
    every_frame(board, tour, what, move |b, n| {
        let a = &b.backlog.animator;
        for s in a.drop_stand_ins() {
            if a.row_widget(&s).is_some_and(|w| w.opacity() > 0.01 || w.can_target()) {
                return Frame::Wrong(format!("frame {n}: the stand-in's row shows"));
            }
        }
        if !flights && b.layer.n_flights() > 0 {
            return Frame::Wrong(format!("frame {n}: something flies"));
        }
        // The rows at the top of the backlog (it is scrolled to the top): drawn where?
        let now: Vec<Option<Rect>> = (0..12).map(|k| b.backlog.store.item(k).and_then(|i| a.row_rects(&i)).map(|(r, _)| r)).collect();
        for (k, (l, r)) in last.borrow().iter().zip(&now).enumerate() {
            if let (Some(l), Some(r)) = (l, r) {
                let step = (l.y - r.y).abs().max((l.x - r.x).abs());
                largest.set(largest.get().max(step));
                if step > 0.5 {
                    moved.set(true);
                }
                if full && step > r.h * 0.6 {
                    return Frame::Wrong(format!("frame {n}: backlog row {k} jumped {step:.0} px"));
                }
            }
        }
        last.replace(now);
        if done(b) && !a.is_animating() {
            if full && !moved.get() {
                return Frame::Wrong("no row moved".into());
            }
            return Frame::Done;
        }
        Frame::Going
    });
}

/// To do's first card into the backlog's top in `mode` (see `Board::set_backlog_mode`)
/// with the crossfade on, every frame checked: drawn once by the layer (the row put
/// aside, no picture left in To do), never missing, the row laid out and drawn as the
/// mode says (its own size cut to the box; the box's size; its own size scaled to the
/// box's width; the same from a texture), the card's look fading into the row's (cross:
/// the two opacities sum to one, the card's only falls), landing in the row's box on the
/// row's look.
fn into_backlog_as(board: &Rc<Board>, tour: &Tour, ms: u64, mode: &'static str) {
    use gtk_smth::motion::{MotionLevel, level};
    let (b, t) = (board.clone(), tour.clone());
    tour.at(ms, move || {
        b.set_backlog_mode(mode);
        let c = &b.columns[0].container;
        let Some(card) = c.layout_children().first().cloned() else { return t.report("a card in To do", false) };
        let (Some(item), Some(p)) = (b.object_of(&card), c.drawn_placement(&card)) else { return t.report("a card in To do", false) };
        let from = rect_in_window(&b, c, p.rect);
        // What a row's margins add to its widget (its outer box is the list view's): from
        // the top row, at rest.
        let a = &b.backlog.animator;
        let margins = b.backlog.store.item(0).and_then(|i| Some((a.row_rects(&i)?.1, a.row_widget(&i)?))).map_or((0.0, 0.0), |(r, w)| (r.w - w.width() as f64, r.h - w.height() as f64));
        b.to_backlog(&card, 0);
        let full = level(&b.window) == MotionLevel::Full;
        let (last, step, last_fade) = (Cell::new(None::<Rect>), Cell::new(0.0), Cell::new((1.0, 0.0)));
        every_frame(&b, &t, &format!("into the backlog, {mode}, crossfading: drawn once and as the mode says in every frame, lands in its row"), move |b, n| {
            let a = &b.backlog.animator;
            if !full {
                let ok = a.n_arrivals() == 0 && backlog_row_in_place(b, &item) && a.row_widget(&item).is_some_and(|w| w.opacity() < 1.0);
                return if ok { Frame::Done } else { Frame::Wrong("reduced: it should fade in at its row".into()) };
            }
            if b.columns[0].container.n_fading() > 0 {
                return Frame::Wrong(format!("frame {n}: a picture left in To do"));
            }
            let Some((r, to_row)) = a.arrival_rect(&item) else {
                if n == 1 {
                    return Frame::Wrong("not flying in the first frame".into());
                }
                let row = a.row_rects(&item).map(|(r, _)| rect_in_window(b, &b.backlog.list, r));
                let lands = |l: Rect, row: Rect| far(l, row) + (l.w - row.w).abs() + (l.h - row.h).abs() <= step.get() * 1.2 + 2.0;
                return match (last.get(), row) {
                    (Some(l), Some(row)) if lands(l, row) && b.layer.n_flights() == 0 && backlog_row_in_place(b, &item) && last_fade.get().1 > 0.95 => Frame::Done,
                    (l, row) => Frame::Wrong(format!("landed at {l:?} with {:?}, the row is at {row:?}, {} flights", last_fade.get(), b.layer.n_flights())),
                };
            };
            if b.layer.n_flights() != 1 {
                return Frame::Wrong(format!("frame {n}: {} flights", b.layer.n_flights()));
            }
            if to_row && backlog_row_in_place(b, &item) {
                return Frame::Wrong(format!("frame {n}: the row is drawn at its place too"));
            }
            let Some(d) = a.arrival_drawn(&item) else { return Frame::Wrong(format!("frame {n}: not drawn")) };
            let w = rect_in_window(b, &b.backlog.list, r);
            if n == 1 && far(w, from) > 60.0 {
                return Frame::Wrong(format!("starts at {w:?}, the card was at {from:?}"));
            }
            if to_row && d.row {
                let (Some((_, base)), Some(row)) = (a.row_rects(&item), a.row_widget(&item)) else { return Frame::Wrong(format!("frame {n}: no row")) };
                let laid_out = (row.width() as f64 + margins.0, row.height() as f64 + margins.1);
                let fill_width = (d.scale.0 - r.w / base.w).abs() < 1e-6 && (d.scale.1 - d.scale.0).abs() < 1e-9;
                let ok = match mode {
                    "clip" => d.content == (base.w, base.h) && laid_out == d.content && d.scale == (1.0, 1.0),
                    "reflow" => (d.content.0 - r.w.ceil()).abs() < 0.5 && d.content.1 >= r.h.ceil() - 0.5 && laid_out == d.content && d.scale == (1.0, 1.0),
                    "scale" => d.content == (base.w, base.h) && laid_out == d.content && fill_width && !d.picture,
                    _ => d.content == (base.w, base.h) && laid_out == d.content && fill_width && d.picture,
                };
                if !ok {
                    return Frame::Wrong(format!("frame {n}: {mode}: drawn {d:?}, laid out {laid_out:?}, the row's box {base:?}"));
                }
            }
            let (old, new) = d.opacities;
            if d.old.is_none() || (old + new - 1.0).abs() > 1e-6 || old > last_fade.get().0 + 1e-9 {
                return Frame::Wrong(format!("frame {n}: crossfade {:?} after {:?}", d.opacities, last_fade.get()));
            }
            last_fade.set(d.opacities);
            if let Some(l) = last.get() {
                step.set(far(l, w) + (l.w - w.w).abs() + (l.h - w.h).abs());
            }
            last.set(Some(w));
            Frame::Going
        });
    });
}

/// `per-card`: a long card and a short one from To do into the backlog's top at once,
/// every frame checked: each drawn as its own options say (the long one laid out at the
/// box's size, the short one scaled to the box's width from a texture), whatever the
/// animator's own mode (`clip`), both landing.
fn into_backlog_per_card(board: &Rc<Board>, tour: &Tour, ms: u64) {
    use gtk_smth::motion::{MotionLevel, level};
    let (b, t) = (board.clone(), tour.clone());
    tour.at(ms, move || {
        b.set_backlog_mode("clip");
        b.set_backlog_mode("per-card");
        let c = &b.columns[0].container;
        let cards = c.layout_children();
        let pick = |long: bool| cards.iter().find(|w| b.object_of(w).is_some_and(|o| long_card(&o) == long)).cloned();
        let (Some(long), Some(short)) = (pick(true), pick(false)) else { return t.report("a long and a short card in To do", false) };
        let items = [b.object_of(&long).unwrap(), b.object_of(&short).unwrap()];
        b.to_backlog(&long, 0);
        b.to_backlog(&short, 0);
        let full = level(&b.window) == MotionLevel::Full;
        let seen = Cell::new((0, 0));
        every_frame(&b, &t, "into the backlog, per card: the long card re-flowed, the short one scaled from a picture, in every frame", move |b, n| {
            let a = &b.backlog.animator;
            if !full {
                let ok = a.n_arrivals() == 0 && items.iter().all(|i| backlog_row_in_place(b, i));
                return if ok { Frame::Done } else { Frame::Wrong("reduced: they should fade in at their rows".into()) };
            }
            let mut flying = false;
            for (k, item) in items.iter().enumerate() {
                let Some((r, to_row)) = a.arrival_rect(item) else {
                    if n == 1 {
                        return Frame::Wrong(format!("card {k} not flying in the first frame"));
                    }
                    continue;
                };
                flying = true;
                let Some(d) = a.arrival_drawn(item) else { return Frame::Wrong(format!("frame {n}: card {k} not drawn")) };
                if !(to_row && d.row) {
                    continue;
                }
                let Some((_, base)) = a.row_rects(item) else { return Frame::Wrong(format!("frame {n}: no row")) };
                let ok = match k {
                    0 => (d.content.0 - r.w.ceil()).abs() < 0.5 && d.scale == (1.0, 1.0) && !d.picture,
                    _ => d.content == (base.w, base.h) && (d.scale.0 - r.w / base.w).abs() < 1e-6 && d.picture,
                };
                if !ok {
                    return Frame::Wrong(format!("frame {n}: card {k} drawn {d:?} in {r:?}, the row's box {base:?}"));
                }
                let (l, s) = seen.get();
                seen.set(if k == 0 { (l + 1, s) } else { (l, s + 1) });
            }
            if flying {
                if b.layer.n_flights() != 1 {
                    return Frame::Wrong(format!("frame {n}: {} flights", b.layer.n_flights()));
                }
                return Frame::Going;
            }
            match seen.get() {
                (l, s) if l > 2 && s > 2 && items.iter().all(|i| backlog_row_in_place(b, i)) => Frame::Done,
                other => Frame::Wrong(format!("landed after {other:?} frames checked")),
            }
        });
    });
}

/// A check on a board.
type Check = Box<dyn Fn(&Rc<Board>) -> bool>;
/// A pointer path's two ends.
type Line = ((f64, f64), (f64, f64));
/// A moved card and where it was drawn before.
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

/// A pointer path in the tour: `steps` motions 25 ms apart from `from()` to `to()` (both
/// asked when the path starts), handed to `motion`.
fn path(
    tour: &Tour,
    ms: u64,
    steps: u64,
    ends: impl Fn() -> Option<Line> + 'static,
    motion: impl Fn((f64, f64)) + 'static,
) {
    let line: Rc<Cell<Option<Line>>> = Rc::default();
    let l = line.clone();
    tour.at(ms, move || l.set(ends()));
    let motion = Rc::new(motion);
    for k in 1..=steps {
        let (l, motion) = (line.clone(), motion.clone());
        tour.at(ms + k * 25, move || {
            if let Some((a, b)) = l.get() {
                let t = k as f64 / steps as f64;
                motion((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
        });
    }
}

/// The scripted tour: moves by button, by keyboard (focus follows), on mid-flight, out of
/// a scrolled column, a drag within a column, a drag out of one column into another (the
/// container's own drag-out and drop-in), one cancelled, with Scale on into the narrow
/// column, and a drag into a second window, checking each step. Checks wait for their
/// condition (`Tour`), so slow frames make the tour longer, not wrong.
fn script(app: &adw::Application, board: &Rc<Board>, path_out: std::path::PathBuf) {
    use gtk_smth::motion::{MotionLevel, level};
    use gtk_smth_demos::record::Recorder;
    let tour = Tour::new(1500);
    let shot = |ms: u64, name: &'static str| {
        let w = board.window.clone();
        tour.at(ms, move || {
            if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(&dir).join(name));
            }
        });
    };
    let check = |ms: u64, what: &'static str, f: Check| {
        let b = board.clone();
        tour.check(ms, what, move || f(&b));
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path_out.as_os_str() != "-" {
        let (r, window) = (recorder.clone(), board.window.clone());
        tour.at(0, move || match Recorder::start(&window, &path_out) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    let full = || level(&gtk::Label::new(None)) == MotionLevel::Full;
    let report = |ms: u64, what: &'static str| {
        let b = board.clone();
        tour.at(ms, move || {
            let counts: Vec<String> = b.columns.iter().map(|c| format!("{} {}", c.name, c.container.layout_children().len())).collect();
            println!("{what}: {}, flights {}", counts.join(", "), b.layer.n_flights());
        });
    };
    check(0, "the board is shown and calm", Box::new(|b| b.columns[0].container.is_mapped() && calm(b)));
    report(100, "start");
    shot(100, "01-board.png");
    // A card on by its button: it flies, above both columns, and lands.
    let moved: Moved = Rc::default();
    let (b, m, t) = (board.clone(), moved.clone(), tour.clone());
    tour.at(300, move || {
        let card = b.columns[0].container.layout_children()[1].clone();
        let from = on_screen(&b, &card).unwrap_or_default();
        let new = b.move_card(&card, 1);
        *m.borrow_mut() = new.clone().map(|n| (n, from));
        let Some(new) = new else { return };
        let t = t.clone();
        on_first_frame(&b, &new, move |b, card| {
            let c = &b.columns[1].container;
            let ok = if full() { c.is_flying(card) } else { c.shown_fraction(card).is_some_and(|f| f < 1.0) && !c.is_flying(card) };
            t.report("the card flies (or fades in at reduced motion)", ok);
            // Reduced motion: in its new place at once.
            let now = on_screen(b, card).unwrap_or_default();
            let ok = !full() || ((now.0 - from.0).abs() < 60.0 && (now.1 - from.1).abs() < 60.0);
            t.report(&format!("it starts where it was ({now:?}, was {from:?})"), ok);
            t.report("drawn by the layer while it flies", !full() || b.layer.n_flights() == 1);
        });
    });
    shot(420, "02-flying.png");
    let m = moved.clone();
    check(1800, "it landed in Doing", Box::new(move |b| {
        let Some((card, _)) = m.borrow().clone() else { return false };
        b.place_of(&card).is_some_and(|(k, _)| k == 1) && calm(b)
    }));
    report(1850, "after the button");

    // By keyboard: focus a card in Doing, Ctrl+→ (focus goes with it).
    let b = board.clone();
    tour.at(2000, move || {
        let card = b.columns[1].container.layout_children()[0].clone();
        if let Some(item) = b.columns[1].container.item_for(&card) {
            item.grab_focus();
        }
        b.move_focused(if b.window.direction() == gtk::TextDirection::Rtl { -1 } else { 1 });
    });
    check(2020, "focus followed the card to Done", Box::new(|b| {
        let done = &b.columns[2].container;
        gtk::prelude::RootExt::focus(&b.window).is_some_and(|f| done.layout_children().iter().any(|c| f.is_ancestor(c) || c.parent().as_ref() == Some(&f)))
    }));
    shot(2100, "03-keyboard.png");
    check(2900, "and it landed", Box::new(|b| calm(b)));

    // On mid-flight: To do → Doing, then once it is on its way, on to Done.
    let (b, m) = (board.clone(), moved.clone());
    tour.at(3100, move || {
        let card = b.columns[0].container.layout_children()[0].clone();
        let from = on_screen(&b, &card).unwrap_or_default();
        *m.borrow_mut() = b.move_card(&card, 1).map(|n| (n, from));
    });
    let m = moved.clone();
    check(3150, "it is on its way", Box::new(move |b| {
        let Some((card, from)) = m.borrow().clone() else { return false };
        // Laid out in Doing and some way into the flight (at reduced motion nothing flies).
        let placed = b.place_of(&card).and_then(|(k, _)| b.columns[k].container.drawn_placement(&card)).is_some_and(|p| p.rect.w > 0.0);
        let now = on_screen(b, &card).unwrap_or(from);
        !full() || (placed && (now.0 - from.0).abs() + (now.1 - from.1).abs() > 40.0)
    }));
    let (b, m, t) = (board.clone(), moved.clone(), tour.clone());
    tour.at(3300, move || {
        let Some((card, _)) = m.borrow().clone() else { return };
        let before = on_screen(&b, &card).unwrap_or_default();
        let new = b.move_card(&card, 1);
        *m.borrow_mut() = new.clone().map(|n| (n, before));
        let Some(new) = new else { return };
        let t = t.clone();
        on_first_frame(&b, &new, move |b, card| {
            let now = on_screen(b, card).unwrap_or_default();
            let ok = !full() || ((now.0 - before.0).abs() < 60.0 && (now.1 - before.1).abs() < 60.0);
            t.report(&format!("sent on mid-flight without a jump ({now:?}, was {before:?})"), ok);
        });
    });
    shot(3300, "04-on-mid-flight.png");
    let m = moved.clone();
    check(4400, "and landed in Done", Box::new(move |b| {
        let Some((card, _)) = m.borrow().clone() else { return false };
        b.place_of(&card).is_some_and(|(k, _)| k == 2) && calm(b)
    }));

    // Out of a scrolled column: fill To do, scroll it down, move a card in view.
    let b = board.clone();
    tour.at(4500, move || {
        for _ in 0..8 {
            b.add_card(0);
        }
    });
    check(4600, "the new cards are in", Box::new(|b| calm(b)));
    let b = board.clone();
    tour.at(5500, move || {
        let adj = b.columns[0].scrolled.vadjustment();
        adj.set_value(adj.upper() - adj.page_size());
    });
    let (b, m, t) = (board.clone(), moved.clone(), tour.clone());
    tour.at(5800, move || {
        let c = &b.columns[0];
        let visible = c.container.layout_children().into_iter().rev().find(|w| {
            w.compute_bounds(&c.scrolled).is_some_and(|r| r.y() > 0.0 && r.y() + r.height() < c.scrolled.height() as f32)
        });
        let Some(card) = visible else {
            t.report("a card in view in the scrolled column", false);
            return;
        };
        let from = on_screen(&b, &card).unwrap_or_default();
        let new = b.move_card(&card, 1);
        *m.borrow_mut() = new.clone().map(|n| (n, from));
        let Some(new) = new else { return };
        let t = t.clone();
        on_first_frame(&b, &new, move |b, card| {
            let now = on_screen(b, card).unwrap_or_default();
            let ok = !full() || ((now.0 - from.0).abs() < 60.0 && (now.1 - from.1).abs() < 60.0);
            t.report(&format!("from a scrolled column it starts where it was shown ({now:?}, was {from:?})"), ok);
        });
    });
    shot(5880, "05-from-scrolled.png");
    check(6900, "and landed", Box::new(|b| calm(b)));

    // A drag within a column (the container's own): the first card of Doing down past the
    // second; the others make room, it settles in its new place.
    let dragged: Rc<RefCell<Option<gtk::Widget>>> = Rc::default();
    let (b, d) = (board.clone(), dragged.clone());
    tour.at(7000, move || {
        let c = &b.columns[1].container;
        let card = c.layout_children()[0].clone();
        let start = middle(c, &card).unwrap_or_default();
        c.script_drag_begin(start);
        *d.borrow_mut() = Some(card);
    });
    let b = board.clone();
    let d = dragged.clone();
    path(
        &tour,
        7000,
        12,
        move || {
            let c = &b.columns[1].container;
            let card = d.borrow().clone()?;
            let start = middle(c, &card)?;
            let r = c.final_rects().get(1).copied().flatten()?;
            Some((start, (start.0, r.y + r.h * 0.75)))
        },
        {
            let b = board.clone();
            move |p| b.columns[1].container.script_drag_to(p)
        },
    );
    shot(7200, "06-reorder.png");
    let b = board.clone();
    tour.at(7400, move || b.columns[1].container.script_drag_end(true));
    let d = dragged.clone();
    check(7500, "dragged within Doing: it took the next place and settled", Box::new(move |b| {
        let Some(card) = d.borrow().clone() else { return false };
        b.columns[1].container.layout_children().iter().position(|w| w == &card) == Some(1) && calm(b)
    }));

    // A drag out of Doing into To do: well out of its column it becomes a drag and drop
    // (`drag-out`; here the tour plays the drop target), Doing closes the gap without a
    // picture, To do makes room where it hovers, and the card settles from where it is
    // let go.
    let before: Rc<RefCell<Vec<usize>>> = Rc::default();
    let release: Rc<Cell<(f64, f64)>> = Rc::default();
    let (b, n, d) = (board.clone(), before.clone(), dragged.clone());
    tour.at(8000, move || {
        b.columns[0].scrolled.vadjustment().set_value(0.0);
        *n.borrow_mut() = counts(&b);
        let c = &b.columns[1].container;
        let card = c.layout_children()[0].clone();
        c.script_drag_begin(middle(c, &card).unwrap_or_default());
        *d.borrow_mut() = Some(card);
    });
    let b = board.clone();
    let d = dragged.clone();
    path(
        &tour,
        8000,
        14,
        move || {
            let (from, to) = (&b.columns[1].container, &b.columns[0].container);
            let start = middle(from, &d.borrow().clone()?)?;
            // Into the middle of To do, level with its second card.
            let r = to.final_rects().get(1).copied().flatten()?;
            Some((start, point_in(to, from, (r.x + r.w / 2.0, r.y + r.h / 2.0))))
        },
        {
            let b = board.clone();
            move |p| b.columns[1].container.script_drag_to(p)
        },
    );
    let n = before.clone();
    check(8400, "dragged out of Doing: it left, its place closes, no picture left behind", Box::new(move |b| {
        let before = n.borrow();
        DRAG.with_borrow(|d| d.is_some()) && before.len() == 3 && counts(b)[1] + 1 == before[1] && b.columns[1].container.n_fading() == 0
    }));
    let (b, r) = (board.clone(), release.clone());
    tour.at(8450, move || {
        let to = &b.columns[0].container;
        let Some(r1) = to.final_rects().get(1).copied().flatten() else { return };
        let p = (r1.x + r1.w / 2.0, r1.y + r1.h / 2.0);
        r.set(p);
        let ok = b.drop_enter(0, p.0, p.1);
        println!("drop enter over To do: {ok}");
    });
    let b = board.clone();
    let r = release.clone();
    path(
        &tour,
        8500,
        8,
        move || {
            let start = r.get();
            let to = &b.columns[0].container;
            let r2 = to.final_rects().get(2).copied().flatten()?;
            Some((start, (start.0, r2.y + r2.h * 0.6)))
        },
        {
            let (b, r) = (board.clone(), release.clone());
            move |p| {
                r.set(p);
                b.drop_motion(0, p.0, p.1);
            }
        },
    );
    check(8750, "To do makes room for it", Box::new(|b| b.columns[0].container.drop_child().is_some()));
    shot(8760, "07-drop-placeholder.png");
    let (b, r, t) = (board.clone(), release.clone(), tour.clone());
    tour.at(8800, move || {
        let hotspot = DRAG.with_borrow(|d| d.as_ref().map(|d| d.hotspot)).unwrap_or_default();
        let dropped = b.drop_done(0);
        t.report("the drop was taken", dropped.is_some());
        let Some(card) = dropped.and_then(|i| i.child()) else { return };
        let p = r.get();
        let held = (p.0 - hotspot.0, p.1 - hotspot.1);
        let t = t.clone();
        on_first_frame(&b, &card, move |b, card| {
            let c = &b.columns[0].container;
            let r = c.drawn_placement(card).map(|p| p.rect).unwrap_or_default();
            let ok = !full() || ((r.x - held.0).abs() < 30.0 && (r.y - held.1).abs() < 30.0);
            t.report(&format!("the dropped card settles from where it was let go ({:.0}, {:.0}; held at {:.0}, {:.0})", r.x, r.y, held.0, held.1), ok);
            let n = c.layout_children().len() as i32;
            let at = c.layout_children().iter().position(|w| w == card).map_or(0, |k| k as i32 + 1);
            let title = b.object_of(card).map(|o| card_text(&o).0).unwrap_or_default();
            t.report(&format!("its position in the set is {at} of {n} ({title:?})"), c.accessible_position(card) == Some((at, n)));
        });
    });
    let n = before.clone();
    check(8900, "the dropped card is in To do, Doing has one less, all calm", Box::new(move |b| {
        let (now, before) = (counts(b), n.borrow());
        before.len() == 3 && now[0] == before[0] + 1 && now[1] + 1 == before[1] && calm(b) && DRAG.with_borrow(|d| d.is_none())
    }));
    report(8950, "after the drop");

    // Dragged out and cancelled (Escape): back where it was.
    let title: Rc<RefCell<String>> = Rc::default();
    let (b, n, d, ti) = (board.clone(), before.clone(), dragged.clone(), title.clone());
    tour.at(9500, move || {
        *n.borrow_mut() = counts(&b);
        let c = &b.columns[1].container;
        let card = c.layout_children()[0].clone();
        *ti.borrow_mut() = b.object_of(&card).map(|o| card_text(&o).0).unwrap_or_default();
        c.script_drag_begin(middle(c, &card).unwrap_or_default());
        *d.borrow_mut() = Some(card);
    });
    let b = board.clone();
    let d = dragged.clone();
    path(
        &tour,
        9500,
        10,
        move || {
            let c = &b.columns[1].container;
            let start = middle(c, &d.borrow().clone()?)?;
            // Up, out over the column's top.
            Some((start, (start.0, -120.0)))
        },
        {
            let b = board.clone();
            move |p| {
                let c = &b.columns[1].container;
                c.script_drag_to(p);
                // Once it is a drag and drop, where the window's pointer watch would see
                // it (no real pointer here).
                DRAG.with_borrow(|d| {
                    if let Some(d) = d.as_ref() {
                        d.back.moved(c, p.0, p.1);
                    }
                });
            }
        },
    );
    check(9800, "dragged out again", Box::new(|_| DRAG.with_borrow(|d| d.is_some())));
    shot(9810, "08-dragged-out.png");
    // Escape: it flies back into its place from where the pointer let it go (no second
    // animation: it isn't grown in at its place).
    let (b, t) = (board.clone(), tour.clone());
    tour.at(9900, move || {
        let held = DRAG.with_borrow(|d| d.as_ref().map(|d| d.back.bounds()));
        cancel_drag();
        let c = &b.columns[1].container;
        let (Some(card), Some(held)) = (c.layout_children().first().cloned(), held) else {
            t.report("cancelled: it flies back from where it was let go", false);
            return;
        };
        let t = t.clone();
        on_first_frame(&b, &card, move |b, card| {
            let c = &b.columns[1].container;
            let r = c.drawn_placement(card).map(|p| p.rect).unwrap_or_default();
            let ok = if full() {
                c.is_flying(card) && (r.x - held.x).abs() < 30.0 && (r.y - held.y).abs() < 30.0
            } else {
                // Reduced motion: fades in at its place; off: just there.
                !c.is_flying(card)
            };
            t.report(&format!("cancelled: it flies back from where it was let go ({:.0}, {:.0}; let go at {:.0}, {:.0})", r.x, r.y, held.x, held.y), ok);
        });
    });
    shot(9960, "08b-flying-back.png");
    let (n, ti) = (before.clone(), title.clone());
    check(10000, "cancelled: it is back where it was", Box::new(move |b| {
        // (With a model the card is made anew: the same text in the first place.)
        let first = b.columns[1].container.layout_children().first().and_then(|w| b.object_of(w)).map(|o| card_text(&o).0);
        !ti.borrow().is_empty() && first.as_deref() == Some(ti.borrow().as_str()) && counts(b) == *n.borrow() && calm(b)
    }));

    // Scale on: into the narrow column, laid out once at its final width.
    let b = board.clone();
    tour.at(10900, move || b.set_scale(true));
    let (b, t) = (board.clone(), tour.clone());
    tour.at(11000, move || {
        let card = b.columns[1].container.layout_children()[0].clone();
        let Some(new) = b.move_card(&card, 1) else { return };
        let t = t.clone();
        on_first_frame(&b, &new, move |b, card| {
            let c = &b.columns[2].container;
            let Some(n) = c.layout_children().iter().position(|w| w == card) else { return };
            let final_w = c.final_rects()[n].map_or(0.0, |r| r.w);
            let item = c.item_for(card).unwrap();
            t.report("scaled: laid out at its final width while it flies", (item.width() as f64 - final_w.ceil()).abs() < 1.0);
        });
    });
    shot(11120, "09-scaled.png");
    check(11200, "and landed", Box::new(|b| calm(b)));

    // Into another window: a card dragged out of this one and dropped on the second
    // window's Doing column (the second window plays its drop target).
    let other: Rc<RefCell<Option<Rc<Board>>>> = Rc::default();
    let (o, a) = (other.clone(), app.clone());
    tour.at(12300, move || {
        let w2 = new_board(&a, 2);
        w2.window.present();
        *o.borrow_mut() = Some(w2);
    });
    let o = other.clone();
    tour.check(12400, "the second window is shown", move || o.borrow().as_ref().is_some_and(|w2| w2.columns[1].container.is_mapped() && calm(w2)));
    let (b, n, d, o) = (board.clone(), before.clone(), dragged.clone(), other.clone());
    tour.at(12500, move || {
        let mut c = counts(&b);
        c.extend(o.borrow().as_ref().map(|w2| counts(w2)).unwrap_or_default());
        *n.borrow_mut() = c;
        let col = &b.columns[0].container;
        let card = col.layout_children()[0].clone();
        col.script_drag_begin(middle(col, &card).unwrap_or_default());
        *d.borrow_mut() = Some(card);
    });
    let b = board.clone();
    let d = dragged.clone();
    path(
        &tour,
        12500,
        10,
        move || {
            let c = &b.columns[0].container;
            let start = middle(c, &d.borrow().clone()?)?;
            Some((start, (start.0, -120.0)))
        },
        {
            let b = board.clone();
            move |p| b.columns[0].container.script_drag_to(p)
        },
    );
    let o = other.clone();
    tour.at(12850, move || {
        let Some(w2) = o.borrow().clone() else { return };
        let ok = w2.drop_enter(1, 120.0, 40.0);
        println!("drop enter over the second window's Doing: {ok}");
    });
    let o = other.clone();
    tour.at(12900, move || {
        if let Some(w2) = o.borrow().clone() {
            w2.drop_motion(1, 120.0, 60.0);
        }
    });
    let (o, t) = (other.clone(), tour.clone());
    tour.at(13100, move || {
        let ok = o.borrow().clone().is_some_and(|w2| w2.drop_done(1).is_some());
        t.report("the second window took the drop", ok);
    });
    let (n, o) = (before.clone(), other.clone());
    tour.check(13200, "the card moved into the second window", move || {
        let Some(w2) = o.borrow().clone() else { return false };
        let b = BOARDS.with_borrow(|b| b.first().cloned());
        let Some(b) = b else { return false };
        let mut now = counts(&b);
        now.extend(counts(&w2));
        let before = n.borrow();
        before.len() == 6 && now[0] + 1 == before[0] && now[4] == before[4] + 1 && calm(&b) && calm(&w2)
            && w2.columns[1].container.layout_children().first().is_some_and(|w| w2.columns[1].container.accessible_position(w) == Some((1, now[4] as i32)))
    });
    shot(13300, "10-other-window.png");

    // Out of the backlog (a stock list view) into To do: the new card flies from the row,
    // drawn once (by the layer; the list leaves no picture), from the first frame until
    // it lands.
    let (b, t) = (board.clone(), tour.clone());
    tour.at(13500, move || {
        let Some(item) = b.backlog.store.item(1) else { return t.report("a backlog row", false) };
        let from = b.backlog.animator.row_rects(&item).map(|(r, _)| rect_in_window(&b, &b.backlog.list, r));
        let Some(card) = b.from_backlog(&item) else { return t.report("the card from the backlog", false) };
        let full = full();
        every_frame(&b, &t, "out of the backlog: drawn once in every frame, from its row into To do", move |b, n| {
            let c = &b.columns[0].container;
            if !full {
                let ok = !c.is_flying(&card) && c.shown_fraction(&card).is_some_and(|f| f < 1.0);
                return if ok { Frame::Done } else { Frame::Wrong("reduced: it should fade in at its place".into()) };
            }
            if b.backlog.animator.n_ghosts() > 0 {
                return Frame::Wrong(format!("frame {n}: a picture left in the list"));
            }
            if c.is_flying(&card) {
                if b.layer.n_flights() != 1 {
                    return Frame::Wrong(format!("frame {n}: {} flights", b.layer.n_flights()));
                }
                if n == 1 {
                    let (Some(at), Some(from)) = (on_screen(b, &card), from) else { return Frame::Wrong("no place".into()) };
                    if (at.0 - from.x).abs() > 60.0 || (at.1 - from.y).abs() > 60.0 {
                        return Frame::Wrong(format!("starts at {at:?}, the row was at {from:?}"));
                    }
                }
                Frame::Going
            } else if n == 1 {
                Frame::Wrong("not flying in the first frame".into())
            } else if b.layer.n_flights() == 0 {
                Frame::Done
            } else {
                Frame::Wrong(format!("frame {n}: landed, and still a flight"))
            }
        });
    });
    shot(13560, "11-out-of-the-backlog.png");
    check(13600, "out of the backlog: landed in To do", Box::new(|b| calm(b)));

    // To do into the backlog's top: it flies to its new row, drawn once in every frame
    // (the list view's row is put aside, no picture in To do), and lands in the row's box
    // while the rows below make room.
    let (b, t) = (board.clone(), tour.clone());
    tour.at(14600, move || {
        let c = &b.columns[0].container;
        let Some(card) = c.layout_children().first().cloned() else { return t.report("a card in To do", false) };
        let (Some(item), Some(p)) = (b.object_of(&card), c.drawn_placement(&card)) else { return t.report("a card in To do", false) };
        let from = rect_in_window(&b, c, p.rect);
        b.to_backlog(&card, 0);
        let full = full();
        let (last, step) = (Cell::new(None::<Rect>), Cell::new(0.0));
        every_frame(&b, &t, "into the backlog: drawn once in every frame, lands in its row's box", move |b, n| {
            let a = &b.backlog.animator;
            if !full {
                let ok = a.n_arrivals() == 0 && backlog_row_in_place(b, &item) && a.row_widget(&item).is_some_and(|w| w.opacity() < 1.0);
                return if ok { Frame::Done } else { Frame::Wrong("reduced: it should fade in at its row".into()) };
            }
            if b.columns[0].container.n_fading() > 0 {
                return Frame::Wrong(format!("frame {n}: a picture left in To do"));
            }
            match a.arrival_rect(&item) {
                Some((r, to_row)) => {
                    let r = rect_in_window(b, &b.backlog.list, r);
                    if b.layer.n_flights() != 1 {
                        return Frame::Wrong(format!("frame {n}: {} flights", b.layer.n_flights()));
                    }
                    if to_row && backlog_row_in_place(b, &item) {
                        return Frame::Wrong(format!("frame {n}: the row is drawn at its place too"));
                    }
                    if n == 1 && far(r, from) > 60.0 {
                        return Frame::Wrong(format!("starts at {r:?}, the card was at {from:?}"));
                    }
                    if let Some(l) = last.get() {
                        step.set(far(l, r) + (l.w - r.w).abs() + (l.h - r.h).abs());
                    }
                    last.set(Some(r));
                    Frame::Going
                }
                None if n == 1 => Frame::Wrong("not flying in the first frame".into()),
                None => {
                    // The row, in place, is the flight's next step: no jump (a spring ends
                    // on it, a timed curve one frame's step before it).
                    let row = a.row_rects(&item).map(|(r, _)| rect_in_window(b, &b.backlog.list, r));
                    let lands = |l: Rect, row: Rect| far(l, row) + (l.w - row.w).abs() + (l.h - row.h).abs() <= step.get() * 1.2 + 2.0;
                    match (last.get(), row) {
                        (Some(l), Some(row)) if lands(l, row) && b.layer.n_flights() == 0 && backlog_row_in_place(b, &item) => Frame::Done,
                        (l, row) => Frame::Wrong(format!("landed at {l:?}, the row is at {row:?}, {} flights", b.layer.n_flights())),
                    }
                }
            }
        });
    });
    shot(14680, "12-into-the-backlog.png");
    check(14700, "into the backlog: landed in its row", Box::new(|b| calm(b)));

    // Into a place further down than the list shows: it flies to where the row is, over
    // the list's bottom edge, drawn in every frame, and is gone.
    let (b, t) = (board.clone(), tour.clone());
    tour.at(15700, move || {
        let c = &b.columns[0].container;
        let Some(card) = c.layout_children().first().cloned() else { return t.report("a card in To do", false) };
        let Some(item) = b.object_of(&card) else { return t.report("a card in To do", false) };
        b.to_backlog(&card, 39);
        let full = full();
        let (last, step) = (Cell::new(None::<Rect>), Cell::new(0.0));
        every_frame(&b, &t, "far down the backlog: flies over the list's edge, drawn in every frame", move |b, n| {
            let a = &b.backlog.animator;
            if !full {
                return if a.n_arrivals() == 0 { Frame::Done } else { Frame::Wrong("reduced: nothing should fly".into()) };
            }
            match a.arrival_rect(&item) {
                Some((r, to_row)) if !to_row && b.layer.n_flights() == 1 => {
                    if let Some(l) = last.get() {
                        step.set((l.y - r.y).abs());
                    }
                    last.set(Some(r));
                    Frame::Going
                }
                Some(_) => Frame::Wrong(format!("frame {n}: heading for a row, or {} flights", b.layer.n_flights())),
                None if n == 1 => Frame::Wrong("not flying in the first frame".into()),
                None => {
                    let edge = b.backlog.list.height() as f64;
                    match last.get() {
                        Some(l) if (l.y - edge).abs() <= step.get() * 1.2 + 3.0 && b.layer.n_flights() == 0 => Frame::Done,
                        l => Frame::Wrong(format!("ended at {l:?}, the edge is at {edge}")),
                    }
                }
            }
        });
    });
    shot(15800, "13-far-down.png");
    check(15800, "far down the backlog: gone, the board calm", Box::new(|b| calm(b) && b.backlog.store.n_items() > 39));

    // A card dragged from Doing over the backlog: the list's rows part where it would
    // land (a stand-in row, kept empty), the gap glides with the pointer and closes when
    // it leaves or the drag is cancelled; dropped, the card flies from the pointer into
    // the gap, drawn once in every frame, while the rows around stay put.
    let drag_to_backlog = |ms: u64| {
        let (b, d) = (board.clone(), dragged.clone());
        tour.at(ms, move || {
            if let Some(a) = b.backlog.list.vadjustment() {
                a.set_value(0.0);
            }
            let c = &b.columns[1].container;
            let Some(card) = c.layout_children().first().cloned() else { return };
            c.script_drag_begin(middle(c, &card).unwrap_or_default());
            *d.borrow_mut() = Some(card);
        });
        let (b, d) = (board.clone(), dragged.clone());
        path(
            &tour,
            ms,
            14,
            move || {
                let from = &b.columns[1].container;
                let start = middle(from, &d.borrow().clone()?)?;
                // Over the backlog's third row.
                let item = b.backlog.store.item(2)?;
                let (_, r) = b.backlog.animator.row_rects(&item)?;
                Some((start, point_in(&b.backlog.list, from, (r.x + r.w / 2.0, r.y + r.h / 2.0))))
            },
            {
                let b = board.clone();
                move |p| b.columns[1].container.script_drag_to(p)
            },
        );
        check(ms + 400, "dragged out of Doing towards the backlog", Box::new(|_| DRAG.with_borrow(|d| d.is_some())));
    };
    // Where the pointer entered the backlog (the animator's coordinates).
    let entered: Rc<Cell<(f64, f64)>> = Rc::default();
    let enter_backlog = |ms: u64, what: &'static str| {
        let (b, t, e) = (board.clone(), tour.clone(), entered.clone());
        tour.at(ms, move || {
            let Some(p) = over_backlog_row(&b, 2, 0.25) else { return t.report("a backlog row to hover", false) };
            e.set(p);
            if !b.drop_enter(BACKLOG, p.0, p.1) {
                return t.report("over the backlog: the drop is taken", false);
            }
            watch_gap(&b, &t, what, false, |b| b.backlog.animator.drop_position() == Some(2));
        });
        check(ms + 10, "the gap is open where the card's middle is", Box::new(|b| b.backlog.animator.drop_position() == Some(2) && calm(b)));
    };
    drag_to_backlog(16000);
    let before: Rc<RefCell<Vec<u32>>> = Rc::default();
    let n = before.clone();
    let b = board.clone();
    tour.at(16000, move || *n.borrow_mut() = vec![b.backlog.store.n_items(), counts(&b)[1] as u32]);
    enter_backlog(16500, "over the backlog: its rows part for the card, in every frame");
    check(
        16520,
        "the gap's row is the stand-in factory's, a row's height; the backlog's factory never bound a stand-in",
        Box::new(|b| {
            let a = &b.backlog.animator;
            let row = a.animator_model().and_then(|m| m.item(0)).and_then(|o| a.row_rects(&o)).map(|(_, r)| r.h);
            let gap = a.drop_stand_ins().first().and_then(|s| a.row_rects(s)).map(|(_, r)| r.h);
            STAND_INS_BOUND.get() == 0 && row.is_some() && gap.is_some_and(|g| (g - row.unwrap()).abs() < 1.0)
        }),
    );
    shot(16520, "14-backlog-gap.png");
    // The pointer moves three rows down: the gap follows.
    let b = board.clone();
    let t = tour.clone();
    path(
        &tour,
        16600,
        8,
        move || {
            let start = over_backlog_row(&b, 2, 0.25)?;
            // Item 5's row, as the list lays it out now (below the gap).
            let end = over_backlog_row(&b, 5, 0.25)?;
            Some((start, end))
        },
        {
            let b = board.clone();
            move |p| b.drop_motion(BACKLOG, p.0, p.1)
        },
    );
    let b = board.clone();
    tour.at(16610, move || watch_gap(&b, &t, "the gap follows the pointer, in every frame", false, |b| b.backlog.animator.drop_position() == Some(5)));
    check(16900, "the gap is at the pointer", Box::new(|b| b.backlog.animator.drop_position() == Some(5) && calm(b)));
    // The pointer leaves the backlog: the gap closes; the drag goes on.
    let (b, t) = (board.clone(), tour.clone());
    tour.at(17000, move || {
        b.drop_leave(BACKLOG);
        watch_gap(&b, &t, "left the backlog: the gap closes, in every frame", false, |b| b.backlog.animator.drop_position().is_none());
    });
    check(17010, "closed, the drag goes on", Box::new(|b| b.backlog.animator.drop_position().is_none() && calm(b) && DRAG.with_borrow(|d| d.is_some())));
    // Back over it, and cancelled (Escape): the gap closes while the card flies back.
    enter_backlog(17200, "back over the backlog: the gap opens again");
    let (b, t) = (board.clone(), tour.clone());
    tour.at(17400, move || {
        cancel_drag();
        watch_gap(&b, &t, "cancelled: the gap closes, in every frame", true, |b| b.backlog.animator.drop_position().is_none());
    });
    let n = before.clone();
    check(17410, "cancelled: the backlog as it was, the card back in Doing", Box::new(move |b| {
        let n = n.borrow();
        n.len() == 2 && b.backlog.store.n_items() == n[0] && counts(b)[1] as u32 == n[1] && calm(b) && DRAG.with_borrow(|d| d.is_none())
    }));
    // Dropped: it flies from the pointer (the card's picture under it, at the card's
    // size) into the gap, drawn once in every frame, while the rows around stay put.
    drag_to_backlog(18000);
    enter_backlog(18500, "over the backlog again: the rows part");
    let (b, t, e) = (board.clone(), tour.clone(), entered.clone());
    tour.at(18600, move || {
        let a = &b.backlog.animator;
        let Some((object, hotspot, size)) = DRAG.with_borrow(|d| d.as_ref().map(|d| (d.object.clone(), d.hotspot, d.size))) else { return t.report("a drag to drop", false) };
        let Some(gap) = a.drop_stand_ins().first().and_then(|s| a.row_rects(s)).map(|(_, r)| rect_in_window(&b, &b.backlog.list, r)) else { return t.report("a gap", false) };
        // Where the pointer is: where the tour entered the backlog.
        let pointer = point_in(&b.backlog.animator, &b.window, e.get());
        let held = Rect::new(pointer.0 - hotspot.0, pointer.1 - hotspot.1, size.0, size.1);
        let after = b.backlog.store.item(2);
        if !b.drop_on_backlog() {
            return t.report("dropped on the backlog: taken", false);
        }
        t.report("dropped on the backlog: taken, where the gap was", b.backlog.store.find(&object) == Some(2));
        let full = full();
        let item = object;
        let (last, step, after_at) = (Cell::new(None::<Rect>), Cell::new(0.0), Cell::new(None::<Rect>));
        every_frame(&b, &t, "dropped: it flies from the pointer into the gap, drawn once in every frame", move |b, n| {
            let a = &b.backlog.animator;
            if !full {
                let ok = a.n_arrivals() == 0 && backlog_row_in_place(b, &item);
                return if ok { Frame::Done } else { Frame::Going };
            }
            // The row after it stays where it is (the gap was there already).
            let now = after.as_ref().and_then(|i| a.row_rects(i)).map(|(r, _)| r);
            match (after_at.get(), now) {
                (None, now) => after_at.set(now),
                (Some(was), Some(now)) if far(was, now) > 1.0 => return Frame::Wrong(format!("frame {n}: the row after it moved {was:?} → {now:?}")),
                _ => {}
            }
            match a.arrival_rect(&item) {
                Some((r, to_row)) => {
                    let r = rect_in_window(b, &b.backlog.list, r);
                    if b.layer.n_flights() != 1 {
                        return Frame::Wrong(format!("frame {n}: {} flights", b.layer.n_flights()));
                    }
                    if to_row && backlog_row_in_place(b, &item) {
                        return Frame::Wrong(format!("frame {n}: the row is drawn at its place too"));
                    }
                    if n == 1 && (far(r, held) > 3.0 || (r.w - held.w).abs() > 3.0 || (r.h - held.h).abs() > 3.0) {
                        return Frame::Wrong(format!("starts at {r:?}, the card was held at {held:?}"));
                    }
                    if let Some(l) = last.get() {
                        step.set(far(l, r) + (l.w - r.w).abs() + (l.h - r.h).abs());
                    }
                    last.set(Some(r));
                    Frame::Going
                }
                None if n == 1 => Frame::Wrong("not flying in the first frame".into()),
                None => {
                    let row = a.row_rects(&item).map(|(r, _)| rect_in_window(b, &b.backlog.list, r));
                    let lands = |l: Rect, row: Rect| far(l, row) + (l.w - row.w).abs() + (l.h - row.h).abs() <= step.get() * 1.2 + 2.0;
                    match (last.get(), row) {
                        (Some(l), Some(row)) if lands(l, row) && far(row, gap) < 1.0 && b.layer.n_flights() == 0 && backlog_row_in_place(b, &item) => Frame::Done,
                        (l, row) => Frame::Wrong(format!("landed at {l:?}, the row is at {row:?}, the gap was at {gap:?}, {} flights", b.layer.n_flights())),
                    }
                }
            }
        });
    });
    shot(18680, "15-dropped-on-the-backlog.png");
    let n = before.clone();
    check(18700, "dropped on the backlog: one more row, Doing one less, all calm", Box::new(move |b| {
        let n = n.borrow();
        n.len() == 2 && b.backlog.store.n_items() == n[0] + 1 && counts(b)[1] as u32 + 1 == n[1] && calm(b) && DRAG.with_borrow(|d| d.is_none()) && b.backlog.animator.drop_position().is_none()
    }));

    // How a card flying into the backlog is sized, in each mode, with its look
    // crossfading into the row's: every frame checked (drawn once, never missing, the
    // row's box as the mode says, the crossfade's opacities), landing in its row.
    let b = board.clone();
    tour.at(19700, move || {
        for _ in 0..5 {
            b.add_card(0);
        }
        b.set_fade(ContentFade::Cross);
        if let Some(a) = b.backlog.list.vadjustment() {
            a.set_value(0.0);
        }
    });
    check(19750, "cards in To do for the backlog's modes", Box::new(|b| calm(b) && b.columns[0].container.layout_children().len() >= 5));
    for (k, mode) in ["clip", "reflow", "scale", "picture"].into_iter().enumerate() {
        let ms = 20000 + k as u64 * 1200;
        into_backlog_as(board, &tour, ms, mode);
        tour.check(ms + 100, format!("into the backlog, {mode}: landed"), {
            let b = board.clone();
            move || calm(&b)
        });
    }
    shot(24900, "16-backlog-modes.png");
    // Out of the backlog with the crossfade: the row's look fades into the card's.
    let (b, t) = (board.clone(), tour.clone());
    tour.at(25000, move || {
        let Some(item) = b.backlog.store.item(1) else { return t.report("a backlog row", false) };
        let Some(card) = b.from_backlog(&item) else { return t.report("the card from the backlog", false) };
        let full = full();
        let last_old = Cell::new(1.0f64);
        every_frame(&b, &t, "out of the backlog with a crossfade: the row's look fades into the card's, in every frame", move |b, n| {
            let c = &b.columns[0].container;
            if !full {
                let ok = !c.is_flying(&card) && c.content_fades_begun(&card) == 0;
                return if ok { Frame::Done } else { Frame::Wrong("reduced: it should only fade in at its place".into()) };
            }
            if c.is_flying(&card) {
                if b.layer.n_flights() != 1 {
                    return Frame::Wrong(format!("frame {n}: {} flights", b.layer.n_flights()));
                }
                if c.content_fades_begun(&card) != 1 {
                    return Frame::Wrong(format!("frame {n}: {} crossfades begun", c.content_fades_begun(&card)));
                }
                match c.content_fade_drawn(&card) {
                    Some((old, new)) => {
                        if (old + new - 1.0).abs() > 1e-6 || old > last_old.get() + 1e-9 {
                            return Frame::Wrong(format!("frame {n}: opacities {old} + {new} after {}", last_old.get()));
                        }
                        last_old.set(old);
                    }
                    None if last_old.get() > 0.02 => return Frame::Wrong(format!("frame {n}: the crossfade stopped at {}", last_old.get())),
                    None => {}
                }
                Frame::Going
            } else if n == 1 {
                Frame::Wrong("not flying in the first frame".into())
            } else if b.layer.n_flights() == 0 {
                Frame::Done
            } else {
                Frame::Wrong(format!("frame {n}: landed, and still a flight"))
            }
        });
    });
    check(25100, "out of the backlog with a crossfade: landed", Box::new(|b| calm(b)));
    // Each card its own way (`per-card`): a long card and a short one at once.
    into_backlog_per_card(board, &tour, 26000);
    check(26100, "into the backlog, per card: landed", Box::new(|b| calm(b)));
    shot(26900, "17-backlog-per-card.png");
    let b = board.clone();
    tour.at(27000, move || {
        b.set_fade(ContentFade::None);
        b.set_backlog_mode("clip");
    });

    report(27200, "end");
    let (a, r, w, t) = (app.clone(), recorder.clone(), board.window.clone(), tour.clone());
    tour.at(27400, move || {
        if let (Some(rec), Some(clock)) = (r.borrow_mut().take(), w.frame_clock()) {
            rec.finish(clock.frame_time());
        }
        t.summary();
        FAILED.set(t.results().1 > 0);
        a.quit();
    });
    tour.start();
}
