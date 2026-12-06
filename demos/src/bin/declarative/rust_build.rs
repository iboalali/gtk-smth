//! `SMTH_BUILD=rust`: the same window as `window.ui`, built in code, widget for widget:
//! the reference the `.ui` and relm4 builds are measured against.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk_smth::{ProgressRange, ScaleFit, SharedElement, SharedMode, SharedTransition, SmthApplicationWindow, TransitionLayer};

use crate::{ALBUM_NAMES, ALBUMS, Handles, Photo};

/// A photo element as all three places have it: the photo covers its box, centred.
pub fn photo_element(picture: &gtk::Picture) -> SharedElement {
    let element = SharedElement::unkeyed();
    element.set_scale_fit(ScaleFit::Cover);
    element.set_scale_xalign(0.5);
    element.set_scale_yalign(0.5);
    element.set_child(Some(picture.clone()));
    element
}

pub fn picture(width: i32, height: i32) -> gtk::Picture {
    gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).width_request(width).height_request(height).build()
}

/// The album page's look, as `window.ui` declares it.
pub fn album_look(element: &SharedElement) {
    element.set_mode(SharedMode::Bounds);
    element.set_fade_mode(gtk_smth::FadeMode::Through);
    element.set_container_color(gtk::gdk::RGBA::parse("#2a5d9f").ok());
    let mut ranges = element.container().ranges;
    ranges.fade = ProgressRange::new(0.0, 0.3);
    ranges.shape_mask = ProgressRange::new(0.0, 0.8);
    element.set_container(element.container().with_ranges(ranges));
}

pub fn build(app: &adw::Application) -> Handles {
    let store = crate::photo_store();
    let opened: Rc<RefCell<Option<Photo>>> = Rc::default();

    // The grid: each tile keyed with its item (`bind_list_item`).
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
        let element = photo_element(&picture(140, 105));
        element.add_css_class("tile");
        element.bind_list_item(list_item);
        list_item.set_child(Some(&element));
    });
    factory.connect_bind(|_, list_item| {
        let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
        let photo = list_item.item().and_downcast::<Photo>().unwrap();
        let picture = list_item.child().and_downcast::<SharedElement>().unwrap().child().and_downcast::<gtk::Picture>().unwrap();
        picture.set_paintable(photo.texture().as_ref());
        picture.set_alternative_text(Some(&photo.title()));
    });
    let grid = gtk::GridView::builder()
        .model(&gtk::NoSelection::new(Some(store.clone())))
        .factory(&factory)
        .min_columns(3)
        .max_columns(6)
        .single_click_activate(true)
        .build();
    let grid_scroll = gtk::ScrolledWindow::builder().vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).child(&grid).build();

    // The album cards.
    let cards = gtk::Box::builder().spacing(12).homogeneous(true).margin_start(12).margin_end(12).margin_top(12).margin_bottom(6).build();
    let mut albums = Vec::new();
    let mut album_buttons = Vec::new();
    for (n, name) in ALBUM_NAMES.iter().enumerate().take(ALBUMS) {
        let button = gtk::Button::builder().label(*name).name(format!("album-{n}")).css_classes(["album-card"]).build();
        let element = SharedElement::new(format!("album-{n}"));
        element.set_mode(SharedMode::Bounds);
        element.set_radius(12.0);
        element.set_child(Some(button.clone()));
        cards.append(&element);
        albums.push(element);
        album_buttons.push(button);
    }
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&cards);
    column.append(&grid_scroll);
    let root_view = adw::ToolbarView::new();
    root_view.add_top_bar(&adw::HeaderBar::new());
    root_view.set_content(Some(&column));
    let root = adw::NavigationPage::builder().tag("photos").title("Photos").child(&root_view).build();

    // The photo's page: the photo, and the photo alone (zoomed).
    let hero_picture = picture(480, 360);
    let hero = photo_element(&hero_picture);
    let title = gtk::Label::builder().css_classes(["title-2"]).build();
    let details_button = gtk::Button::builder().label("Details").halign(gtk::Align::Center).css_classes(["pill"]).build();
    let page_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(24).halign(gtk::Align::Center).build();
    page_box.append(&hero);
    page_box.append(&title);
    page_box.append(&details_button);
    let full_picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).hexpand(true).vexpand(true).build();
    let full = photo_element(&full_picture);
    let zoom_stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::None).build();
    zoom_stack.add_named(&page_box, Some("page"));
    zoom_stack.add_named(&full, Some("full"));
    let zoom_button = gtk::ToggleButton::builder().icon_name("zoom-in-symbolic").tooltip_text("Zoom").build();
    let photo_bar = adw::HeaderBar::new();
    photo_bar.pack_end(&zoom_button);
    let photo_view = adw::ToolbarView::new();
    photo_view.add_top_bar(&photo_bar);
    photo_view.set_content(Some(&zoom_stack));
    let photo_page = adw::NavigationPage::builder().tag("photo").title("Photo").child(&photo_view).build();

    // The album's page: the open end of the container transform.
    let album_title = gtk::Label::builder().margin_top(48).css_classes(["title-1"]).build();
    let album_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).hexpand(true).vexpand(true).css_classes(["album-page"]).build();
    album_box.append(&album_title);
    album_box.append(&gtk::Label::new(Some("20 photos")));
    let album_page = SharedElement::unkeyed();
    album_look(&album_page);
    album_page.set_child(Some(album_box.clone()));
    let album_view = adw::ToolbarView::new();
    album_view.add_top_bar(&adw::HeaderBar::new());
    album_view.set_content(Some(&album_page));
    let album_nav_page = adw::NavigationPage::builder().tag("album").title("Album").child(&album_view).build();

    let nav = adw::NavigationView::new();
    nav.add(&root);
    nav.add(&photo_page);
    nav.add(&album_nav_page);
    let layer = TransitionLayer::new();
    layer.set_navigation_view(Some(&nav));
    layer.set_child(Some(&nav));

    // The details dialog.
    let dialog_picture = picture(320, 240);
    let dialog_element = photo_element(&dialog_picture);
    dialog_element.set_halign(gtk::Align::Center);
    let dialog_title = gtk::Label::new(None);
    let dialog_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(24).margin_end(24).margin_bottom(24).build();
    dialog_box.append(&dialog_element);
    dialog_box.append(&dialog_title);
    let dialog_view = adw::ToolbarView::new();
    dialog_view.add_top_bar(&adw::HeaderBar::new());
    dialog_view.set_content(Some(&dialog_box));
    let dialog = adw::Dialog::builder().title("Details").content_width(380).child(&dialog_view).build();

    let window = SmthApplicationWindow::new(app);
    window.set_default_size(960, 700);
    window.set_content(Some(&layer));

    // Opening a photo: every element that shows it gets its key.
    {
        let (opened, store, zoom_button, nav) = (opened.clone(), store.clone(), zoom_button.clone(), nav.clone());
        let (hero, full, dialog_element) = (hero.clone(), full.clone(), dialog_element.clone());
        let (hero_picture, full_picture, dialog_picture, title, dialog_title, photo_page) =
            (hero_picture.clone(), full_picture.clone(), dialog_picture.clone(), title.clone(), dialog_title.clone(), photo_page.clone());
        grid.connect_activate(move |_, position| {
            let photo = store.item(position).and_downcast::<Photo>().unwrap();
            zoom_button.set_active(false);
            for element in [&hero, &full, &dialog_element] {
                element.set_key_item(Some(photo.upcast_ref::<gtk::glib::Object>()));
            }
            for picture in [&hero_picture, &full_picture, &dialog_picture] {
                picture.set_paintable(photo.texture().as_ref());
            }
            title.set_label(&photo.title());
            dialog_title.set_label(&photo.title());
            photo_page.set_title(&photo.title());
            opened.replace(Some(photo));
            nav.push_by_tag("photo");
        });
    }
    for button in &album_buttons {
        let (album_page, album_title, nav) = (album_page.clone(), album_title.clone(), nav.clone());
        button.connect_clicked(move |button| {
            let key = button.widget_name();
            let n: usize = key.trim_start_matches("album-").parse().unwrap_or(0);
            album_title.set_label(ALBUM_NAMES[n]);
            album_page.set_key(Some(key.as_str()));
            nav.push_by_tag("album");
        });
    }
    {
        let (dialog, window) = (dialog.clone(), window.clone());
        details_button.connect_clicked(move |_| dialog.present(Some(&window)));
    }
    let zoom: Rc<RefCell<Option<SharedTransition>>> = Rc::default();
    let zooms = Rc::new(Cell::new((0, 0)));
    {
        let (zoom, layer, zoom_stack, hero) = (zoom.clone(), layer.clone(), zoom_stack.clone(), hero.clone());
        zoom_button.connect_toggled(move |button| {
            let name = if button.is_active() { "full" } else { "page" };
            if zoom_stack.visible_child_name().as_deref() == Some(name) {
                return;
            }
            zoom.replace(Some(layer.begin_transition_for(hero.shared_key())));
            zoom_stack.set_visible_child_name(name);
        });
    }
    {
        let (zoom, zooms) = (zoom.clone(), zooms.clone());
        layer.connect_transition_finished(move |_, transition, committed| {
            if zoom.borrow().as_ref() == Some(transition) {
                zoom.take();
                let (yes, no) = zooms.get();
                zooms.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
            }
        });
    }

    Handles {
        window: window.upcast(),
        layer,
        nav,
        grid,
        grid_scroll,
        album_buttons,
        albums,
        album_page,
        hero,
        full,
        details_button,
        zoom_button,
        dialog,
        dialog_element,
        zooms,
        keep: RefCell::new(Some(Box::new(opened))),
    }
}
