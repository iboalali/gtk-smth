//! Shared elements from `GtkBuilder`: every property of `SmthSharedElement` and
//! `SmthTransitionLayer` set in a `.ui` file (the container transform's whole look
//! included), their `<child>`ren, the layer's `navigation-view` by `id`, the `resolve`
//! signal connected in a `.ui`, `SmthWindow` in a `.ui` and as the parent of a composite
//! template, and a list defined in a `.ui` file only (a `GtkBuilderListItemFactory` whose
//! template binds each row's `key-item` to its item, and a page whose element is bound to
//! the selection's item) that opens into its page and goes back to a row that is there,
//! to one that was scrolled away (over the list's edge), and to one revealed by the
//! `resolve` handler; and `bind_list_item` doing the same from code. GTK runs on the main thread, so this test has its own `main`
//! (`harness = false`). Without a display it is skipped; it fails on any GTK warning or
//! critical.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, prelude::*, subclass::prelude::*};
use gtk_smth::__private::FlightInfo;
use gtk_smth::prelude::*;
use gtk_smth::{
    ContainerTransform, FadeMode, FitMode, ProgressRange, ProgressRanges, Rect, Resolve, ScaleFit, SharedEffects, SharedElement, SharedFallback, SharedKey,
    SharedMode, SharedPicture, SharedResize, SmthWindow, TransitionLayer,
};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

/// Run until `widget`'s frame clock has drawn `n` more frames.
fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn close(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Rect {
    let b = widget.as_ref().compute_bounds(layer).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

/// Every property, none at its default.
const EVERYTHING: &str = r##"<interface>
  <object class="GtkAdjustment" id="item"/>
  <object class="SmthTransitionLayer" id="layer">
    <property name="navigation-view">pages</property>
    <property name="postpone-timeout">120</property>
    <property name="fallback">fade</property>
    <property name="software-effects">light</property>
    <child>
      <object class="GtkStack" id="pages">
        <child>
          <object class="SmthSharedElement" id="element">
            <property name="key">photo</property>
            <property name="key-item">item</property>
            <property name="mode">bounds</property>
            <property name="picture">always</property>
            <property name="fade-mode">through</property>
            <property name="fit-mode">height</property>
            <property name="radius">12.5</property>
            <property name="scrim">rgba(10,20,30,0.5)</property>
            <property name="elevation">false</property>
            <property name="container-color">#336699</property>
            <property name="fade-range-start">0.1</property>
            <property name="fade-range-end">0.4</property>
            <property name="scale-range-start">0.05</property>
            <property name="scale-range-end">0.9</property>
            <property name="scale-mask-range-start">0.2</property>
            <property name="scale-mask-range-end">0.8</property>
            <property name="shape-mask-range-start">0.15</property>
            <property name="shape-mask-range-end">0.6</property>
            <property name="resize">clip</property>
            <property name="scale-fit">cover</property>
            <property name="scale-xalign">0.5</property>
            <property name="scale-yalign">0.25</property>
            <property name="postponed">true</property>
            <property name="keep-source-visible">true</property>
            <property name="leave-gap">true</property>
            <property name="ride-page">true</property>
            <child>
              <object class="GtkLabel" id="content"><property name="label">Inside</property></object>
            </child>
          </object>
        </child>
      </object>
    </child>
  </object>
  <object class="SmthSharedElement" id="plain">
    <property name="child"><object class="GtkLabel" id="plain-content"/></property>
  </object>
</interface>"##;

/// The properties a `.ui` file has to be able to set (all of them but the widget's own).
fn own_properties(type_: glib::Type) -> Vec<String> {
    let class = glib::object::ObjectClass::from_type(type_).expect("a class");
    class
        .list_properties()
        .iter()
        .filter(|p| p.owner_type() == type_ && p.flags().contains(glib::ParamFlags::WRITABLE))
        .map(|p| p.name().to_string())
        .collect()
}

fn every_property_from_a_ui_file() {
    let builder = gtk::Builder::from_string(EVERYTHING);
    // Every property of both is in the file above: a new one can't be left out of it.
    for (type_, n) in [(SharedElement::static_type(), 28), (TransitionLayer::static_type(), 5)] {
        let names = own_properties(type_);
        assert_eq!(names.len(), n, "{}: {names:?}", type_.name());
        // (The container transform as one boxed value is for code; its parts are here.)
        for name in names.into_iter().filter(|n| n != "container") {
            assert!(EVERYTHING.contains(&format!("<property name=\"{name}\">")), "{}:{name} isn't set in the .ui file", type_.name());
        }
    }
    let layer: TransitionLayer = builder.object("layer").expect("the layer");
    let pages: gtk::Stack = builder.object("pages").expect("the stack");
    let element: SharedElement = builder.object("element").expect("the element");
    let item: glib::Object = builder.object("item").expect("the item");
    // The layer: its child, and the navigation view by `id` (named before it is built).
    assert_eq!(layer.child().as_ref(), Some(pages.upcast_ref::<gtk::Widget>()));
    assert_eq!(layer.navigation_view().as_ref(), Some(pages.upcast_ref::<gtk::Widget>()));
    assert_eq!((layer.postpone_timeout(), layer.fallback(), layer.software_effects()), (120, SharedFallback::Fade, SharedEffects::Light));
    // The element: its child, its key (both parts), and the look.
    assert_eq!(element.child(), builder.object::<gtk::Widget>("content"));
    assert_eq!(element.shared_key(), Some(SharedKey::both("photo", &item)));
    assert_eq!((element.mode(), element.picture()), (SharedMode::Bounds, SharedPicture::Always));
    let rgba = |s: &str| gdk::RGBA::parse(s).unwrap();
    let ranges = ProgressRanges {
        fade: ProgressRange::new(0.1, 0.4),
        scale: ProgressRange::new(0.05, 0.9),
        scale_mask: ProgressRange::new(0.2, 0.8),
        shape_mask: ProgressRange::new(0.15, 0.6),
    };
    let look = ContainerTransform::default()
        .with_fade(FadeMode::Through)
        .with_fit(FitMode::Height)
        .with_scrim(Some(rgba("rgba(10,20,30,0.5)")))
        .with_elevation(false)
        .with_color(Some(rgba("#336699")))
        .with_ranges(ranges);
    assert_eq!(element.container(), look, "the container transform, from its parts");
    assert_eq!(element.radius(), 12.5);
    assert_eq!((element.resize(), element.scale_fit(), element.scale_xalign(), element.scale_yalign()), (SharedResize::Clip, ScaleFit::Cover, 0.5, 0.25));
    assert!(element.postponed() && element.keep_source_visible() && element.leave_gap() && element.ride_page());
    // `child` as a property, too.
    let plain: SharedElement = builder.object("plain").expect("the other element");
    assert_eq!(plain.child(), builder.object::<gtk::Widget>("plain-content"));
    assert_eq!(plain.container(), ContainerTransform::default());

    // The ranges as properties: their own notifications, and the boxed value's.
    let told: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    let t = told.clone();
    plain.connect_notify_local(None, move |_, p| t.borrow_mut().push(p.name().to_string()));
    let take = || {
        let mut names = std::mem::take(&mut *told.borrow_mut());
        names.sort();
        names
    };
    plain.set_property("shape-mask-range-end", 0.5_f64);
    assert_eq!(take(), ["container", "shape-mask-range-end"]);
    plain.set_property("shape-mask-range-end", 0.5_f64);
    assert!(take().is_empty(), "the same again: nobody is told");
    plain.set_property("fade-range-start", 1.0_f64);
    assert_eq!(take(), ["container", "fade-range-start"]);
    assert_eq!(plain.container().ranges.shape_mask, ProgressRange::new(0.0, 0.5));
    assert_eq!(plain.property::<f64>("fade-range-start"), 1.0);
    plain.set_container(ContainerTransform::default());
    assert_eq!(take(), ["container", "fade-range-start", "shape-mask-range-end"]);
}

/// A colour can't be unset in a `.ui` file (an empty value doesn't parse): one that draws
/// nothing (`rgba(0,0,0,0)`) is none.
fn no_scrim_from_a_ui_file() {
    let builder = gtk::Builder::from_string(
        r#"<interface><object class="SmthSharedElement" id="e">
             <property name="scrim">rgba(0,0,0,0)</property>
             <property name="container-color">#00000000</property>
           </object></interface>"#,
    );
    let element: SharedElement = builder.object("e").unwrap();
    assert_eq!((element.scrim(), element.container_color()), (None, None));
    assert_eq!(element.container(), ContainerTransform::default().with_scrim(None));
    element.set_scrim(Some(gdk::RGBA::new(0.0, 0.0, 0.0, 0.0)));
    element.set_container_color(Some(gdk::RGBA::TRANSPARENT));
    assert_eq!((element.scrim(), element.container_color()), (None, None), "from code, too");
}

mod templated {
    use super::*;

    /// A window of the app's own with a composite template, whose parent is `SmthWindow`.
    #[derive(Default, gtk::CompositeTemplate)]
    #[template(string = r#"<interface>
      <template class="TestBuilderWindow" parent="SmthWindow">
        <property name="default-width">500</property>
        <property name="default-height">400</property>
        <child>
          <object class="SmthTransitionLayer" id="layer">
            <child>
              <object class="GtkStack" id="stack">
                <property name="transition-type">none</property>
                <child>
                  <object class="GtkStackPage">
                    <property name="name">small</property>
                    <property name="child">
                      <object class="SmthSharedElement" id="small">
                        <property name="key">box</property>
                        <property name="halign">start</property>
                        <property name="valign">start</property>
                        <child><object class="GtkBox"><property name="width-request">40</property><property name="height-request">40</property></object></child>
                      </object>
                    </property>
                  </object>
                </child>
                <child>
                  <object class="GtkStackPage">
                    <property name="name">large</property>
                    <property name="child">
                      <object class="SmthSharedElement" id="large">
                        <property name="key">box</property>
                        <property name="halign">end</property>
                        <property name="valign">end</property>
                        <child><object class="GtkBox"><property name="width-request">200</property><property name="height-request">160</property></object></child>
                      </object>
                    </property>
                  </object>
                </child>
              </object>
            </child>
          </object>
        </child>
      </template>
    </interface>"#)]
    pub struct Window {
        #[template_child]
        pub layer: TemplateChild<TransitionLayer>,
        #[template_child]
        pub stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub small: TemplateChild<SharedElement>,
        #[template_child]
        pub large: TemplateChild<SharedElement>,
        pub snapshots: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Window {
        const NAME: &'static str = "TestBuilderWindow";
        type Type = super::TemplatedWindow;
        type ParentType = SmthWindow;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Window {}
    impl WidgetImpl for Window {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.snapshots.set(self.snapshots.get() + 1);
            // (SmthWindow's, with the hook, then GtkWindow's.)
            self.parent_snapshot(snapshot);
        }
    }
    impl WindowImpl for Window {}
}

glib::wrapper! {
    pub struct TemplatedWindow(ObjectSubclass<templated::Window>) @extends SmthWindow, gtk::Window, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

/// `SmthWindow` as the parent of an app's composite template: the template's shared
/// elements fly as in any window, and the subclass's snapshot goes through the hook's.
fn a_window_template() {
    let window: TemplatedWindow = glib::Object::new();
    assert!(window.is::<SmthWindow>() && window.type_().parent() == Some(SmthWindow::static_type()));
    // (Through `SmthWindowExt`, on the subclass: libadwaita isn't in this process.)
    assert!(!window.is_adwaita(), "GTK's window");
    let imp = window.imp();
    assert_eq!(window.content().as_ref(), Some(imp.layer.upcast_ref::<gtk::Widget>()));
    window.present();
    wait_for("shown", || imp.small.is_mapped() && imp.small.width() > 0);
    frames(&*imp.layer, 2);
    imp.layer.begin_transition();
    imp.stack.set_visible_child_name("large");
    wait_for("flying", || imp.layer.shared_flights().first().is_some_and(|f| f.stage == "flying" && f.progress > 0.2));
    let f = imp.layer.shared_flights()[0].clone();
    assert_eq!(f.key, SharedKey::name("box"));
    wait_for("landed", || imp.layer.shared_flights().is_empty());
    assert!(imp.snapshots.get() > 2, "the subclass draws");
    window.destroy();
}

/// A list and its page from a `.ui` file only: the rows' keys are bound to their items
/// in the list item template, the page's to the selection's item; the `resolve` signal
/// is connected in the file.
const LIST: &str = r##"<interface>
  <object class="GtkSingleSelection" id="selection">
    <property name="autoselect">false</property>
    <property name="model"><object class="GListStore" id="store"><property name="item-type">GtkStringObject</property></object></property>
  </object>
  <object class="GtkWindow" id="window">
    <property name="default-width">420</property>
    <property name="default-height">520</property>
    <child>
      <object class="SmthTransitionLayer" id="layer">
        <signal name="resolve" handler="resolve"/>
        <child>
          <object class="GtkOverlay">
            <child>
              <object class="GtkBox">
                <property name="orientation">vertical</property>
                <child><object class="GtkLabel"><property name="label">Elsewhere</property><property name="height-request">44</property></object></child>
                <child>
                  <object class="GtkScrolledWindow" id="scrolled">
                    <property name="hscrollbar-policy">never</property>
                    <property name="vexpand">true</property>
                    <child>
                      <object class="GtkListView" id="list">
                        <property name="model">selection</property>
                        <property name="factory">
                          <object class="GtkBuilderListItemFactory">
                            <property name="bytes"><![CDATA[
<interface>
  <template class="GtkListItem">
    <property name="child">
      <object class="SmthSharedElement">
        <property name="mode">MODE</property>
        <property name="radius">8</property>
        <binding name="key-item"><lookup name="item">GtkListItem</lookup></binding>
        <child>
          <object class="GtkLabel">
            <property name="xalign">0</property>
            <property name="height-request">36</property>
            <property name="width-request">100</property>
            <binding name="label"><lookup name="string" type="GtkStringObject"><lookup name="item">GtkListItem</lookup></lookup></binding>
          </object>
        </child>
      </object>
    </property>
  </template>
</interface>
]]></property>
                          </object>
                        </property>
                      </object>
                    </child>
                  </object>
                </child>
              </object>
            </child>
            <child type="overlay">
              <object class="GtkBox" id="page">
                <property name="orientation">vertical</property>
                <property name="visible">false</property>
                <style><class name="view"/></style>
                <child>
                  <object class="SmthSharedElement" id="hero">
                    <property name="mode">MODE</property>
                    <property name="valign">start</property>
                    <property name="margin-top">30</property>
                    <property name="margin-start">20</property>
                    <property name="margin-end">20</property>
                    <binding name="key-item"><lookup name="selected-item">selection</lookup></binding>
                    <child><object class="GtkLabel"><property name="label">Open</property><property name="height-request">220</property><property name="hexpand">true</property></object></child>
                  </object>
                </child>
              </object>
            </child>
          </object>
        </child>
      </object>
    </child>
  </object>
</interface>"##;

/// The `.ui`-only list (see [`LIST`]).
struct UiList {
    window: gtk::Window,
    layer: TransitionLayer,
    list: gtk::ListView,
    scrolled: gtk::ScrolledWindow,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    page: gtk::Box,
    hero: SharedElement,
    /// What the `resolve` handler says, and how often it was asked.
    answer: Rc<Cell<bool>>,
    asked: Rc<Cell<u32>>,
}

impl UiList {
    fn new(mode: SharedMode) -> UiList {
        let scope = gtk::BuilderRustScope::new();
        let answer = Rc::new(Cell::new(false));
        let asked = Rc::new(Cell::new(0));
        let (a, n) = (answer.clone(), asked.clone());
        scope.add_callback("resolve", move |_| {
            n.set(n.get() + 1);
            Some(if a.get() { Resolve::Reveal } else { Resolve::Auto }.to_value())
        });
        let builder = gtk::Builder::new();
        builder.set_scope(Some(&scope));
        let mode = if mode == SharedMode::Bounds { "bounds" } else { "element" };
        builder.add_from_string(&LIST.replace("MODE", mode)).expect("the .ui file");
        let store: gio::ListStore = builder.object("store").unwrap();
        let items: Vec<gtk::StringObject> = (0..2000).map(|n| gtk::StringObject::new(&format!("Row {n}"))).collect();
        store.extend_from_slice(&items);
        let window: gtk::Window = builder.object("window").unwrap();
        let list: gtk::ListView = builder.object("list").unwrap();
        window.present();
        wait_for("shown", || list.is_mapped() && list.height() > 100);
        let layer: TransitionLayer = builder.object("layer").unwrap();
        frames(&layer, 3);
        UiList {
            window,
            layer,
            list,
            scrolled: builder.object("scrolled").unwrap(),
            store,
            selection: builder.object("selection").unwrap(),
            page: builder.object("page").unwrap(),
            hero: builder.object("hero").unwrap(),
            answer,
            asked,
        }
    }

    fn item(&self, position: u32) -> glib::Object {
        self.store.item(position).unwrap()
    }

    /// The row elements, each with the item its list item shows now.
    fn rows(&self) -> Vec<SharedElement> {
        let mut found = Vec::new();
        let mut row = self.list.first_child();
        while let Some(r) = row {
            row = r.next_sibling();
            if let Some(element) = r.first_child().and_downcast::<SharedElement>() {
                found.push(element);
            }
        }
        found
    }

    fn row_of(&self, item: &glib::Object) -> Option<SharedElement> {
        self.rows().into_iter().find(|e| e.is_mapped() && e.key_item().as_ref() == Some(item))
    }

    /// Every row's key is the item its label shows (the template's two bindings agree),
    /// or none on a row that shows nothing.
    fn keys_follow_items(&self) -> bool {
        self.rows().iter().all(|e| {
            let label = e.child().and_downcast::<gtk::Label>().unwrap().label();
            match e.key_item() {
                Some(item) => item.downcast_ref::<gtk::StringObject>().unwrap().string() == label,
                None => !e.is_mapped(),
            }
        })
    }

    fn view(&self) -> Rect {
        bounds(&self.scrolled, &self.layer)
    }

    fn open(&self, position: u32) {
        // (The selection is what the page shows: its element's key follows it.)
        self.selection.set_selected(position);
        let key = SharedKey::item(&self.item(position));
        assert_eq!(self.hero.shared_key(), Some(key.clone()), "bound to the selection");
        self.layer.begin_transition_for([key]);
        self.page.set_visible(true);
        frames(&self.layer, 1);
    }

    fn close(&self) {
        self.layer.begin_transition_for([self.hero.shared_key().unwrap()]);
        self.page.set_visible(false);
        frames(&self.layer, 1);
    }

    fn flight(&self) -> FlightInfo {
        let flights = self.layer.shared_flights();
        assert_eq!(flights.len(), 1, "one flight: {flights:?}");
        flights[0].clone()
    }

    fn landed(&self) {
        wait_for("landed", || self.layer.shared_flights().is_empty());
        frames(&self.layer, 2);
    }

    fn scroll_to(&self, position: u32) {
        self.list.scroll_to(position, gtk::ListScrollFlags::NONE, None);
        frames(&self.layer, 3);
    }
}

fn a_ui_list_opens_and_closes() {
    for mode in [SharedMode::Element, SharedMode::Bounds] {
        let s = UiList::new(mode);
        assert!(s.keys_follow_items());
        let item = s.item(5);
        let row = s.row_of(&item).expect("row 5 is built");
        assert_eq!(row.mode(), mode);
        let row_rect = bounds(&row, &s.layer);
        s.open(5);
        let f = s.flight();
        assert_eq!((f.key.clone(), f.stage, f.bounds), (SharedKey::item(&item), "flying", mode == SharedMode::Bounds));
        assert!(close(f.rect, row_rect, 2.0), "{mode:?}: from the row: {f:?}");
        s.landed();
        let hero_rect = bounds(&s.hero, &s.layer);
        s.close();
        let f = s.flight();
        assert!(close(f.source, hero_rect, 0.5) && close(f.target.unwrap(), row_rect, 0.5), "{mode:?}: back into the row: {f:?}");
        s.landed();
        assert!(!row.is_hidden_in_place() && !s.hero.is_hidden_in_place());
        assert_eq!(s.asked.get(), 0, "nobody asked: the row was there");
        s.window.destroy();
    }
}

fn a_ui_list_scrolled_away() {
    let s = UiList::new(SharedMode::Element);
    let item = s.item(4);
    let row_rect = bounds(&s.row_of(&item).unwrap(), &s.layer);
    s.open(4);
    s.landed();
    // Scrolled far down under the page: the row's widget shows another item now, and
    // its key went with it (the template's binding).
    s.scroll_to(1000);
    assert!(s.row_of(&item).is_none(), "the row has no widget any more");
    assert!(s.keys_follow_items(), "every recycled row has its new item's key");
    assert!(s.rows().iter().all(|e| e.key_item().as_ref() != Some(&item)));
    let scrolled = s.scrolled.vadjustment().value();
    s.close();
    frames(&s.layer, 3);
    let f = s.flight();
    let (view, to) = (s.view(), f.target.expect("somewhere to go"));
    assert!(f.to_place && f.stage == "flying", "over the edge: {f:?}");
    assert!((to.y + to.h - view.y).abs() < 0.5 && (to.h - row_rect.h).abs() < 0.5, "just above the list: {to:?} vs {view:?}");
    s.landed();
    assert_eq!(s.scrolled.vadjustment().value(), scrolled, "nothing was scrolled");
    assert_eq!(s.asked.get(), 1, "the .ui file's handler was asked once");

    // The handler in the .ui file says `Reveal`: scrolled to the row, into it.
    s.answer.set(true);
    s.open(4);
    s.landed();
    s.close();
    wait_for("revealed", || s.row_of(&item).is_some());
    s.landed();
    let row = s.row_of(&item).expect("revealed");
    assert!(s.view().y <= bounds(&row, &s.layer).y + 0.5, "the row shows");
    assert!(s.keys_follow_items());
    s.window.destroy();
}

/// The same key from code: `bind_list_item` in a `GtkSignalListItemFactory`'s `setup`
/// keys each row to its item, through every rebind as the list scrolls.
fn bind_list_item_from_code() {
    let store = gio::ListStore::new::<gtk::StringObject>();
    let items: Vec<gtk::StringObject> = (0..500).map(|n| gtk::StringObject::new(&format!("Row {n}"))).collect();
    store.extend_from_slice(&items);
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
        let element = SharedElement::unkeyed();
        element.set_child(Some(gtk::Label::builder().height_request(36).build()));
        element.bind_list_item(list_item);
        assert_eq!(element.key_item(), None, "nothing shown yet");
        list_item.set_child(Some(&element));
    });
    factory.connect_bind(|_, list_item| {
        let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
        let element = list_item.child().and_downcast::<SharedElement>().unwrap();
        assert_eq!(element.key_item(), list_item.item(), "keyed before the app's bind");
        let text = list_item.item().and_downcast::<gtk::StringObject>().unwrap().string();
        element.child().and_downcast::<gtk::Label>().unwrap().set_label(&text);
    });
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory));
    let scrolled = gtk::ScrolledWindow::builder().child(&list).build();
    let layer = TransitionLayer::new();
    layer.set_child(Some(&scrolled));
    let window = gtk::Window::builder().child(&layer).default_width(300).default_height(400).build();
    window.present();
    wait_for("shown", || list.is_mapped() && list.height() > 100);
    let check = || {
        let mut row = list.first_child();
        let mut n = 0;
        while let Some(r) = row {
            row = r.next_sibling();
            let Some(element) = r.first_child().and_downcast::<SharedElement>() else { continue };
            if !element.is_mapped() {
                continue;
            }
            let label = element.child().and_downcast::<gtk::Label>().unwrap().label();
            let key = element.key_item().and_downcast::<gtk::StringObject>().expect("keyed").string();
            assert_eq!(key, label);
            n += 1;
        }
        assert!(n > 5, "rows: {n}");
    };
    frames(&layer, 2);
    check();
    assert_eq!(layer.n_shared_elements(SharedKey::item(&store.item(3).unwrap())), 1);
    list.scroll_to(400, gtk::ListScrollFlags::NONE, None);
    frames(&layer, 3);
    check();
    assert_eq!(layer.n_shared_elements(SharedKey::item(&store.item(3).unwrap())), 0, "its row shows another item");
    window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the shared element builder tests");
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
    let only = std::env::args().nth(1);
    let tests: [(&str, fn()); 6] = [
        ("every_property_from_a_ui_file", every_property_from_a_ui_file),
        ("no_scrim_from_a_ui_file", no_scrim_from_a_ui_file),
        ("a_window_template", a_window_template),
        ("a_ui_list_opens_and_closes", a_ui_list_opens_and_closes),
        ("a_ui_list_scrolled_away", a_ui_list_scrolled_away),
        ("bind_list_item_from_code", bind_list_item_from_code),
    ];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
