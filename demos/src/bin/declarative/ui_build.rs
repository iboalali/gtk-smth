//! `SMTH_BUILD=ui`: the window is a composite template (`window.ui`) whose parent is
//! `SmthApplicationWindow`. Everything about the shared elements is in the file; here are
//! the photos, the two properties its bindings read (`opened`, `album-key`) and the
//! template callbacks.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gio, glib, CompositeTemplate};
use gtk_smth::{SharedElement, SharedTransition, SmthApplicationWindow, TransitionLayer};

use crate::{ALBUM_NAMES, Handles, Photo};

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate, glib::Properties)]
    #[template(file = "window.ui")]
    #[properties(wrapper_type = super::Window)]
    pub struct Window {
        /// The photo the photo page (and the dialog) show: their elements' key.
        #[property(get, set = Self::set_opened, nullable, explicit_notify)]
        pub opened: RefCell<Option<Photo>>,
        /// The album page's key.
        #[property(get, set, nullable)]
        pub album_key: RefCell<Option<String>>,
        #[template_child]
        pub layer: TemplateChild<TransitionLayer>,
        #[template_child]
        pub nav: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub store: TemplateChild<gio::ListStore>,
        #[template_child]
        pub grid: TemplateChild<gtk::GridView>,
        #[template_child]
        pub grid_scroll: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub album0: TemplateChild<SharedElement>,
        #[template_child]
        pub album1: TemplateChild<SharedElement>,
        #[template_child]
        pub album2: TemplateChild<SharedElement>,
        #[template_child]
        pub album_button0: TemplateChild<gtk::Button>,
        #[template_child]
        pub album_button1: TemplateChild<gtk::Button>,
        #[template_child]
        pub album_button2: TemplateChild<gtk::Button>,
        #[template_child]
        pub album_page: TemplateChild<SharedElement>,
        #[template_child]
        pub album_title: TemplateChild<gtk::Label>,
        #[template_child]
        pub hero: TemplateChild<SharedElement>,
        #[template_child]
        pub full: TemplateChild<SharedElement>,
        #[template_child]
        pub zoom_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub zoom_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub details_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub details: TemplateChild<adw::Dialog>,
        #[template_child]
        pub dialog_element: TemplateChild<SharedElement>,
        /// The zoom's transition, while it runs.
        pub zoom: RefCell<Option<SharedTransition>>,
        pub zooms: Rc<Cell<(u32, u32)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Window {
        const NAME: &'static str = "DeclarativeWindow";
        type Type = super::Window;
        type ParentType = SmthApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for Window {
        fn constructed(&self) {
            self.parent_constructed();
            self.store.extend_from_slice(&(0..crate::PHOTOS).map(Photo::new).collect::<Vec<_>>());
        }
    }

    impl WidgetImpl for Window {}
    impl WindowImpl for Window {}
    impl ApplicationWindowImpl for Window {}

    // (Connected `swapped` in the file: the template first, then the signal's values.)
    #[gtk::template_callbacks]
    impl Window {
        #[template_callback]
        fn on_photo_activated(&self, position: u32) {
            let photo = self.store.item(position).and_downcast::<Photo>();
            // (Back to the photo itself, not zoomed: no transition of the app's own.)
            self.zoom_button.set_active(false);
            self.obj().set_opened(photo);
            self.nav.push_by_tag("photo");
        }

        #[template_callback]
        fn on_album_clicked(&self, button: &gtk::Button) {
            let key = button.widget_name();
            let n: usize = key.trim_start_matches("album-").parse().unwrap_or(0);
            self.album_title.set_label(ALBUM_NAMES[n]);
            self.obj().set_album_key(Some(key.to_string()));
            self.nav.push_by_tag("album");
        }

        #[template_callback]
        fn on_details_clicked(&self) {
            self.details.present(Some(&*self.obj()));
        }

        #[template_callback]
        fn on_zoom_toggled(&self, button: &gtk::ToggleButton) {
            let name = if button.is_active() { "full" } else { "page" };
            if self.zoom_stack.visible_child_name().as_deref() == Some(name) {
                return;
            }
            // An explicit transition: begun before the change it animates.
            let key = self.hero.shared_key().into_iter();
            let transition = self.layer.begin_transition_for(key);
            self.zoom.replace(Some(transition));
            self.zoom_stack.set_visible_child_name(name);
        }

        #[template_callback]
        fn on_transition_finished(&self, transition: &SharedTransition, committed: bool) {
            if self.zoom.borrow().as_ref() == Some(transition) {
                self.zoom.take();
                let (yes, no) = self.zooms.get();
                self.zooms.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
            }
        }
    }

    impl Window {
        fn set_opened(&self, photo: Option<Photo>) {
            if *self.opened.borrow() != photo {
                self.opened.replace(photo);
                self.obj().notify_opened();
            }
        }
    }
}

glib::wrapper! {
    pub struct Window(ObjectSubclass<imp::Window>) @extends SmthApplicationWindow, gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

pub fn build(app: &adw::Application) -> Handles {
    let window: Window = glib::Object::builder().property("application", app).build();
    let imp = window.imp();
    Handles {
        window: window.clone().upcast(),
        layer: imp.layer.get(),
        nav: imp.nav.get(),
        grid: imp.grid.get(),
        grid_scroll: imp.grid_scroll.get(),
        album_buttons: vec![imp.album_button0.get(), imp.album_button1.get(), imp.album_button2.get()],
        albums: vec![imp.album0.get(), imp.album1.get(), imp.album2.get()],
        album_page: imp.album_page.get(),
        hero: imp.hero.get(),
        full: imp.full.get(),
        details_button: imp.details_button.get(),
        zoom_button: imp.zoom_button.get(),
        dialog: imp.details.get(),
        dialog_element: imp.dialog_element.get(),
        zooms: imp.zooms.clone(),
        keep: RefCell::new(None),
    }
}
