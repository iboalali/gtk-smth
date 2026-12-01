//! `AnimatedLayout` as a widget: measure, properties and `.ui` files, keyboard reordering,
//! removal and hidden children. GTK runs on the main thread, so this test has its own
//! `main` (`harness = false` in Cargo.toml). Without a display it is skipped.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{glib, prelude::*};
use gtk_smth_prototype::animated_layout::{AnimatedLayout, AnimatedLayoutItem, ChildLayout, SizeMode};
use gtk_smth_prototype::layouts::{LayoutKind, PADDING, ROW_HEIGHT, SPACING};

/// A child with a fixed minimum and natural size.
fn block(w: i32, h: i32) -> gtk::Widget {
    gtk::Box::builder().width_request(w).height_request(h).build().upcast()
}

fn span(columns: u32, rows: u32) -> ChildLayout {
    ChildLayout { columns, rows, featured: false }
}

/// Run the main loop until `done` or a timeout.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

fn iterate(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn measure_works_without_a_scrolled_window() {
    let layout = AnimatedLayout::new();
    layout.set_columns(2);
    for _ in 0..3 {
        layout.append(&block(100, 50), span(1, 1));
    }
    // Two cells of the widest child, spacing and padding.
    let min_w = (2.0 * PADDING + 2.0 * 100.0 + SPACING) as i32;
    assert_eq!(layout.measure(gtk::Orientation::Horizontal, -1).0, min_w);
    // Two rows of the default height.
    let two_rows = (2.0 * PADDING + 2.0 * ROW_HEIGHT + SPACING) as i32;
    assert_eq!(layout.measure(gtk::Orientation::Vertical, min_w).0, two_rows);
    // Height-for-width: one column is taller.
    layout.set_columns(1);
    let three_rows = (2.0 * PADDING + 3.0 * ROW_HEIGHT + 2.0 * SPACING) as i32;
    assert_eq!(layout.measure(gtk::Orientation::Vertical, 400).0, three_rows);
    layout.set_columns(2);

    // A child that needs more than a row: rows grow, nothing overlaps.
    let tall = block(80, 260);
    layout.append(&tall, span(1, 1));
    let h = layout.measure(gtk::Orientation::Vertical, min_w).0;
    assert_eq!(h, (2.0 * PADDING + 2.0 * 260.0 + SPACING) as i32);

    // In a vertical box in a window: allocated at least its minimum, and the window
    // can't get narrower than that.
    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    vbox.append(&layout);
    let window = gtk::Window::builder().child(&vbox).default_width(10).default_height(10).build();
    window.present();
    wait_for("allocation", || layout.width() > 0);
    assert!(layout.width() >= min_w, "{} < {min_w}", layout.width());
    assert!(layout.height() >= h);
    let (min, _, _, _) = window.measure(gtk::Orientation::Horizontal, -1);
    assert!(min >= min_w);

    // Hiding a child takes it out of the layout (and of the size).
    tall.set_visible(false);
    assert_eq!(layout.measure(gtk::Orientation::Vertical, min_w).0, two_rows);
    tall.set_visible(true);
    window.destroy();
}

fn builder_and_properties() {
    // Types must be registered before GtkBuilder sees their names.
    AnimatedLayout::static_type();
    AnimatedLayoutItem::static_type();
    let ui = r#"
<interface>
  <object class="ProtoAnimatedLayout" id="layout">
    <property name="layout-kind">masonry</property>
    <property name="columns">3</property>
    <property name="size-mode">clip</property>
    <property name="spring-damping-ratio">1.0</property>
    <property name="spring-stiffness">500</property>
    <child>
      <object class="GtkLabel" id="plain"><property name="label">A</property></object>
    </child>
    <child>
      <object class="ProtoAnimatedLayoutItem" id="wide">
        <property name="column-span">2</property>
        <property name="row-span">2</property>
        <property name="featured">true</property>
        <child>
          <object class="GtkLabel" id="inner"><property name="label">B</property></object>
        </child>
      </object>
    </child>
  </object>
</interface>"#;
    let builder = gtk::Builder::from_string(ui);
    let layout: AnimatedLayout = builder.object("layout").expect("layout");
    assert_eq!(layout.layout_kind(), LayoutKind::Masonry);
    assert_eq!(layout.columns(), 3);
    assert_eq!(layout.size_mode(), SizeMode::Clip);
    assert_eq!(layout.spring_damping_ratio(), 1.0);
    assert_eq!(layout.spring_stiffness(), 500.0);
    let plain: gtk::Label = builder.object("plain").unwrap();
    let wide: AnimatedLayoutItem = builder.object("wide").unwrap();
    let inner: gtk::Label = builder.object("inner").unwrap();
    // A plain widget is wrapped in an item; an item keeps the span from the .ui file.
    assert_eq!(layout.layout_children(), vec![plain.clone().upcast::<gtk::Widget>(), wide.clone().upcast()]);
    assert!(plain.parent().is_some_and(|p| p.is::<AnimatedLayoutItem>()));
    assert_eq!(layout.child_layout(&wide), Some(ChildLayout { columns: 2, rows: 2, featured: true }));
    assert_eq!(layout.item_for(&inner), None, "only the item's child counts, not grandchildren");
    assert_eq!(inner.parent().as_ref(), Some(wide.upcast_ref()));
    assert_eq!(layout.child_layout(&plain), Some(ChildLayout::default()));

    // Notify once per real change.
    let notified = Rc::new(Cell::new(0));
    let n = notified.clone();
    layout.connect_columns_notify(move |_| n.set(n.get() + 1));
    layout.set_columns(4);
    layout.set_columns(4);
    assert_eq!(notified.get(), 1);
    let n = notified.clone();
    wide.connect_column_span_notify(move |_| n.set(n.get() + 1));
    layout.set_child_layout(&wide, ChildLayout { columns: 1, rows: 2, featured: true });
    assert_eq!(notified.get(), 2);

    // Property bindings, e.g. from a spin button's adjustment.
    let adjustment = gtk::Adjustment::new(2.0, 1.0, 6.0, 1.0, 1.0, 0.0);
    adjustment.bind_property("value", &layout, "columns").transform_to(|_, v: f64| Some(v as u32)).sync_create().build();
    assert_eq!(layout.columns(), 2);
    adjustment.set_value(5.0);
    assert_eq!(layout.columns(), 5);
    let kind_from: Rc<RefCell<Vec<LayoutKind>>> = Rc::default();
    let k = kind_from.clone();
    layout.connect_layout_kind_notify(move |l| k.borrow_mut().push(l.layout_kind()));
    layout.set_property("layout-kind", LayoutKind::Featured);
    assert_eq!(*kind_from.borrow(), vec![LayoutKind::Featured]);

    // Accessible roles, like a list: the container a list, every item a list item.
    assert_eq!(layout.accessible_role(), gtk::AccessibleRole::List);
    assert_eq!(wide.accessible_role(), gtk::AccessibleRole::ListItem);
    assert!(wide.is_focusable());
}

fn keyboard_reorder() {
    let layout = AnimatedLayout::new();
    layout.set_columns(3);
    let children: Vec<gtk::Widget> = (0..6).map(|_| block(60, 40)).collect();
    for c in &children {
        layout.append(c, span(1, 1));
    }
    let window = gtk::Window::builder().child(&layout).build();
    window.present();
    wait_for("allocation", || layout.width() > 0);
    let order = |l: &AnimatedLayout| {
        l.layout_children().iter().map(|w| children.iter().position(|c| c == w).unwrap()).collect::<Vec<_>>()
    };
    let item1 = layout.item_for(&children[1]).unwrap();
    item1.grab_focus();
    let focused = |w: &gtk::Window, item: &AnimatedLayoutItem| gtk::prelude::GtkWindowExt::focus(w).as_ref() == Some(item.upcast_ref());
    assert!(focused(&window, &item1));

    // Without a handler the container moves the item itself.
    layout.activate_action("animated-layout.move-right", None).unwrap();
    assert_eq!(order(&layout), [0, 2, 1, 3, 4, 5]);
    // Down: to the slot below (third column, second row).
    layout.activate_action("animated-layout.move-down", None).unwrap();
    assert_eq!(order(&layout), [0, 2, 3, 4, 5, 1]);
    layout.activate_action("animated-layout.move-start", None).unwrap();
    assert_eq!(order(&layout), [1, 0, 2, 3, 4, 5]);
    // GTK's sibling order (focus order) follows.
    let mut siblings = vec![];
    let mut w = layout.first_child();
    while let Some(c) = w {
        siblings.push(c.downcast_ref::<AnimatedLayoutItem>().unwrap().child().unwrap());
        w = c.next_sibling();
    }
    assert_eq!(siblings, layout.layout_children());
    assert!(focused(&window, &item1), "the moved item keeps focus");

    // An app that keeps its own order handles `reorder` and says so.
    let asked = Rc::new(RefCell::new(None));
    let a = asked.clone();
    let id = layout.connect_reorder(move |_, item, position| {
        a.replace(Some((item.clone(), position)));
        true
    });
    layout.activate_action("animated-layout.move-end", None).unwrap();
    assert_eq!(asked.borrow().clone(), Some((item1.clone(), 5)));
    assert_eq!(order(&layout), [1, 0, 2, 3, 4, 5], "handled by the app, so the container didn't move it");
    layout.disconnect(id);

    // Right-to-left: Left moves forward.
    layout.set_direction(gtk::TextDirection::Rtl);
    iterate(50);
    layout.activate_action("animated-layout.move-left", None).unwrap();
    assert_eq!(order(&layout), [0, 1, 2, 3, 4, 5]);
    window.destroy();
}

fn removal_fades_out_and_can_come_back() {
    let layout = AnimatedLayout::new();
    let children: Vec<gtk::Widget> = (0..4).map(|_| block(60, 40)).collect();
    for c in &children {
        layout.append(c, span(1, 1));
    }
    let window = gtk::Window::builder().child(&layout).default_width(600).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && layout.position_of(&children[3]).is_some_and(|p| p.0 > 0.0));
    let animations = layout.settings().is_gtk_enable_animations();

    // Removed like from any stock container: no parent any more, free to go elsewhere.
    layout.remove(&children[1]);
    assert!(children[1].parent().is_none());
    assert_eq!(layout.layout_children().len(), 3);
    assert_eq!(layout.n_fading(), usize::from(animations));

    // Added back while fading: picks up from the ghost.
    layout.insert(&children[1], 1, span(1, 1));
    assert_eq!(layout.n_fading(), 0);
    assert_eq!(layout.layout_children()[1], children[1]);

    // Removed for good, the ghost goes away once it has faded (needs frame callbacks).
    layout.remove(&children[2]);
    let other = gtk::Box::new(gtk::Orientation::Vertical, 0);
    other.append(&children[2]);
    assert_eq!(children[2].parent().as_ref(), Some(other.upcast_ref()));
    wait_for("the ghost to fade", || layout.n_fading() == 0);

    // Focus in a removed item moves to the one taking its place.
    let item3 = layout.item_for(&children[3]).unwrap();
    layout.item_for(&children[1]).unwrap().grab_focus();
    layout.remove(&children[1]);
    assert_eq!(gtk::prelude::GtkWindowExt::focus(&window).as_ref(), Some(item3.upcast_ref()));

    // A hidden child's item leaves the layout, focus and the accessibility tree.
    let focused_item = layout.item_for(&children[3]).unwrap();
    focused_item.grab_focus();
    children[3].set_visible(false);
    iterate(50);
    assert!(!focused_item.is_mapped());
    let focus = gtk::prelude::GtkWindowExt::focus(&window);
    assert!(focus.as_ref() != Some(focused_item.upcast_ref()), "focus stays on a hidden item");
    children[3].set_visible(true);
    iterate(50);
    assert!(focused_item.is_mapped());

    layout.remove_all();
    assert!(layout.layout_children().is_empty());
    assert_eq!(layout.measure(gtk::Orientation::Vertical, 300).0, (2.0 * PADDING) as i32);
    window.destroy();
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the widget tests");
        return;
    }
    let tests: [(&str, fn()); 4] = [
        ("measure_works_without_a_scrolled_window", measure_works_without_a_scrolled_window),
        ("builder_and_properties", builder_and_properties),
        ("keyboard_reorder", keyboard_reorder),
        ("removal_fades_out_and_can_come_back", removal_fades_out_and_can_come_back),
    ];
    for (name, test) in tests {
        test();
        println!("test {name} ... ok");
    }
}
