//! `SMTH_BUILD=relm4`: the same window as a relm4 component. The window, the layer that
//! follows the navigation view and every element are in `view!` (children nested in the
//! elements as in any bin, keys and pictures `#[watch]`ed from the model); the grid is a
//! relm4 `TypedGridView` whose tiles are keyed with `bind_list_item` in `setup`; the
//! album cards are a factory; the zoom is a transition begun in `update_with_view` from a
//! message and kept in the model, and its end comes back as a message
//! (`Msg::ZoomFinished`, from the transition's `finished` signal). The transition itself
//! isn't put in a message: relm4 wants messages that can cross threads (a factory's
//! forwarded output, commands), and a `SharedTransition` lives on the main thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use gtk_smth::{FadeMode, ScaleFit, SharedElement, SharedMode, SharedTransition};
use relm4::factory::{DynamicIndex, FactoryComponent, FactorySender, FactoryVecDeque};
use relm4::prelude::*;
use relm4::typed_view::grid::{RelmGridItem, TypedGridView};

use crate::{ALBUM_NAMES, ALBUMS, Handles, PHOTOS, texture, title};

/// A tile of the grid: relm4 keeps the photo in a `BoxedAnyObject`, the grid's item, which
/// is the key (`bind_list_item`).
#[derive(Debug)]
struct PhotoItem {
    n: u32,
}

impl RelmGridItem for PhotoItem {
    type Root = SharedElement;
    type Widgets = gtk::Picture;

    fn setup(list_item: &gtk::ListItem) -> (SharedElement, gtk::Picture) {
        relm4::view! {
            root = gtk_smth::SharedElement {
                set_scale_fit: ScaleFit::Cover,
                set_scale_xalign: 0.5,
                set_scale_yalign: 0.5,
                add_css_class: "tile",

                #[name = "picture"]
                gtk::Picture {
                    set_content_fit: gtk::ContentFit::Cover,
                    set_can_shrink: true,
                    set_size_request: (140, 105),
                },
            }
        }
        // Its key is the list item's item, through every rebind; none while unbound.
        root.bind_list_item(list_item);
        (root, picture)
    }

    fn bind(&mut self, picture: &mut gtk::Picture, _: &mut SharedElement) {
        picture.set_paintable(Some(&texture(self.n)));
        picture.set_alternative_text(Some(&title(self.n)));
    }
}

/// An album card: a factory component, keyed by its album.
#[derive(Debug)]
struct AlbumCard {
    n: usize,
}

#[relm4::factory]
impl FactoryComponent for AlbumCard {
    type Init = usize;
    type Input = ();
    type Output = usize;
    type CommandOutput = ();
    type ParentWidget = gtk::Box;

    view! {
        #[root]
        gtk_smth::SharedElement {
            set_key: Some(format!("album-{}", self.n)),
            set_mode: SharedMode::Bounds,
            set_radius: 12.0,

            gtk::Button {
                set_label: ALBUM_NAMES[self.n],
                set_widget_name: &format!("album-{}", self.n),
                add_css_class: "album-card",
                connect_clicked[sender, n = self.n] => move |_| {
                    let _ = sender.output(n);
                },
            },
        }
    }

    fn init_model(n: usize, _: &DynamicIndex, _: FactorySender<Self>) -> Self {
        Self { n }
    }
}

pub struct App {
    photos: TypedGridView<PhotoItem, gtk::NoSelection>,
    albums: FactoryVecDeque<AlbumCard>,
    /// The grid's item for the photo that is open: the key of its page's elements.
    opened: Option<glib::Object>,
    opened_n: u32,
    album: Option<usize>,
    zoomed: bool,
    /// The zoom's transition, while it runs (begun from `Msg::Zoom`).
    zoom: Option<SharedTransition>,
    zooms: Rc<Cell<(u32, u32)>>,
}

#[derive(Debug)]
pub enum Msg {
    OpenPhoto(u32),
    OpenAlbum(usize),
    Details,
    Zoom(bool),
    /// The zoom's transition ended (committed or not).
    ZoomFinished(bool),
}

#[relm4::component(pub)]
impl Component for App {
    type Init = Rc<Cell<(u32, u32)>>;
    type Input = Msg;
    type Output = ();
    type CommandOutput = ();

    view! {
        #[root]
        gtk_smth::SmthApplicationWindow {
            set_default_size: (960, 700),

            // The scope, around the navigation view it follows.
            #[name = "layer"]
            gtk_smth::TransitionLayer {
                set_navigation_view: Some(&nav),

                #[name = "nav"]
                adw::NavigationView {
                    add = &adw::NavigationPage {
                        set_tag: Some("photos"),
                        set_title: "Photos",

                        #[wrap(Some)]
                        set_child = &adw::ToolbarView {
                            add_top_bar = &adw::HeaderBar {},

                            #[wrap(Some)]
                            set_content = &gtk::Box {
                                set_orientation: gtk::Orientation::Vertical,

                                #[local_ref]
                                cards -> gtk::Box {
                                    set_spacing: 12,
                                    set_homogeneous: true,
                                    set_margin_start: 12,
                                    set_margin_end: 12,
                                    set_margin_top: 12,
                                    set_margin_bottom: 6,
                                },

                                #[name = "grid_scroll"]
                                gtk::ScrolledWindow {
                                    set_vexpand: true,
                                    set_hscrollbar_policy: gtk::PolicyType::Never,

                                    #[local_ref]
                                    grid -> gtk::GridView {
                                        set_min_columns: 3,
                                        set_max_columns: 6,
                                        set_single_click_activate: true,
                                        connect_activate[sender] => move |_, position| sender.input(Msg::OpenPhoto(position)),
                                    },
                                },
                            },
                        },
                    },

                    add = &adw::NavigationPage {
                        set_tag: Some("photo"),
                        #[watch]
                        set_title: &title(model.opened_n),

                        #[wrap(Some)]
                        set_child = &adw::ToolbarView {
                            add_top_bar = &adw::HeaderBar {
                                pack_end: zoom_button = &gtk::ToggleButton {
                                    set_icon_name: "zoom-in-symbolic",
                                    set_tooltip_text: Some("Zoom"),
                                    #[watch]
                                    #[block_signal(zoom_handler)]
                                    set_active: model.zoomed,
                                    connect_toggled[sender] => move |button| sender.input(Msg::Zoom(button.is_active())) @zoom_handler,
                                },
                            },

                            #[wrap(Some)]
                            set_content = &gtk::Stack {
                                set_transition_type: gtk::StackTransitionType::None,

                                add_named[Some("page")] = &gtk::Box {
                                    set_orientation: gtk::Orientation::Vertical,
                                    set_spacing: 12,
                                    set_margin_top: 24,
                                    set_halign: gtk::Align::Center,

                                    #[name = "hero"]
                                    gtk_smth::SharedElement {
                                        set_scale_fit: ScaleFit::Cover,
                                        set_scale_xalign: 0.5,
                                        set_scale_yalign: 0.5,
                                        #[watch]
                                        set_key_item: model.opened.as_ref(),

                                        gtk::Picture {
                                            set_content_fit: gtk::ContentFit::Cover,
                                            set_can_shrink: true,
                                            set_size_request: (480, 360),
                                            #[watch]
                                            set_paintable: Some(&texture(model.opened_n)),
                                        },
                                    },

                                    gtk::Label {
                                        add_css_class: "title-2",
                                        #[watch]
                                        set_label: &title(model.opened_n),
                                    },

                                    #[name = "details_button"]
                                    gtk::Button {
                                        set_label: "Details",
                                        set_halign: gtk::Align::Center,
                                        add_css_class: "pill",
                                        connect_clicked => Msg::Details,
                                    },
                                },

                                #[name = "full"]
                                add_named[Some("full")] = &gtk_smth::SharedElement {
                                    set_scale_fit: ScaleFit::Cover,
                                    set_scale_xalign: 0.5,
                                    set_scale_yalign: 0.5,
                                    #[watch]
                                    set_key_item: model.opened.as_ref(),

                                    gtk::Picture {
                                        set_content_fit: gtk::ContentFit::Cover,
                                        set_can_shrink: true,
                                        set_hexpand: true,
                                        set_vexpand: true,
                                        #[watch]
                                        set_paintable: Some(&texture(model.opened_n)),
                                    },
                                },

                                // (After its pages: the stack has them by then.)
                                #[watch]
                                set_visible_child_name: if model.zoomed { "full" } else { "page" },
                            },
                        },
                    },

                    add = &adw::NavigationPage {
                        set_tag: Some("album"),
                        set_title: "Album",

                        #[wrap(Some)]
                        set_child = &adw::ToolbarView {
                            add_top_bar = &adw::HeaderBar {},

                            // The open end of the album's container transform.
                            #[wrap(Some)]
                            set_content: album_page = &gtk_smth::SharedElement {
                                set_mode: SharedMode::Bounds,
                                set_fade_mode: FadeMode::Through,
                                set_container_color: gtk::gdk::RGBA::parse("#2a5d9f").ok().as_ref(),
                                set_fade_range_end: 0.3,
                                set_shape_mask_range_end: 0.8,
                                #[watch]
                                set_key: model.album.map(|n| format!("album-{n}")).as_deref(),

                                gtk::Box {
                                    set_orientation: gtk::Orientation::Vertical,
                                    set_spacing: 12,
                                    set_hexpand: true,
                                    set_vexpand: true,
                                    add_css_class: "album-page",

                                    gtk::Label {
                                        set_margin_top: 48,
                                        add_css_class: "title-1",
                                        #[watch]
                                        set_label: ALBUM_NAMES[model.album.unwrap_or(0)],
                                    },
                                    gtk::Label {
                                        set_label: "20 photos",
                                    },
                                },
                            },
                        },
                    },
                },
            },
        },

        // The details dialog: not in the window's tree until it is presented.
        #[name = "dialog"]
        adw::Dialog {
            set_title: "Details",
            set_content_width: 380,

            #[wrap(Some)]
            set_child = &adw::ToolbarView {
                add_top_bar = &adw::HeaderBar {},

                #[wrap(Some)]
                set_content = &gtk::Box {
                    set_orientation: gtk::Orientation::Vertical,
                    set_spacing: 12,
                    set_margin_start: 24,
                    set_margin_end: 24,
                    set_margin_bottom: 24,

                    #[name = "dialog_element"]
                    gtk_smth::SharedElement {
                        set_halign: gtk::Align::Center,
                        set_scale_fit: ScaleFit::Cover,
                        set_scale_xalign: 0.5,
                        set_scale_yalign: 0.5,
                        #[watch]
                        set_key_item: model.opened.as_ref(),

                        gtk::Picture {
                            set_content_fit: gtk::ContentFit::Cover,
                            set_can_shrink: true,
                            set_size_request: (320, 240),
                            #[watch]
                            set_paintable: Some(&texture(model.opened_n)),
                        },
                    },

                    gtk::Label {
                        #[watch]
                        set_label: &title(model.opened_n),
                    },
                },
            },
        }
    }

    fn init(zooms: Self::Init, root: Self::Root, sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let mut photos = TypedGridView::<PhotoItem, gtk::NoSelection>::new();
        photos.extend_from_iter((0..PHOTOS).map(|n| PhotoItem { n }));
        let mut albums = FactoryVecDeque::builder().launch(gtk::Box::default()).forward(sender.input_sender(), Msg::OpenAlbum);
        {
            let mut guard = albums.guard();
            for n in 0..ALBUMS {
                guard.push_back(n);
            }
        }
        let model = App { photos, albums, opened: None, opened_n: 0, album: None, zoomed: false, zoom: None, zooms };
        let grid = &model.photos.view;
        let cards = model.albums.widget();
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update_with_view(&mut self, widgets: &mut Self::Widgets, message: Msg, sender: ComponentSender<Self>, root: &Self::Root) {
        match message {
            Msg::OpenPhoto(position) => {
                self.opened = self.photos.selection_model.item(position);
                self.opened_n = self.photos.get(position).map_or(0, |item| item.borrow().n);
                self.zoomed = false;
                // The page's elements get their key before the page is pushed.
                self.update_view(widgets, sender);
                widgets.nav.push_by_tag("photo");
            }
            Msg::OpenAlbum(n) => {
                self.album = Some(n);
                self.update_view(widgets, sender);
                widgets.nav.push_by_tag("album");
            }
            Msg::Details => widgets.dialog.present(Some(root)),
            Msg::Zoom(on) => {
                if on != self.zoomed {
                    // An explicit transition: begun before the change, which
                    // `update_view` makes (the stack's visible child is watched).
                    let transition = widgets.layer.begin_transition_for(widgets.hero.shared_key());
                    let input = sender.input_sender().clone();
                    transition.connect_finished(move |_, committed| input.emit(Msg::ZoomFinished(committed)));
                    // (A zoom turned around in the middle: the first one ends, uncommitted.)
                    self.zoom = Some(transition);
                    self.zoomed = on;
                }
                self.update_view(widgets, sender);
            }
            Msg::ZoomFinished(committed) => {
                if self.zoom.as_ref().is_some_and(|t| t.is_finished()) {
                    self.zoom = None;
                }
                let (yes, no) = self.zooms.get();
                self.zooms.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
            }
        }
    }
}

pub fn build(app: &adw::Application) -> Handles {
    let zooms = Rc::new(Cell::new((0, 0)));
    let controller = App::builder().launch(zooms.clone()).detach();
    let window = controller.widget().clone();
    app.add_window(&window);
    let handles = {
        let w = controller.widgets();
        let mut albums = Vec::new();
        let mut child = w.cards.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            albums.push(c.downcast::<SharedElement>().expect("a card's root"));
        }
        let album_buttons = albums.iter().map(|a| a.child().and_downcast::<gtk::Button>().expect("its button")).collect();
        Handles {
            window: window.upcast(),
            layer: w.layer.clone(),
            nav: w.nav.clone(),
            grid: w.grid.clone(),
            grid_scroll: w.grid_scroll.clone(),
            album_buttons,
            albums,
            album_page: w.album_page.clone(),
            hero: w.hero.clone(),
            full: w.full.clone(),
            details_button: w.details_button.clone(),
            zoom_button: w.zoom_button.clone(),
            dialog: w.dialog.clone(),
            dialog_element: w.dialog_element.clone(),
            zooms,
            keep: RefCell::new(None),
        }
    };
    handles.keep.replace(Some(Box::new(controller)));
    handles
}
