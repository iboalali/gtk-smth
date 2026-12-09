//! `AnimatedContainer` as a widget: measure, properties and `.ui` files, keyboard reordering,
//! removal and hidden children, selection (clicks, keys, rubber band), model binding,
//! filter and sort functions, the GtkFlowBox layout properties and drag to reorder. GTK
//! runs on the main thread, so this test has its own
//! `main` (`harness = false` in Cargo.toml). Without a display it is skipped.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, prelude::*};
use gtk_smth::__private::{PADDING, ROW_HEIGHT, SPACING};
use gtk_smth::prelude::*;
use gtk_smth::{
    AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ChildLayout, FeaturedLayout, FlowLayout, GridLayout, ListLayout,
    MasonryLayout, PaneLayout, SizeMode, TileLayout, TileLayoutKind,
};

/// The container's tile layout (the default is a `GridLayout`).
fn tiles(layout: &AnimatedContainer) -> TileLayout {
    layout.layout().downcast().expect("a tile layout")
}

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

fn measure_works_without_a_scrolled_window() {
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(2);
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
    tiles(&layout).set_columns(1);
    let three_rows = (2.0 * PADDING + 3.0 * ROW_HEIGHT + 2.0 * SPACING) as i32;
    assert_eq!(layout.measure(gtk::Orientation::Vertical, 400).0, three_rows);
    tiles(&layout).set_columns(2);

    // A child that needs more than a row: every row grows (Grid is homogeneous whatever
    // the property says). The padding is CSS, and measure includes it.
    let tall = block(80, 260);
    layout.append(&tall, span(1, 1));
    let h = layout.measure(gtk::Orientation::Vertical, min_w).0;
    assert_eq!(h, (2.0 * PADDING + 2.0 * 260.0 + SPACING) as i32);
    tiles(&layout).set_homogeneous(true);
    assert_eq!(layout.measure(gtk::Orientation::Vertical, min_w).0, h);
    tiles(&layout).set_homogeneous(false);

    // In a vertical box in a window: allocated at least its minimum, and the window
    // can't get narrower than that.
    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    vbox.append(&layout);
    let window = gtk::Window::builder().child(&vbox).default_width(10).default_height(10).build();
    window.present();
    wait_for("allocation", || layout.width() > 0);
    // `width()` is the content box: the CSS padding is around it.
    let pad = 2 * PADDING as i32;
    assert!(layout.width() + pad >= min_w, "{} < {min_w}", layout.width() + pad);
    assert!(layout.height() + pad >= h);
    let (min, _, _, _) = window.measure(gtk::Orientation::Horizontal, -1);
    assert!(min >= min_w);
    // Children are placed inside the padding.
    let first = layout.layout_children()[0].clone();
    assert_eq!(layout.position_of(&first), Some((0.0, 0.0)));
    let bounds = layout.compute_bounds(&layout).unwrap();
    assert_eq!((bounds.x(), bounds.y()), (-PADDING as f32, -PADDING as f32), "the border box starts before the padding");

    // Hiding a child takes it out of the layout (and of the size).
    tall.set_visible(false);
    assert_eq!(layout.measure(gtk::Orientation::Vertical, min_w).0, two_rows);
    tall.set_visible(true);
    window.destroy();
}

fn builder_and_properties() {
    // Types must be registered before GtkBuilder sees their names.
    AnimatedContainer::static_type();
    AnimatedContainerItem::static_type();
    MasonryLayout::static_type();
    let ui = r#"
<interface>
  <object class="SmthAnimatedContainer" id="layout">
    <property name="layout">
      <object class="SmthMasonryLayout" id="masonry">
        <property name="columns">3</property>
      </object>
    </property>
    <property name="size-mode">clip</property>
    <property name="spring-damping-ratio">1.0</property>
    <property name="spring-stiffness">500</property>
    <child>
      <object class="GtkLabel" id="plain"><property name="label">A</property></object>
    </child>
    <child>
      <object class="SmthAnimatedContainerItem" id="wide">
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
    let layout: AnimatedContainer = builder.object("layout").expect("layout");
    let masonry: MasonryLayout = builder.object("masonry").expect("masonry");
    assert_eq!(layout.layout(), masonry.clone().upcast::<AnimatedLayoutManager>());
    assert_eq!(tiles(&layout).kind(), TileLayoutKind::Masonry);
    assert_eq!(masonry.columns(), 3);
    assert_eq!(layout.size_mode(), SizeMode::Clip);
    assert_eq!(layout.spring_damping_ratio(), 1.0);
    assert_eq!(layout.spring_stiffness(), 500.0);
    let plain: gtk::Label = builder.object("plain").unwrap();
    let wide: AnimatedContainerItem = builder.object("wide").unwrap();
    let inner: gtk::Label = builder.object("inner").unwrap();
    // A plain widget is wrapped in an item; an item keeps the span from the .ui file.
    assert_eq!(layout.layout_children(), vec![plain.clone().upcast::<gtk::Widget>(), wide.clone().upcast()]);
    assert!(plain.parent().is_some_and(|p| p.is::<AnimatedContainerItem>()));
    assert_eq!(layout.child_layout(&wide), Some(ChildLayout { columns: 2, rows: 2, featured: true }));
    assert_eq!(layout.item_for(&inner), None, "only the item's child counts, not grandchildren");
    assert_eq!(inner.parent().as_ref(), Some(wide.upcast_ref()));
    assert_eq!(layout.child_layout(&plain), Some(ChildLayout::default()));

    // Notify once per real change.
    let notified = Rc::new(Cell::new(0));
    let n = notified.clone();
    masonry.connect_columns_notify(move |_| n.set(n.get() + 1));
    tiles(&layout).set_columns(4);
    tiles(&layout).set_columns(4);
    assert_eq!(notified.get(), 1);
    let n = notified.clone();
    wide.connect_column_span_notify(move |_| n.set(n.get() + 1));
    layout.set_child_layout(&wide, ChildLayout { columns: 1, rows: 2, featured: true });
    assert_eq!(notified.get(), 2);

    // Property bindings, e.g. from a spin button's adjustment.
    let adjustment = gtk::Adjustment::new(2.0, 1.0, 6.0, 1.0, 1.0, 0.0);
    adjustment.bind_property("value", &masonry, "columns").transform_to(|_, v: f64| Some(v as u32)).sync_create().build();
    assert_eq!(masonry.columns(), 2);
    adjustment.set_value(5.0);
    assert_eq!(masonry.columns(), 5);
    // Another layout object: `notify::layout`, once.
    let kind_from: Rc<RefCell<Vec<TileLayoutKind>>> = Rc::default();
    let k = kind_from.clone();
    layout.connect_layout_notify(move |l| k.borrow_mut().push(tiles(l).kind()));
    let featured = FeaturedLayout::new();
    layout.set_property("layout", &featured);
    layout.set_layout(featured.upcast_ref::<AnimatedLayoutManager>()); // the same one again: no notify
    assert_eq!(*kind_from.borrow(), vec![TileLayoutKind::Featured]);

    // Accessible roles, like a list: the container a list, every item a list item.
    assert_eq!(layout.accessible_role(), gtk::AccessibleRole::List);
    assert_eq!(wide.accessible_role(), gtk::AccessibleRole::ListItem);
    assert!(wide.is_focusable());
}

fn keyboard_reorder() {
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(3);
    let children: Vec<gtk::Widget> = (0..6).map(|_| block(60, 40)).collect();
    for c in &children {
        layout.append(c, span(1, 1));
    }
    let window = gtk::Window::builder().child(&layout).build();
    window.present();
    wait_for("allocation", || layout.width() > 0);
    let order = |l: &AnimatedContainer| {
        l.layout_children().iter().map(|w| children.iter().position(|c| c == w).unwrap()).collect::<Vec<_>>()
    };
    let item1 = layout.item_for(&children[1]).unwrap();
    item1.grab_focus();
    let focused = |w: &gtk::Window, item: &AnimatedContainerItem| gtk::prelude::GtkWindowExt::focus(w).as_ref() == Some(item.upcast_ref());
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
        siblings.push(c.downcast_ref::<AnimatedContainerItem>().unwrap().child().unwrap());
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
    frames(&layout, 2);
    layout.activate_action("animated-layout.move-left", None).unwrap();
    assert_eq!(order(&layout), [0, 1, 2, 3, 4, 5]);
    window.destroy();
}

fn removal_fades_out_and_can_come_back() {
    let layout = AnimatedContainer::new();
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
    frames(&layout, 2);
    assert!(!focused_item.is_mapped());
    let focus = gtk::prelude::GtkWindowExt::focus(&window);
    assert!(focus.as_ref() != Some(focused_item.upcast_ref()), "focus stays on a hidden item");
    children[3].set_visible(true);
    frames(&layout, 2);
    assert!(focused_item.is_mapped());

    layout.remove_all();
    assert!(layout.layout_children().is_empty());
    assert_eq!(layout.measure(gtk::Orientation::Vertical, 300).0, (2.0 * PADDING) as i32, "just the CSS padding");
    window.destroy();
}

/// A window with `n` 60×40 children in 3 columns, settled. Returns the window, the layout
/// and the children.
fn grid_window(n: usize) -> (gtk::Window, AnimatedContainer, Vec<gtk::Widget>) {
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(3);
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
fn center(layout: &AnimatedContainer, child: &gtk::Widget) -> (f64, f64) {
    let (x, y) = layout.position_of(child).unwrap();
    let item = layout.item_for(child).unwrap();
    (x + item.width() as f64 / 2.0, y + item.height() as f64 / 2.0)
}

/// Indices (into `children`) of the selected children.
fn selected(layout: &AnimatedContainer, children: &[gtk::Widget]) -> Vec<usize> {
    let mut v: Vec<usize> = layout
        .selected_children()
        .iter()
        .map(|i| children.iter().position(|c| Some(c) == i.child().as_ref()).unwrap())
        .collect();
    v.sort();
    v
}

fn counter(layout: &AnimatedContainer, signal: &str) -> Rc<Cell<u32>> {
    let n = Rc::new(Cell::new(0));
    let c = n.clone();
    layout.connect_closure(signal, false, glib::closure_local!(move |_: &AnimatedContainer| c.set(c.get() + 1)));
    n
}

fn move_cursor(layout: &AnimatedContainer, step: gtk::MovementStep, count: i32, extend: bool, modify: bool) -> bool {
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
    frames(&layout, 2);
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
    // From the padding (outside the content box, so negative).
    layout.script_rubberband_begin((-PADDING / 2.0, -PADDING / 2.0), NONE);
    layout.script_rubberband_to(pos(4));
    frames(&layout, 2);
    let band = layout.first_child().into_iter().chain(std::iter::successors(layout.first_child(), |w| w.next_sibling())).find(|w| w.css_name() == "rubberband");
    assert!(band.as_ref().is_some_and(|b| b.width() > 0 && b.height() > 0), "the band is a `rubberband` CSS node");
    let active: Vec<usize> = (0..9).filter(|&n| layout.item_for(&children[n]).unwrap().state_flags().contains(gtk::StateFlags::ACTIVE)).collect();
    assert_eq!(active, [0, 1, 3, 4], "what the band would select is :active while it is dragged");
    layout.script_rubberband_end(true);
    assert_eq!(selected(&layout, &children), [0, 1, 3, 4]);
    assert_eq!(changed.get(), 1);
    assert!(!layout.item_for(&children[0]).unwrap().state_flags().contains(gtk::StateFlags::ACTIVE));
    frames(&layout, 2);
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
    layout.script_rubberband_begin((w + PADDING / 2.0, -PADDING / 2.0), NONE);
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
fn names(layout: &AnimatedContainer) -> Vec<String> {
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
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(3);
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
    frames(&layout, 2);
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
    frames(&layout, 2);
    assert_eq!(layout.n_fading(), 0, "its picture stopped fading");

    // Removed for good: left the selection, a later insert of the same item is new.
    let object = store.item(2).unwrap();
    store.remove(2);
    assert!(!names(&layout).contains(&"b".to_string()));
    frames(&layout, 2);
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

/// Labels named after their index, 60×40, in a 3-column window; settled.
fn named_window(names: &[&str]) -> (gtk::Window, AnimatedContainer) {
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(3);
    for n in names {
        layout.append(&gtk::Label::builder().label(*n).width_request(60).height_request(40).build(), span(1, 1));
    }
    let window = gtk::Window::builder().child(&layout).default_width(500).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    (window, layout)
}

fn label_of(item: &AnimatedContainerItem) -> String {
    item.child().and_downcast::<gtk::Label>().unwrap().label().to_string()
}

/// The names of the children that are laid out, in order.
fn shown(layout: &AnimatedContainer) -> Vec<String> {
    layout.layout_children_items().iter().filter(|i| !i.is_filtered_out() && i.is_child_visible()).map(label_of).collect()
}

fn filter_and_sort() {
    let (window, layout) = named_window(&["a", "b", "c", "d", "e", "f"]);
    layout.set_selection_mode(gtk::SelectionMode::Multiple);
    let label = |name: &str| layout.layout_children_items().into_iter().find(|i| label_of(i) == name).unwrap();
    let animations = layout.settings().is_gtk_enable_animations();
    let h_all = layout.measure(gtk::Orientation::Vertical, 300).0;

    // Filter: the others close the gap; those filtered out fade away (a picture of each).
    layout.select_child(&label("b"));
    label("b").grab_focus();
    let hide: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(vec!["b", "d", "f"]));
    let h = hide.clone();
    layout.set_filter_func(move |item| !h.borrow().contains(&label_of(item).as_str()));
    assert_eq!(shown(&layout), ["a", "c", "e"]);
    assert_eq!(layout.n_fading(), if animations { 3 } else { 0 });
    // The layout pass that follows sees them hidden: still one picture each.
    painted(&layout);
    assert_eq!(layout.n_fading(), if animations { 3 } else { 0 }, "no second picture");
    assert!(layout.measure(gtk::Orientation::Vertical, 300).0 < h_all, "one row fewer");
    // As in GtkFlowBox, a filtered-out child keeps its selection...
    assert!(label("b").is_selected());
    assert_eq!(layout.selected_children().len(), 1);
    // ...but keyboard focus moves on to the next shown child, as on removal.
    assert_eq!(gtk::prelude::GtkWindowExt::focus(&window).as_ref(), Some(label("c").upcast_ref()));
    // Keyboard navigation, select-all and the rubber band skip filtered-out children.
    layout.unselect_all();
    layout.select_all();
    let mut selected: Vec<String> = layout.selected_children().iter().map(label_of).collect();
    selected.sort();
    assert_eq!(selected, ["a", "c", "e"]);
    layout.unselect_all();
    label("a").grab_focus();
    move_cursor(&layout, gtk::MovementStep::VisualPositions, 1, false, false);
    assert_eq!(layout.selected_children(), [label("c")]);
    // Keyboard reordering steps over them (to the next shown child's index).
    label("a").grab_focus();
    layout.activate_action("animated-layout.move-right", None).unwrap();
    let order: Vec<String> = layout.layout_children_items().iter().map(label_of).collect();
    assert_eq!(order, ["b", "c", "a", "d", "e", "f"], "a takes c's index: shown, a moved past c");
    assert_eq!(shown(&layout), ["c", "a", "e"]);
    wait_for("the fade", || layout.n_fading() == 0);

    // A new child is filtered when it is added.
    hide.borrow_mut().push("b2");
    layout.append(&gtk::Label::builder().label("b2").width_request(60).height_request(40).build(), span(1, 1));
    assert!(label("b2").is_filtered_out());
    // `changed()` filters one item again; `invalidate_filter` all of them.
    hide.borrow_mut().retain(|n| *n != "d");
    label("d").changed();
    assert!(shown(&layout).contains(&"d".to_string()));
    frames(&layout, 2);
    // Filtered back in while still fading: it turns around (the picture is picked up).
    hide.borrow_mut().push("d");
    layout.invalidate_filter();
    assert_eq!(layout.n_fading(), usize::from(animations));
    hide.borrow_mut().retain(|n| *n != "d");
    layout.invalidate_filter();
    frames(&layout, 2);
    assert_eq!(layout.n_fading(), 0, "the picture became the child again");
    layout.unset_filter_func();
    assert_eq!(shown(&layout).len(), 7);

    // Sort: every child moves to its place; GTK's sibling order follows.
    layout.set_sort_func(|a, b| label_of(b).cmp(&label_of(a)));
    let order: Vec<String> = layout.layout_children_items().iter().map(label_of).collect();
    assert_eq!(order, ["f", "e", "d", "c", "b2", "b", "a"]);
    let siblings: Vec<String> = std::iter::successors(layout.first_child(), |w| w.next_sibling())
        .filter_map(|w| w.downcast::<AnimatedContainerItem>().ok())
        .map(|i| label_of(&i))
        .collect();
    assert_eq!(siblings, order);
    assert!(layout.is_animating());
    // Added children go where they sort, whatever position is asked for.
    layout.insert(&gtk::Label::new(Some("cc")), 0, span(1, 1));
    assert_eq!(layout.layout_children_items()[3..5].iter().map(label_of).collect::<Vec<_>>(), ["cc", "c"]);
    // Moves don't fight the sort; keyboard reordering is refused (no handler takes it).
    layout.move_to(&label("a"), 0);
    assert_eq!(label_of(&layout.layout_children_items()[0]), "f");
    label("e").grab_focus();
    layout.activate_action("animated-layout.move-left", None).unwrap();
    assert_eq!(label_of(&layout.layout_children_items()[1]), "e");
    // A handler can take it by changing what the sort compares: a rank on the side.
    let rank: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(layout.layout_children_items().iter().map(label_of).collect()));
    let r = rank.clone();
    layout.set_sort_func(move |a, b| {
        let pos = |i: &AnimatedContainerItem| r.borrow().iter().position(|n| *n == label_of(i));
        pos(a).cmp(&pos(b))
    });
    let r = rank.clone();
    let id = layout.connect_reorder(move |layout, item, position| {
        let name = label_of(item);
        let mut rank = r.borrow_mut();
        rank.retain(|n| *n != name);
        rank.insert(position as usize, name);
        drop(rank);
        layout.invalidate_sort();
        true
    });
    label("e").grab_focus();
    layout.activate_action("animated-layout.move-left", None).unwrap();
    assert_eq!(label_of(&layout.layout_children_items()[0]), "e");
    layout.disconnect(id);
    // `changed()` puts one child where it sorts now.
    rank.borrow_mut().retain(|n| n != "a");
    rank.borrow_mut().insert(0, "a".into());
    label("a").changed();
    assert_eq!(label_of(&layout.layout_children_items()[0]), "a");
    // Unsorted, moves work again.
    layout.unset_sort_func();
    layout.move_to(&label("a"), 3);
    assert_eq!(label_of(&layout.layout_children_items()[3]), "a");
    window.destroy();
}

/// Filtering and sorting through a model, as GtkFlowBox wants it: a GtkFilterListModel and
/// a GtkSortListModel over a GListStore. The container's own functions are ignored.
fn filter_and_sort_models() {
    let store = store_of(&["a", "b", "c", "d", "e"]);
    let filter = gtk::CustomFilter::new(|_| true);
    let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(3);
    layout.bind_model(Some(&filtered), |object| {
        let s = object.downcast_ref::<gtk::StringObject>().unwrap().string();
        gtk::Label::builder().label(s.as_str()).width_request(60).height_request(40).build().upcast()
    });
    let window = gtk::Window::builder().child(&layout).default_width(500).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    let animations = layout.settings().is_gtk_enable_animations();
    let label = |name: &str| layout.layout_children().into_iter().find(|w| w.downcast_ref::<gtk::Label>().unwrap().label() == name).unwrap();

    // The container's filter and sort functions are ignored while bound, with GtkFlowBox's
    // warning.
    let warnings: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let w = warnings.clone();
    let handler = glib::log_set_handler(Some("AnimatedContainer"), glib::LogLevels::LEVEL_WARNING, false, false, move |_, _, message| {
        w.lock().unwrap().push(message.to_string());
    });
    layout.set_filter_func(|_| false);
    layout.set_sort_func(|a, b| label_of(b).cmp(&label_of(a)));
    glib::log_remove_handler(Some("AnimatedContainer"), handler);
    assert_eq!(*warnings.lock().unwrap(), ["AnimatedContainer with a model will ignore sort and filter functions"; 2]);
    assert_eq!(names(&layout), ["a", "b", "c", "d", "e"]);
    layout.unset_filter_func();
    layout.unset_sort_func();

    // Filtering the model: the items it drops fade out, the rest close the gap.
    filter.set_filter_func(|o| o.downcast_ref::<gtk::StringObject>().unwrap().string() != "b");
    assert_eq!(names(&layout), ["a", "c", "d", "e"]);
    assert_eq!(layout.n_fading(), usize::from(animations));
    // Keyboard reordering in the filtered view moves the item in the store under it.
    layout.item_for(&label("a")).unwrap().grab_focus();
    layout.activate_action("animated-layout.move-right", None).unwrap();
    let in_store: Vec<String> = (0..store.n_items()).map(|n| store.item(n).and_downcast::<gtk::StringObject>().unwrap().string().to_string()).collect();
    assert_eq!(in_store, ["b", "c", "a", "d", "e"]);
    assert_eq!(names(&layout), ["c", "a", "d", "e"]);
    filter.set_filter_func(|_| true);
    assert_eq!(names(&layout), ["b", "c", "a", "d", "e"]);

    // A sort model with a sorter decides the order: reordering is refused.
    let sorter = gtk::StringSorter::new(Some(gtk::PropertyExpression::new(gtk::StringObject::static_type(), None::<gtk::Expression>, "string")));
    let sorted = gtk::SortListModel::new(Some(store.clone()), Some(sorter.clone()));
    layout.bind_model(Some(&sorted), |object| {
        let s = object.downcast_ref::<gtk::StringObject>().unwrap().string();
        gtk::Label::builder().label(s.as_str()).width_request(60).height_request(40).build().upcast()
    });
    assert_eq!(names(&layout), ["a", "b", "c", "d", "e"]);
    assert!(!layout.request_reorder(&label("a"), 3));
    // Re-sorting moves the same widgets (one items-changed: removed and added again).
    let a = label("a");
    sorter.set_ignore_case(false);
    sorter.set_expression(Some(gtk::ClosureExpression::new::<String>(
        &[] as &[gtk::Expression],
        glib::closure!(|o: glib::Object| {
            let s = o.downcast_ref::<gtk::StringObject>().unwrap().string().to_string();
            if s == "a" { "z".to_string() } else { s }
        }),
    )));
    assert_eq!(names(&layout), ["b", "c", "d", "e", "a"]);
    assert_eq!(label("a"), a, "moved, not re-created");
    window.destroy();
}

fn flowbox_properties() {
    AnimatedContainer::static_type();
    GridLayout::static_type();
    let ui = r#"
<interface>
  <object class="SmthAnimatedContainer" id="layout">
    <property name="layout">
      <object class="SmthGridLayout">
        <property name="homogeneous">true</property>
        <property name="row-spacing">4</property>
        <property name="column-spacing">20</property>
        <property name="min-children-per-line">2</property>
        <property name="max-children-per-line">5</property>
      </object>
    </property>
    <property name="reorderable">true</property>
    <child><object class="GtkLabel"><property name="label">A</property><property name="width-request">80</property></object></child>
    <child><object class="GtkLabel"><property name="label">B</property><property name="width-request">80</property></object></child>
    <child><object class="GtkLabel"><property name="label">C</property><property name="width-request">80</property></object></child>
  </object>
</interface>"#;
    let builder = gtk::Builder::from_string(ui);
    let layout: AnimatedContainer = builder.object("layout").unwrap();
    let grid = tiles(&layout);
    assert!(grid.homogeneous());
    assert_eq!((grid.row_spacing(), grid.column_spacing()), (4, 20));
    assert_eq!((grid.min_children_per_line(), grid.max_children_per_line()), (2, 5));
    assert_eq!(grid.columns(), 0, "children per line switch columns to fitting");
    assert!(layout.reorderable());
    // Minimum: 2 per line; natural: 5 per line (like GtkFlowBox, not capped by the count).
    let (min, nat, _, _) = layout.measure(gtk::Orientation::Horizontal, -1);
    assert_eq!(min, (2.0 * PADDING + 2.0 * 80.0 + 20.0) as i32);
    assert_eq!(nat, (2.0 * PADDING + 5.0 * 80.0 + 4.0 * 20.0) as i32);
    // In a window as wide as three: three per line.
    let window = gtk::Window::builder().child(&layout).default_width((2.0 * PADDING + 3.0 * 80.0 + 2.0 * 20.0) as i32 + 30).build();
    window.present();
    wait_for("allocation", || layout.width() > 0);
    assert_eq!(grid.columns_in_use(), 3);
    window.set_child(None::<&gtk::Widget>);
    window.destroy();
    // `columns` back to a number fixes the count again.
    tiles(&layout).set_columns(1);
    assert_eq!(grid.columns_in_use(), 1);
    assert_eq!(layout.measure(gtk::Orientation::Horizontal, -1).0, (2.0 * PADDING + 80.0) as i32);

    // Notify once per change; bindings work.
    let notified = Rc::new(Cell::new(0));
    let n = notified.clone();
    grid.connect_notify_local(Some("row-spacing"), move |_, _| n.set(n.get() + 1));
    tiles(&layout).set_row_spacing(8);
    tiles(&layout).set_row_spacing(8);
    assert_eq!(notified.get(), 1);
    let toggle = gtk::CheckButton::new();
    toggle.bind_property("active", &grid, "homogeneous").sync_create().build();
    assert!(!grid.homogeneous());
}

fn spacing_animates() {
    let (window, layout) = named_window(&["a", "b", "c", "d"]);
    let second = layout.layout_children()[1].clone();
    let before = layout.position_of(&second).unwrap().0;
    tiles(&layout).set_column_spacing(60);
    // The cells get narrower, the spacing wider: the second column starts later, and gets
    // there with the springs (not in one jump).
    let animations = layout.settings().is_gtk_enable_animations();
    wait_for("the first frame", || layout.position_of(&second).unwrap().0 != before);
    let mid = layout.position_of(&second).unwrap().0;
    assert!(layout.is_animating() || !animations, "a spacing change moves the children with the springs");
    wait_for("settling", || !layout.is_animating());
    let after = layout.position_of(&second).unwrap().0;
    assert!(after > before);
    assert!(mid < after || !animations, "{before} {mid} {after}");
    window.destroy();
}

fn drag_to_reorder() {
    let (window, layout) = named_window(&["a", "b", "c", "d", "e", "f"]);
    let order = |l: &AnimatedContainer| l.layout_children_items().iter().map(label_of).collect::<Vec<_>>();
    let item = |name: &str| layout.layout_children_items().into_iter().find(|i| label_of(i) == name).unwrap();
    let centre = |name: &str| center(&layout, &item(name).child().unwrap());
    // Off: a press on a child is not a drag.
    assert!(!layout.script_drag_begin(centre("a")));
    layout.set_reorderable(true);
    layout.set_selection_mode(gtk::SelectionMode::Multiple);
    layout.select_child(&item("a").child().unwrap());

    // Within the drag threshold nothing happens; past it the child follows the pointer.
    let (ax, ay) = centre("a");
    assert!(layout.script_drag_begin((ax, ay)));
    layout.script_drag_to((ax + 2.0, ay));
    assert!(layout.dragged_child().is_none());
    layout.script_drag_to((ax + 20.0, ay + 5.0));
    assert_eq!(layout.dragged_child(), Some(item("a")));
    assert!(item("a").has_css_class("dragging"));
    frames(&layout, 2);
    let (px, py) = layout.position_of(&item("a")).unwrap();
    assert_eq!((px, py), (20.0, 5.0), "drawn where the pointer took it");
    // Over another child's place it takes that place (through `reorder`), the others make room.
    let reordered = Rc::new(Cell::new(0));
    let r = reordered.clone();
    let id = layout.connect_reorder(move |_, _, _| {
        r.set(r.get() + 1);
        false
    });
    let (cx, cy) = centre("c");
    layout.script_drag_to((cx, cy));
    assert_eq!(order(&layout), ["b", "c", "a", "d", "e", "f"]);
    assert_eq!(reordered.get(), 1);
    // Staying over it doesn't swap back and forth.
    layout.script_drag_to((cx + 1.0, cy));
    assert_eq!(reordered.get(), 1);
    layout.disconnect(id);
    // Let go: it settles into its slot, the selection is as before.
    layout.script_drag_end(true);
    assert!(layout.dragged_child().is_none());
    assert!(!item("a").has_css_class("dragging"));
    frames(&layout, 2);
    wait_for("the drop to settle", || !layout.is_animating());
    assert_eq!(layout.position_of(&item("a")), layout.child_at_slot(cx, cy).and_then(|w| layout.position_of(&w)));
    let slot = layout.child_at_slot(cx, cy).unwrap();
    assert_eq!(slot, item("a").child().unwrap());
    assert_eq!(layout.selected_children(), [item("a")]);

    // Escape puts it back where it started.
    let (ex, ey) = centre("e");
    layout.script_drag_begin((ex, ey));
    let (bx, by) = centre("b");
    layout.script_drag_to((bx, by));
    assert_eq!(order(&layout)[0], "e");
    layout.script_drag_end(false);
    assert_eq!(order(&layout), ["b", "c", "a", "d", "e", "f"]);

    // From a gap it isn't a drag to reorder: in multiple mode that is a rubber band.
    let w = layout.width() as f64;
    assert!(!layout.script_drag_begin((w + PADDING / 2.0, -PADDING / 2.0)));

    // Right to left: the first child is on the right; dragging it left moves it forward.
    layout.set_direction(gtk::TextDirection::Rtl);
    wait_for("the mirror", || layout.position_of(&item("b")).is_some_and(|p| p.0 > w / 2.0));
    wait_for("settling", || !layout.is_animating());
    let (bx, by) = centre("b");
    let (cx, cy) = centre("a");
    assert!(cx < bx, "a is left of b");
    layout.script_drag_begin((bx, by));
    layout.script_drag_to((cx, cy));
    layout.script_drag_end(true);
    assert_eq!(order(&layout), ["c", "a", "b", "d", "e", "f"]);
    layout.set_direction(gtk::TextDirection::Ltr);

    // With a sort function the order is the sort's: the drag is refused, the child goes back.
    layout.set_sort_func(|a, b| label_of(a).cmp(&label_of(b)));
    let (ax, ay) = centre("a");
    let (fx, fy) = centre("f");
    layout.script_drag_begin((ax, ay));
    layout.script_drag_to((fx, fy));
    layout.script_drag_end(true);
    assert_eq!(order(&layout), ["a", "b", "c", "d", "e", "f"]);
    layout.unset_sort_func();
    window.destroy();

    // Bound to a GListStore, the drag moves the item in the store.
    let store = store_of(&["p", "q", "r", "s"]);
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(3);
    layout.set_reorderable(true);
    layout.bind_model(Some(&store), |object| {
        let s = object.downcast_ref::<gtk::StringObject>().unwrap().string();
        gtk::Label::builder().label(s.as_str()).width_request(60).height_request(40).build().upcast()
    });
    let window = gtk::Window::builder().child(&layout).default_width(500).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    let first = layout.layout_children()[0].clone();
    let last = layout.layout_children()[3].clone();
    layout.script_drag_begin(center(&layout, &first));
    layout.script_drag_to(center(&layout, &last));
    layout.script_drag_end(true);
    let in_store: Vec<String> = (0..store.n_items()).map(|n| store.item(n).and_downcast::<gtk::StringObject>().unwrap().string().to_string()).collect();
    assert_eq!(in_store, ["q", "r", "s", "p"]);
    assert_eq!(names(&layout), in_store);
    window.destroy();
}

// The layout interface: any layout object, swapped at run time.

/// A test layout written like an app's own: children down a diagonal (child `k` at
/// `k * 20`), child 1 turned 45 degrees, child 2 off to the side and half transparent,
/// child 0 drawn on top unless `flip_z`. `Right` jumps two children. Its features and roles
/// are set from the test.
mod stack {
    use super::*;
    use gtk::subclass::prelude::*;
    use gtk_smth::subclass::prelude::*;
    use gtk_smth::{Arrangement, ChildPlacement, ChildTransform, LayoutChildren, LayoutFeatures, Navigation, NavigationContext, Rect};

    mod imp {
        use super::*;

        pub struct StackLayout {
            pub flip_z: Cell<bool>,
            pub features: Cell<LayoutFeatures>,
            pub role: Cell<gtk::AccessibleRole>,
            pub child_role: Cell<gtk::AccessibleRole>,
        }

        impl Default for StackLayout {
            fn default() -> Self {
                Self {
                    flip_z: Cell::new(false),
                    features: Cell::new(LayoutFeatures::all()),
                    role: Cell::new(gtk::AccessibleRole::List),
                    child_role: Cell::new(gtk::AccessibleRole::ListItem),
                }
            }
        }

        #[glib::object_subclass]
        impl ObjectSubclass for StackLayout {
            const NAME: &'static str = "TestStackLayout";
            type Type = super::StackLayout;
            type ParentType = AnimatedLayoutManager;
        }

        impl ObjectImpl for StackLayout {}

        impl AnimatedLayoutManagerImpl for StackLayout {
            fn request_mode(&self) -> gtk::SizeRequestMode {
                gtk::SizeRequestMode::ConstantSize
            }

            fn measure(&self, _children: &LayoutChildren, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32) {
                (400, 400)
            }

            fn allocate(&self, children: &LayoutChildren, _width: i32, _height: i32) -> Arrangement {
                let n = children.len();
                let placements = (0..n)
                    .map(|k| {
                        let at = if k == 2 { Rect::new(300.0, 0.0, 100.0, 100.0) } else { Rect::new(k as f64 * 20.0, k as f64 * 20.0, 100.0, 100.0) };
                        let mut p = ChildPlacement::new(at).with_z(if self.flip_z.get() { k as i32 } else { (n - k) as i32 });
                        if k == 1 {
                            p = p.with_transform(ChildTransform::rotated(45.0));
                        }
                        if k == 2 {
                            p = p.with_opacity(0.5);
                        }
                        p
                    })
                    .collect();
                Arrangement::new(placements)
            }

            fn navigate(&self, cx: &NavigationContext, from: usize, step: Navigation) -> Option<usize> {
                match step {
                    Navigation::Right => Some((from + 2).min(cx.rects.len() - 1)).filter(|&to| to != from),
                    _ => self.parent_navigate(cx, from, step),
                }
            }

            fn features(&self) -> LayoutFeatures {
                self.features.get()
            }

            fn accessible_role(&self) -> gtk::AccessibleRole {
                self.role.get()
            }

            fn child_accessible_role(&self) -> gtk::AccessibleRole {
                self.child_role.get()
            }
        }
    }

    glib::wrapper! {
        pub struct StackLayout(ObjectSubclass<imp::StackLayout>) @extends AnimatedLayoutManager;
    }

    impl StackLayout {
        pub fn new() -> Self {
            glib::Object::new()
        }
        pub fn set_flip_z(&self, flip: bool) {
            self.imp().flip_z.set(flip);
            self.layout_changed();
        }
        pub fn set_features(&self, features: LayoutFeatures) {
            self.imp().features.set(features);
            self.features_changed();
        }
        pub fn set_roles(&self, role: gtk::AccessibleRole, child: gtk::AccessibleRole) {
            self.imp().role.set(role);
            self.imp().child_role.set(child);
            self.features_changed();
        }
    }

    pub use gtk_smth::LayoutFeatures as Features;
}

use stack::{Features, StackLayout};

/// A list of 40 px rows in sections of five; each section's first row is its header,
/// sticky at the top of the view inside its section (CSS sticky headers).
mod sections {
    use super::*;
    use gtk::subclass::prelude::*;
    use gtk_smth::subclass::prelude::*;
    use gtk_smth::{Arrangement, ChildPlacement, LayoutChildren, Rect, Sticky};

    pub const ROW: f64 = 40.0;
    pub const SECTION: usize = 5;

    mod imp {
        use super::*;

        #[derive(Default)]
        pub struct SectionsLayout;

        #[glib::object_subclass]
        impl ObjectSubclass for SectionsLayout {
            const NAME: &'static str = "TestSectionsLayout";
            type Type = super::SectionsLayout;
            type ParentType = AnimatedLayoutManager;
        }

        impl ObjectImpl for SectionsLayout {}

        impl AnimatedLayoutManagerImpl for SectionsLayout {
            fn request_mode(&self) -> gtk::SizeRequestMode {
                gtk::SizeRequestMode::ConstantSize
            }

            fn measure(&self, children: &LayoutChildren, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32) {
                match orientation {
                    gtk::Orientation::Horizontal => (100, 100),
                    _ => {
                        let h = (children.len() as f64 * ROW) as i32;
                        (h, h)
                    }
                }
            }

            fn allocate(&self, children: &LayoutChildren, width: i32, _height: i32) -> Arrangement {
                Arrangement::new(
                    (0..children.len())
                        .map(|k| {
                            let p = ChildPlacement::new(Rect::new(0.0, k as f64 * ROW, width as f64, ROW));
                            if k % SECTION == 0 {
                                let from = k as f64 * ROW;
                                p.with_sticky(Sticky::start(gtk::Orientation::Vertical, 0.0).within(from, from + SECTION as f64 * ROW)).with_z(1)
                            } else {
                                p
                            }
                        })
                        .collect(),
                )
            }
        }
    }

    glib::wrapper! {
        pub struct SectionsLayout(ObjectSubclass<imp::SectionsLayout>) @extends AnimatedLayoutManager;
    }
}

fn sticky_section_headers() {
    use sections::{ROW, SectionsLayout};
    let container = AnimatedContainer::new();
    let layout: SectionsLayout = glib::Object::new();
    container.set_layout(layout.upcast_ref::<AnimatedLayoutManager>());
    let rows: Vec<gtk::Widget> = (0..20).map(|_| block(100, 40)).collect();
    for r in &rows {
        container.append(r, ChildLayout::default());
    }
    let scrolled = gtk::ScrolledWindow::builder().child(&container).hscrollbar_policy(gtk::PolicyType::Never).build();
    let window = gtk::Window::builder().child(&scrolled).default_width(200).default_height(200).build();
    window.present();
    wait_for("allocation", || container.height() > 0 && scrolled.vadjustment().page_size() > 0.0);
    frames(&container, 2);
    let on_screen = |w: &gtk::Widget| {
        let r = container.drawn_placement(w).unwrap().rect;
        container.compute_point(&scrolled, &gtk::graphene::Point::new(0.0, r.y as f32)).unwrap().y() as f64
    };
    let pad = on_screen(&rows[0]);
    let adjustment = scrolled.vadjustment();
    let scroll_to = |v: f64| {
        adjustment.set_value(v);
        frames(&container, 2);
        assert!(!container.is_animating(), "scrolling doesn't animate");
    };
    // Scrolled into its section: the header stays at the top, the rows scroll on.
    scroll_to(60.0);
    assert!((on_screen(&rows[0]) - pad).abs() < 0.5, "stuck: {}", on_screen(&rows[0]));
    assert!((on_screen(&rows[1]) - (pad + ROW - 60.0)).abs() < 0.5);
    // Near its section's end the next header pushes it out.
    scroll_to(180.0);
    assert!((on_screen(&rows[0]) - (pad + 5.0 * ROW - ROW - 180.0)).abs() < 0.5, "pushed: {}", on_screen(&rows[0]));
    assert!((on_screen(&rows[5]) - (pad + 5.0 * ROW - 180.0)).abs() < 0.5, "the next one where it is: {}", on_screen(&rows[5]));
    scroll_to(220.0);
    assert!((on_screen(&rows[5]) - pad).abs() < 0.5, "then it sticks");
    // A header is drawn over the rows (no cover: they scroll under it, as in CSS).
    let header = container.drawn_placement(&rows[5]).unwrap().rect;
    assert!(rows[6].can_target());
    let hit = container.child_at_pos(10.0, header.y + 5.0).and_then(|i| i.child());
    assert_eq!(hit.as_ref(), Some(&rows[5]));
    // Back to the start: everything where it was.
    scroll_to(0.0);
    assert!((on_screen(&rows[0]) - pad).abs() < 0.5 && (on_screen(&rows[5]) - (pad + 5.0 * ROW)).abs() < 0.5);
    window.destroy();
}

/// GTK's warnings and criticals while `f` runs.
fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    logged("Gtk", f)
}

/// Every warning and critical logged, as "domain: message" (see `main`).
static LOGGED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The warnings and criticals logged in `domain` while `f` runs.
fn logged(domain: &str, f: impl FnOnce()) -> Vec<String> {
    let before = LOGGED.lock().unwrap().len();
    f();
    let all = LOGGED.lock().unwrap();
    all[before..].iter().filter(|m| m.starts_with(&format!("{domain}: "))).cloned().collect()
}

fn layout_swap_animates() {
    let (window, layout) = named_window(&["a", "b", "c", "d"]);
    let d = layout.layout_children()[3].clone();
    let before = layout.position_of(&d).unwrap();
    let list = ListLayout::new();
    layout.set_layout(list.upcast_ref::<AnimatedLayoutManager>());
    let animations = layout.settings().is_gtk_enable_animations();
    wait_for("the first frame", || layout.position_of(&d).unwrap() != before);
    assert!(layout.is_animating() || !animations, "a new layout moves the children with the springs");
    wait_for("settling", || !layout.is_animating());
    // One per row now: d is below c, at the left.
    let rects = layout.final_rects();
    let (c, d_rect) = (rects[2].unwrap(), rects[3].unwrap());
    assert!(d_rect.y > c.y && d_rect.x == c.x, "{c:?} {d_rect:?}");
    assert_ne!(layout.position_of(&d).unwrap(), before);
    // A layout serves one container at a time.
    let other = AnimatedContainer::new();
    let complaints = logged("AnimatedContainer", || other.set_layout(list.upcast_ref::<AnimatedLayoutManager>()));
    assert_eq!(complaints.len(), 1, "{complaints:?}");
    assert_ne!(other.layout(), list.clone().upcast::<AnimatedLayoutManager>(), "already in use: refused");
    window.destroy();
}

fn custom_layout_places_transforms_and_draws_in_order() {
    let layout = AnimatedContainer::new();
    let stack = StackLayout::new();
    layout.set_layout(stack.upcast_ref::<AnimatedLayoutManager>());
    let children: Vec<gtk::Widget> = (0..3).map(|_| block(10, 10)).collect();
    for c in &children {
        layout.append(c, span(1, 1));
    }
    let window = gtk::Window::builder().child(&layout).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    let item = |k: usize| layout.item_for(&children[k]).unwrap();
    // Measure comes from the layout.
    assert_eq!(layout.measure(gtk::Orientation::Horizontal, -1).0, 400 + 2 * PADDING as i32);
    // Transform, opacity, drawing order.
    let p1 = layout.drawn_placement(&children[1]).unwrap();
    assert_eq!(p1.transform.rotation, 45.0);
    assert_eq!(layout.drawn_placement(&children[2]).unwrap().opacity, 0.5);
    assert!(layout.drawn_placement(&children[0]).unwrap().z > p1.z);
    let r = p1.rect;
    // Where 0 and 1 overlap, 0 is on top.
    assert_eq!(layout.child_at_pos(r.x + 40.0, r.y + 40.0), Some(item(0)));
    // Picking follows the drawn shape: below child 1's box but inside the turned square.
    assert_eq!(layout.child_at_pos(r.x + 50.0, r.y + 108.0), Some(item(1)));
    // In its box's corner but outside the turned square: nothing there.
    assert_eq!(layout.child_at_pos(r.x + 98.0, r.y + 98.0), None);
    // The drawing order changes with the layout.
    stack.set_flip_z(true);
    let z = |k: usize| layout.drawn_placement(&children[k]).unwrap().z;
    wait_for("the new order", || z(1) > z(0));
    assert_eq!(layout.child_at_pos(r.x + 40.0, r.y + 40.0), Some(item(1)));

    // The layout's navigation: Right jumps two.
    item(0).grab_focus();
    layout.activate_action("animated-layout.move-right", None).unwrap();
    let order: Vec<usize> = layout.layout_children().iter().map(|w| children.iter().position(|c| c == w).unwrap()).collect();
    assert_eq!(order, [1, 2, 0]);
    window.destroy();
}

fn features_are_up_to_the_layout() {
    let (window, layout, children) = grid_window(6);
    layout.set_selection_mode(gtk::SelectionMode::Multiple);
    let stack = StackLayout::new();
    stack.set_features(Features::REORDER);
    layout.set_layout(stack.upcast_ref::<AnimatedLayoutManager>());
    wait_for("settling", || !layout.is_animating());
    // No selection: selecting does nothing, nor does the rubber band.
    layout.select_child(&layout.item_for(&children[0]).unwrap());
    assert!(layout.selected_children().is_empty());
    layout.script_rubberband_begin((-PADDING / 2.0, -PADDING / 2.0), NONE);
    layout.script_rubberband_to(center(&layout, &children[1]));
    layout.script_rubberband_end(true);
    assert!(layout.selected_children().is_empty());
    // Selection back on: it works; dropped again: the selection is cleared.
    stack.set_features(Features::SELECTION | Features::REORDER);
    layout.select_child(&layout.item_for(&children[0]).unwrap());
    assert_eq!(selected(&layout, &children), [0]);
    stack.set_features(Features::REORDER);
    assert!(layout.selected_children().is_empty());
    // No reordering: the move actions do nothing.
    stack.set_features(Features::SELECTION);
    layout.item_for(&children[0]).unwrap().grab_focus();
    let _ = layout.activate_action("animated-layout.move-right", None);
    assert_eq!(layout.layout_children(), children);
    // List semantics off: the items have no position in a set.
    window.destroy();
}

fn roles_follow_the_layout_while_shown() {
    let (window, layout, children) = grid_window(3);
    let item = layout.item_for(&children[0]).unwrap();
    let role = |w: &gtk::Widget| w.at_context().accessible_role();
    assert_eq!(role(layout.upcast_ref()), gtk::AccessibleRole::List);
    assert_eq!(role(item.upcast_ref()), gtk::AccessibleRole::ListItem);
    let stack = StackLayout::new();
    stack.set_roles(gtk::AccessibleRole::Grid, gtk::AccessibleRole::GridCell);
    let complaints = gtk_complaints(|| {
        layout.set_layout(stack.upcast_ref::<AnimatedLayoutManager>());
        wait_for("settling", || !layout.is_animating());
        assert_eq!(role(layout.upcast_ref()), gtk::AccessibleRole::Grid);
        assert_eq!(role(item.upcast_ref()), gtk::AccessibleRole::GridCell);
        // The layout changes its mind.
        stack.set_roles(gtk::AccessibleRole::Group, gtk::AccessibleRole::Group);
        assert_eq!(role(layout.upcast_ref()), gtk::AccessibleRole::Group);
        assert_eq!(role(item.upcast_ref()), gtk::AccessibleRole::Group);
        // Out of the window and back: GTK's own context takes the role.
        window.set_child(None::<&gtk::Widget>);
        assert_eq!(role(layout.upcast_ref()), gtk::AccessibleRole::Group);
        window.set_child(Some(&layout));
        layout.set_layout(GridLayout::new().upcast_ref::<AnimatedLayoutManager>());
        assert_eq!(role(layout.upcast_ref()), gtk::AccessibleRole::List);
        assert_eq!(role(item.upcast_ref()), gtk::AccessibleRole::ListItem);
    });
    assert!(complaints.is_empty(), "{complaints:?}");
    window.destroy();
}

fn flow_layout_matches_gtk_flowbox() {
    // The same children in a GtkFlowBox and in the container with `FlowLayout`, side by
    // side at the same width: every child gets the same box (relative to the first).
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&format!("flowbox.parity {{ padding: {PADDING}px; }} flowboxchild {{ padding: 0; }}"));
    gtk::style_context_add_provider_for_display(&gdk::Display::default().unwrap(), &provider, gtk::STYLE_PROVIDER_PRIORITY_USER);
    let texts = ["Short", "A label that is quite a bit longer than the others", "Mid length text", "x", "Another fairly long label to wrap", "Two words"];
    let make = || -> Vec<gtk::Widget> {
        texts
            .iter()
            .map(|t| gtk::Label::builder().label(*t).wrap(true).max_width_chars(20).build().upcast())
            .collect()
    };
    for (homogeneous, spacing) in [(false, 6), (true, 10)] {
        let flowbox = gtk::FlowBox::builder()
            .homogeneous(homogeneous)
            .row_spacing(spacing)
            .column_spacing(spacing)
            .selection_mode(gtk::SelectionMode::None)
            .valign(gtk::Align::Start)
            .css_classes(["parity"])
            .build();
        for c in make() {
            flowbox.append(&c);
        }
        let flow = FlowLayout::new();
        flow.set_homogeneous(homogeneous);
        flow.set_row_spacing(spacing);
        flow.set_column_spacing(spacing);
        let layout = AnimatedContainer::new();
        layout.set_valign(gtk::Align::Start);
        layout.set_layout(flow.upcast_ref::<AnimatedLayoutManager>());
        for c in make() {
            layout.append(&c, span(1, 1));
        }
        let row = gtk::Box::builder().homogeneous(true).build();
        row.append(&flowbox);
        row.append(&layout);
        let window = gtk::Window::builder().child(&row).default_width(900).build();
        window.present();
        wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
        assert_eq!(layout.width(), flowbox.width(), "the same content width");
        for width in [900, 600, 420] {
            window.set_default_size(width, -1);
            wait_for("resize", || row.width() <= width && !layout.is_animating());
            frames(&layout, 2);
            let fb: Vec<gtk::graphene::Rect> =
                (0..texts.len()).map(|k| flowbox.child_at_index(k as i32).unwrap().compute_bounds(&flowbox).unwrap()).collect();
            let ours = layout.final_rects();
            let (fx, fy) = (fb[0].x() as f64, fb[0].y() as f64);
            let (ox, oy) = (ours[0].unwrap().x, ours[0].unwrap().y);
            for k in 0..texts.len() {
                let (f, o) = (fb[k], ours[k].unwrap());
                let want = (f.x() as f64 - fx, f.y() as f64 - fy, f.width() as f64, f.height() as f64);
                let got = (o.x - ox, o.y - oy, o.w, o.h);
                assert_eq!(got, want, "child {k} at width {width} (homogeneous {homogeneous})");
            }
            assert_eq!(flow.children_per_line(), {
                let y0 = fb[0].y();
                fb.iter().filter(|r| r.y() == y0).count() as u32
            });
        }
        window.destroy();
    }
    gtk::style_context_remove_provider_for_display(&gdk::Display::default().unwrap(), &provider);
}

/// Three panes side by side in a scrolled window 1200 px wide; settled.
fn pane_window() -> (gtk::Window, AnimatedContainer, PaneLayout, gtk::ScrolledWindow) {
    let layout = AnimatedContainer::new();
    let panes = PaneLayout::new();
    layout.set_layout(panes.upcast_ref::<AnimatedLayoutManager>());
    for _ in 0..3 {
        layout.append(&block(100, 200), span(1, 1));
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .halign(gtk::Align::Start)
        .width_request(1200)
        .child(&layout)
        .build();
    let window = gtk::Window::builder().child(&scrolled).default_width(1300).default_height(400).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating() && layout.n_fading() == 0);
    (window, layout, panes, scrolled)
}

fn panes_become_a_snapping_row_when_narrow() {
    let (window, layout, panes, scrolled) = pane_window();
    assert!(!panes.narrow());
    let rects = layout.final_rects();
    assert!(rects.iter().all(|r| r.unwrap().w >= 320.0));
    let scrolled_on = |s: &gtk::ScrolledWindow| s.hadjustment().upper() > s.hadjustment().page_size() + 1.0;
    assert!(!scrolled_on(&scrolled));
    // Narrow: a row of panes, each one view wide, that scrolls sideways.
    scrolled.set_width_request(500);
    wait_for("the row", || panes.narrow() && !layout.is_animating());
    let view = scrolled.hadjustment().page_size();
    let rects = layout.final_rects();
    for r in &rects {
        assert!((r.unwrap().w - view + 2.0 * PADDING).abs() <= 1.0 || (r.unwrap().w - view).abs() <= 1.0, "{r:?} for a view of {view}");
    }
    assert!(scrolled_on(&scrolled));
    // Focus the third: it scrolls there (sideways).
    layout.layout_children_items()[2].grab_focus();
    wait_for("scrolling to the third", || scrolled.hadjustment().value() > rects[1].unwrap().x);
    // Let go between two panes: it snaps to one.
    scrolled.hadjustment().set_value(rects[1].unwrap().x * 0.8);
    let starts: Vec<f64> = rects.iter().map(|r| r.unwrap().x).collect();
    wait_for("snapping", || {
        let v = scrolled.hadjustment().value();
        starts.iter().any(|s| (v - s).abs() < 1.5 || (v - (s + PADDING)).abs() < 1.5)
    });
    // Hidden while it would snap (or snaps): it doesn't scroll the hidden view.
    let between = rects[1].unwrap().x * 0.8;
    scrolled.hadjustment().set_value(between);
    scrolled.set_visible(false);
    // (Nothing to wait for: frames go by, as many as the snap would take, and it doesn't
    // move. A snap runs on the frame clock, so frames, not a time.)
    frames(&layout.root().unwrap(), 36);
    assert_eq!(scrolled.hadjustment().value(), between, "no snapping while hidden");
    scrolled.set_visible(true);
    wait_for("snapping once shown", || {
        let v = scrolled.hadjustment().value();
        starts.iter().any(|s| (v - s).abs() < 1.5 || (v - (s + PADDING)).abs() < 1.5)
    });
    scrolled.hadjustment().set_value(between);
    wait_for("snapping under way", || {
        let v = scrolled.hadjustment().value();
        (v - between).abs() > 2.0
    });
    scrolled.set_visible(false);
    let held = scrolled.hadjustment().value();
    frames(&layout.root().unwrap(), 24);
    assert_eq!(scrolled.hadjustment().value(), held, "stopped when hidden");
    scrolled.set_visible(true);
    // Wide again: side by side.
    scrolled.set_width_request(1200);
    wait_for("side by side", || !panes.narrow() && !layout.is_animating());
    wait_for("no sideways scrolling", || !scrolled_on(&scrolled));
    assert!(layout.final_rects().iter().all(|r| r.unwrap().w < 500.0));
    window.destroy();
}

fn spring_animation_on_the_frame_clock() {
    use gtk_smth::motion::Preset;
    use gtk_smth::spring::SpringAnimation;
    let area = gtk::DrawingArea::builder().width_request(100).height_request(100).build();
    let window = gtk::Window::builder().child(&area).build();
    window.present();
    wait_for("mapping", || area.is_mapped());
    let anim = SpringAnimation::new(&area, 0.0_f64);
    anim.set_params(Preset::StandardSpatialDefault);
    let changes = Rc::new(Cell::new(0));
    let settled = Rc::new(RefCell::new(Vec::new()));
    let (c, s) = (changes.clone(), settled.clone());
    anim.connect_value_changed(move |_| c.set(c.get() + 1));
    anim.connect_settled(move |v| s.borrow_mut().push(*v));
    anim.animate_to(100.0);
    if area.settings().is_gtk_enable_animations() {
        assert!(anim.is_animating());
        wait_for("moving", || anim.value() > 10.0);
        // Retarget mid-flight: no jump back to the start, still moving.
        let before = anim.value();
        anim.animate_to(-50.0);
        assert_eq!(anim.value(), before);
        assert!(anim.velocity() > 0.0, "keeps its speed for now");
        wait_for("settling", || !anim.is_animating());
        assert!(changes.get() > 3, "a change per frame");
    }
    assert_eq!(anim.value(), anim.target(), "settled exactly on the target");
    assert_eq!(settled.borrow().last().copied(), Some(anim.target()));
    // Unmapped: it jumps, as AdwAnimation does.
    window.set_visible(false);
    anim.animate_to(7.0);
    assert!(!anim.is_animating());
    assert_eq!(anim.value(), 7.0);
    // Dropping the last handle stops it.
    window.set_visible(true);
    wait_for("mapping again", || area.is_mapped());
    anim.animate_to(70.0);
    drop(anim);
    frames(&area, 3);
    window.destroy();
}

fn reduced_motion_crossfades() {
    use gtk_smth::motion::{self, MotionLevel};
    use gtk_smth::spring::SpringAnimation;
    let settings = gtk::Settings::default().unwrap();
    let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") else {
        println!("  (no gtk-interface-reduced-motion before GTK 4.20: skipped)");
        return;
    };
    if !settings.is_gtk_enable_animations() {
        return;
    }
    let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
    let before = settings.property_value("gtk-interface-reduced-motion");
    let (window, layout) = named_window(&["a", "b", "c", "d"]);
    assert_eq!(motion::level(&layout), MotionLevel::Full);
    let level = Rc::new(Cell::new(MotionLevel::Full));
    let l = level.clone();
    let handler = motion::connect_level_changed(&layout, move |new| l.set(new));
    // A second listener, disconnected at once, is never called and lets its closure go.
    let other = Rc::new(Cell::new(0));
    let o = other.clone();
    motion::connect_level_changed(&layout, move |_| o.set(o.get() + 1)).disconnect();
    assert_eq!(Rc::strong_count(&other), 1, "the disconnected closure is dropped");
    settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
    assert_eq!(motion::level(&layout), MotionLevel::Reduced);
    assert_eq!(level.get(), MotionLevel::Reduced, "told about the change");
    assert_eq!(other.get(), 0, "a disconnected listener isn't told");
    // The settings change reloads the theme, which may resize the labels: let that pass.
    frames(&layout, 2);
    wait_for("the theme change", || !layout.is_animating() && layout.n_fading() == 0);
    // The container crossfades: children are at their new places at once, pictures of
    // where they were fade out, and they fade in.
    tiles(&layout).set_columns(1);
    wait_for("a layout pass", || layout.n_fading() > 0);
    let d = layout.layout_children()[3].clone();
    assert_eq!(layout.position_of(&d).map(|(x, y)| (x as i32, y as i32)), layout.final_rects()[3].map(|r| (r.x as i32, r.y as i32)));
    assert!(layout.is_animating(), "fading");
    assert_eq!(layout.n_fading(), 4, "every child changed place or size: a picture of each");
    let a = layout.layout_children()[0].clone();
    wait_for("fading in", || layout.shown_fraction(&d).is_some_and(|f| f > 0.0 && f < 1.0));
    wait_for("settling", || !layout.is_animating() && layout.n_fading() == 0);
    assert_eq!(layout.shown_fraction(&d), Some(1.0));
    // A new child fades in where it goes, without growing.
    let e = gtk::Label::builder().label("e").width_request(60).height_request(40).build();
    layout.append(&e, span(1, 1));
    wait_for("fading in", || layout.shown_fraction(&e).is_some_and(|f| f < 1.0));
    let final_e = layout.final_rects()[4].unwrap();
    assert_eq!(layout.drawn_placement(&e).map(|p| (p.rect.y as i32, p.rect.h as i32)), Some((final_e.y as i32, final_e.h as i32)));
    wait_for("settling", || !layout.is_animating());
    // A removed child fades out (and the ones after it crossfade up).
    layout.remove(&a);
    assert!(layout.n_fading() >= 1, "a fades");
    wait_for("settling", || !layout.is_animating() && layout.n_fading() == 0);
    // A re-layout caused by a resize alone switches at once, even when the arrangement
    // changes (panes side by side become a row): no pictures, no fades. Crossfading every
    // child on screen for a window drag would be more motion, not less.
    let (pane_window, panes, pane_layout, scrolled) = pane_window();
    scrolled.set_width_request(500);
    wait_for("the row", || pane_layout.narrow());
    assert_eq!(panes.n_fading(), 0, "no pictures for a resize");
    assert!(!panes.is_animating(), "a resize switches at once");
    let first = panes.layout_children()[0].clone();
    assert_eq!(panes.position_of(&first).map(|(x, _)| x as i32), panes.final_rects()[0].map(|r| r.x as i32));
    // A change of the content still crossfades: closing a pane.
    panes.remove(&first);
    assert_eq!(panes.n_fading(), 1, "the closed pane fades out");
    wait_for("fading", || panes.is_animating());
    wait_for("settling", || !panes.is_animating() && panes.n_fading() == 0);
    pane_window.destroy();
    // A spring animation jumps.
    let anim = SpringAnimation::new(&layout, 0.0_f64);
    anim.animate_to(10.0);
    assert!(!anim.is_animating());
    assert_eq!(anim.value(), 10.0);
    // An effect (a fade, a colour) still runs at reduced motion.
    anim.set_kind(gtk_smth::motion::MotionKind::Effect);
    anim.animate_to(15.0);
    assert!(anim.is_animating(), "an effect animates at reduced motion");
    anim.jump_to(10.0);
    anim.set_kind(gtk_smth::motion::MotionKind::Movement);
    anim.set_follow_motion(false);
    anim.animate_to(20.0);
    assert!(anim.is_animating(), "not following motion: animates anyway");
    handler.disconnect();
    assert_eq!(Rc::strong_count(&level), 1, "disconnecting drops the closure");
    settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    assert_eq!(motion::level(&layout), MotionLevel::Full);
    assert_eq!(level.get(), MotionLevel::Reduced, "not told after disconnecting");
    window.destroy();
}

/// A drawing area that sleeps once in its next draw after `slow_next_frame`: a slow
/// frame, like one that builds many widgets or decodes a picture.
fn slow_painter() -> (gtk::DrawingArea, Rc<Cell<u64>>) {
    let area = gtk::DrawingArea::builder().width_request(20).height_request(20).build();
    let armed = Rc::new(Cell::new(0_u64));
    let a = armed.clone();
    area.set_draw_func(move |_, _, _, _| {
        let ms = a.replace(0);
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(ms));
        }
    });
    (area, armed)
}

fn slow_next_frame(area: &gtk::DrawingArea, armed: &Cell<u64>, ms: u64) {
    armed.set(ms);
    area.queue_draw();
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

fn timed_animation_on_the_frame_clock() {
    use gtk_smth::motion::{DurationToken, EasingPreset};
    use gtk_smth::timed::{Easing, TimedAnimation, TimedParams};
    let area = gtk::DrawingArea::builder().width_request(100).height_request(100).build();
    let window = gtk::Window::builder().child(&area).build();
    window.present();
    wait_for("mapping", || area.is_mapped());
    let anim = TimedAnimation::new(&area, 0.0_f64);
    let params = TimedParams::new(DurationToken::Medium2.seconds(), Easing::EMPHASIZED);
    anim.set_params(params);
    assert_eq!(anim.params(), params);
    assert_eq!(EasingPreset::for_easing(anim.params().easing()), EasingPreset::Emphasized);
    let settled = Rc::new(RefCell::new(Vec::new()));
    let s = settled.clone();
    anim.connect_settled(move |v| s.borrow_mut().push(*v));
    let start = Instant::now();
    anim.animate_to(100.0);
    if area.settings().is_gtk_enable_animations() {
        assert!(anim.is_animating());
        wait_for("moving", || anim.value() > 20.0);
        // Retarget mid-flight: no jump, and it keeps going the way it went for now.
        let before = anim.value();
        anim.animate_to(-50.0);
        assert_eq!(anim.value(), before);
        assert!(anim.velocity() > 0.0, "keeps its speed for now");
        wait_for("settling", || !anim.is_animating());
        assert!(start.elapsed() >= Duration::from_millis(300), "one duration after the retarget at least");
    }
    assert_eq!(anim.value(), -50.0, "exactly on the target");
    assert_eq!(settled.borrow().last().copied(), Some(-50.0));
    window.destroy();
}

fn slow_first_frame_does_not_jump() {
    use gtk_smth::spring::SpringAnimation;
    use gtk_smth::timed::{Easing, TimedAnimation, TimedParams};
    if !gtk::Settings::default().unwrap().is_gtk_enable_animations() {
        return;
    }
    let (area, armed) = slow_painter();
    area.set_size_request(100, 100);
    let window = gtk::Window::builder().child(&area).build();
    window.present();
    wait_for("mapping", || area.is_mapped());
    frames(&area, 2);
    for guard in [true, false] {
        gtk_smth::__private::set_frame_pacing_guard(guard);
        // Linear over a second: the value is the time in milliseconds.
        let timed = TimedAnimation::new(&area, 0.0_f64);
        timed.set_params(TimedParams::new(1.0, Easing::LINEAR));
        let spring = SpringAnimation::new(&area, 0.0_f64);
        let values = Rc::new(RefCell::new(Vec::new()));
        let (v, a) = (values.clone(), area.clone());
        timed.connect_value_changed(move |x| {
            v.borrow_mut().push((0, *x));
            a.queue_draw();
        });
        let (v, a) = (values.clone(), area.clone());
        spring.connect_value_changed(move |x| {
            v.borrow_mut().push((1, *x));
            a.queue_draw();
        });
        // Started, and the first frame that shows it takes 300 ms.
        slow_next_frame(&area, &armed, 300);
        timed.animate_to(1000.0);
        spring.animate_to(1000.0);
        wait_for("three frames", || values.borrow().iter().filter(|(k, _)| *k == 0).count() >= 3);
        let of = |k: usize| values.borrow().iter().filter(|(n, _)| *n == k).map(|(_, x)| *x).collect::<Vec<f64>>();
        let (t, s) = (of(0), of(1));
        // The spring at 300 ms, for comparison.
        let mut reference = gtk_smth::spring::SpringValue::new(0.0_f64);
        reference.animate_to(0.0, 1000.0);
        if guard {
            assert!(t[1] < 40.0, "timed: one frame after the slow one, not 300 ms: {t:?}");
            assert!(s[1] < reference.value(0.04), "spring: {s:?}");
        } else {
            assert!(t[1] > 250.0, "without the guard it jumps (the test would see it): {t:?}");
            assert!(s[1] > reference.value(0.25), "{s:?}");
        }
        timed.jump_to(0.0);
        spring.jump_to(0.0);
        frames(&area, 2);
    }
    gtk_smth::__private::set_frame_pacing_guard(true);
    window.destroy();
}

fn container_slow_frame_does_not_jump() {
    if !gtk::Settings::default().unwrap().is_gtk_enable_animations() {
        return;
    }
    let (area, armed) = slow_painter();
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(3);
    for n in ["a", "b", "c", "d", "e", "f"] {
        layout.append(&gtk::Label::builder().label(n).width_request(60).height_request(40).build(), span(1, 1));
    }
    let window = gtk::Window::builder().child(&layout).titlebar(&area).default_width(500).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    for guard in [true, false] {
        gtk_smth::__private::set_frame_pacing_guard(guard);
        tiles(&layout).set_columns(1);
        wait_for("moving", || layout.is_animating());
        frames(&layout, 3);
        // Retargeted mid-flight in a frame that takes 300 ms.
        let before = layout.animation_time();
        tiles(&layout).set_columns(2);
        slow_next_frame(&area, &armed, 300);
        frames(&layout, 3);
        let elapsed = layout.animation_time() - before;
        if guard {
            assert!(elapsed < 0.1, "three frames of animation, not the slow frame: {elapsed}");
        } else {
            assert!(elapsed > 0.28, "without the guard: {elapsed}");
        }
        wait_for("settling", || !layout.is_animating());
        tiles(&layout).set_columns(3);
        wait_for("settling", || !layout.is_animating());
    }
    gtk_smth::__private::set_frame_pacing_guard(true);
    window.destroy();
}

fn container_timed_curve() {
    use gtk_smth::motion::{Curve, EasingPreset};
    use gtk_smth::timed::{Easing, TimedParams};
    let (window, layout) = named_window(&["a", "b", "c", "d"]);
    let linear = TimedParams::new(0.5, Easing::LINEAR);
    layout.set_timed(Some(linear));
    assert_eq!(layout.timed_duration(), 500);
    assert_eq!(layout.timed_easing(), EasingPreset::Linear);
    assert_eq!(layout.curve(), Curve::Timed(linear));
    // A curve that isn't a preset reads as custom; setting `custom` keeps it.
    layout.set_timed(Some(TimedParams::new(0.5, Easing::CubicBezier(0.1, 0.2, 0.3, 0.4))));
    assert_eq!(layout.timed_easing(), EasingPreset::Custom);
    layout.set_timed_easing(EasingPreset::Custom);
    assert_eq!(layout.timed().unwrap().easing(), Easing::CubicBezier(0.1, 0.2, 0.3, 0.4));
    layout.set_timed_easing(EasingPreset::Linear);
    assert_eq!(layout.timed(), Some(linear));
    if layout.settings().is_gtk_enable_animations() {
        let d = layout.layout_children()[3].clone();
        let from = layout.position_of(&d).unwrap();
        tiles(&layout).set_columns(1);
        let samples = Rc::new(RefCell::new(Vec::new()));
        let start = layout.animation_time();
        wait_for("settling", || {
            if layout.is_animating() {
                samples.borrow_mut().push((layout.animation_time() - start, layout.position_of(&d).unwrap()));
            }
            !layout.is_animating() && layout.animation_time() > start
        });
        let to = layout.final_rects()[3].unwrap();
        let mut checked = 0;
        for (t, (x, y)) in samples.borrow().iter().copied() {
            if t > 0.0 && t < 0.5 {
                let f = t / 0.5;
                let (ex, ey) = (from.0 + (to.x - from.0) * f, from.1 + (to.y - from.1) * f);
                assert!((x - ex).abs() < 1.5 && (y - ey).abs() < 1.5, "at {t:.3}: ({x:.1}, {y:.1}), linear gives ({ex:.1}, {ey:.1})");
                checked += 1;
            }
            assert!(t <= 0.5 + 0.02, "a timed curve ends on time: still moving at {t}");
        }
        assert!(checked >= 5, "{checked} frames checked");
        assert_eq!(layout.position_of(&d), Some((to.x, to.y)));
    }
    layout.set_timed(None);
    assert_eq!(layout.timed_duration(), 0);
    assert_eq!(layout.curve(), Curve::Spring(layout.spring()));
    window.destroy();
}

/// A container (tiles, height for width) next to a box whose width the test sets: the
/// container gets narrower in the same layout pass as the box gets wider.
fn squeezed_window() -> (gtk::Window, AnimatedContainer, Vec<gtk::Widget>, gtk::Box) {
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(3);
    layout.set_hexpand(true);
    let children: Vec<gtk::Widget> = (0..6).map(|_| block(60, 40)).collect();
    for c in &children {
        layout.append(c, span(1, 1));
    }
    let side = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.append(&layout);
    row.append(&side);
    let window = gtk::Window::builder().child(&row).default_width(600).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    frames(&layout, 2);
    (window, layout, children, side)
}

/// Height for width: a content change in the same layout pass as a width change (a
/// scrollbar that shows up because of it) animates; a resize doesn't cut the removed
/// children's fading short.
fn content_change_with_a_resize() {
    if !gtk::Settings::default().unwrap().is_gtk_enable_animations() {
        return;
    }
    let (window, layout, children, side) = squeezed_window();
    let width = layout.width();
    let before = layout.position_of(&children[5]).unwrap();
    // Removed and narrower in one go: the others move, the removed one fades.
    layout.remove(&children[0]);
    side.set_size_request(40, -1);
    wait_for("the new width", || layout.width() < width);
    assert!(layout.is_animating(), "the removal animates");
    let now = layout.position_of(&children[5]).unwrap();
    assert!((now.0 - before.0).abs() < 30.0 && (now.1 - before.1).abs() < 30.0, "moving from where it was: {before:?} → {now:?}");
    wait_for("settled", || !layout.is_animating() && layout.n_fading() == 0);
    // A fading child, and a resize alone: it goes on fading.
    layout.remove(&children[1]);
    assert_eq!(layout.n_fading(), 1);
    // (The removal's layout pass first.)
    frames(&layout, 2);
    assert_eq!(layout.n_fading(), 1);
    let width = layout.width();
    side.set_size_request(80, -1);
    wait_for("the new width", || layout.width() < width);
    assert_eq!(layout.n_fading(), 1, "still fading after the resize");
    wait_for("faded", || layout.n_fading() == 0);
    window.destroy();
}

/// The child being dragged to a new place is removed: the drag ends with it (nothing is
/// dragged any more, and the view stops scrolling under the pointer).
fn removing_the_dragged_child() {
    let layout = AnimatedContainer::new();
    tiles(&layout).set_columns(3);
    layout.set_reorderable(true);
    let children: Vec<gtk::Widget> = (0..30).map(|_| block(60, 40)).collect();
    for c in &children {
        layout.append(c, span(1, 1));
    }
    let scrolled = gtk::ScrolledWindow::builder().child(&layout).hscrollbar_policy(gtk::PolicyType::Never).build();
    let window = gtk::Window::builder().child(&scrolled).default_width(400).default_height(150).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    let adjustment = scrolled.vadjustment();
    assert!(adjustment.upper() > adjustment.page_size() + 100.0, "it scrolls");
    let (x, y) = center(&layout, &children[0]);
    assert!(layout.script_drag_begin((x, y)));
    layout.script_drag_to((x + 20.0, y + 20.0));
    let item = layout.dragged_child().expect("dragging");
    assert!(item.has_css_class("dragging"));
    // Below the view's edge: it scrolls.
    layout.script_drag_to((x, adjustment.value() + adjustment.page_size() + 30.0));
    let start = adjustment.value();
    wait_for("scrolling", || adjustment.value() > start + 5.0);
    layout.remove(&children[0]);
    assert!(layout.dragged_child().is_none(), "nothing is dragged any more");
    assert!(!item.has_css_class("dragging"));
    // (The view may still glide a little, to the focus that moved on; an autoscroll
    // would go on to the end.)
    // Stopped: where it was for six frames running (an autoscroll steps in every frame).
    let (mut last, mut still) = (adjustment.value(), 0);
    let waited = Instant::now();
    while still < 6 {
        frames(&layout, 1);
        still = if adjustment.value() == last { still + 1 } else { 0 };
        last = adjustment.value();
        assert!(waited.elapsed() < Duration::from_secs(5), "timed out waiting for the view to stop");
    }
    let end = adjustment.upper() - adjustment.page_size();
    assert!(last < end - 100.0, "the view stopped scrolling: at {last} of {end}");
    // A press and a drag on another child works as ever.
    layout.script_drag_end(true);
    wait_for("settled", || !layout.is_animating());
    let (x, y) = center(&layout, &children[1]);
    assert!(layout.script_drag_begin((x, y)));
    layout.script_drag_to((x + 20.0, y + 20.0));
    assert_eq!(layout.dragged_child().and_then(|i| i.child()).as_ref(), Some(&children[1]));
    layout.script_drag_end(false);
    window.destroy();
}

/// The springs' damping ratios can't be 0: such a spring never settles, and the frame
/// clock would run for ever.
fn damping_ratios_are_positive() {
    let container = AnimatedContainer::new();
    for name in ["spring-damping-ratio", "reorder-spring-damping-ratio"] {
        let pspec = container.find_property(name).unwrap().downcast::<glib::ParamSpecDouble>().unwrap();
        assert!(pspec.minimum() > 0.0, "{name}: minimum {}", pspec.minimum());
    }
}

/// How opaque the container is drawn at a point (container coordinates), from a picture of
/// it.
fn alpha_at(container: &AnimatedContainer, x: f64, y: f64) -> f64 {
    let paintable = gtk::WidgetPaintable::new(Some(container));
    let (w, h) = (paintable.intrinsic_width(), paintable.intrinsic_height());
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, w as f64, h as f64);
    let Some(node) = snapshot.to_node() else { return 0.0 };
    let renderer = container.native().and_then(|n| n.renderer()).expect("a renderer");
    let texture = renderer.render_texture(&node, Some(&gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32)));
    let bounds = container.compute_bounds(container).unwrap();
    let (px, py) = ((x - bounds.x() as f64) as usize, (y - bounds.y() as f64) as usize);
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    bytes[py * stride + px * 4 + 3] as f64 / 255.0
}

/// Run until the window has painted another frame (without asking for one more after it,
/// so the container's drawing is there to read).
fn painted(widget: &impl IsA<gtk::Widget>) {
    let clock = widget.frame_clock().expect("realized");
    let done = Rc::new(Cell::new(false));
    let d = done.clone();
    let handler = clock.connect_after_paint(move |_| d.set(true));
    widget.as_ref().queue_draw();
    wait_for("a painted frame", || done.get());
    clock.disconnect(handler);
}

/// A window with `n` solid 60×40 children (focusable buttons) in 3 columns, settled.
fn solid_window(n: usize) -> (gtk::Window, AnimatedContainer, Vec<gtk::Widget>) {
    let provider = gtk::CssProvider::new();
    provider.load_from_string("animatedcontainer.solid > animatedcontaineritem { background: rgb(200, 0, 0); }");
    gtk::style_context_add_provider_for_display(&gdk::Display::default().unwrap(), &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let layout = AnimatedContainer::new();
    layout.add_css_class("solid");
    tiles(&layout).set_columns(3);
    let children: Vec<gtk::Widget> =
        (0..n).map(|k| gtk::Button::builder().label(k.to_string()).css_classes(["solid"]).width_request(60).height_request(40).build().upcast()).collect();
    for c in &children {
        layout.append(c, span(1, 1));
    }
    let window = gtk::Window::builder().child(&layout).default_width(500).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    painted(&layout);
    painted(&layout);
    (window, layout, children)
}

/// The middle of a child's box as laid out now.
fn middle_of(layout: &AnimatedContainer, child: &gtk::Widget) -> (f64, f64) {
    let r = layout.drawn_placement(child).expect("placed").rect;
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

fn hiding_fades_out_and_turns_around() {
    let animations = gtk::Settings::default().unwrap().is_gtk_enable_animations();
    let (window, layout, children) = solid_window(7);
    assert!(layout.animate_hiding(), "on by default");
    let settle = || wait_for("settling", || !layout.is_animating() && layout.n_fading() == 0);

    // The last child hides: GTK unmaps it at once (out of the layout, focus, keyboard
    // navigation and the accessibility tree), but its picture fades out where it was.
    let last = children[6].clone();
    let (x, y) = middle_of(&layout, &last);
    let a = alpha_at(&layout, x, y);
    assert!(a > 0.95, "drawn before: {a} at {x},{y} {:?} {:?}", layout.drawn_placement(&last).map(|p| p.rect), layout.compute_bounds(&layout));
    let item = layout.item_for(&last).unwrap();
    last.set_visible(false);
    assert!(!item.is_child_visible() && !item.is_mapped(), "unmapped at once");
    painted(&layout);
    let fading = layout.fading_of(&last);
    assert_eq!(fading.len(), usize::from(animations), "one picture of it: {fading:?}");
    if animations {
        let r = fading[0].0;
        assert!((r.x + r.w / 2.0 - x).abs() < 1.0 && (r.y + r.h / 2.0 - y).abs() < 1.0, "where it was: {r:?}");
        assert!(alpha_at(&layout, x, y) > 0.0, "the picture is drawn");
    }
    settle();
    assert_eq!(alpha_at(&layout, x, y), 0.0, "gone after");
    assert!(layout.fading_of(&last).is_empty());

    // Shown again: grows in like a new child.
    last.set_visible(true);
    painted(&layout);
    assert!(layout.fading_of(&last).is_empty());
    settle();

    // Shown again while the picture fades: it turns around from there, no jump.
    if animations {
        layout.set_time_scale(0.25);
        last.set_visible(false);
        wait_for("half way out", || layout.fading_of(&last).first().is_some_and(|f| f.1 < 0.7));
        let before = layout.fading_of(&last)[0].1;
        last.set_visible(true);
        painted(&layout);
        assert!(layout.fading_of(&last).is_empty(), "the picture became the child again");
        let now = layout.shown_fraction(&last).unwrap();
        assert!(now < 0.95 && (now - before).abs() < 0.2, "carries on from the picture: {before} → {now}");
        layout.set_time_scale(1.0);
        settle();
        assert_eq!(layout.shown_fraction(&last), Some(1.0));
    }

    // Hidden mid-flight: the picture starts where the child is drawn and moves on.
    if animations {
        layout.set_time_scale(0.25);
        let first = children[0].clone();
        layout.move_to(&first, 5);
        wait_for("moving", || layout.drawn_placement(&first).is_some_and(|p| p.rect != layout.final_rects()[5].unwrap()));
        painted(&layout);
    painted(&layout);
        let drawn = layout.drawn_placement(&first).unwrap().rect;
        first.set_visible(false);
        painted(&layout);
        let fading = layout.fading_of(&first);
        assert_eq!(fading.len(), 1);
        let r = fading[0].0;
        assert!((r.x - drawn.x).abs() < 40.0 && (r.y - drawn.y).abs() < 40.0, "from where it was drawn: {drawn:?} → {r:?}");
        layout.set_time_scale(1.0);
        settle();
        first.set_visible(true);
        layout.move_to(&first, 0);
        settle();
    }

    // Many at once: a picture of each.
    for c in &children[1..4] {
        c.set_visible(false);
    }
    painted(&layout);
    let n: usize = children[1..4].iter().map(|c| layout.fading_of(c).len()).sum();
    assert_eq!(n, if animations { 3 } else { 0 });
    settle();
    for c in &children[1..4] {
        c.set_visible(true);
    }
    settle();

    // Hidden and removed in the same turn: the picture it left fades out.
    let gone = children[5].clone();
    gone.set_visible(false);
    layout.remove(&gone);
    assert_eq!(layout.fading_of(&gone).len(), usize::from(animations), "hidden, then removed");
    settle();
    gone.set_visible(true);
    layout.append(&gone, span(1, 1));
    settle();

    // The item itself hidden (an app that adds `AnimatedContainerItem`s): the same.
    let own = layout.item_for(&children[4]).unwrap();
    own.set_visible(false);
    painted(&layout);
    assert_eq!(layout.fading_of(&children[4]).len(), usize::from(animations), "the item hidden");
    settle();
    own.set_visible(true);
    settle();

    // Never drawn: nothing to fade.
    let new = gtk::Button::builder().label("new").css_classes(["solid"]).width_request(60).height_request(40).build();
    layout.append(&new, span(1, 1));
    new.set_visible(false);
    painted(&layout);
    assert!(layout.fading_of(&new).is_empty(), "never drawn, no picture");
    settle();

    // The opt-out: gone at once.
    layout.set_animate_hiding(false);
    painted(&layout);
    children[2].set_visible(false);
    painted(&layout);
    assert!(layout.fading_of(&children[2]).is_empty(), "animate-hiding off");
    children[2].set_visible(true);
    layout.set_animate_hiding(true);
    settle();

    // Hidden while it is dragged to a new place: the drag ends with it, as on removal; its
    // picture fades where it was held, and shown again it goes back to its slot.
    layout.set_reorderable(true);
    let held = children[1].clone();
    let (x, y) = middle_of(&layout, &held);
    assert!(layout.script_drag_begin((x, y)));
    layout.script_drag_to((x + 20.0, y + 20.0));
    layout.script_drag_to((x + 60.0, y + 30.0));
    painted(&layout);
    let item = layout.dragged_child().expect("dragging");
    held.set_visible(false);
    painted(&layout);
    frames(&layout, 2);
    assert!(layout.dragged_child().is_none(), "the drag ended with it");
    assert!(!item.has_css_class("dragging"));
    assert_eq!(layout.fading_of(&held).len(), usize::from(animations));
    layout.script_drag_to((x + 90.0, y + 40.0));
    layout.script_drag_end(true);
    settle();
    held.set_visible(true);
    painted(&layout);
    settle();
    let index = layout.layout_children().iter().position(|c| c == &held).unwrap();
    assert_eq!(layout.drawn_placement(&held).map(|p| p.rect), layout.final_rects()[index], "back in its slot");
    window.destroy();
}

/// Focus in a child that hides moves where it would in a `GtkFlowBox` whose cell hides
/// (GTK's window moves it; hiding only the content leaves `GtkFlowBox` an empty cell,
/// while here the item follows its child), and keyboard navigation skips the hidden child
/// at once.
fn hidden_focus_like_flowbox() {
    let (window, layout, children) = solid_window(6);
    let flow = gtk::FlowBox::builder().min_children_per_line(3).max_children_per_line(3).build();
    let stock: Vec<gtk::Widget> = (0..6).map(|k| gtk::Button::with_label(&k.to_string()).upcast()).collect();
    for c in &stock {
        flow.append(c);
    }
    let stock_window = gtk::Window::builder().child(&flow).default_width(500).build();
    stock_window.present();
    wait_for("allocation", || flow.width() > 0);
    let index = |w: Option<gtk::Widget>, of: &[gtk::Widget]| w.and_then(|w| of.iter().position(|c| &w == c || w.is_ancestor(c) || c.is_ancestor(&w)));
    children[2].grab_focus();
    stock[2].grab_focus();
    children[2].set_visible(false);
    stock[2].parent().unwrap().set_visible(false);
    frames(&layout, 2);
    frames(&stock_window, 2);
    let ours = gtk::prelude::GtkWindowExt::focus(&window);
    let theirs = gtk::prelude::GtkWindowExt::focus(&stock_window);
    assert_eq!(index(ours.clone(), &children), index(theirs.clone(), &stock), "focus moved as in GtkFlowBox: {ours:?} / {theirs:?}");
    // The cursor skips it.
    layout.item_for(&children[1]).unwrap().grab_focus();
    assert!(move_cursor(&layout, gtk::MovementStep::VisualPositions, 1, false, false));
    let focus = gtk::prelude::GtkWindowExt::focus(&window);
    assert_eq!(index(focus, &children), Some(3), "keyboard navigation skips the hidden child");
    stock_window.destroy();
    window.destroy();
}

/// At reduced motion a hidden child's picture only fades (where it was, no shrinking, as a
/// removed one's); with animations off it is gone at once.
fn hiding_at_reduced_motion_and_off() {
    let settings = gtk::Settings::default().unwrap();
    if !settings.is_gtk_enable_animations() {
        return;
    }
    let (window, layout, children) = solid_window(4);
    let settle = || wait_for("settling", || !layout.is_animating() && layout.n_fading() == 0);
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        frames(&layout, 2);
        settle();
        let last = children[3].clone();
        let at = layout.drawn_placement(&last).unwrap().rect;
        last.set_visible(false);
        painted(&layout);
        let fading = layout.fading_of(&last);
        assert_eq!(fading.len(), 1, "a picture at reduced motion");
        assert_eq!(fading[0].0, at, "where it was");
        wait_for("fading", || layout.fading_of(&last).first().is_some_and(|f| f.1 < 0.9));
        assert_eq!(layout.fading_of(&last)[0].0, at, "it doesn't move");
        settle();
        last.set_visible(true);
        settle();
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
        frames(&layout, 2);
        settle();
    }
    settings.set_gtk_enable_animations(false);
    children[3].set_visible(false);
    painted(&layout);
    assert!(layout.fading_of(&children[3]).is_empty(), "animations off: gone at once");
    children[3].set_visible(true);
    settings.set_gtk_enable_animations(true);
    settle();
    window.destroy();
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the widget tests");
        return;
    }
    // Keep warnings and criticals (GTK logs structured, so a writer, not a handler).
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    let tests: [(&str, fn()); 31] = [
        ("measure_works_without_a_scrolled_window", measure_works_without_a_scrolled_window),
        ("builder_and_properties", builder_and_properties),
        ("keyboard_reorder", keyboard_reorder),
        ("removal_fades_out_and_can_come_back", removal_fades_out_and_can_come_back),
        ("hiding_fades_out_and_turns_around", hiding_fades_out_and_turns_around),
        ("hidden_focus_like_flowbox", hidden_focus_like_flowbox),
        ("hiding_at_reduced_motion_and_off", hiding_at_reduced_motion_and_off),
        ("selection_like_flowbox", selection_like_flowbox),
        ("rubberband", rubberband),
        ("model_binding", model_binding),
        ("filter_and_sort", filter_and_sort),
        ("filter_and_sort_models", filter_and_sort_models),
        ("flowbox_properties", flowbox_properties),
        ("spacing_animates", spacing_animates),
        ("drag_to_reorder", drag_to_reorder),
        ("layout_swap_animates", layout_swap_animates),
        ("custom_layout_places_transforms_and_draws_in_order", custom_layout_places_transforms_and_draws_in_order),
        ("features_are_up_to_the_layout", features_are_up_to_the_layout),
        ("roles_follow_the_layout_while_shown", roles_follow_the_layout_while_shown),
        ("flow_layout_matches_gtk_flowbox", flow_layout_matches_gtk_flowbox),
        ("panes_become_a_snapping_row_when_narrow", panes_become_a_snapping_row_when_narrow),
        ("spring_animation_on_the_frame_clock", spring_animation_on_the_frame_clock),
        ("reduced_motion_crossfades", reduced_motion_crossfades),
        ("timed_animation_on_the_frame_clock", timed_animation_on_the_frame_clock),
        ("slow_first_frame_does_not_jump", slow_first_frame_does_not_jump),
        ("container_slow_frame_does_not_jump", container_slow_frame_does_not_jump),
        ("container_timed_curve", container_timed_curve),
        ("sticky_section_headers", sticky_section_headers),
        ("damping_ratios_are_positive", damping_ratios_are_positive),
        ("content_change_with_a_resize", content_change_with_a_resize),
        ("removing_the_dragged_child", removing_the_dragged_child),
    ];
    for (name, test) in tests {
        let mut complaints = gtk_complaints(test);
        if name == "reduced_motion_crossfades" || name == "hiding_at_reduced_motion_and_off" {
            // Changing a GtkSettings property reloads the theme; a theme whose resources
            // aren't installed in a headless session (Yaru's) complains then. Not ours.
            complaints.retain(|c| !c.contains("Theme parser error"));
        }
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
