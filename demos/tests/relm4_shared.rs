//! Shared elements in relm4: a component whose `view!` has the window (`SmthWindow`, its
//! content nested), the layer around an `AdwNavigationView` it follows (by the view's
//! name), and elements with their children nested and their look set as properties;
//! factory components keyed by their model (the key follows the model, a removed card
//! takes its key away); a `TypedListView` whose rows are keyed with `bind_list_item`
//! (the keys follow the recycled rows, and the way back to a row that has no widget goes
//! over the list's edge); and a transition begun, sought, let go and reported through a
//! component's messages. Own `main` (`harness = false`); skipped without a display;
//! fails on any GTK warning or critical.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::glib;
use gtk_smth::{FadeMode, Rect, SharedElement, SharedKey, SharedMode, SharedTransition, SmthWindow, TransitionLayer};
use relm4::factory::{DynamicIndex, FactoryComponent, FactorySender, FactoryVecDeque};
use relm4::prelude::*;
use relm4::typed_view::list::{RelmListItem, TypedListView};

static LOGGED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Rect {
    let b = widget.as_ref().compute_bounds(layer).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

fn close(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

/// Run the main loop until nothing flies, and two more frames.
fn landed(layer: &TransitionLayer) {
    wait_for("landed", || layer.shared_flights().is_empty());
    frames(layer, 2);
}

// --- A component: the window, the layer around the navigation view, two elements. ---

struct NavApp {
    opened: Option<String>,
}

#[derive(Debug)]
enum NavMsg {
    Open(String),
}

#[relm4::component]
impl Component for NavApp {
    type Init = ();
    type Input = NavMsg;
    type Output = ();
    type CommandOutput = ();

    view! {
        gtk_smth::SmthWindow {
            set_default_size: (800, 600),

            #[name = "layer"]
            gtk_smth::TransitionLayer {
                set_navigation_view: Some(&nav),

                #[name = "nav"]
                adw::NavigationView {
                    add = &adw::NavigationPage {
                        set_tag: Some("list"),
                        set_title: "List",

                        #[wrap(Some)]
                        set_child = &gtk::Box {
                            set_halign: gtk::Align::Start,
                            set_valign: gtk::Align::Start,
                            set_margin_all: 20,

                            #[name = "small"]
                            gtk_smth::SharedElement {
                                set_key: Some("box"),
                                set_mode: SharedMode::Bounds,
                                set_radius: 8.0,

                                #[name = "small_content"]
                                gtk::Label {
                                    set_label: "Small",
                                    set_size_request: (80, 50),
                                },
                            },
                        },
                    },

                    add = &adw::NavigationPage {
                        set_tag: Some("detail"),
                        set_title: "Detail",

                        #[name = "large"]
                        #[wrap(Some)]
                        set_child = &gtk_smth::SharedElement {
                            #[watch]
                            set_key: model.opened.as_deref(),
                            set_mode: SharedMode::Bounds,
                            set_fade_mode: FadeMode::Cross,
                            set_fade_range_end: 0.5,
                            clear_scrim: (),

                            gtk::Label {
                                set_label: "Large",
                                set_hexpand: true,
                                set_vexpand: true,
                            },
                        },
                    },
                },
            },
        }
    }

    fn init(_: (), root: Self::Root, _sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let model = NavApp { opened: None };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update_with_view(&mut self, widgets: &mut Self::Widgets, message: NavMsg, sender: ComponentSender<Self>, _: &Self::Root) {
        match message {
            NavMsg::Open(key) => {
                self.opened = Some(key);
                // The page's element is keyed before the page is pushed.
                self.update_view(widgets, sender);
                widgets.nav.push_by_tag("detail");
            }
        }
    }
}

fn a_component_in_view() {
    let controller = NavApp::builder().launch(()).detach();
    let window = controller.widget().clone();
    window.present();
    // (relm4 borrows the widgets for each message: take what the test needs first.)
    let (layer, nav, small, large, small_content) = {
        let w = controller.widgets();
        (w.layer.clone(), w.nav.clone(), w.small.clone(), w.large.clone(), w.small_content.clone())
    };
    // What `view!` made of it: nested children are the window's content and the
    // elements' children; the layer follows the view by name; the look as set.
    assert_eq!(window.content().as_ref(), Some(layer.upcast_ref::<gtk::Widget>()));
    assert_eq!(layer.child().as_ref(), Some(nav.upcast_ref::<gtk::Widget>()));
    assert_eq!(layer.navigation_view().as_ref(), Some(nav.upcast_ref::<gtk::Widget>()));
    assert_eq!(small.child().as_ref(), Some(small_content.upcast_ref::<gtk::Widget>()));
    assert_eq!((small.mode(), small.radius()), (SharedMode::Bounds, 8.0));
    assert_eq!((large.fade_mode(), large.scrim(), large.container().ranges.fade.end), (FadeMode::Cross, None, 0.5));
    assert_eq!(large.shared_key(), None, "nothing open yet");
    wait_for("shown", || small.is_mapped() && small.width() > 0);
    frames(&layer, 2);
    let small_rect = bounds(&small, &layer);

    // A message opens the page: the box opens from the small element, in step with it.
    controller.emit(NavMsg::Open("box".into()));
    let mut seen = Vec::new();
    wait_for("on its way", || {
        frames(&layer, 1);
        if let Some(f) = layer.shared_flights().first() {
            seen.push(f.clone());
        }
        seen.len() >= 3
    });
    assert!(seen.iter().all(|f| f.key == SharedKey::name("box") && f.bounds), "{seen:?}");
    assert!(close(seen[0].source, small_rect, 0.5), "from the small element: {:?}", seen[0]);
    assert!(seen.windows(2).all(|w| w[1].openness >= w[0].openness - 1e-6), "opening");
    landed(&layer);
    assert_eq!(large.shared_key(), Some(SharedKey::name("box")));
    let large_rect = bounds(&large, &layer);
    assert!(large_rect.w > 4.0 * small_rect.w);

    // And back into it.
    nav.pop();
    wait_for("flying back", || layer.shared_flights().first().is_some_and(|f| f.progress > 0.2));
    let f = layer.shared_flights()[0].clone();
    assert!(close(f.target.unwrap(), small_rect, 0.5), "{f:?}");
    landed(&layer);
    assert!(!small.is_hidden_in_place() && !small.is_in_flight());
    window.destroy();
}

// --- Factory components, keyed by their model. ---

#[derive(Debug)]
struct Card {
    id: u32,
}

#[derive(Debug)]
enum CardMsg {
    SetId(u32),
}

#[relm4::factory]
impl FactoryComponent for Card {
    type Init = u32;
    type Input = CardMsg;
    type Output = ();
    type CommandOutput = ();
    type ParentWidget = gtk::Box;

    view! {
        #[root]
        gtk_smth::SharedElement {
            #[watch]
            set_key: Some(format!("card-{}", self.id)),

            gtk::Label {
                #[watch]
                set_label: &format!("Card {}", self.id),
                set_size_request: (100, 40),
            },
        }
    }

    fn init_model(id: u32, _: &DynamicIndex, _: FactorySender<Self>) -> Self {
        Self { id }
    }

    fn update(&mut self, message: CardMsg, _: FactorySender<Self>) {
        match message {
            CardMsg::SetId(id) => self.id = id,
        }
    }
}

fn factory_components_are_keyed() {
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).halign(gtk::Align::Start).valign(gtk::Align::Start).build();
    let mut cards: FactoryVecDeque<Card> = FactoryVecDeque::builder().launch(column.clone()).detach();
    {
        let mut guard = cards.guard();
        for id in 0..4 {
            guard.push_back(id);
        }
    }
    let detail = SharedElement::unkeyed();
    detail.set_child(Some(gtk::Label::builder().label("Detail").width_request(300).height_request(240).build()));
    detail.set_halign(gtk::Align::End);
    detail.set_valign(gtk::Align::End);
    let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::None).build();
    stack.add_named(&column, Some("cards"));
    stack.add_named(&detail, Some("detail"));
    let layer = TransitionLayer::new();
    layer.set_child(Some(&stack));
    let window = gtk::Window::builder().child(&layer).default_width(600).default_height(500).build();
    window.present();
    wait_for("shown", || column.is_mapped() && column.height() > 100);
    frames(&layer, 2);
    for id in 0..4 {
        assert_eq!(layer.n_shared_elements(format!("card-{id}")), 1, "card {id} is keyed");
    }

    // The key follows the model: a card that shows another item has its key.
    cards.send(1, CardMsg::SetId(7));
    wait_for("the new key", || layer.n_shared_elements("card-7") == 1);
    assert_eq!(layer.n_shared_elements("card-1"), 0);
    // A card taken away takes its key with it.
    cards.guard().remove(2);
    wait_for("gone", || layer.n_shared_elements("card-2") == 0);

    // A card opens into the detail (the app's own transition), and back.
    let card0 = column.first_child().and_downcast::<SharedElement>().expect("a card's root");
    let from = bounds(&card0, &layer);
    detail.set_key(Some("card-0"));
    layer.begin_transition_for(["card-0"]);
    stack.set_visible_child_name("detail");
    frames(&layer, 1);
    let f = layer.shared_flights().first().cloned().expect("flying");
    assert!(f.key == SharedKey::name("card-0") && close(f.source, from, 0.5), "{f:?}");
    landed(&layer);
    layer.begin_transition_for(["card-0"]);
    stack.set_visible_child_name("cards");
    frames(&layer, 1);
    assert!(layer.shared_flights().first().is_some_and(|f| f.target.is_some_and(|t| close(t, from, 0.5))), "back to the card");
    landed(&layer);
    assert!(close(bounds(&card0, &layer), from, 0.5) && !card0.is_hidden_in_place(), "{:?} vs {from:?}, hidden {}, flights {:?}", bounds(&card0, &layer), card0.is_hidden_in_place(), layer.shared_flights());
    window.destroy();
}

// --- A typed list view, its rows keyed with `bind_list_item`. ---

#[derive(Debug)]
struct Row(u32);

impl RelmListItem for Row {
    type Root = SharedElement;
    type Widgets = gtk::Label;

    fn setup(list_item: &gtk::ListItem) -> (SharedElement, gtk::Label) {
        relm4::view! {
            root = gtk_smth::SharedElement {
                #[name = "label"]
                gtk::Label {
                    set_height_request: 40,
                    set_xalign: 0.0,
                },
            }
        }
        root.bind_list_item(list_item);
        (root, label)
    }

    fn bind(&mut self, label: &mut gtk::Label, _: &mut SharedElement) {
        label.set_label(&format!("Row {}", self.0));
    }
}

fn typed_list_view_rows_are_keyed() {
    let mut typed: TypedListView<Row, gtk::NoSelection> = TypedListView::new();
    typed.extend_from_iter((0..300).map(Row));
    let scrolled = gtk::ScrolledWindow::builder().vexpand(true).child(&typed.view).build();
    let detail = SharedElement::unkeyed();
    detail.set_child(Some(gtk::Label::builder().label("Detail").hexpand(true).height_request(260).build()));
    detail.set_valign(gtk::Align::Start);
    let nav = adw::NavigationView::new();
    nav.add(&adw::NavigationPage::builder().tag("list").title("List").child(&scrolled).build());
    nav.add(&adw::NavigationPage::builder().tag("detail").title("Detail").child(&detail).build());
    let layer = TransitionLayer::new();
    layer.set_navigation_view(Some(&nav));
    layer.set_child(Some(&nav));
    let window = gtk::Window::builder().child(&layer).default_width(400).default_height(500).build();
    window.present();
    wait_for("rows", || typed.view.is_mapped() && typed.view.height() > 100);
    frames(&layer, 2);
    let rows = || {
        let mut found = Vec::new();
        let mut row = typed.view.first_child();
        while let Some(r) = row {
            row = r.next_sibling();
            if let Some(e) = r.first_child().and_downcast::<SharedElement>()
                && e.is_mapped()
            {
                found.push(e);
            }
        }
        found
    };
    // Each row's key is relm4's item for it (a `BoxedAnyObject` of the model), the one
    // its label shows.
    let keys_follow = || {
        rows().iter().all(|e| {
            let item = e.key_item().and_downcast::<glib::BoxedAnyObject>().expect("keyed");
            let label = e.child().and_downcast::<gtk::Label>().unwrap().label();
            label == format!("Row {}", item.borrow::<Row>().0)
        })
    };
    assert!(keys_follow());
    let item = typed.selection_model.item(3).expect("row 3");
    let row = rows().into_iter().find(|e| e.key_item().as_ref() == Some(&item)).expect("row 3 is built");
    let row_rect = bounds(&row, &layer);

    detail.set_key_item(Some(&item));
    nav.push_by_tag("detail");
    frames(&layer, 2);
    assert!(layer.shared_flights().first().is_some_and(|f| f.key == SharedKey::item(&item)), "flies from its row");
    landed(&layer);

    // Scrolled far away under the page: the way back goes over the list's edge.
    typed.view.scroll_to(250, gtk::ListScrollFlags::NONE, None);
    nav.pop();
    let mut over = false;
    wait_for("back", || {
        frames(&layer, 1);
        over |= layer.shared_flights().first().is_some_and(|f| f.to_place && f.target.is_some_and(|t| t.y + t.h <= bounds(&scrolled, &layer).y + 0.5));
        layer.shared_flights().is_empty() && !detail.is_mapped()
    });
    assert!(over, "over the top edge of the list");
    frames(&layer, 2);
    assert!(rows().iter().all(|e| e.key_item().as_ref() != Some(&item)), "no row has its key any more");
    assert!(keys_follow(), "every recycled row has its new item's key");
    assert!(row_rect.h > 0.0);
    window.destroy();
}

// --- A transition through a component's messages. ---

struct Seeker {
    on_b: bool,
    transition: Option<SharedTransition>,
    told: Rc<RefCell<Vec<bool>>>,
}

#[derive(Debug)]
enum SeekMsg {
    Begin,
    Seek(f64),
    Release(bool),
    Finished(bool),
}

#[relm4::component]
impl Component for Seeker {
    type Init = Rc<RefCell<Vec<bool>>>;
    type Input = SeekMsg;
    type Output = ();
    type CommandOutput = ();

    view! {
        gtk::Window {
            set_default_size: (600, 500),

            #[name = "layer"]
            gtk_smth::TransitionLayer {
                gtk::Stack {
                    set_transition_type: gtk::StackTransitionType::None,

                    add_named[Some("a")] = &gtk::Box {
                        set_halign: gtk::Align::Start,
                        set_valign: gtk::Align::Start,

                        #[name = "small"]
                        gtk_smth::SharedElement {
                            set_key: Some("photo"),
                            gtk::Label { set_label: "a", set_size_request: (60, 40) },
                        },
                    },
                    add_named[Some("b")] = &gtk::Box {
                        set_halign: gtk::Align::End,
                        set_valign: gtk::Align::End,

                        #[name = "large"]
                        gtk_smth::SharedElement {
                            set_key: Some("photo"),
                            gtk::Label { set_label: "b", set_size_request: (300, 220) },
                        },
                    },

                    #[watch]
                    set_visible_child_name: if model.on_b { "b" } else { "a" },
                },
            },
        }
    }

    fn init(told: Self::Init, root: Self::Root, _sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let model = Seeker { on_b: false, transition: None, told };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update_with_view(&mut self, widgets: &mut Self::Widgets, message: SeekMsg, sender: ComponentSender<Self>, _: &Self::Root) {
        match message {
            SeekMsg::Begin => {
                // Begun before the change; held in the model for the messages that drive
                // it; its end comes back as a message.
                let transition = widgets.layer.begin_transition_for(["photo"]);
                let input = sender.input_sender().clone();
                transition.connect_finished(move |_, committed| input.emit(SeekMsg::Finished(committed)));
                transition.seek(0.0);
                self.transition = Some(transition);
                self.on_b = true;
            }
            SeekMsg::Seek(progress) => {
                if let Some(t) = &self.transition {
                    t.seek(progress);
                }
            }
            SeekMsg::Release(commit) => {
                if let Some(t) = &self.transition {
                    t.finish(commit, 0.0);
                }
            }
            SeekMsg::Finished(committed) => {
                self.told.borrow_mut().push(committed);
                self.transition = None;
                // Let go early: the old screen again.
                self.on_b = committed;
            }
        }
        self.update_view(widgets, sender);
    }
}

fn a_transition_through_messages() {
    let told: Rc<RefCell<Vec<bool>>> = Rc::default();
    let controller = Seeker::builder().launch(told.clone()).detach();
    let window = controller.widget().clone();
    window.present();
    let (layer, small, large) = {
        let w = controller.widgets();
        (w.layer.clone(), w.small.clone(), w.large.clone())
    };
    wait_for("shown", || small.is_mapped() && small.width() > 0);
    frames(&layer, 2);
    let small_rect = bounds(&small, &layer);

    // Sought by messages (an app's gesture): the element follows the progress.
    controller.emit(SeekMsg::Begin);
    frames(&layer, 2);
    controller.emit(SeekMsg::Seek(0.5));
    let progress = Cell::new(0.0);
    wait_for("half way", || {
        frames(&layer, 1);
        progress.set(layer.shared_flights().first().map_or(0.0, |f| f.progress));
        (progress.get() - 0.5).abs() < 0.02
    });
    let f = layer.shared_flights()[0].clone();
    assert_eq!(f.stage, "flying");
    // Let go early: back to the source, reported as not committed, the old page again.
    controller.emit(SeekMsg::Release(false));
    wait_for("told", || told.borrow().len() == 1);
    assert_eq!(*told.borrow(), [false]);
    landed(&layer);
    assert!(small.is_mapped() && !large.is_mapped() && close(bounds(&small, &layer), small_rect, 0.5));

    // All the way this time.
    controller.emit(SeekMsg::Begin);
    frames(&layer, 2);
    controller.emit(SeekMsg::Seek(0.3));
    frames(&layer, 3);
    controller.emit(SeekMsg::Release(true));
    wait_for("told", || told.borrow().len() == 2);
    assert_eq!(*told.borrow(), [false, true]);
    landed(&layer);
    assert!(large.is_mapped() && !large.is_hidden_in_place());
    window.destroy();
}

fn main() {
    if adw::init().is_err() {
        println!("no display: skipping the relm4 shared element tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    gtk_smth::init();
    let _ = SmthWindow::static_type();
    let only = std::env::args().nth(1);
    let tests: [(&str, fn()); 4] = [
        ("a_component_in_view", a_component_in_view),
        ("factory_components_are_keyed", factory_components_are_keyed),
        ("typed_list_view_rows_are_keyed", typed_list_view_rows_are_keyed),
        ("a_transition_through_messages", a_transition_through_messages),
    ];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        LOGGED.lock().unwrap().clear();
        test();
        let complaints = std::mem::take(&mut *LOGGED.lock().unwrap());
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
