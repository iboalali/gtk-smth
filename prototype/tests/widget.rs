//! `AnimatedLayout` as a widget: measure, properties and `.ui` files, keyboard reordering,
//! removal and hidden children, selection (clicks, keys, rubber band) and model binding. GTK runs on the main thread, so this test has its own
//! `main` (`harness = false` in Cargo.toml). Without a display it is skipped.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, prelude::*};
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

/// A window with `n` 60×40 children in 3 columns, settled. Returns the window, the layout
/// and the children.
fn grid_window(n: usize) -> (gtk::Window, AnimatedLayout, Vec<gtk::Widget>) {
    let layout = AnimatedLayout::new();
    layout.set_columns(3);
    let children: Vec<gtk::Widget> = (0..n).map(|_| block(60, 40)).collect();
    for c in &children {
        layout.append(c, span(1, 1));
    }
    let window = gtk::Window::builder().child(&layout).default_width(500).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    (window, layout, children)
}

/// The centre of a child where it is drawn now.
fn center(layout: &AnimatedLayout, child: &gtk::Widget) -> (f64, f64) {
    let (x, y) = layout.position_of(child).unwrap();
    let item = layout.item_for(child).unwrap();
    (x + item.width() as f64 / 2.0, y + item.height() as f64 / 2.0)
}

/// Indices (into `children`) of the selected children.
fn selected(layout: &AnimatedLayout, children: &[gtk::Widget]) -> Vec<usize> {
    let mut v: Vec<usize> = layout
        .selected_children()
        .iter()
        .map(|i| children.iter().position(|c| Some(c) == i.child().as_ref()).unwrap())
        .collect();
    v.sort();
    v
}

fn counter(layout: &AnimatedLayout, signal: &str) -> Rc<Cell<u32>> {
    let n = Rc::new(Cell::new(0));
    let c = n.clone();
    layout.connect_closure(signal, false, glib::closure_local!(move |_: &AnimatedLayout| c.set(c.get() + 1)));
    n
}

fn move_cursor(layout: &AnimatedLayout, step: gtk::MovementStep, count: i32, extend: bool, modify: bool) -> bool {
    layout.emit_by_name::<bool>("move-cursor", &[&step, &count, &extend, &modify])
}

const NONE: gdk::ModifierType = gdk::ModifierType::empty();
const CTRL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;
const SHIFT: gdk::ModifierType = gdk::ModifierType::SHIFT_MASK;

fn selection_like_flowbox() {
    let (window, layout, children) = grid_window(6);
    assert_eq!(layout.selection_mode(), gtk::SelectionMode::Single);
    assert!(layout.activate_on_single_click());
    let changed = counter(&layout, "selected-children-changed");
    let activated: Rc<RefCell<Vec<usize>>> = Rc::default();
    let (a, c) = (activated.clone(), children.clone());
    layout.connect_child_activated(move |_, item| a.borrow_mut().push(c.iter().position(|w| Some(w) == item.child().as_ref()).unwrap()));
    let click = |n: usize, mods| {
        let (x, y) = center(&layout, &children[n]);
        layout.script_click(x, y, 1, mods);
    };

    // Single mode, single-click activation: a click selects, activates and focuses.
    click(1, NONE);
    assert_eq!(selected(&layout, &children), [1]);
    assert_eq!(*activated.borrow(), [1]);
    assert_eq!(changed.get(), 1);
    let item1 = layout.item_for(&children[1]).unwrap();
    assert!(item1.is_selected() && item1.state_flags().contains(gtk::StateFlags::SELECTED));
    assert_eq!(gtk::prelude::GtkWindowExt::focus(&window).as_ref(), Some(item1.upcast_ref()));
    click(4, NONE);
    assert_eq!(selected(&layout, &children), [4]);
    assert!(!item1.is_selected() && !item1.state_flags().contains(gtk::StateFlags::SELECTED));
    // Clicking a selected child again keeps it (and activates again), as in GtkFlowBox.
    click(4, NONE);
    assert_eq!(selected(&layout, &children), [4]);
    assert_eq!(*activated.borrow(), [1, 4, 4]);

    // Multiple mode with double-click activation (like a file manager).
    layout.set_activate_on_single_click(false);
    layout.set_selection_mode(gtk::SelectionMode::Multiple);
    assert_eq!(selected(&layout, &children), [4], "single to multiple keeps it; GtkFlowBox clears only from multiple or to none");
    click(0, NONE);
    click(2, CTRL);
    assert_eq!(selected(&layout, &children), [0, 2]);
    click(4, SHIFT);
    assert_eq!(selected(&layout, &children), [0, 1, 2, 3, 4], "Shift extends from the last plain click");
    click(2, CTRL);
    assert_eq!(selected(&layout, &children), [0, 1, 3, 4]);
    click(5, NONE);
    assert_eq!(selected(&layout, &children), [5]);
    assert_eq!(activated.borrow().len(), 3, "no activation from single clicks");
    let (x, y) = center(&layout, &children[3]);
    layout.script_click(x, y, 1, NONE);
    layout.script_click(x, y, 2, NONE);
    assert_eq!(activated.borrow().last(), Some(&3), "a double click activates");

    // Keyboard, like GtkFlowBox: arrows move and select, Shift extends, Ctrl only moves.
    layout.unselect_all();
    layout.item_for(&children[0]).unwrap().grab_focus();
    assert!(move_cursor(&layout, gtk::MovementStep::VisualPositions, 1, false, false));
    assert_eq!(selected(&layout, &children), [1]);
    assert!(move_cursor(&layout, gtk::MovementStep::DisplayLines, 1, true, false));
    assert_eq!(selected(&layout, &children), [1, 2, 3, 4], "Shift+Down extends to the child below, in child order");
    assert!(move_cursor(&layout, gtk::MovementStep::VisualPositions, 1, false, true));
    assert_eq!(selected(&layout, &children), [1, 2, 3, 4], "Ctrl moves the cursor only");
    let item5 = layout.item_for(&children[5]).unwrap();
    assert_eq!(gtk::prelude::GtkWindowExt::focus(&window).as_ref(), Some(item5.upcast_ref()));
    layout.emit_by_name::<()>("toggle-cursor-child", &[]);
    assert_eq!(selected(&layout, &children), [1, 2, 3, 4, 5], "Ctrl+Space toggles the cursor child");
    layout.emit_by_name::<()>("toggle-cursor-child", &[]);
    assert_eq!(selected(&layout, &children), [1, 2, 3, 4]);
    assert!(move_cursor(&layout, gtk::MovementStep::BufferEnds, -1, false, false));
    assert_eq!(selected(&layout, &children), [0], "Home");
    // At the edge the move fails: `keynav-failed` (by default an error bell), nothing changes.
    move_cursor(&layout, gtk::MovementStep::DisplayLines, -1, false, false);
    assert_eq!(selected(&layout, &children), [0]);

    // Ctrl+A skips hidden children, Shift+Ctrl+A clears.
    children[2].set_visible(false);
    layout.emit_by_name::<()>("select-all", &[]);
    assert_eq!(selected(&layout, &children), [0, 1, 3, 4, 5]);
    // Keyboard steps skip hidden children too.
    layout.item_for(&children[1]).unwrap().grab_focus();
    move_cursor(&layout, gtk::MovementStep::VisualPositions, 1, false, false);
    assert_eq!(selected(&layout, &children), [3]);
    children[2].set_visible(true);
    layout.emit_by_name::<()>("unselect-all", &[]);
    assert!(layout.selected_children().is_empty());

    // Selection belongs to the item: it survives moves and keyboard reordering.
    layout.select_child(&children[1]);
    layout.select_child(&children[4]);
    layout.move_to(&children[1], 5);
    layout.set_order([&children[4], &children[0]]);
    layout.item_for(&children[4]).unwrap().grab_focus();
    layout.activate_action("animated-layout.move-end", None).unwrap();
    assert_eq!(selected(&layout, &children), [1, 4]);
    // Right to left: Left moves forward, the selection follows the cursor.
    layout.set_direction(gtk::TextDirection::Rtl);
    iterate(50);
    layout.item_for(&layout.layout_children()[0]).unwrap().grab_focus();
    move_cursor(&layout, gtk::MovementStep::VisualPositions, -1, false, false);
    assert_eq!(layout.selected_children(), [layout.item_for(&layout.layout_children()[1]).unwrap()]);
    layout.set_direction(gtk::TextDirection::Ltr);

    // A removed child leaves the selection (and says so); put back, it starts unselected.
    layout.select_all();
    let before = changed.get();
    layout.remove(&children[3]);
    assert_eq!(changed.get(), before + 1);
    assert!(!selected(&layout, &children).contains(&3));
    layout.insert(&children[3], 3, span(1, 1));
    assert!(!layout.item_for(&children[3]).unwrap().is_selected());

    // Browse always keeps one; none clears and ignores clicks.
    layout.set_selection_mode(gtk::SelectionMode::Browse);
    assert!(layout.selected_children().is_empty(), "from multiple the selection is cleared");
    click(2, NONE);
    layout.unselect_all();
    assert_eq!(selected(&layout, &children), [2]);
    layout.set_selection_mode(gtk::SelectionMode::None);
    assert!(layout.selected_children().is_empty());
    click(1, NONE);
    assert!(layout.selected_children().is_empty());
    window.destroy();
}

fn rubberband() {
    let (window, layout, children) = grid_window(9);
    layout.set_selection_mode(gtk::SelectionMode::Multiple);
    let changed = counter(&layout, "selected-children-changed");
    let pos = |n: usize| center(&layout, &children[n]);

    // From the padding above child 0 to the middle of child 4: 0, 1, 3, 4.
    layout.script_rubberband_begin((PADDING / 2.0, PADDING / 2.0), NONE);
    layout.script_rubberband_to(pos(4));
    iterate(30);
    let band = layout.first_child().into_iter().chain(std::iter::successors(layout.first_child(), |w| w.next_sibling())).find(|w| w.css_name() == "rubberband");
    assert!(band.as_ref().is_some_and(|b| b.width() > 0 && b.height() > 0), "the band is a `rubberband` CSS node");
    let active: Vec<usize> = (0..9).filter(|&n| layout.item_for(&children[n]).unwrap().state_flags().contains(gtk::StateFlags::ACTIVE)).collect();
    assert_eq!(active, [0, 1, 3, 4], "what the band would select is :active while it is dragged");
    layout.script_rubberband_end(true);
    assert_eq!(selected(&layout, &children), [0, 1, 3, 4]);
    assert_eq!(changed.get(), 1);
    assert!(!layout.item_for(&children[0]).unwrap().state_flags().contains(gtk::StateFlags::ACTIVE));
    iterate(30);
    assert!(!std::iter::successors(layout.first_child(), |w| w.next_sibling()).any(|w| w.css_name() == "rubberband"));

    // Shift adds, Ctrl toggles, no modifier replaces.
    layout.script_rubberband_begin(pos(8), SHIFT);
    layout.script_rubberband_to(pos(7));
    let active: Vec<usize> = (0..9).filter(|&n| layout.item_for(&children[n]).unwrap().state_flags().contains(gtk::StateFlags::ACTIVE)).collect();
    assert_eq!(active, [0, 1, 3, 4, 7, 8], "with Shift the preview keeps the selection");
    layout.script_rubberband_end(true);
    assert_eq!(selected(&layout, &children), [0, 1, 3, 4, 7, 8]);
    layout.script_rubberband_begin(pos(1), CTRL);
    layout.script_rubberband_to(pos(2));
    layout.script_rubberband_end(true);
    assert_eq!(selected(&layout, &children), [0, 2, 3, 4, 7, 8]);
    // Cancelled (Escape): nothing changes.
    layout.script_rubberband_begin(pos(5), NONE);
    layout.script_rubberband_to(pos(6));
    layout.script_rubberband_end(false);
    assert_eq!(selected(&layout, &children), [0, 2, 3, 4, 7, 8]);
    layout.script_rubberband_begin(pos(5), NONE);
    layout.script_rubberband_to(pos(5));
    layout.script_rubberband_end(true);
    assert_eq!(selected(&layout, &children), [5]);

    // By area, where the children are drawn: in right to left the first child is on the
    // right.
    layout.set_direction(gtk::TextDirection::Rtl);
    wait_for("the mirrored layout", || layout.position_of(&children[0]).is_some_and(|p| p.0 > layout.width() as f64 / 2.0));
    wait_for("the mirror animation", || !layout.is_animating());
    let w = layout.width() as f64;
    layout.script_rubberband_begin((w - PADDING / 2.0, PADDING / 2.0), NONE);
    layout.script_rubberband_to(pos(0));
    layout.script_rubberband_end(true);
    assert_eq!(selected(&layout, &children), [0]);
    layout.set_direction(gtk::TextDirection::Ltr);

    // Only in multiple mode.
    layout.set_selection_mode(gtk::SelectionMode::Single);
    layout.script_rubberband_begin(pos(0), NONE);
    assert!(layout.rubberband_rect().is_none());
    window.destroy();
}

/// Model items: a `GObject` with a name, so moves can be told from new widgets.
fn names(layout: &AnimatedLayout) -> Vec<String> {
    layout.layout_children().iter().map(|w| w.downcast_ref::<gtk::Label>().unwrap().label().to_string()).collect()
}

fn store_of(names: &[&str]) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::StringObject>();
    for n in names {
        store.append(&gtk::StringObject::new(n));
    }
    store
}

fn model_binding() {
    let layout = AnimatedLayout::new();
    layout.set_columns(3);
    layout.set_selection_mode(gtk::SelectionMode::Multiple);
    let store = store_of(&["a", "b", "c", "d", "e"]);
    let created = Rc::new(Cell::new(0));
    let c = created.clone();
    layout.bind_model(Some(&store), move |object| {
        c.set(c.get() + 1);
        let s = object.downcast_ref::<gtk::StringObject>().unwrap().string();
        gtk::Label::builder().label(s.as_str()).width_request(60).height_request(40).build().upcast()
    });
    let window = gtk::Window::builder().child(&layout).default_width(500).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    assert_eq!(names(&layout), ["a", "b", "c", "d", "e"]);
    assert_eq!(created.get(), 5);
    assert_eq!(layout.model().as_ref(), Some(store.upcast_ref::<gio::ListModel>()));
    let label = |name: &str| layout.layout_children().into_iter().find(|w| w.downcast_ref::<gtk::Label>().unwrap().label() == name).unwrap();
    let animations = layout.settings().is_gtk_enable_animations();

    // Insert and remove follow the model; a removal fades out.
    store.insert(1, &gtk::StringObject::new("x"));
    assert_eq!(names(&layout), ["a", "x", "b", "c", "d", "e"]);
    iterate(50);
    store.remove(1);
    assert_eq!(names(&layout), ["a", "b", "c", "d", "e"]);
    assert_eq!(layout.n_fading(), usize::from(animations));
    wait_for("the fade", || layout.n_fading() == 0);
    let created_before = created.get();

    // One items-changed that takes items out and puts them back is a move: same widgets,
    // no fading, selection and focus kept.
    let (b, d) = (label("b"), label("d"));
    layout.select_child(&b);
    layout.select_child(&d);
    layout.item_for(&d).unwrap().grab_focus();
    let changed = counter(&layout, "selected-children-changed");
    let reversed: Vec<glib::Object> = (0..5).rev().map(|n| store.item(n).unwrap()).collect();
    store.splice(0, 5, &reversed);
    assert_eq!(names(&layout), ["e", "d", "c", "b", "a"]);
    assert_eq!(created.get(), created_before, "moved, not re-created");
    assert_eq!(layout.n_fading(), 0);
    assert_eq!(label("b"), b);
    assert!(layout.item_for(&b).unwrap().is_selected() && layout.item_for(&d).unwrap().is_selected());
    assert_eq!(changed.get(), 0, "a move doesn't change the selection");
    assert_eq!(gtk::prelude::GtkWindowExt::focus(&window).as_ref(), Some(layout.item_for(&d).unwrap().upcast_ref()));

    // GListStore has no move: remove and insert in the same turn also move.
    let object = store.item(1).unwrap();
    store.remove(1);
    store.insert(4, &object);
    assert_eq!(names(&layout), ["e", "c", "b", "a", "d"]);
    assert_eq!(label("d"), d, "the same widget");
    assert_eq!(created.get(), created_before);
    assert!(layout.item_for(&d).unwrap().is_selected(), "keeps its selection");
    assert_eq!(gtk::prelude::GtkWindowExt::focus(&window).as_ref(), Some(layout.item_for(&d).unwrap().upcast_ref()), "and focus");
    iterate(20);
    assert_eq!(layout.n_fading(), 0, "its picture stopped fading");

    // Removed for good: left the selection, a later insert of the same item is new.
    let object = store.item(2).unwrap();
    store.remove(2);
    assert!(!names(&layout).contains(&"b".to_string()));
    iterate(20);
    store.append(&object);
    assert_eq!(created.get(), created_before + 1);
    assert!(!layout.item_for(&label("b")).unwrap().is_selected());

    // Keyboard reordering with a bound GListStore and no handler: the store is changed.
    layout.item_for(&label("e")).unwrap().grab_focus();
    layout.activate_action("animated-layout.move-right", None).unwrap();
    let in_store: Vec<String> = (0..store.n_items()).map(|n| store.item(n).and_downcast::<gtk::StringObject>().unwrap().string().to_string()).collect();
    assert_eq!(in_store, ["c", "e", "a", "d", "b"]);
    assert_eq!(names(&layout), in_store);
    // An app's drag goes the same way.
    assert!(layout.request_reorder(&label("b"), 0));
    assert_eq!(names(&layout), ["b", "c", "e", "a", "d"]);
    // A handler can take it instead (and update the model itself).
    let id = layout.connect_reorder(|_, _, _| true);
    assert!(layout.request_reorder(&label("b"), 3));
    assert_eq!(names(&layout), ["b", "c", "e", "a", "d"]);
    layout.disconnect(id);

    // While bound, the container's own mutators leave the children alone.
    layout.remove_all();
    assert_eq!(layout.layout_children().len(), 5);

    // A model that isn't a GListStore: nobody moves it unless the app does.
    let list = gtk::StringList::new(&["p", "q", "r"]);
    layout.bind_model(Some(&list), |object| {
        let s = object.downcast_ref::<gtk::StringObject>().unwrap().string();
        gtk::Label::new(Some(s.as_str())).upcast()
    });
    assert_eq!(names(&layout), ["p", "q", "r"]);
    assert!(!layout.request_reorder(&label("p"), 2));
    assert_eq!(names(&layout), ["p", "q", "r"]);
    list.splice(0, 3, &["r", "q", "p"]);
    assert_eq!(names(&layout), ["r", "q", "p"], "new string objects: new widgets");

    layout.unbind_model();
    assert!(layout.layout_children().is_empty());
    assert!(layout.model().is_none());
    window.destroy();
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the widget tests");
        return;
    }
    let tests: [(&str, fn()); 7] = [
        ("measure_works_without_a_scrolled_window", measure_works_without_a_scrolled_window),
        ("builder_and_properties", builder_and_properties),
        ("keyboard_reorder", keyboard_reorder),
        ("removal_fades_out_and_can_come_back", removal_fades_out_and_can_come_back),
        ("selection_like_flowbox", selection_like_flowbox),
        ("rubberband", rubberband),
        ("model_binding", model_binding),
    ];
    for (name, test) in tests {
        test();
        println!("test {name} ... ok");
    }
}
