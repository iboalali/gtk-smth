//! `TabStripLayout` in a real container: widths and scrolling, closing with the pointer,
//! opening and closing sideways, pinned tabs, drag to reorder (on the row, past groups,
//! dragged out), groups that collapse, the selection passing on, keyboard moves, smooth
//! scrolling to the selected tab, accessible roles, right to left. GTK runs on the main
//! thread, so this test has its own `main` (`harness = false`). Without a display it is
//! skipped; any GTK warning or critical fails it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ChildLayout, Navigation, TabGroup, TabStripLayout};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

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

struct Strip {
    window: gtk::Window,
    container: AnimatedContainer,
    tabs: TabStripLayout,
    scrolled: gtk::ScrolledWindow,
}

impl Strip {
    fn settle(&self) {
        // A change queues a layout pass; let it run first.
        iterate(40);
        wait_for("settling", || !self.container.is_animating() && self.container.n_fading() == 0);
    }

    fn items(&self) -> Vec<AnimatedContainerItem> {
        self.container.layout_children_items()
    }

    fn titles(&self) -> Vec<String> {
        self.items().iter().map(|i| i.child().and_downcast::<gtk::Label>().unwrap().label().to_string()).collect()
    }

    fn rect(&self, item: &AnimatedContainerItem) -> gtk_smth::Rect {
        let n = self.items().iter().position(|i| i == item).unwrap();
        self.container.final_rects()[n].unwrap()
    }

    fn tab(&self, title: &str) -> AnimatedContainerItem {
        let n = self.titles().iter().position(|t| t == title).unwrap();
        self.items()[n].clone()
    }
}

/// A strip of `n` tabs titled "0", "1", ... in a scrolled window `width` wide; settled.
fn strip(n: usize, width: i32) -> Strip {
    let container = AnimatedContainer::new();
    let tabs = TabStripLayout::new();
    container.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
    container.set_selection_mode(gtk::SelectionMode::Browse);
    container.set_reorderable(true);
    for k in 0..n {
        container.append(&gtk::Label::builder().label(k.to_string()).height_request(30).build(), ChildLayout::default());
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&container)
        .build();
    scrolled.child().and_downcast::<gtk::Viewport>().unwrap().set_scroll_to_focus(false);
    let window = gtk::Window::builder().child(&scrolled).default_width(width).default_height(60).build();
    window.present();
    wait_for("allocation", || container.width() > 0);
    let s = Strip { window, container, tabs, scrolled };
    s.settle();
    s
}

fn widths_and_scrolling() {
    let s = strip(3, 900);
    let page = s.scrolled.hadjustment().page_size();
    // Expanding: three tabs fill the strip.
    let rects: Vec<_> = s.container.final_rects().into_iter().map(Option::unwrap).collect();
    let used = rects[2].x + rects[2].w;
    assert!((used - s.container.width() as f64).abs() <= 1.0, "{rects:?} in {}", s.container.width());
    assert!(rects.iter().all(|r| (r.w - rects[0].w).abs() <= 1.0), "alike: {rects:?}");
    // Not expanding: at most the maximum, room left at the end.
    s.tabs.set_expand_tabs(false);
    s.settle();
    assert!(s.container.final_rects().iter().all(|r| r.unwrap().w == 220.0));
    // Many tabs: each at the minimum, and the view scrolls.
    for k in 3..12 {
        s.container.append(&gtk::Label::new(Some(&k.to_string())), ChildLayout::default());
    }
    s.settle();
    assert!(s.container.final_rects().iter().all(|r| r.unwrap().w == 120.0));
    assert!(s.scrolled.hadjustment().upper() > page + 100.0, "scrolls: {} for a page of {page}", s.scrolled.hadjustment().upper());
    s.window.destroy();
}

fn open_and_close_sideways() {
    let s = strip(3, 600);
    s.container.set_time_scale(0.2);
    let label = gtk::Label::builder().label("new").height_request(30).build();
    s.container.append(&label, ChildLayout::default());
    let item = s.container.item_for(&label).unwrap();
    wait_for("the first frames", || s.container.drawn_placement(&label).is_some_and(|p| p.rect.w > 0.0));
    let final_rect = s.rect(&item);
    let drawn = s.container.drawn_placement(&label).unwrap().rect;
    assert!(drawn.w < final_rect.w, "opens from no width: {drawn:?} → {final_rect:?}");
    assert_eq!((drawn.x, drawn.h), (final_rect.x, final_rect.h), "at its place, full height");
    s.container.set_time_scale(1.0);
    s.settle();
    // Closing: a picture narrows away while the others take the room.
    s.container.remove(&label);
    assert_eq!(s.container.n_fading(), 1);
    s.settle();
    s.window.destroy();
}

fn close_with_pointer_keeps_widths() {
    let s = strip(4, 900);
    let strip_width = s.container.width();
    let width_of = |t: &str| s.rect(&s.tab(t)).w;
    let before = width_of("2");
    let place_of_3 = s.rect(&s.tab("3")).x;
    let frozen = Rc::new(Cell::new(0));
    let f = frozen.clone();
    s.tabs.connect_resize_frozen_notify(move |_| f.set(f.get() + 1));
    // The pointer is over the strip: closing tab 1 leaves the others' widths.
    s.tabs.set_pointer_inside(true);
    s.container.remove(&s.tab("1"));
    s.settle();
    assert!(s.tabs.resize_frozen());
    assert_eq!(width_of("2"), before, "widths held");
    assert!(s.rect(&s.tab("3")).x < place_of_3, "the next tab slides under the pointer");
    assert_eq!(s.container.width(), strip_width, "the strip keeps its width");
    // Another close while held: still held.
    s.container.remove(&s.tab("2"));
    s.settle();
    assert_eq!(width_of("3"), before);
    // The pointer leaves: the tabs take the room.
    s.tabs.set_pointer_inside(false);
    assert!(!s.tabs.resize_frozen());
    s.settle();
    assert!(width_of("3") > before, "{} after leaving, {before} before", width_of("3"));
    wait_for("notify", || frozen.get() == 2);
    // Without the pointer nothing is held.
    s.container.remove(&s.tab("3"));
    s.settle();
    assert!(!s.tabs.resize_frozen());
    s.window.destroy();
}

fn pinned_tabs() {
    let s = strip(4, 900);
    let three = s.tab("3");
    s.tabs.set_tab_pinned(&three, true);
    s.settle();
    assert_eq!(s.titles(), ["3", "0", "1", "2"], "to the start");
    assert!(s.tabs.is_tab_pinned(&three));
    assert!(three.has_css_class("pinned"));
    let natural = three.measure(gtk::Orientation::Horizontal, -1).1 as f64;
    assert_eq!(s.rect(&three).w, natural, "its natural width");
    // A second pinned tab goes after the first.
    s.tabs.set_tab_pinned(&s.tab("1"), true);
    s.settle();
    assert_eq!(s.titles(), ["3", "1", "0", "2"]);
    // Keyboard moves stay in the section.
    assert!(!s.container.reorder_step(&s.tab("0"), Navigation::Left), "an unpinned tab doesn't enter the pinned ones");
    assert!(!s.container.reorder_step(&s.tab("1"), Navigation::Right), "a pinned tab doesn't leave them");
    assert!(s.container.reorder_step(&s.tab("1"), Navigation::Start));
    assert_eq!(s.titles(), ["1", "3", "0", "2"]);
    assert!(s.container.reorder_step(&s.tab("0"), Navigation::End));
    assert_eq!(s.titles(), ["1", "3", "2", "0"]);
    // Unpinned: the start of the others.
    s.tabs.set_tab_pinned(&s.tab("1"), false);
    s.settle();
    assert_eq!(s.titles(), ["3", "1", "2", "0"]);
    s.window.destroy();
}

/// Where a child is drawn, in the scrolled window's coordinates (on screen).
fn on_screen(s: &Strip, item: &AnimatedContainerItem) -> f64 {
    let r = s.container.drawn_placement(item).unwrap().rect;
    s.container.compute_point(&s.scrolled, &gtk::graphene::Point::new(r.x as f32, 0.0)).unwrap().x() as f64
}

fn pinned_tabs_stay_while_the_others_scroll() {
    let s = strip(14, 500);
    let (zero, one) = (s.tab("0"), s.tab("1"));
    s.tabs.set_tab_pinned(&zero, true);
    s.tabs.set_tab_pinned(&one, true);
    s.settle();
    let adjustment = s.scrolled.hadjustment();
    assert!(adjustment.upper() > adjustment.page_size() + 300.0, "scrolls");
    let (x0, x1) = (on_screen(&s, &zero), on_screen(&s, &one));
    // Scrolled: the pinned tabs stay where they were on screen, at once (no animation).
    adjustment.set_value(400.0);
    iterate(30);
    assert!(!s.container.is_animating(), "scrolling isn't a change to animate");
    assert!((on_screen(&s, &zero) - x0).abs() < 0.5 && (on_screen(&s, &one) - x1).abs() < 0.5, "pinned tabs stay put");
    // The others scroll under them, out of sight and out of reach.
    let pinned_end = s.container.drawn_placement(&one).unwrap().rect;
    let area = s.container.visible_area();
    assert!(area.x >= pinned_end.x + pinned_end.w, "{area:?} starts after the pinned tabs {pinned_end:?}");
    let under = s.items().into_iter().find(|i| {
        let r = s.container.drawn_placement(i).unwrap().rect;
        !s.tabs.is_tab_pinned(i) && r.x < area.x && r.x + r.w > area.x
    });
    let under = under.expect("a tab partly under the pinned ones");
    assert!(!under.can_target(), "the pointer doesn't reach the part under the pinned tabs");
    let (px, py) = (pinned_end.x + pinned_end.w / 2.0, pinned_end.y + pinned_end.h / 2.0);
    assert_eq!(s.container.child_at_pos(px, py).as_ref(), Some(&one), "the pinned tab is on top");
    // Scrolling to a tab brings it out from under them.
    s.container.scroll_to(&under);
    s.settle();
    wait_for("the scroll", || s.container.final_rects()[s.items().iter().position(|i| i == &under).unwrap()].unwrap().x >= s.container.visible_area().x - 0.5);
    // Back at the start nothing is covered.
    adjustment.set_value(0.0);
    iterate(30);
    assert!(s.items().iter().all(|i| i.can_target()), "reachable again");
    assert!((on_screen(&s, &zero) - x0).abs() < 0.5);
    // Pinning a tab while scrolled: it glides from where it is to the pinned ones, without
    // a jump. (Not at the end of the strip: the pinned tab is narrower, so the strip gets
    // shorter and a view scrolled to its end would move, as in libadwaita.)
    adjustment.set_value(400.0);
    iterate(30);
    let area = s.container.visible_area();
    let last = s
        .items()
        .into_iter()
        .rev()
        .find(|i| s.container.drawn_placement(i).is_some_and(|p| p.rect.x > area.x && p.rect.x + p.rect.w < area.x + area.w))
        .expect("a tab in view");
    let before = on_screen(&s, &last);
    s.container.set_time_scale(0.2);
    s.tabs.set_tab_pinned(&last, true);
    wait_for("the first frames", || s.container.is_animating());
    iterate(20);
    let first = on_screen(&s, &last);
    assert!((first - before).abs() < 40.0, "no jump: {before} → {first}");
    s.container.set_time_scale(1.0);
    s.settle();
    let after = on_screen(&s, &last);
    assert!(after < before - 100.0, "it went to the pinned tabs: {after}");
    let scroll = adjustment.value();
    adjustment.set_value(scroll - 50.0);
    iterate(30);
    assert!((on_screen(&s, &last) - after).abs() < 0.5, "and stays there");
    s.window.destroy();
}

/// How opaque the container is drawn at a point (container coordinates), from a picture of
/// it.
fn alpha_at(container: &AnimatedContainer, x: f64, y: f64) -> f64 {
    let paintable = gtk::WidgetPaintable::new(Some(container));
    let (w, h) = (paintable.intrinsic_width(), paintable.intrinsic_height());
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, w as f64, h as f64);
    // Nothing at all (between a change and the next frame): transparent everywhere.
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

/// The attention marks at the view's edges (left, right): shown or not.
fn edge_marks(s: &Strip) -> (bool, bool) {
    let mut marks = Vec::new();
    let mut child = s.container.first_child();
    while let Some(c) = child {
        if let Some(r) = c.downcast_ref::<gtk::Revealer>().filter(|r| r.has_css_class("attention")) {
            marks.push((r.halign(), r.reveals_child()));
        }
        child = c.next_sibling();
    }
    assert_eq!(marks.len(), 2, "two marks");
    let shown = |a: gtk::Align| marks.iter().any(|&(h, r)| h == a && r);
    (shown(gtk::Align::Start), shown(gtk::Align::End))
}

fn attention_and_edge_fades() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string("animatedcontainer.solid > animatedcontaineritem { background: rgb(200, 0, 0); }");
    let display = gdk::Display::default().unwrap();
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let s = strip(14, 500);
    s.container.add_css_class("solid");
    s.settle();
    let tab0 = s.rect(&s.tab("0"));
    let y = tab0.y + tab0.h / 2.0;
    let area = s.container.visible_area();
    let middle = area.x + area.w / 2.0;
    let in_tab = s.container.final_rects().into_iter().flatten().find(|r| r.x <= middle && r.x + r.w >= middle).unwrap();
    // At the start: the tabs fade out towards the right edge, where more follow; not at
    // the left.
    assert!(alpha_at(&s.container, in_tab.x + in_tab.w / 2.0, y) > 0.95, "solid in the middle");
    assert!(alpha_at(&s.container, area.x + area.w - 2.0, y) < 0.1, "faded at the right edge");
    assert!(alpha_at(&s.container, tab0.x + 2.0, y) > 0.95, "not at the left");
    // Scrolled to the end: the other way round.
    let adjustment = s.scrolled.hadjustment();
    adjustment.set_value(adjustment.upper() - adjustment.page_size());
    iterate(30);
    let area = s.container.visible_area();
    assert!(alpha_at(&s.container, area.x + 2.0, y) < 0.1, "faded at the left edge");
    let last = s.rect(&s.tab("13"));
    assert!(alpha_at(&s.container, last.x + last.w - 2.0, y) > 0.95, "not at the right");

    // A tab out of sight on the left asks for attention: the mark at the left edge shows.
    assert_eq!(edge_marks(&s), (false, false));
    let zero = s.tab("0");
    zero.set_needs_attention(true);
    assert!(zero.has_css_class("needs-attention"));
    wait_for("the left mark", || edge_marks(&s) == (true, false));
    // In sight, no mark at the edge; under the tab, its own mark grows.
    adjustment.set_value(0.0);
    wait_for("no mark", || edge_marks(&s) == (false, false));
    let below = (tab0.x + tab0.w / 2.0, tab0.y + tab0.h + 3.0);
    wait_for("the mark under the tab", || alpha_at(&s.container, below.0, below.1) > 0.3);
    assert!(alpha_at(&s.container, below.0 - tab0.w * 0.45, below.1) < 0.05, "short, in the middle");
    // The last tab out of sight on the right.
    s.tab("13").set_needs_attention(true);
    wait_for("the right mark", || edge_marks(&s) == (false, true));
    zero.set_needs_attention(false);
    s.tab("13").set_needs_attention(false);
    wait_for("gone", || edge_marks(&s) == (false, false));
    wait_for("the mark under the tab shrinks away", || alpha_at(&s.container, below.0, below.1) < 0.05);
    gtk::style_context_remove_provider_for_display(&display, &provider);
    s.window.destroy();
}

/// The mark under a tab is sized from the tab's content when the app says what that is
/// (`set_tab_content`), as `AdwTab` measures its icon and title: 60 % of what the content
/// needs, no more than the tab gives it.
fn attention_mark_from_content() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string("animatedcontainer.solid > animatedcontaineritem { background: rgb(200, 0, 0); }");
    let display = gdk::Display::default().unwrap();
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let s = strip(3, 1200);
    s.container.add_css_class("solid");
    // A wide tab (220 px) whose middle needs 100 px: a mark of 60 px. The estimate without
    // content (the tab's width less twice its height) would give 96 px.
    let content = gtk::Label::builder().label("x").width_request(100).build();
    let tab = gtk::Box::builder().height_request(30).build();
    tab.append(&content);
    let item = s.container.insert(&tab, 3, ChildLayout::default()).unwrap();
    s.settle();
    let r = s.rect(&item);
    assert!(r.w > 200.0, "a wide tab: {}", r.w);
    let (cx, below) = (r.x + r.w / 2.0, r.y + r.h + 3.0);
    item.set_needs_attention(true);
    wait_for("the estimated mark", || alpha_at(&s.container, cx + 40.0, below) > 0.3);
    // Grown to its full width (250 ms).
    iterate(300);
    s.tabs.set_tab_content(&tab, Some(&content));
    assert_eq!(s.tabs.tab_content(&tab).as_ref(), Some(content.upcast_ref()));
    iterate(30);
    assert!(alpha_at(&s.container, cx + 25.0, below) > 0.3, "60 % of the content");
    assert!(alpha_at(&s.container, cx + 35.0, below) < 0.05, "and no wider");
    assert!(alpha_at(&s.container, cx - 35.0, below) < 0.05, "centred");
    // A small content: the 20 px minimum.
    content.set_width_request(10);
    iterate(30);
    assert!(alpha_at(&s.container, cx + 8.0, below) > 0.3 && alpha_at(&s.container, cx + 13.0, below) < 0.05, "at least 20 px");
    // Without: the estimate again.
    s.tabs.set_tab_content(&tab, None::<&gtk::Widget>);
    iterate(30);
    assert!(alpha_at(&s.container, cx + 40.0, below) > 0.3);
    item.set_needs_attention(false);
    s.settle();
    gtk::style_context_remove_provider_for_display(&display, &provider);
    s.window.destroy();
}

fn centre(s: &Strip, item: &AnimatedContainerItem) -> (f64, f64) {
    let r = s.rect(item);
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

fn drag_on_the_row() {
    let s = strip(4, 900);
    let zero = s.tab("0");
    let (x, y) = centre(&s, &zero);
    let w = s.rect(&zero).w;
    assert!(s.container.script_drag_begin((x, y)));
    // Down and right: it stays on the row; over tab 1's middle it takes its place.
    s.container.script_drag_to((x + 20.0, y + 15.0));
    iterate(20);
    assert_eq!(s.container.position_of(&zero).unwrap().1, s.rect(&zero).y, "on the row");
    s.container.script_drag_to((x + w * 0.7, y));
    iterate(20);
    assert_eq!(s.titles(), ["1", "0", "2", "3"], "covers tab 1's middle");
    // Back left past it: swaps back (no hysteresis needed).
    s.container.script_drag_to((x, y));
    iterate(20);
    assert_eq!(s.titles(), ["0", "1", "2", "3"]);
    // Past the end of the strip: kept inside.
    s.container.script_drag_to((x + 5000.0, y));
    iterate(20);
    let drawn = s.container.position_of(&zero).unwrap().0;
    assert!(drawn + w <= s.container.width() as f64, "kept in the strip: {drawn}");
    assert_eq!(s.titles(), ["1", "2", "3", "0"]);
    s.container.script_drag_end(true);
    s.settle();
    // Escape puts it back.
    let (x, y) = centre(&s, &s.tab("1"));
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 2.0 * w, y));
    iterate(20);
    assert_ne!(s.titles()[0], "1");
    s.container.script_drag_end(false);
    assert_eq!(s.titles(), ["1", "2", "3", "0"]);
    s.settle();

    // Dragged out: well below the strip it ends, and `drag-out` says which tab.
    s.container.set_can_drag_out(true);
    let out: Rc<RefCell<Option<AnimatedContainerItem>>> = Rc::default();
    let hotspot: Rc<Cell<Option<(f64, f64)>>> = Rc::default();
    let (o, h) = (out.clone(), hotspot.clone());
    s.container.connect_drag_out(move |c, item, _, _| {
        o.replace(Some(item.clone()));
        h.set(c.drag_out_hotspot());
    });
    let two = s.tab("2");
    let (x, y) = centre(&s, &two);
    let r = s.container.drawn_placement(&two).unwrap().rect;
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x, y + 15.0));
    assert!(out.borrow().is_none(), "not yet");
    s.container.script_drag_to((x, y + 200.0));
    assert_eq!(out.borrow().as_ref(), Some(&two));
    // Where it was held, though the strip kept it on the row while the pointer went down.
    let (hx, hy) = hotspot.get().expect("a hotspot in the handler");
    assert!((hx - (x - r.x)).abs() < 1.0 && (hy - (y - r.y)).abs() < 1.0, "held at ({hx}, {hy}), grabbed at ({}, {})", x - r.x, y - r.y);
    assert_eq!(s.container.drag_out_hotspot(), None, "only in the handler");
    assert!(s.container.dragged_child().is_none(), "the drag ended");
    s.settle();
    s.window.destroy();
}

fn groups() {
    let s = strip(5, 1200);
    let group = TabGroup::new("Work", &gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
    // A header before tabs 1 and 2.
    let header = gtk::Label::builder().label("Work").height_request(30).build();
    s.container.insert(&header, 1, ChildLayout::default());
    s.tabs.set_group_header(&header, Some(&group));
    let header_item = s.container.item_for(&header).unwrap();
    s.tabs.set_tab_group(&s.tab("2"), Some(&group));
    s.tabs.set_tab_group(&s.tab("1"), Some(&group));
    s.settle();
    assert_eq!(s.titles(), ["0", "Work", "2", "1", "3", "4"], "members follow the header");
    assert!(!header_item.selectable());
    assert_eq!(header_item.accessible_role(), gtk::AccessibleRole::Button);
    assert_eq!(s.tab("2").accessible_role(), gtk::AccessibleRole::Tab);
    assert_eq!(s.container.accessible_role(), gtk::AccessibleRole::TabList);
    // Positions in the set count tabs only: "tab 2 of 5", the header has none.
    assert_eq!(s.container.accessible_position(&header_item), None, "the header isn't in the set");
    assert_eq!(s.container.accessible_position(&s.tab("0")), Some((1, 5)));
    assert_eq!(s.container.accessible_position(&s.tab("2")), Some((2, 5)));
    assert_eq!(s.container.accessible_position(&s.tab("4")), Some((5, 5)));
    // The header can't be dragged, and can't be selected.
    let (hx, hy) = centre(&s, &header_item);
    assert!(!s.container.script_drag_begin((hx, hy)));
    s.container.select_child(&header_item);
    assert!(!header_item.is_selected());
    // Tab 0 dragged right passes the group as a whole.
    let zero = s.tab("0");
    let (x, y) = centre(&s, &zero);
    let group_end = s.rect(&s.tab("1"));
    assert!(s.container.script_drag_begin((x, y)));
    let w = s.rect(&zero).w;
    // Far enough that the dragged box covers the group's middle.
    let group_mid = (s.rect(&header_item).x + group_end.x + group_end.w) / 2.0;
    s.container.script_drag_to((group_mid - w / 2.0 + 10.0 + (x - s.rect(&zero).x), y));
    iterate(20);
    s.container.script_drag_end(true);
    s.settle();
    assert_eq!(s.titles(), ["Work", "2", "1", "0", "3", "4"], "after the group's last tab");
    // A tab in the group moves within it only.
    assert!(s.container.reorder_step(&s.tab("2"), Navigation::Right));
    assert_eq!(s.titles(), ["Work", "1", "2", "0", "3", "4"]);
    assert!(!s.container.reorder_step(&s.tab("2"), Navigation::Right), "the group's end");
    // Collapsing hides the tabs (they narrow away) and passes the selection on.
    s.container.select_child(&s.tab("1"));
    group.set_collapsed(true);
    assert!(s.tab("1").is_hidden_by_layout() && s.tab("2").is_hidden_by_layout());
    assert_eq!(s.container.selected_children(), [s.tab("0")], "the next shown tab");
    assert!(s.container.n_fading() >= 2, "both narrow away as pictures");
    s.settle();
    assert!(s.container.final_rects()[1].is_none(), "no space");
    // Tab 3 moved left past the collapsed group lands before its header.
    assert!(s.container.reorder_step(&s.tab("0"), Navigation::Left));
    assert_eq!(s.titles(), ["0", "Work", "1", "2", "3", "4"]);
    // Open again.
    group.set_collapsed(false);
    s.settle();
    assert!(!s.tab("1").is_hidden_by_layout());
    assert!(s.container.final_rects()[2].is_some());
    s.window.destroy();
}

/// A group no tab uses any more is let go (the strip watched every group it was ever
/// given until it was disposed): taken off its tabs and header, or its tabs closed. A
/// tab put back keeps following its group.
fn unused_groups_are_let_go() {
    let s = strip(4, 1200);
    // Taken off its only tab.
    let group = TabGroup::new("Work", &gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
    let weak = group.downgrade();
    s.tabs.set_tab_group(&s.tab("1"), Some(&group));
    s.settle();
    s.tabs.set_tab_group(&s.tab("1"), None);
    drop(group);
    s.settle();
    assert!(weak.upgrade().is_none(), "a group on no tab is let go");
    // A header and a tab: let go once neither is in it.
    let group = TabGroup::new("Home", &gdk::RGBA::new(0.9, 0.5, 0.2, 1.0));
    let weak = group.downgrade();
    let header = gtk::Label::builder().label("Home").height_request(30).build();
    s.container.insert(&header, 1, ChildLayout::default());
    s.tabs.set_group_header(&header, Some(&group));
    s.tabs.set_tab_group(&s.tab("2"), Some(&group));
    s.settle();
    s.tabs.set_tab_group(&s.tab("2"), None);
    drop(group);
    s.settle();
    assert!(weak.upgrade().is_some(), "still the header's group");
    s.tabs.set_group_header(&header, None);
    s.settle();
    assert!(weak.upgrade().is_none(), "on neither: let go");
    s.container.remove(&header);
    s.settle();
    // Its tab closed.
    let group = TabGroup::new("Play", &gdk::RGBA::new(0.2, 0.9, 0.5, 1.0));
    let weak = group.downgrade();
    s.tabs.set_tab_group(&s.tab("3"), Some(&group));
    s.settle();
    let three = s.tab("3").child().unwrap();
    s.container.remove(&three);
    drop(group);
    s.settle();
    iterate(40);
    assert!(weak.upgrade().is_none(), "a group whose tabs closed is let go");
    // A tab taken out and put back as the same item still follows its group.
    let group = TabGroup::new("Back", &gdk::RGBA::new(0.5, 0.2, 0.9, 1.0));
    let one = s.tab("1");
    s.tabs.set_tab_group(&one, Some(&group));
    s.settle();
    s.container.remove(&one);
    s.settle();
    s.container.append(&one, ChildLayout::default());
    s.settle();
    s.container.select_child(&one);
    group.set_collapsed(true);
    assert!(one.is_hidden_by_layout(), "collapsing still hides it");
    assert!(!one.is_selected(), "and passes the selection on");
    s.window.destroy();
}

/// Roles changed while no assistive technology has looked at the widgets: GTK leaves
/// their accessible objects unrealized and then answers `accessible_role` from the widget's
/// property. Run in a child process on GTK's `test` backend, so the session (a desktop
/// with a screen reader's listeners, or a headless shell with none) doesn't matter.
fn roles_without_a_screen_reader() {
    let s = strip(4, 1200);
    let group = TabGroup::new("Work", &gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
    // A header nobody has asked about.
    let header = gtk::Label::builder().label("Work").height_request(30).build();
    s.container.insert(&header, 1, ChildLayout::default());
    s.settle();
    let item = s.container.item_for(&header).unwrap();
    assert_eq!(item.accessible_role(), gtk::AccessibleRole::Tab);
    assert!(!item.at_context().property::<bool>("realized"), "nothing realized it");
    s.tabs.set_group_header(&header, Some(&group));
    assert_eq!(item.accessible_role(), gtk::AccessibleRole::Button, "unrealized: the property");
    s.tabs.set_group_header(&header, None);
    assert_eq!(item.accessible_role(), gtk::AccessibleRole::Tab, "and back");
    // A tab whose own object GTK realized before its parent's (focus does that in an
    // active window; here, naming the window its parent for a moment): its role can only
    // change on a new object, which must be realized as well.
    let tab = s.tab("2");
    tab.set_accessible_parent(Some(&s.window), None::<&gtk::Accessible>);
    tab.set_accessible_parent(None::<&gtk::Accessible>, None::<&gtk::Accessible>);
    assert!(tab.at_context().property::<bool>("realized"), "realized");
    assert!(!s.container.at_context().property::<bool>("realized"), "but not its parent");
    s.tabs.set_group_header(&tab.child().unwrap(), Some(&group));
    assert_eq!(tab.accessible_role(), gtk::AccessibleRole::Button, "realized: a new object");
    s.tabs.set_group_header(&tab.child().unwrap(), None);
    assert_eq!(tab.accessible_role(), gtk::AccessibleRole::Tab);
    s.settle();
    s.window.destroy();
}

fn selection_passes_on_and_scrolls() {
    let s = strip(12, 500);
    s.container.select_child(&s.tab("4"));
    s.settle();
    // Closing the selected tab selects the one that takes its place.
    s.container.remove(&s.tab("4"));
    assert_eq!(s.container.selected_children(), [s.tab("5")]);
    // The last one: the one before.
    s.container.select_child(&s.tab("11"));
    s.container.remove(&s.tab("11"));
    assert_eq!(s.container.selected_children(), [s.tab("10")]);
    s.settle();
    // Wrapping next and previous (Ctrl+Page Down / Up).
    assert!(s.tabs.select_next());
    assert_eq!(s.container.selected_children(), [s.tab("0")], "wraps to the first");
    assert!(s.tabs.select_previous());
    assert_eq!(s.container.selected_children(), [s.tab("10")]);
    // Selecting a tab out of view scrolls there smoothly.
    let adjustment = s.scrolled.hadjustment();
    adjustment.set_value(0.0);
    iterate(30);
    s.container.select_child(&s.tab("10"));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let v = seen.clone();
    adjustment.connect_value_changed(move |a| v.borrow_mut().push(a.value()));
    wait_for("scrolled to the end", || adjustment.value() >= adjustment.upper() - adjustment.page_size() - 1.0);
    let in_between = seen.borrow().iter().filter(|&&v| v > 1.0 && v < adjustment.upper() - adjustment.page_size() - 1.0).count();
    let animations = s.container.settings().is_gtk_enable_animations();
    assert!(in_between >= 2 || !animations, "smooth: {:?}", seen.borrow());
    s.window.destroy();
}

fn right_to_left() {
    let s = strip(3, 600);
    s.container.set_direction(gtk::TextDirection::Rtl);
    s.settle();
    let rects: Vec<_> = s.container.final_rects().into_iter().map(Option::unwrap).collect();
    assert!(rects[0].x > rects[1].x && rects[1].x > rects[2].x, "first at the right: {rects:?}");
    // Right goes back in the order.
    assert!(s.container.reorder_step(&s.tab("1"), Navigation::Right));
    assert_eq!(s.titles(), ["1", "0", "2"]);
    s.settle();
    // A drag to the left moves it on.
    let one = s.tab("1");
    let (x, y) = centre(&s, &one);
    let w = s.rect(&one).w;
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x - w * 0.7, y));
    iterate(20);
    s.container.script_drag_end(true);
    s.settle();
    assert_eq!(s.titles(), ["0", "1", "2"]);
    s.window.destroy();

    // A pinned tab stays at the right while the others scroll.
    let s = strip(14, 500);
    s.container.set_direction(gtk::TextDirection::Rtl);
    let zero = s.tab("0");
    s.tabs.set_tab_pinned(&zero, true);
    s.settle();
    let adjustment = s.scrolled.hadjustment();
    let x0 = on_screen(&s, &zero);
    assert!(x0 > 300.0, "at the right: {x0}");
    let value = adjustment.value();
    adjustment.set_value(if value > 200.0 { value - 300.0 } else { value + 300.0 });
    iterate(30);
    assert!((on_screen(&s, &zero) - x0).abs() < 0.5, "stays put");
    let area = s.container.visible_area();
    let pinned = s.container.drawn_placement(&zero).unwrap().rect;
    assert!(area.x + area.w <= pinned.x, "the others show left of it: {area:?}, {pinned:?}");
    s.window.destroy();
}

/// The attention marks shown, by where they are on screen: (at the left edge, at the
/// right edge).
fn edge_marks_on_screen(s: &Strip) -> (bool, bool) {
    let area = s.container.visible_area();
    let middle = area.x + area.w / 2.0;
    let (mut left, mut right) = (false, false);
    let mut child = s.container.first_child();
    while let Some(c) = child {
        if let Some(r) = c.downcast_ref::<gtk::Revealer>().filter(|r| r.has_css_class("attention") && r.reveals_child()) {
            let b = r.compute_bounds(&s.container).unwrap();
            if ((b.x() + b.width() / 2.0) as f64) < middle {
                left = true;
            } else {
                right = true;
            }
        }
        child = c.next_sibling();
    }
    (left, right)
}

/// Right to left, the mark shows at the edge the tab is beyond on screen.
fn right_to_left_attention() {
    let s = strip(14, 500);
    s.container.set_direction(gtk::TextDirection::Rtl);
    s.settle();
    let adjustment = s.scrolled.hadjustment();
    let mut checked = 0;
    for value in [0.0, adjustment.upper() - adjustment.page_size()] {
        adjustment.set_value(value);
        iterate(30);
        let area = s.container.visible_area();
        for title in ["0", "13"] {
            let tab = s.tab(title);
            let r = s.rect(&tab);
            let centre = r.x + r.w / 2.0;
            let want = if centre <= area.x {
                (true, false)
            } else if centre >= area.x + area.w {
                (false, true)
            } else {
                continue;
            };
            tab.set_needs_attention(true);
            wait_for("a mark", || edge_marks_on_screen(&s) != (false, false));
            iterate(30);
            assert_eq!(edge_marks_on_screen(&s), want, "tab {title} at {centre}, the view shows {area:?}");
            tab.set_needs_attention(false);
            wait_for("no mark", || edge_marks_on_screen(&s) == (false, false));
            checked += 1;
        }
    }
    assert_eq!(checked, 2, "both ends were out of sight once");
    s.window.destroy();
}

fn swapping_layouts_and_selectable() {
    let s = strip(4, 900);
    let controllers = |c: &AnimatedContainer| c.observe_controllers().n_items();
    let with_tabs = controllers(&s.container);
    // Swapped away: what `attached` installed goes (`detached`), the roles change.
    s.container.set_layout(gtk_smth::GridLayout::new().upcast_ref::<AnimatedLayoutManager>());
    s.settle();
    assert!(controllers(&s.container) < with_tabs, "controllers removed");
    assert_eq!(s.container.accessible_role(), gtk::AccessibleRole::List);
    assert_eq!(s.tab("0").accessible_role(), gtk::AccessibleRole::ListItem);
    s.container.set_layout(s.tabs.upcast_ref::<AnimatedLayoutManager>());
    s.settle();
    assert_eq!(controllers(&s.container), with_tabs, "and come back");
    assert_eq!(s.tab("0").accessible_role(), gtk::AccessibleRole::Tab);
    // An item that isn't selectable leaves the selection and can't be selected again;
    // clicking it keeps the selection where it was.
    let (one, two) = (s.tab("1"), s.tab("2"));
    s.container.select_child(&one);
    one.set_selectable(false);
    assert!(s.container.selected_children().is_empty());
    s.container.select_child(&two);
    let (x, y) = centre(&s, &one);
    s.container.script_click(x, y, 1, gdk::ModifierType::empty());
    assert_eq!(s.container.selected_children(), [two]);
    s.window.destroy();
}

fn timing_like_libadwaita() {
    use gtk_smth::motion::{Curve, Preset};
    use gtk_smth::timed::{Easing, TimedParams};
    let s = strip(3, 600);
    let ease = |ms: f64| Curve::Timed(TimedParams::new(ms / 1000.0, Easing::EASE));
    // By default the strip times its animations like `AdwTabBox`: 200 ms of `ease`.
    assert!(s.container.layout_motion());
    assert_eq!(s.container.curve(), ease(200.0));
    let before = s.container.animation_time();
    s.container.append(&gtk::Label::builder().label("3").height_request(30).build(), ChildLayout::default());
    s.settle();
    let took = s.container.animation_time() - before;
    assert!((0.19..0.24).contains(&took), "opening took {took} s");
    // A drag: the others make room over 250 ms.
    let one = s.tab("1");
    let (x, y) = centre(&s, &one);
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 40.0, y));
    assert_eq!(s.container.curve(), ease(250.0));
    s.container.script_drag_end(true);
    s.settle();
    // The app can still choose a spring: setting one turns the layout's timing off.
    s.container.set_spring(Preset::Layout.params());
    assert!(!s.container.layout_motion());
    assert_eq!(s.container.curve(), Curve::Spring(Preset::Layout.params()));
    let before = s.container.animation_time();
    s.container.remove(&s.tab("3"));
    s.settle();
    assert!(s.container.animation_time() - before > 0.3, "a spring settles later than 200 ms");
    s.container.set_layout_motion(true);
    assert_eq!(s.container.curve(), ease(200.0));
    s.window.destroy();
}

fn drop_from_outside() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string("animatedcontainer.solid > animatedcontaineritem { background: rgb(200, 0, 0); }");
    let display = gdk::Display::default().unwrap();
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let s = strip(4, 900);
    s.container.add_css_class("solid");
    s.settle();
    let (one, two) = (s.tab("1"), s.tab("2"));
    let (r1, r2) = (s.rect(&one), s.rect(&two));
    let y = r1.y + r1.h / 2.0;
    // A tab dragged in over the gap between tabs 1 and 2, held by its middle: it makes room
    // there, invisible (the drag's own picture shows it).
    let label = gtk::Label::builder().label("in").height_request(30).build();
    let hold = (60.0, 15.0);
    let item = s.tabs.begin_drop(&label, r2.x - 3.0, y, hold).expect("an item");
    assert_eq!(s.container.drop_child().as_ref(), Some(&item));
    assert_eq!(s.titles(), ["0", "1", "in", "2", "3"], "where the pointer is");
    assert!(s.rect(&two).x > r2.x, "the others make room");
    s.settle();
    let middle = s.rect(&item);
    assert!(alpha_at(&s.container, middle.x + middle.w / 2.0, y) < 0.05, "not drawn");
    // It follows the pointer like a dragged tab.
    s.container.drop_motion(s.rect(&s.tab("3")).x + 80.0, y);
    iterate(20);
    assert_eq!(s.titles(), ["0", "1", "2", "3", "in"]);
    // The drag leaves: its place closes, with no picture fading.
    s.tabs.cancel_drop();
    assert_eq!(s.titles(), ["0", "1", "2", "3"]);
    assert_eq!(s.container.n_fading(), 0);
    assert!(label.parent().is_none(), "the widget left");
    assert!(s.container.drop_child().is_none());
    s.settle();
    // Back and dropped: it stays, shows and settles into its place.
    let label = gtk::Label::builder().label("in").height_request(30).build();
    s.tabs.begin_drop(&label, r1.x + 10.0, y, hold).unwrap();
    assert_eq!(s.titles(), ["0", "in", "1", "2", "3"]);
    let item = s.tabs.finish_drop().expect("kept");
    assert!(s.container.drop_child().is_none() && s.container.dragged_child().is_none());
    assert!(!item.has_css_class("dragging"));
    s.settle();
    let r = s.rect(&item);
    assert_eq!(s.container.drawn_placement(&item).unwrap().rect, r, "in its place");
    assert!(alpha_at(&s.container, r.x + r.w / 2.0, y) > 0.95, "and drawn");
    gtk::style_context_remove_provider_for_display(&display, &provider);
    s.window.destroy();

    // In a strip that scrolls the view moves by half the new tab, and back if it leaves.
    let s = strip(14, 500);
    let adjustment = s.scrolled.hadjustment();
    adjustment.set_value(300.0);
    iterate(30);
    let r = s.rect(&s.tab("5"));
    let label = gtk::Label::builder().label("in").height_request(30).build();
    s.tabs.begin_drop(&label, r.x + 10.0, r.y + 10.0, hold).unwrap();
    let half = (label.parent().unwrap().measure(gtk::Orientation::Horizontal, -1).1 / 2) as f64;
    wait_for("the scroll", || (adjustment.value() - (300.0 + half)).abs() < 1.0);
    s.tabs.cancel_drop();
    wait_for("the scroll back", || (adjustment.value() - 300.0).abs() < 1.0);
    s.settle();
    s.window.destroy();
}

/// A strip bound to a list of titles.
fn bound_strip(store: &gio::ListStore, width: i32) -> Strip {
    let container = AnimatedContainer::new();
    let tabs = TabStripLayout::new();
    container.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
    container.set_selection_mode(gtk::SelectionMode::Browse);
    container.set_reorderable(true);
    container.bind_model(Some(store), |o| {
        let title = o.downcast_ref::<gtk::StringObject>().unwrap().string();
        gtk::Label::builder().label(title.as_str()).height_request(30).build().upcast()
    });
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&container)
        .build();
    scrolled.child().and_downcast::<gtk::Viewport>().unwrap().set_scroll_to_focus(false);
    let window = gtk::Window::builder().child(&scrolled).default_width(width).default_height(60).build();
    window.present();
    wait_for("allocation", || container.width() > 0);
    let s = Strip { window, container, tabs, scrolled };
    s.settle();
    s
}

fn store_titles(store: &gio::ListStore) -> Vec<String> {
    (0..store.n_items()).map(|k| store.item(k).and_downcast::<gtk::StringObject>().unwrap().string().to_string()).collect()
}

/// A tab dragged into a strip bound to a model: a stand-in makes room (the model doesn't
/// count it, and may change meanwhile); dropped, the app inserts the item into the model at
/// the position the drop made, and the new tab takes over the stand-in's place and motion.
fn drop_into_a_model() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string("animatedcontainer.solid > animatedcontaineritem { background: rgb(200, 0, 0); }");
    let display = gdk::Display::default().unwrap();
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let store = gio::ListStore::new::<gtk::StringObject>();
    for k in 0..4 {
        store.append(&gtk::StringObject::new(&k.to_string()));
    }
    let s = bound_strip(&store, 900);
    s.container.add_css_class("solid");
    let (r1, r2) = (s.rect(&s.tab("1")), s.rect(&s.tab("2")));
    let y = r1.y + r1.h / 2.0;
    let hold = (60.0, 15.0);
    let stand_in = gtk::Label::builder().label("in").height_request(30).build();
    let placeholder = s.tabs.begin_drop(&stand_in, r2.x - 3.0, y, hold).expect("allowed with a model");
    assert_eq!(s.titles(), ["0", "1", "in", "2", "3"]);
    assert_eq!(store.n_items(), 4, "not in the model");
    // The model changes during the drop: the stand-in keeps its neighbours, and the
    // children follow the model's positions around it.
    store.insert(0, &gtk::StringObject::new("a"));
    store.remove(4);
    assert_eq!(s.titles(), ["a", "0", "1", "in", "2"]);
    assert_eq!(store_titles(&store), ["a", "0", "1", "2"]);
    // Moving it is the container's business only.
    s.settle();
    s.container.drop_motion(s.rect(&s.tab("2")).x + 80.0, y);
    iterate(20);
    assert_eq!(s.titles(), ["a", "0", "1", "2", "in"]);
    assert_eq!(store_titles(&store), ["a", "0", "1", "2"], "the model didn't move");
    let r0 = s.rect(&s.tab("0"));
    s.container.drop_motion(r0.x + r0.w + 10.0, y);
    iterate(20);
    assert_eq!(s.titles(), ["a", "0", "in", "1", "2"]);
    s.settle();
    // Held 15 px right of its place: drawn there, not in its slot.
    let slot = s.rect(&placeholder);
    s.container.drop_motion(slot.x + hold.0 + 15.0, y);
    iterate(20);
    let before = s.container.drawn_placement(&placeholder).unwrap().rect;
    assert!((before.x - (slot.x + 15.0)).abs() < 1.0, "drawn where the pointer holds it");
    // Dropped: the app inserts into its model where the drop says.
    let dropped = gtk::StringObject::new("in");
    let asked = Cell::new(None);
    let new = s.tabs.finish_drop_with(|position| {
        asked.set(Some(position));
        store.insert(position, &dropped);
    });
    assert_eq!(asked.get(), Some(2), "the model position");
    let new = new.expect("the new tab took over");
    assert_ne!(new, placeholder);
    assert!(stand_in.parent().is_none() && placeholder.parent().is_none(), "the stand-in left");
    assert_eq!(s.titles(), ["a", "0", "in", "1", "2"]);
    assert_eq!(store_titles(&store), ["a", "0", "in", "1", "2"]);
    assert_eq!(s.container.n_fading(), 0, "no picture of the stand-in");
    assert!(s.container.drop_child().is_none() && s.container.dragged_child().is_none());
    // No jump: it starts where the stand-in was drawn and glides into its slot.
    assert_eq!(s.container.drawn_placement(&new).unwrap().rect.x, before.x);
    iterate(16);
    let x = s.container.drawn_placement(&new).unwrap().rect.x;
    assert!(x <= before.x && x > slot.x + 7.0, "on its way from the drop: {x} (from {} to {})", before.x, slot.x);
    s.settle();
    let r = s.rect(&new);
    assert_eq!(s.container.drawn_placement(&new).unwrap().rect, r, "in its place");
    assert!(alpha_at(&s.container, r.x + r.w / 2.0, y) > 0.95, "and drawn");
    // Dropped but the app adds nothing: the place closes.
    let stand_in = gtk::Label::builder().label("in").height_request(30).build();
    s.tabs.begin_drop(&stand_in, r1.x + 10.0, y, hold).unwrap();
    assert!(s.tabs.finish_drop_with(|_| {}).is_none());
    assert!(stand_in.parent().is_none());
    assert_eq!(s.titles(), store_titles(&store));
    s.settle();
    gtk::style_context_remove_provider_for_display(&display, &provider);
    s.window.destroy();
}

/// The strip a tab is dragged out of, as `AdwTabBox` does it: the view scrolls back by
/// half the tab and the widths are held as for a close under the pointer; put back
/// (the drag was cancelled), the tab opens and is scrolled into view.
fn drag_out_source_side() {
    let s = strip(14, 500);
    s.container.set_can_drag_out(true);
    let adjustment = s.scrolled.hadjustment();
    adjustment.set_value(300.0);
    iterate(30);
    let area = s.container.visible_area();
    let tab = s.items().into_iter().find(|i| {
        let r = s.rect(i);
        r.x > area.x + 10.0 && r.x + r.w < area.x + area.w - 10.0
    });
    let tab = tab.expect("a tab in view");
    let widget = tab.child().unwrap();
    let index = s.items().iter().position(|i| i == &tab).unwrap();
    let half = (tab.measure(gtk::Orientation::Horizontal, -1).1 / 2) as f64;
    let out = Rc::new(Cell::new(false));
    let o = out.clone();
    // The app takes the tab away (a drag and drop starts).
    s.container.connect_drag_out(move |c, item, _, _| {
        o.set(true);
        c.remove(&item.child().unwrap());
    });
    let (x, y) = centre(&s, &tab);
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 10.0, y));
    iterate(20);
    s.container.script_drag_to((x + 10.0, y + 300.0));
    assert!(out.get(), "dragged out");
    wait_for("the view scrolls back by half the tab", || (adjustment.value() - (300.0 - half)).abs() < 1.0);
    wait_for("the widths held", || s.tabs.resize_frozen());
    s.settle();
    // Cancelled: back where it was, from a view scrolled elsewhere. It opens there and
    // the view follows it.
    adjustment.set_value(adjustment.upper() - adjustment.page_size());
    iterate(30);
    let item = s.container.insert(&widget, index as i32, ChildLayout::default()).unwrap();
    s.settle();
    wait_for("the tab scrolled into view", || {
        let (r, a) = (s.rect(&item), s.container.visible_area());
        r.x >= a.x - 0.5 && r.x + r.w <= a.x + a.w + 0.5 && !s.container.is_animating()
    });
    assert!(!s.tabs.resize_frozen(), "a new tab lets the widths go");
    s.window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    let before = LOGGED.lock().unwrap().len();
    f();
    iterate(20);
    LOGGED.lock().unwrap()[before..].to_vec()
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the tab strip tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    if std::env::var_os("SMTH_A11Y_SUBRUN").is_some() {
        let complaints = gtk_complaints(roles_without_a_screen_reader);
        assert!(complaints.is_empty(), "GTK complained: {complaints:?}");
        return;
    }
    let tests: [(&str, fn()); 18] = [
        ("widths_and_scrolling", widths_and_scrolling),
        ("open_and_close_sideways", open_and_close_sideways),
        ("close_with_pointer_keeps_widths", close_with_pointer_keeps_widths),
        ("pinned_tabs", pinned_tabs),
        ("pinned_tabs_stay_while_the_others_scroll", pinned_tabs_stay_while_the_others_scroll),
        ("attention_and_edge_fades", attention_and_edge_fades),
        ("attention_mark_from_content", attention_mark_from_content),
        ("drag_on_the_row", drag_on_the_row),
        ("groups", groups),
        ("unused_groups_are_let_go", unused_groups_are_let_go),
        ("selection_passes_on_and_scrolls", selection_passes_on_and_scrolls),
        ("right_to_left", right_to_left),
        ("right_to_left_attention", right_to_left_attention),
        ("swapping_layouts_and_selectable", swapping_layouts_and_selectable),
        ("timing_like_libadwaita", timing_like_libadwaita),
        ("drop_from_outside", drop_from_outside),
        ("drop_into_a_model", drop_into_a_model),
        ("drag_out_source_side", drag_out_source_side),
    ];
    for (name, test) in tests {
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
    // The same binary again on GTK's test backend (read once, at the first accessible).
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .env("SMTH_A11Y_SUBRUN", "1")
        .env("GTK_A11Y", "test")
        .status()
        .unwrap();
    assert!(status.success(), "roles_without_a_screen_reader failed");
    println!("test roles_without_a_screen_reader ... ok");
}
