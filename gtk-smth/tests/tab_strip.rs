//! `TabStripLayout` in a real container: widths and scrolling, closing with the pointer,
//! opening and closing sideways, pinned tabs, drag to reorder (on the row, past groups,
//! before a group after the pinned tabs, dragged out), groups that collapse, the
//! selection passing on, keyboard moves, smooth
//! scrolling to the selected tab, accessible roles, right to left, the window-wide shortcuts
//! one by one and Escape ending a drag with the focus elsewhere (real keys, in the
//! headless session), joined tabs, a browser's multiple
//! selection and its tabs dragged together, several tabs dropped in, several tabs of a
//! cancelled drag crossfading back at reduced motion. GTK runs on the main thread, so
//! this test has its own `main` (`harness = false`). Without a display it is skipped; any
//! GTK warning or critical fails it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ChildLayout, Navigation, TabGroup, TabStripLayout, TabStripShortcuts};


static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

/// Run what the main loop has ready (idle callbacks, events) until nothing is left.
fn pending() {
    let context = glib::MainContext::default();
    for _ in 0..10_000 {
        if !context.iteration(false) {
            return;
        }
    }
}

/// Run until `widget`'s frame clock has drawn `n` more frames: a change made before is
/// laid out and drawn then, however long the frames take (a fixed time can pass on a
/// busy machine without a frame in it).
fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    // (A draw is asked for only while waiting: one left pending would leave the
    // widget's drawing empty until the next frame, which `alpha_at` reads.)
    wait_for("frames", || {
        let done = clock.frame_counter() >= start + n;
        if !done {
            widget.as_ref().queue_draw();
        }
        done
    });
}

struct Strip {
    window: gtk::Window,
    container: AnimatedContainer,
    tabs: TabStripLayout,
    scrolled: gtk::ScrolledWindow,
}

impl Strip {
    fn settle(&self) {
        // A change queues a layout pass; let it run first: two frames, however long they
        // take (nothing animates before them).
        frames(&self.container, 2);
        wait_for("settling", || !self.container.is_animating() && self.container.n_fading() == 0);
    }

    fn items(&self) -> Vec<AnimatedContainerItem> {
        self.container.layout_children_items()
    }

    /// Mid-drag, the pointer still: run until nothing moves any more, every child drawn
    /// where it was for three frames running (the first frame of a move may not step
    /// yet: it doesn't count, see `AnimationClock`).
    fn settle_drag(&self) {
        let drawn = || self.items().iter().map(|i| self.container.position_of(i)).collect::<Vec<_>>();
        let (mut last, mut still, start) = (drawn(), 0, Instant::now());
        while still < 2 {
            frames(&self.container, 1);
            let now = drawn();
            still = if now == last { still + 1 } else { 0 };
            last = now;
            assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for the drag to settle");
        }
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
    frames(&s.container, 2);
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
    frames(&s.container, 2);
    assert!(s.items().iter().all(|i| i.can_target()), "reachable again");
    assert!((on_screen(&s, &zero) - x0).abs() < 0.5);
    // Pinning a tab while scrolled: it glides from where it is to the pinned ones, without
    // a jump. (Not at the end of the strip: the pinned tab is narrower, so the strip gets
    // shorter and a view scrolled to its end would move, as in libadwaita.)
    adjustment.set_value(400.0);
    frames(&s.container, 2);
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
    frames(&s.container, 1);
    let first = on_screen(&s, &last);
    assert!((first - before).abs() < 40.0, "no jump: {before} → {first}");
    s.container.set_time_scale(1.0);
    s.settle();
    let after = on_screen(&s, &last);
    assert!(after < before - 100.0, "it went to the pinned tabs: {after}");
    let scroll = adjustment.value();
    adjustment.set_value(scroll - 50.0);
    frames(&s.container, 2);
    assert!((on_screen(&s, &last) - after).abs() < 0.5, "and stays there");
    s.window.destroy();
}

/// How opaque the container is drawn at a point (container coordinates), from a picture of
/// it.
fn alpha_at(container: &AnimatedContainer, x: f64, y: f64) -> f64 {
    let paintable = gtk::WidgetPaintable::new(Some(container));
    let (w, h) = (paintable.intrinsic_width(), paintable.intrinsic_height());
    // Nothing at all between a change (an animation's step asks for a draw) and the next
    // frame: the drawing that frame makes is read.
    let drawing = || {
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, w as f64, h as f64);
        snapshot.to_node()
    };
    let mut node = drawing();
    let start = Instant::now();
    while node.is_none() {
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for a drawing");
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        node = drawing();
    }
    let node = node.unwrap();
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
    frames(&s.container, 2);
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
    // A wide tab whose middle needs 100 px: a mark of 60 px. The estimate without content
    // (60 % of the tab's width less twice its height) is wider.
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
    // Grown to its full width (the estimate's), not only past the 60 px it shrinks to.
    let estimate = ((r.w - 2.0 * r.h) * 0.6).clamp(20.0, 180.0);
    wait_for("the mark grown", || alpha_at(&s.container, cx + estimate / 2.0 - 1.5, below) > 0.3);
    s.tabs.set_tab_content(&tab, Some(&content));
    assert_eq!(s.tabs.tab_content(&tab).as_ref(), Some(content.upcast_ref()));
    frames(&s.container, 2);
    assert!(alpha_at(&s.container, cx + 25.0, below) > 0.3, "60 % of the content");
    assert!(alpha_at(&s.container, cx + 35.0, below) < 0.05, "and no wider");
    assert!(alpha_at(&s.container, cx - 35.0, below) < 0.05, "centred");
    // A small content: the 20 px minimum.
    content.set_width_request(10);
    frames(&s.container, 2);
    assert!(alpha_at(&s.container, cx + 8.0, below) > 0.3 && alpha_at(&s.container, cx + 13.0, below) < 0.05, "at least 20 px");
    // Without: the estimate again.
    s.tabs.set_tab_content(&tab, None::<&gtk::Widget>);
    frames(&s.container, 2);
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
    frames(&s.container, 2);
    assert_eq!(s.container.position_of(&zero).unwrap().1, s.rect(&zero).y, "on the row");
    s.container.script_drag_to((x + w * 0.7, y));
    frames(&s.container, 2);
    assert_eq!(s.titles(), ["1", "0", "2", "3"], "covers tab 1's middle");
    // Back left past it: swaps back (no hysteresis needed).
    s.container.script_drag_to((x, y));
    frames(&s.container, 2);
    assert_eq!(s.titles(), ["0", "1", "2", "3"]);
    // Past the end of the strip: kept inside.
    s.container.script_drag_to((x + 5000.0, y));
    frames(&s.container, 2);
    let drawn = s.container.position_of(&zero).unwrap().0;
    assert!(drawn + w <= s.container.width() as f64, "kept in the strip: {drawn}");
    assert_eq!(s.titles(), ["1", "2", "3", "0"]);
    s.container.script_drag_end(true);
    s.settle();
    // Escape puts it back.
    let (x, y) = centre(&s, &s.tab("1"));
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 2.0 * w, y));
    frames(&s.container, 2);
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
    // The header can't be selected (dragged, it takes its group: see
    // `single_tabs_and_headers_dragged_like_chrome`).
    s.container.select_child(&header_item);
    assert!(!header_item.is_selected());
    // Tab 0 dragged right to the end of the strip passes the group (and leaves no group
    // there, as in Chrome).
    let zero = s.tab("0");
    let (x, y) = centre(&s, &zero);
    assert!(s.container.script_drag_begin((x, y)));
    for step in 1..=60 {
        s.container.script_drag_to((x + step as f64 * 20.0, y));
        frames(&s.container, 1);
    }
    s.container.script_drag_end(true);
    s.settle();
    assert_eq!(s.titles(), ["Work", "2", "1", "3", "4", "0"]);
    assert_eq!(s.tabs.tab_group(&s.tab("0")), None);
    s.container.request_reorder(&s.tab("0"), 3);
    s.settle();
    assert_eq!(s.titles(), ["Work", "2", "1", "0", "3", "4"]);
    // A keyboard step, as Chrome's: in the group a tab passes the next one; at the
    // group's end it first leaves the group where it is, and coming back it joins again
    // where it is (see `keyboard_moves_like_chrome`).
    assert!(s.container.reorder_step(&s.tab("2"), Navigation::Right));
    assert_eq!(s.titles(), ["Work", "1", "2", "0", "3", "4"]);
    assert!(s.container.reorder_step(&s.tab("2"), Navigation::Right), "out of the group");
    assert_eq!(s.titles(), ["Work", "1", "2", "0", "3", "4"]);
    assert_eq!(s.tabs.tab_group(&s.tab("2")), None);
    assert!(s.container.reorder_step(&s.tab("2"), Navigation::Left), "into it again");
    assert_eq!(s.titles(), ["Work", "1", "2", "0", "3", "4"]);
    assert_eq!(s.tabs.tab_group(&s.tab("2")).as_ref(), Some(&group));
    // Collapsing hides the tabs (they narrow away) and passes the selection on.
    s.container.select_child(&s.tab("1"));
    group.set_collapsed(true);
    assert!(s.tab("1").is_hidden_by_layout() && s.tab("2").is_hidden_by_layout());
    assert_eq!(s.container.selected_children(), [s.tab("0")], "the next shown tab");
    assert!(s.container.n_fading() >= 2, "both narrow away as pictures");
    // The layout pass that follows sees them hidden: still one picture each.
    frames(&s.container, 2);
    for tab in ["1", "2"] {
        assert!(s.container.fading_of(&s.tab(tab)).len() <= 1, "one picture of tab {tab}");
    }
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
    // The header's steps take the group past the next tab (Chrome's
    // `TabStrip::ShiftGroupRelative`).
    assert!(s.container.reorder_step(&header_item, Navigation::Right));
    assert_eq!(s.titles(), ["0", "3", "Work", "1", "2", "4"]);
    assert!(s.container.reorder_step(&header_item, Navigation::Left));
    assert_eq!(s.titles(), ["0", "Work", "1", "2", "3", "4"]);
    assert!(!s.container.reorder_step(&header_item, Navigation::End), "no Home / End for a group");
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
    frames(&s.container, 2);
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
    frames(&s.container, 2);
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
    frames(&s.container, 2);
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
    frames(&s.container, 2);
    assert!((on_screen(&s, &zero) - x0).abs() < 0.5, "stays put");
    let area = s.container.visible_area();
    let pinned = s.container.drawn_placement(&zero).unwrap().rect;
    assert!(area.x + area.w <= pinned.x, "the others show left of it: {area:?}, {pinned:?}");
    s.window.destroy();
}

/// Right to left the view scrolls the other way: by half a tab dropped in towards the
/// strip's end (the left), back when it leaves, and back by half a tab dragged out
/// towards the start, as left to right. Scroll positions here are from the strip's start
/// (the right): the adjustment's `upper - page - value`.
fn right_to_left_scrolling() {
    let rtl = |s: &Strip| {
        for w in [s.scrolled.upcast_ref::<gtk::Widget>(), &s.scrolled.child().unwrap(), s.container.upcast_ref()] {
            w.set_direction(gtk::TextDirection::Rtl);
        }
        s.settle();
    };
    let from_start = |a: &gtk::Adjustment| a.upper() - a.page_size() - a.value();
    let s = strip(14, 500);
    rtl(&s);
    let adjustment = s.scrolled.hadjustment();
    adjustment.set_value(adjustment.upper() - adjustment.page_size() - 300.0);
    frames(&s.container, 2);
    let r = s.rect(&s.tab("5"));
    let label = gtk::Label::builder().label("in").height_request(30).build();
    s.tabs.begin_drop(&label, r.x + r.w - 10.0, r.y + 10.0, (60.0, 15.0)).unwrap();
    assert_eq!(s.titles()[5], "in");
    let half = (label.parent().unwrap().measure(gtk::Orientation::Horizontal, -1).1 / 2) as f64;
    wait_for("the scroll", || (from_start(&adjustment) - (300.0 + half)).abs() < 1.0 && !s.container.is_animating());
    s.tabs.cancel_drop();
    wait_for("the scroll back", || (from_start(&adjustment) - 300.0).abs() < 1.0 && !s.container.is_animating());
    s.settle();
    s.window.destroy();

    let s = strip(14, 500);
    rtl(&s);
    s.container.set_can_drag_out(true);
    let adjustment = s.scrolled.hadjustment();
    adjustment.set_value(adjustment.upper() - adjustment.page_size() - 300.0);
    frames(&s.container, 2);
    let area = s.container.visible_area();
    let tab = s.items().into_iter().find(|i| {
        let r = s.rect(i);
        r.x > area.x + 10.0 && r.x + r.w < area.x + area.w - 10.0
    });
    let tab = tab.expect("a tab in view");
    let half = (tab.measure(gtk::Orientation::Horizontal, -1).1 / 2) as f64;
    s.container.connect_drag_out(move |c, item, _, _| c.remove(&item.child().unwrap()));
    let (x, y) = centre(&s, &tab);
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x - 10.0, y));
    frames(&s.container, 2);
    s.container.script_drag_to((x - 10.0, y + 300.0));
    wait_for("the view scrolls back by half the tab", || (from_start(&adjustment) - (300.0 - half)).abs() < 1.0 && !s.container.is_animating());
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
        frames(&s.container, 2);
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
            frames(&s.container, 2);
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
    frames(&s.container, 2);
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
    frames(&s.container, 2);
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
    frames(&s.container, 2);
    assert_eq!(s.titles(), ["a", "0", "1", "2", "in"]);
    assert_eq!(store_titles(&store), ["a", "0", "1", "2"], "the model didn't move");
    let r0 = s.rect(&s.tab("0"));
    s.container.drop_motion(r0.x + r0.w + 10.0, y);
    frames(&s.container, 2);
    assert_eq!(s.titles(), ["a", "0", "in", "1", "2"]);
    s.settle();
    // Held 15 px right of its place: drawn there, not in its slot.
    let slot = s.rect(&placeholder);
    s.container.drop_motion(slot.x + hold.0 + 15.0, y);
    frames(&s.container, 2);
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
    frames(&s.container, 1);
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
    frames(&s.container, 2);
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
    frames(&s.container, 2);
    s.container.script_drag_to((x + 10.0, y + 300.0));
    assert!(out.get(), "dragged out");
    wait_for("the view scrolls back by half the tab", || (adjustment.value() - (300.0 - half)).abs() < 1.0);
    wait_for("the widths held", || s.tabs.resize_frozen());
    s.settle();
    // Cancelled: back where it was, from a view scrolled elsewhere. It opens there and
    // the view follows it.
    adjustment.set_value(adjustment.upper() - adjustment.page_size());
    frames(&s.container, 2);
    let item = s.container.insert(&widget, index as i32, ChildLayout::default()).unwrap();
    s.settle();
    wait_for("the tab scrolled into view", || {
        let (r, a) = (s.rect(&item), s.container.visible_area());
        r.x >= a.x - 0.5 && r.x + r.w <= a.x + a.w + 0.5 && !s.container.is_animating()
    });
    assert!(!s.tabs.resize_frozen(), "a new tab lets the widths go");
    s.window.destroy();
}

/// `enabled-shortcuts` and the `shortcuts` switch over it, without keys.
fn shortcut_flags() {
    let tabs = TabStripLayout::new();
    let pspec = tabs.find_property("enabled-shortcuts").unwrap();
    assert_eq!(pspec.default_value().get::<TabStripShortcuts>().unwrap(), TabStripShortcuts::ALL_SHORTCUTS);
    assert_eq!(tabs.enabled_shortcuts(), TabStripShortcuts::ALL_SHORTCUTS, "all on, as stock");
    assert!(tabs.shortcuts());
    let notified = Rc::new(RefCell::new(Vec::<String>::new()));
    let n = notified.clone();
    tabs.connect_notify_local(None, move |_, p| n.borrow_mut().push(p.name().to_string()));
    // (GLib's notify queue decides the order.)
    let sorted = |mut v: Vec<String>| {
        v.sort();
        v
    };
    // One off: the switch stays on.
    tabs.remove_shortcuts(TabStripShortcuts::CONTROL_HOME | TabStripShortcuts::CONTROL_END);
    assert_eq!(tabs.enabled_shortcuts(), TabStripShortcuts::ALL_SHORTCUTS - TabStripShortcuts::CONTROL_HOME - TabStripShortcuts::CONTROL_END);
    assert!(tabs.shortcuts());
    assert_eq!(notified.take(), ["enabled-shortcuts"]);
    // True while some are on leaves the set as it is.
    tabs.set_shortcuts(true);
    assert!(!tabs.enabled_shortcuts().contains(TabStripShortcuts::CONTROL_HOME));
    assert!(notified.take().is_empty());
    // Off: none; on again: all.
    tabs.set_shortcuts(false);
    assert!(tabs.enabled_shortcuts().is_empty());
    assert_eq!(sorted(notified.take()), ["enabled-shortcuts", "shortcuts"]);
    tabs.set_shortcuts(true);
    assert_eq!(tabs.enabled_shortcuts(), TabStripShortcuts::ALL_SHORTCUTS);
    assert_eq!(sorted(notified.take()), ["enabled-shortcuts", "shortcuts"]);
    // The last one off turns the switch off; one on turns it on.
    tabs.set_enabled_shortcuts(TabStripShortcuts::ALT_ZERO);
    notified.take();
    tabs.remove_shortcuts(TabStripShortcuts::ALT_ZERO);
    assert!(!tabs.shortcuts());
    assert_eq!(sorted(notified.take()), ["enabled-shortcuts", "shortcuts"]);
    tabs.add_shortcuts(TabStripShortcuts::CONTROL_TAB);
    assert!(tabs.shortcuts());
    assert_eq!(tabs.enabled_shortcuts(), TabStripShortcuts::CONTROL_TAB);
    // Bits that name no shortcut are dropped by the helpers.
    tabs.add_shortcuts(TabStripShortcuts::from_bits_retain(0x1000));
    assert_eq!(tabs.enabled_shortcuts(), TabStripShortcuts::CONTROL_TAB);
    // From a `.ui` file, by the flags' nicks.
    gtk_smth::init();
    let builder = gtk::Builder::from_string(
        r#"<interface><object class="SmthTabStripLayout" id="tabs">
             <property name="enabled-shortcuts">control-tab | control-shift-tab | alt-digits</property>
           </object><object class="SmthTabStripLayout" id="off">
             <property name="shortcuts">false</property>
           </object></interface>"#,
    );
    let tabs: TabStripLayout = builder.object("tabs").unwrap();
    assert_eq!(tabs.enabled_shortcuts(), TabStripShortcuts::CONTROL_TAB | TabStripShortcuts::CONTROL_SHIFT_TAB | TabStripShortcuts::ALT_DIGITS);
    let off: TabStripLayout = builder.object("off").unwrap();
    assert!(off.enabled_shortcuts().is_empty());
}

/// Real key presses through the headless shell's remote desktop
/// (`org.gnome.Mutter.RemoteDesktop`), as a user's. Only in the test session
/// (`demos/scripts/headless.sh` sets `SMTH_TEST_SESSION`), never on a desktop.
struct Keyboard {
    bus: gio::DBusConnection,
    session: String,
    /// Key presses and releases and button presses and releases the watched window has
    /// seen (see [`Keyboard::watch`]).
    seen: Rc<Cell<u32>>,
    watching: Cell<bool>,
}

impl Keyboard {
    const CONTROL: u32 = 0xffe3;
    const SHIFT: u32 = 0xffe1;
    const ALT: u32 = 0xffe9;
    const HOME: u32 = 0xff50;
    const END: u32 = 0xff57;
    const PAGE_DOWN: u32 = 0xff56;
    const PAGE_UP: u32 = 0xff55;
    const LEFT: u32 = 0xff51;
    const RIGHT: u32 = 0xff53;
    const ONE: u32 = 0x31;
    const ESCAPE: u32 = 0xff1b;

    fn new() -> Option<Self> {
        let session = std::env::var("SMTH_TEST_SESSION").ok()?;
        if std::env::var("WAYLAND_DISPLAY").ok()? != session {
            return None;
        }
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let reply = bus
            .call_sync(
                Some("org.gnome.Mutter.RemoteDesktop"),
                "/org/gnome/Mutter/RemoteDesktop",
                "org.gnome.Mutter.RemoteDesktop",
                "CreateSession",
                None,
                Some(glib::VariantTy::new("(o)").unwrap()),
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .ok()?;
        let session = reply.child_value(0).str()?.to_string();
        let keyboard = Keyboard { bus, session, seen: Rc::default(), watching: Cell::new(false) };
        keyboard.call("Start", None);
        Some(keyboard)
    }

    fn call(&self, method: &str, args: Option<&glib::Variant>) {
        self.bus
            .call_sync(
                Some("org.gnome.Mutter.RemoteDesktop"),
                &self.session,
                "org.gnome.Mutter.RemoteDesktop.Session",
                method,
                args,
                None,
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .unwrap_or_else(|e| panic!("remote desktop {method}: {e}"));
    }

    /// Count the key and button events that reach `window` (before anything takes them):
    /// from then on each key and button waits until the window has it.
    fn watch(&self, window: &gtk::Window) {
        let events = gtk::EventControllerLegacy::new();
        events.set_propagation_phase(gtk::PropagationPhase::Capture);
        let seen = self.seen.clone();
        events.connect_event(move |_, event| {
            use gdk::EventType::*;
            if matches!(event.event_type(), KeyPress | KeyRelease | ButtonPress | ButtonRelease) {
                seen.set(seen.get() + 1);
            }
            glib::Propagation::Proceed
        });
        window.add_controller(events);
        self.watching.set(true);
    }

    /// Send an event with `method`; once watching, wait until the window has it. (The
    /// remote desktop takes the calls in order, so the pointer's motions before a button
    /// are where it is by then.)
    fn send(&self, method: &str, args: &glib::Variant, counts: bool) {
        let before = self.seen.get();
        self.call(method, Some(args));
        if counts && self.watching.get() {
            wait_for(method, || self.seen.get() > before);
        }
    }

    fn key(&self, keysym: u32, down: bool) {
        self.send("NotifyKeyboardKeysym", &(keysym, down).to_variant(), true);
    }

    /// A click with the pointer moved from the top left corner of the screen by
    /// `(x, y)`.
    fn click_at(&self, x: f64, y: f64) {
        self.send("NotifyPointerMotionRelative", &(-5000.0f64, -5000.0f64).to_variant(), false);
        self.send("NotifyPointerMotionRelative", &(x, y).to_variant(), false);
        for down in [true, false] {
            self.send("NotifyPointerButton", &(0x110i32, down).to_variant(), true);
        }
    }

    /// Make the maximized `window` active under the remote desktop's keys, with the focus
    /// on `entry`, and watch it; `any_key` is set by a key controller on the window.
    fn activate(&self, window: &gtk::Window, entry: &gtk::Entry, any_key: &Cell<bool>) {
        self.click_at(640.0, 760.0);
        entry.grab_focus();
        // The first keys the remote desktop sends may be lost: Shift (which does nothing)
        // until one arrives; then the window is active. (One that hasn't come in 50 ms is
        // taken for lost and sent again: a time to give up on it, not a wait for something
        // to happen.)
        for _ in 0..20 {
            self.chord(&[], Self::SHIFT);
            let sent = Instant::now();
            while !any_key.get() && sent.elapsed() < Duration::from_millis(50) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            }
            if any_key.get() {
                break;
            }
        }
        wait_for("the window to be active", || any_key.get() && window.is_active());
        self.watch(window);
        wait_for("the entry to have the focus", || entry.delegate().is_some_and(|d| d.has_focus()));
    }

    /// Press the modifiers, tap `keysym`, let go.
    fn chord(&self, modifiers: &[u32], keysym: u32) {
        for &m in modifiers {
            self.key(m, true);
        }
        self.key(keysym, true);
        self.key(keysym, false);
        for &m in modifiers.iter().rev() {
            self.key(m, false);
        }
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        let _ = self.bus.call_sync(
            Some("org.gnome.Mutter.RemoteDesktop"),
            &self.session,
            "org.gnome.Mutter.RemoteDesktop.Session",
            "Stop",
            None,
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        );
    }
}

/// Each window-wide shortcut that is off lets its key through to the focused entry and
/// the window; one that is on takes it (with two tabs or more), as with
/// `adw_tab_view_remove_shortcuts`.
fn shortcuts_one_by_one() {
    let Some(keyboard) = Keyboard::new() else {
        println!("not in the headless test session: skipping the key presses");
        return;
    };
    let container = AnimatedContainer::new();
    let tabs = TabStripLayout::new();
    container.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
    container.set_selection_mode(gtk::SelectionMode::Browse);
    for k in 0..3 {
        container.append(&gtk::Label::builder().label(k.to_string()).height_request(30).build(), ChildLayout::default());
    }
    let entry = gtk::Entry::builder().text("some text").build();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&container);
    column.append(&entry);
    let window = gtk::Window::builder().child(&column).default_width(600).default_height(120).build();
    // What reaches the window after the focused entry (nothing took it), and whether
    // any key came at all.
    let reached = Rc::new(RefCell::new(Vec::<gdk::Key>::new()));
    let any_key = Rc::new(Cell::new(false));
    let keys = gtk::EventControllerKey::new();
    let (r, any) = (reached.clone(), any_key.clone());
    keys.connect_key_pressed(move |_, key, _, _| {
        any.set(true);
        if !matches!(key, gdk::Key::Control_L | gdk::Key::Shift_L | gdk::Key::Alt_L) {
            r.borrow_mut().push(key);
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    // Maximized, so a click low on the screen is on it (below the entry), as under a
    // user's hands.
    window.maximize();
    window.present();
    wait_for("the window to show", || window.is_maximized() && container.width() > 0);
    keyboard.activate(&window, &entry, &any_key);

    let items = container.layout_children_items();
    let selected = || container.selected_children().first().and_then(|s| items.iter().position(|i| i == s));
    let at_end = || {
        entry.set_position(-1);
        assert_eq!(entry.position(), 9);
    };

    // Ctrl+Home, on (as stock): the strip selects the first tab, the entry keeps its cursor.
    container.select_child(&items[2]);
    at_end();
    keyboard.chord(&[Keyboard::CONTROL], Keyboard::HOME);
    wait_for("Ctrl+Home to select the first tab", || selected() == Some(0));
    assert_eq!(entry.position(), 9, "the strip took Ctrl+Home");
    // Off: the entry gets it (the cursor to the start), the selection stays.
    tabs.remove_shortcuts(TabStripShortcuts::CONTROL_HOME | TabStripShortcuts::CONTROL_END);
    container.select_child(&items[2]);
    at_end();
    keyboard.chord(&[Keyboard::CONTROL], Keyboard::HOME);
    wait_for("Ctrl+Home to reach the entry", || entry.position() == 0);
    assert_eq!(selected(), Some(2), "the strip let Ctrl+Home through");
    // Ctrl+End, off too: the entry; Ctrl+Shift+Home, still on: the strip moves the tab.
    keyboard.chord(&[Keyboard::CONTROL], Keyboard::END);
    wait_for("Ctrl+End to reach the entry", || entry.position() == 9);
    assert_eq!(selected(), Some(2));
    keyboard.chord(&[Keyboard::CONTROL, Keyboard::SHIFT], Keyboard::HOME);
    wait_for("Ctrl+Shift+Home to move the selected tab", || container.layout_children_items().first() == Some(&items[2]));
    container.request_reorder(&items[2], 2);
    wait_for("the tab back", || container.layout_children_items() == items);
    // On again: the strip takes Ctrl+End.
    tabs.add_shortcuts(TabStripShortcuts::CONTROL_END);
    container.select_child(&items[0]);
    at_end();
    entry.set_position(0);
    keyboard.chord(&[Keyboard::CONTROL], Keyboard::END);
    wait_for("Ctrl+End to select the last tab", || selected() == Some(2));
    assert_eq!(entry.position(), 0, "the strip took Ctrl+End");

    // Ctrl+Page Down: on, the next tab; off, the key goes on to the window.
    container.select_child(&items[0]);
    keyboard.chord(&[Keyboard::CONTROL], Keyboard::PAGE_DOWN);
    wait_for("Ctrl+Page Down to select the next tab", || selected() == Some(1));
    assert!(!reached.borrow().contains(&gdk::Key::Page_Down), "taken: {:?}", reached.borrow());
    tabs.remove_shortcuts(TabStripShortcuts::CONTROL_PAGE_DOWN);
    keyboard.chord(&[Keyboard::CONTROL], Keyboard::PAGE_DOWN);
    wait_for("Ctrl+Page Down to reach the window", || reached.borrow().contains(&gdk::Key::Page_Down));
    assert_eq!(selected(), Some(1));
    // Ctrl+Tab is a flag of its own: still on.
    assert!(tabs.enabled_shortcuts().contains(TabStripShortcuts::CONTROL_TAB));

    // Alt+1: on, the first tab; with ALT_DIGITS off, through to the window (Alt+0 is
    // another flag).
    reached.take();
    keyboard.chord(&[Keyboard::ALT], Keyboard::ONE);
    wait_for("Alt+1 to select the first tab", || selected() == Some(0));
    assert!(!reached.borrow().contains(&gdk::Key::_1));
    tabs.remove_shortcuts(TabStripShortcuts::ALT_DIGITS);
    assert!(tabs.enabled_shortcuts().contains(TabStripShortcuts::ALT_ZERO));
    container.select_child(&items[2]);
    keyboard.chord(&[Keyboard::ALT], Keyboard::ONE);
    wait_for("Alt+1 to reach the window", || reached.borrow().contains(&gdk::Key::_1));
    assert_eq!(selected(), Some(2));

    // All off with the switch, then on: Ctrl+Home is the strip's again.
    tabs.set_shortcuts(false);
    at_end();
    keyboard.chord(&[Keyboard::CONTROL], Keyboard::HOME);
    wait_for("Ctrl+Home to reach the entry, all off", || entry.position() == 0);
    assert_eq!(selected(), Some(2));
    tabs.set_shortcuts(true);
    at_end();
    keyboard.chord(&[Keyboard::CONTROL], Keyboard::HOME);
    wait_for("Ctrl+Home to select the first tab, all on", || selected() == Some(0));
    assert_eq!(entry.position(), 9);
    // One tab: the strip lets it through even when on, as `AdwTabView` does.
    container.remove(&items[1]);
    container.remove(&items[2]);
    wait_for("one tab", || container.layout_children_items().len() == 1);
    keyboard.chord(&[Keyboard::CONTROL], Keyboard::HOME);
    wait_for("Ctrl+Home to reach the entry with one tab", || entry.position() == 0);

    drop(keyboard);
    window.destroy();
}

/// Escape ends the strip's own drag (and a column's, and a rubber band) wherever the
/// keyboard focus is in the window, as a stock drag's Escape does: here an entry outside
/// the containers keeps the focus throughout. Without a drag Escape goes on to the
/// entry and the window; a drag in one container leaves the other alone.
fn escape_with_the_focus_outside() {
    let Some(keyboard) = Keyboard::new() else {
        println!("not in the headless test session: skipping the key presses");
        return;
    };
    let strip = AnimatedContainer::new();
    strip.set_layout(TabStripLayout::new().upcast_ref::<AnimatedLayoutManager>());
    strip.set_selection_mode(gtk::SelectionMode::Browse);
    strip.set_reorderable(true);
    // A board's column: a list of cards, multiple selection for a rubber band.
    let column = AnimatedContainer::new();
    column.set_layout(gtk_smth::ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
    column.set_reorderable(true);
    column.set_vexpand(true);
    for k in 0..4 {
        strip.append(&gtk::Label::builder().label(k.to_string()).height_request(30).build(), ChildLayout::default());
        column.append(&gtk::Label::builder().label(format!("card {k}")).height_request(40).build(), ChildLayout::default());
    }
    let entry = gtk::Entry::builder().text("some text").build();
    let page = gtk::Box::new(gtk::Orientation::Vertical, 6);
    page.append(&strip);
    page.append(&column);
    page.append(&entry);
    let window = gtk::Window::builder().child(&page).default_width(600).default_height(400).build();
    let reached = Rc::new(Cell::new(0u32));
    let any_key = Rc::new(Cell::new(false));
    let keys = gtk::EventControllerKey::new();
    let (r, any) = (reached.clone(), any_key.clone());
    keys.connect_key_pressed(move |_, key, _, _| {
        any.set(true);
        if key == gdk::Key::Escape {
            r.set(r.get() + 1);
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    window.maximize();
    window.present();
    wait_for("the window to show", || window.is_maximized() && strip.width() > 0 && column.height() > 0);
    keyboard.activate(&window, &entry, &any_key);
    let focused = || entry.delegate().is_some_and(|d| d.has_focus());
    let escape = || {
        keyboard.key(Keyboard::ESCAPE, true);
        keyboard.key(Keyboard::ESCAPE, false);
    };
    // Escape that a drag takes: it may stop before the window's own controllers see it
    // (the press), so only its release is waited for.
    let escape_taken = || {
        keyboard.send("NotifyKeyboardKeysym", &(Keyboard::ESCAPE, true).to_variant(), false);
        keyboard.key(Keyboard::ESCAPE, false);
    };
    let tabs = strip.layout_children_items();
    let cards = column.layout_children_items();
    let centre = |c: &AnimatedContainer, i: &AnimatedContainerItem| {
        let (x, y) = c.position_of(i).unwrap();
        (x + i.width() as f64 / 2.0, y + i.height() as f64 / 2.0)
    };

    // No drag: Escape reaches the window.
    escape();
    wait_for("Escape to reach the window", || reached.get() == 1);

    // The strip's own drag: tab 0 past tab 2, Escape puts it back; the focus stays.
    let (x, y) = centre(&strip, &tabs[0]);
    assert!(strip.script_drag_begin((x, y)));
    strip.script_drag_to((x + 2.5 * tabs[0].width() as f64, y));
    frames(&strip, 2);
    assert!(strip.dragged_child().is_some());
    assert_ne!(strip.layout_children_items(), tabs, "the drag moved the tab");
    escape_taken();
    wait_for("Escape to end the strip's drag", || strip.dragged_child().is_none());
    assert_eq!(strip.layout_children_items(), tabs, "back where it started");
    assert_eq!(reached.get(), 1, "the drag took Escape");
    assert!(focused(), "the focus stayed on the entry");

    // A column's drag (as on the board): the strip is left alone.
    let (x, y) = centre(&column, &cards[0]);
    assert!(column.script_drag_begin((x, y)));
    column.script_drag_to((x, y + 2.5 * cards[0].height() as f64));
    frames(&column, 2);
    assert_ne!(column.layout_children_items(), cards, "the drag moved the card");
    escape_taken();
    wait_for("Escape to end the column's drag", || column.dragged_child().is_none());
    assert_eq!(column.layout_children_items(), cards);
    assert_eq!(strip.layout_children_items(), tabs);
    assert_eq!(reached.get(), 1);
    assert!(focused());

    // A rubber band in the column: Escape ends it, nothing selected.
    column.set_selection_mode(gtk::SelectionMode::Multiple);
    let below = column.position_of(&cards[3]).unwrap().1 + cards[3].height() as f64 + 20.0;
    column.script_rubberband_begin((5.0, below.min(column.height() as f64 - 2.0)), gdk::ModifierType::empty());
    column.script_rubberband_to((column.width() as f64 / 2.0, 5.0));
    assert!(column.rubberband_rect().is_some());
    escape_taken();
    wait_for("Escape to end the rubber band", || column.rubberband_rect().is_none());
    assert!(column.selected_children().is_empty(), "a cancelled band selects nothing");
    assert_eq!(reached.get(), 1);

    // Nothing on again: Escape goes on to the window.
    escape();
    wait_for("Escape to reach the window again", || reached.get() == 2);

    drop(keyboard);
    window.destroy();
}

fn classes(item: &AnimatedContainerItem) -> Vec<&'static str> {
    ["linked", "linked-start", "linked-end", "linked-selected", "tab-active", "tab-selected"].into_iter().filter(|c| item.has_css_class(c)).collect()
}

/// Tabs joined into a unit: closer together, drawn joined, always moving as one (drag,
/// Escape, keyboard, pinning, groups), passed as a whole, and kept whole.
fn joined_tabs() {
    let s = strip(6, 900);
    let changed: Rc<RefCell<Vec<String>>> = Rc::default();
    let c = changed.clone();
    s.tabs.connect_tab_link_changed(move |_, item| c.borrow_mut().push(item.child().and_downcast::<gtk::Label>().unwrap().label().to_string()));
    assert!(s.tabs.link_tabs(&[s.tab("1")]).is_none(), "one tab is no unit");
    let link = s.tabs.link_tabs(&[s.tab("3"), s.tab("1")]).expect("a unit");
    s.settle();
    // They gather beside the first, in order, 1 px apart.
    assert_eq!(s.titles(), ["0", "1", "3", "2", "4", "5"]);
    assert_eq!(*changed.borrow(), ["1", "3"]);
    let (one, three) = (s.tab("1"), s.tab("3"));
    assert_eq!(s.tabs.linked_tabs(&link), [one.clone(), three.clone()]);
    assert_eq!(s.tabs.tab_link(&three).as_ref(), Some(&link));
    assert_eq!(s.rect(&three).x - (s.rect(&one).x + s.rect(&one).w), 1.0, "joined tabs sit 1 px apart");
    assert_eq!(s.rect(&s.tab("2")).x - (s.rect(&three).x + s.rect(&three).w), 6.0);
    assert_eq!(classes(&one), ["linked", "linked-start"]);
    assert_eq!(classes(&three), ["linked", "linked-end"]);
    s.container.select_child(&three);
    frames(&s.container, 2);
    assert!(one.has_css_class("linked-selected") && three.has_css_class("linked-selected"), "the whole unit lights up");

    // Dragging any of them lifts both; over tab 2's middle the unit takes its place.
    let (x, y) = centre(&s, &one);
    let gap = s.rect(&three).x - s.rect(&one).x;
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 20.0, y));
    frames(&s.container, 2);
    assert_eq!(s.container.dragged_children(), [one.clone(), three.clone()]);
    assert!(three.has_css_class("dragging"), "the other one is lifted too");
    let w2 = s.rect(&s.tab("2")).w;
    s.container.script_drag_to((x + w2 * 0.8, y));
    frames(&s.container, 2);
    assert_eq!(s.titles(), ["0", "2", "1", "3", "4", "5"], "the unit moved as one");
    s.settle_drag();
    let (p1, p3) = (s.container.position_of(&one).unwrap().0, s.container.position_of(&three).unwrap().0);
    assert!((p3 - p1 - gap).abs() < 0.5, "drawn together: {p1} and {p3}");
    // Escape: back where they were.
    s.container.script_drag_end(false);
    assert_eq!(s.titles(), ["0", "1", "3", "2", "4", "5"]);
    s.settle();
    assert!(!three.has_css_class("dragging"));
    // Keyboard: the unit moves past tab 2 as one, and a lone tab passes the unit whole.
    assert!(s.container.reorder_step(&three, Navigation::Right));
    assert_eq!(s.titles(), ["0", "2", "1", "3", "4", "5"]);
    assert!(s.container.reorder_step(&s.tab("2"), Navigation::Right));
    assert_eq!(s.titles(), ["0", "1", "3", "2", "4", "5"], "tab 2 passed the unit in one step");
    s.settle();
    // A lone tab dragged over the unit lands after it, not inside.
    let zero = s.tab("0");
    let (x, y) = centre(&s, &zero);
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 20.0, y));
    frames(&s.container, 2);
    s.container.script_drag_to((x + s.rect(&one).w * 0.9, y));
    frames(&s.container, 2);
    assert_eq!(s.titles()[..3], ["0", "1", "3"], "short of the unit's middle");
    s.container.script_drag_to((x + s.rect(&one).w * 1.6, y));
    frames(&s.container, 2);
    assert_eq!(s.titles()[..3], ["1", "3", "0"], "past the unit's middle: after it");
    s.container.script_drag_end(true);
    s.settle();

    // Pinned together, and drawn joined there.
    s.tabs.set_tab_pinned(&three, true);
    s.settle();
    assert_eq!(s.titles()[..2], ["1", "3"]);
    assert!(s.tabs.is_tab_pinned(&one) && s.tabs.is_tab_pinned(&three));
    assert_eq!(s.rect(&three).x - (s.rect(&one).x + s.rect(&one).w), 1.0);
    s.tabs.set_tab_pinned(&one, false);
    s.settle();
    assert!(!s.tabs.is_tab_pinned(&one) && !s.tabs.is_tab_pinned(&three));
    // In a group together.
    let group = TabGroup::new("g", &gdk::RGBA::BLUE);
    s.tabs.set_tab_group(&one, Some(&group));
    assert_eq!(s.tabs.tab_group(&three).as_ref(), Some(&group));
    s.tabs.set_tab_group(&three, None);
    assert!(s.tabs.tab_group(&one).is_none());
    s.settle();

    // Kept whole: one tab moved away alone (by the app or its model) brings the other.
    let order = s.titles();
    let at = order.iter().position(|t| t == "1").unwrap();
    assert_eq!(order[at + 1], "3");
    s.container.request_reorder(&three, 5);
    s.tabs.check_links();
    let t = s.titles();
    assert_eq!(t[t.len() - 2..], ["1", "3"], "gathered beside the moved tab: {t:?}");
    s.settle();
    // A tab opened inside the unit goes after it.
    let at = s.titles().iter().position(|x| x == "3").unwrap();
    s.container.insert(&gtk::Label::builder().label("new").height_request(30).build(), at as i32, ChildLayout::default());
    s.tabs.check_links();
    let t = s.titles();
    let n = t.iter().position(|x| x == "new").unwrap();
    assert_eq!(t[n - 2..=n], ["1", "3", "new"], "{t:?}");
    s.settle();
    // Unjoined from the middle of a unit of three: after the unit.
    let four = s.tab("4");
    s.tabs.set_tab_link(&four, Some(&link));
    let t = s.titles();
    let n = t.iter().position(|x| x == "1").unwrap();
    assert_eq!(t[n..n + 3], ["1", "3", "4"]);
    s.settle();
    s.tabs.set_tab_link(&three, None);
    let t = s.titles();
    assert_eq!(t[n..n + 3], ["1", "4", "3"], "after the unit: {t:?}");
    assert!(!classes(&three).iter().any(|c| c.starts_with("linked")), "{:?}", classes(&three));
    s.settle();
    // Closed: the one left is a tab of its own again.
    changed.borrow_mut().clear();
    let four_widget = four.child().unwrap();
    s.container.remove(&four_widget);
    s.tabs.check_links();
    assert!(s.tabs.tab_link(&one).is_none(), "the unit came apart");
    wait_for("tab-link-changed", || !changed.borrow().is_empty());
    assert_eq!(*changed.borrow(), ["1"]);
    assert!(!classes(&one).iter().any(|c| c.starts_with("linked")), "{:?}", classes(&one));
    s.settle();
    s.window.destroy();
}

/// A browser's multiple selection: an active tab, Ctrl and Shift, and a selected set that
/// drags, moves and leaves together.
fn multiple_selection_like_a_browser() {
    let s = strip(6, 900);
    s.container.set_selection_mode(gtk::SelectionMode::Multiple);
    let click = |title: &str, mods: gdk::ModifierType| {
        let (x, y) = centre(&s, &s.tab(title));
        s.container.script_click(x, y, 1, mods);
    };
    let selected = || s.tabs.selected_tabs().iter().map(|i| i.child().and_downcast::<gtk::Label>().unwrap().label().to_string()).collect::<Vec<_>>();
    let active = || s.tabs.active_tab().map(|i| i.child().and_downcast::<gtk::Label>().unwrap().label().to_string());
    let none = gdk::ModifierType::empty();
    let (ctrl, shift) = (gdk::ModifierType::CONTROL_MASK, gdk::ModifierType::SHIFT_MASK);
    click("1", none);
    assert_eq!((selected(), active()), (vec!["1".to_string()], Some("1".into())));
    click("3", ctrl);
    assert_eq!((selected(), active()), (vec!["1".to_string(), "3".into()], Some("3".into())), "Ctrl adds and activates");
    assert_eq!(classes(&s.tab("1")), ["tab-selected"]);
    assert_eq!(classes(&s.tab("3")), ["tab-active"]);
    click("5", shift);
    assert_eq!(selected(), ["3", "4", "5"], "Shift: from the anchor");
    assert_eq!(active(), Some("5".into()));
    click("0", ctrl | shift);
    assert_eq!(selected(), ["0", "1", "2", "3", "4", "5"], "Ctrl+Shift adds the range");
    click("5", ctrl);
    assert_eq!(selected(), ["0", "1", "2", "3", "4"], "Ctrl takes the active tab out");
    assert_eq!(active(), Some("0".into()), "the first selected becomes active");
    click("2", none);
    assert_eq!((selected(), active()), (vec!["2".to_string()], Some("2".into())), "a click selects only it");
    click("2", ctrl);
    assert_eq!(selected(), ["2"], "the last one stays");
    // Switching tabs (shortcuts, the app) selects only the new active tab.
    click("4", ctrl);
    assert!(s.tabs.select_next());
    assert_eq!((selected(), active()), (vec!["5".to_string()], Some("5".into())));
    s.tabs.set_active_tab(&s.tab("1"));
    assert_eq!((selected(), active()), (vec!["1".to_string()], Some("1".into())));

    // Dragging a selected tab takes the others: they gather beside it and keep their order.
    click("4", ctrl);
    let (one, four) = (s.tab("1"), s.tab("4"));
    let (x, y) = centre(&s, &four);
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x - 20.0, y));
    frames(&s.container, 2);
    assert_eq!(s.titles(), ["0", "2", "3", "1", "4", "5"], "gathered before the dragged tab");
    assert_eq!(s.container.dragged_children(), [one.clone(), four.clone()]);
    s.settle_drag();
    let (p1, p4) = (s.container.position_of(&one).unwrap().0, s.container.position_of(&four).unwrap().0);
    assert!((p4 - p1 - (s.rect(&one).w + 6.0)).abs() < 0.5, "drawn side by side: {p1} {p4}");
    // Over tab 3's middle: the run takes its place.
    s.container.script_drag_to((x - s.rect(&s.tab("3")).w * 0.8, y));
    frames(&s.container, 2);
    assert_eq!(s.titles(), ["0", "2", "1", "4", "3", "5"]);
    // Escape: each back where it was.
    s.container.script_drag_end(false);
    assert_eq!(s.titles(), ["0", "1", "2", "3", "4", "5"]);
    s.settle();
    assert_eq!(selected(), ["1", "4"], "still selected");
    // A press on a tab that isn't selected drags it alone (and selects it).
    let (x, y) = centre(&s, &s.tab("2"));
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 20.0, y));
    frames(&s.container, 2);
    assert_eq!(s.container.dragged_children(), [s.tab("2")]);
    s.container.script_drag_end(false);
    s.settle();
    // Keyboard: only the tab moves, whatever else is selected, as Chrome's
    // `TabStripModel::MoveTabRelative`.
    click("1", none);
    click("3", ctrl);
    assert!(s.container.reorder_step(&s.tab("3"), Navigation::Right));
    assert_eq!(s.titles(), ["0", "1", "2", "4", "3", "5"]);
    assert_eq!(selected(), ["1", "3"], "still selected");
    // Joined tabs count whole: with tab 5 joined to 0, selecting 0 drags 5 as well.
    s.settle();
    s.tabs.link_tabs(&[s.tab("0"), s.tab("5")]).unwrap();
    s.settle();
    click("0", none);
    click("4", ctrl);
    let (x, y) = centre(&s, &s.tab("4"));
    s.container.set_can_drag_out(true);
    let out: Rc<RefCell<Vec<AnimatedContainerItem>>> = Rc::default();
    let o = out.clone();
    let handler = s.container.connect_drag_out(move |c, _, _, _| {
        o.replace(c.drag_out_children());
    });
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x, y + 15.0));
    frames(&s.container, 2);
    s.container.script_drag_to((x, y + 300.0));
    let titles: Vec<String> = out.borrow().iter().map(|i| i.child().and_downcast::<gtk::Label>().unwrap().label().to_string()).collect();
    assert_eq!(titles, ["0", "5", "4"], "all of them, in order");
    assert!(s.container.drag_out_children().is_empty(), "only in the handler");
    s.container.disconnect(handler);
    s.settle();
    s.window.destroy();
}

/// Several tabs dragged in together, without and with a bound model.
fn drop_many_from_outside() {
    let s = strip(4, 900);
    let (r1, r2) = (s.rect(&s.tab("1")), s.rect(&s.tab("2")));
    let y = r1.y + r1.h / 2.0;
    let widgets: Vec<gtk::Widget> = ["a", "b"].iter().map(|t| gtk::Label::builder().label(*t).height_request(30).build().upcast()).collect();
    // Held by the second.
    let items = s.tabs.begin_drop_many(&widgets, 1, r2.x - 3.0, y, (60.0, 15.0));
    assert_eq!(items.len(), 2);
    assert_eq!(s.container.drop_children(), items);
    assert_eq!(s.container.drop_child().as_ref(), Some(&items[1]));
    assert_eq!(s.titles(), ["0", "1", "a", "b", "2", "3"]);
    s.settle_drag();
    s.container.drop_motion(s.rect(&s.tab("3")).x + 200.0, y);
    frames(&s.container, 2);
    assert_eq!(s.titles(), ["0", "1", "2", "3", "a", "b"], "as one");
    let kept = s.tabs.finish_drop_many();
    assert_eq!(kept, items);
    assert!(s.container.drop_child().is_none());
    s.settle();
    s.window.destroy();

    let store = gio::ListStore::new::<gtk::StringObject>();
    for k in 0..4 {
        store.append(&gtk::StringObject::new(&k.to_string()));
    }
    let s = bound_strip(&store, 900);
    let r1 = s.rect(&s.tab("1"));
    let widgets: Vec<gtk::Widget> = ["a", "b"].iter().map(|t| gtk::Label::builder().label(*t).height_request(30).build().upcast()).collect();
    s.tabs.begin_drop_many(&widgets, 0, r1.x + 10.0, y, (60.0, 15.0));
    assert_eq!(s.titles(), ["0", "a", "b", "1", "2", "3"]);
    assert_eq!(store.n_items(), 4);
    // The model changes meanwhile: the stand-ins keep together.
    store.remove(0);
    assert_eq!(s.titles(), ["a", "b", "1", "2", "3"]);
    let new = s.tabs.finish_drop_many_with(|position| {
        assert_eq!(position, 0);
        store.splice(position, 0, &[gtk::StringObject::new("a"), gtk::StringObject::new("b")]);
    });
    assert_eq!(new.len(), 2);
    assert_eq!(s.titles(), ["a", "b", "1", "2", "3"]);
    assert_eq!(store_titles(&store), ["a", "b", "1", "2", "3"]);
    assert!(widgets.iter().all(|w| w.parent().is_none()), "the stand-ins left");
    s.settle();
    // Joined tabs in a bound strip: the model follows the unit's moves.
    s.tabs.link_tabs(&[s.tab("1"), s.tab("3")]).unwrap();
    s.settle();
    assert_eq!(store_titles(&store), ["a", "b", "1", "3", "2"]);
    assert!(s.container.reorder_step(&s.tab("1"), Navigation::End));
    assert_eq!(store_titles(&store), ["a", "b", "2", "1", "3"]);
    assert!(s.container.reorder_step(&s.tab("3"), Navigation::Start));
    assert_eq!(store_titles(&store), ["1", "3", "a", "b", "2"]);
    s.settle();
    s.window.destroy();
}

/// Checks every painted frame: each unit of joined tabs is laid out side by side (by the
/// boxes the last layout pass gave, and in the container's order), and the GTK sibling
/// order (what keyboard focus and screen readers follow) is the container's order.
struct UnitWatch {
    clock: gdk::FrameClock,
    handler: Option<glib::SignalHandlerId>,
    bad: Rc<RefCell<Vec<String>>>,
    frames: Rc<Cell<u32>>,
}

impl UnitWatch {
    fn new(s: &Strip) -> Self {
        let clock = s.container.frame_clock().expect("a frame clock");
        let (container, tabs) = (s.container.clone(), s.tabs.clone());
        let bad: Rc<RefCell<Vec<String>>> = Rc::default();
        let frames: Rc<Cell<u32>> = Rc::default();
        let (b, f) = (bad.clone(), frames.clone());
        let handler = clock.connect_after_paint(move |_| {
            f.set(f.get() + 1);
            let items = container.layout_children_items();
            let title = |i: &AnimatedContainerItem| i.child().and_downcast::<gtk::Label>().map(|l| l.label().to_string()).unwrap_or_default();
            let rects = container.final_rects();
            let mut placed: Vec<(f64, usize)> = (0..items.len()).filter_map(|n| rects.get(n).copied().flatten().map(|r| (r.x, n))).collect();
            placed.sort_by(|a, b| a.0.total_cmp(&b.0));
            let by_place: Vec<usize> = placed.iter().map(|p| p.1).collect();
            let by_order: Vec<usize> = (0..items.len()).collect();
            let mut seen = Vec::new();
            for item in &items {
                let Some(link) = tabs.tab_link(item) else { continue };
                if seen.contains(&link) {
                    continue;
                }
                seen.push(link.clone());
                for (what, order) in [("on screen", &by_place), ("in order", &by_order)] {
                    let at: Vec<usize> = (0..order.len()).filter(|&k| tabs.tab_link(&items[order[k]]).as_ref() == Some(&link)).collect();
                    if at.len() > 1 && at[at.len() - 1] - at[0] + 1 != at.len() {
                        let shown: Vec<String> = order.iter().map(|&n| title(&items[n])).collect();
                        b.borrow_mut().push(format!("a unit apart {what}: {shown:?}"));
                    }
                }
            }
            let mut siblings = Vec::new();
            let mut child = container.first_child();
            while let Some(c) = child {
                if let Some(item) = c.downcast_ref::<AnimatedContainerItem>()
                    && items.contains(item)
                {
                    siblings.push(item.clone());
                }
                child = c.next_sibling();
            }
            if siblings != items {
                b.borrow_mut().push("the sibling order isn't the container's".to_string());
            }
        });
        UnitWatch { clock, handler: Some(handler), bad, frames }
    }

    /// Run `step`, let everything settle and check every frame drawn meanwhile.
    fn step(&self, s: &Strip, what: &str, step: impl FnOnce()) {
        let frames = self.frames.get();
        step();
        s.settle();
        assert!(self.frames.get() > frames, "{what}: no frame was drawn");
        let bad = self.bad.take();
        assert!(bad.is_empty(), "{what}: {bad:?}");
    }
}

impl Drop for UnitWatch {
    fn drop(&mut self) {
        if let Some(handler) = self.handler.take() {
            self.clock.disconnect(handler);
        }
    }
}

/// The tabs of every unit in the strip side by side, in the container and on screen.
fn units_whole(s: &Strip) -> bool {
    let items = s.items();
    items.iter().filter_map(|i| s.tabs.tab_link(i)).all(|link| {
        let at: Vec<usize> = (0..items.len()).filter(|&n| s.tabs.tab_link(&items[n]).as_ref() == Some(&link)).collect();
        at[at.len() - 1] - at[0] + 1 == at.len()
    })
}

/// A unit of joined tabs is never drawn apart, not even for a frame: whatever splits it
/// (the app's moves and inserts, the keyboard, a drag, joining, unjoining, pinning,
/// groups) is put right before the strip is laid out, and the tabs glide to their places
/// in one movement.
fn joined_tabs_never_shown_apart() {
    let s = strip(8, 1000);
    let w = UnitWatch::new(&s);
    w.step(&s, "join", || {
        s.tabs.link_tabs(&[s.tab("1"), s.tab("2")]).unwrap();
    });
    let (one, two) = (s.tab("1"), s.tab("2"));
    // The app moves one tab of the unit alone, through `reorder` and directly.
    w.step(&s, "request_reorder", || {
        s.container.request_reorder(&two, 6);
    });
    assert_eq!(s.titles()[5..], ["1", "2", "7"], "gathered beside the moved tab");
    w.step(&s, "move_to", || s.container.move_to(&one, 0));
    assert_eq!(s.titles()[..2], ["1", "2"]);
    w.step(&s, "move_after", || s.container.move_after(&two, Some(&s.tab("5"))));
    assert!(units_whole(&s));
    // A tab opened or moved inside the unit goes after it.
    w.step(&s, "insert inside", || {
        let at = s.items().iter().position(|i| i == &two).unwrap();
        s.container.insert(&gtk::Label::builder().label("new").height_request(30).build(), at as i32, ChildLayout::default());
    });
    let t = s.titles();
    let n = t.iter().position(|x| x == "new").unwrap();
    assert_eq!(t[n - 2..=n], ["1", "2", "new"], "{t:?}");
    w.step(&s, "move inside", || {
        let at = s.items().iter().position(|i| i == &two).unwrap();
        s.container.move_to(&s.tab("0"), at - 1);
    });
    assert!(units_whole(&s), "{:?}", s.titles());
    // The keyboard: a lone tab passes the unit whole, the unit moves as one.
    w.step(&s, "keyboard", || {
        let before = s.items().iter().position(|i| i == &one).unwrap();
        let lone = s.items()[before - 1].clone();
        assert!(s.container.reorder_step(&lone, Navigation::Right));
        assert!(s.container.reorder_step(&two, Navigation::Start));
        assert!(s.container.reorder_step(&one, Navigation::End));
    });
    assert!(units_whole(&s));
    // A drag of a lone tab over the unit, dropped there.
    w.step(&s, "drag", || {
        let first = s.items()[0].clone();
        let at = s.items().iter().position(|i| i == &one).unwrap();
        s.container.move_to(&first, 0);
        let (x, y) = centre(&s, &first);
        assert!(s.container.script_drag_begin((x, y)));
        s.container.script_drag_to((x + 20.0, y));
        frames(&s.container, 2);
        let target = s.rect(&s.items()[at]);
        s.container.script_drag_to((target.x + target.w * 0.5, y));
        frames(&s.container, 2);
        s.container.script_drag_end(true);
    });
    assert!(units_whole(&s));
    // Joining a tab from afar, two apart from each other, unjoining from the middle.
    w.step(&s, "set_tab_link", || {
        let link = s.tabs.tab_link(&one).unwrap();
        s.tabs.set_tab_link(&s.tab("0"), Some(&link));
    });
    assert_eq!(s.tabs.linked_tabs(&s.tabs.tab_link(&one).unwrap()).len(), 3);
    w.step(&s, "unjoin from the middle", || s.tabs.set_tab_link(&two, None));
    w.step(&s, "link_tabs", || {
        s.tabs.link_tabs(&[s.tab("3"), s.tab("6")]).unwrap();
    });
    // Pinning and groups take the unit along.
    w.step(&s, "pin", || s.tabs.set_tab_pinned(&s.tab("6"), true));
    w.step(&s, "unpin", || s.tabs.set_tab_pinned(&s.tab("3"), false));
    let group = TabGroup::new("g", &gdk::RGBA::BLUE);
    w.step(&s, "group", || s.tabs.set_tab_group(&s.tab("6"), Some(&group)));
    w.step(&s, "ungroup", || s.tabs.set_tab_group(&s.tab("3"), None));
    // Closing a tab of a unit of three keeps the other two together.
    w.step(&s, "join a third", || {
        let link = s.tabs.tab_link(&one).unwrap();
        s.tabs.set_tab_link(&s.tab("7"), Some(&link));
    });
    w.step(&s, "close", || s.container.remove(&s.tab("0").child().unwrap()));
    assert!(units_whole(&s), "{:?}", s.titles());

    // An app that keeps the order itself and moves the tabs later (a `reorder` handler
    // that answers in its own time, as a relm4 factory does): shown whole meanwhile.
    let container = s.container.clone();
    // (The app's moves asked for and made.)
    let (asked, made) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (a, m) = (asked.clone(), made.clone());
    let handler = s.container.connect_reorder(move |_, item, position| {
        let (container, item, m) = (container.clone(), item.clone(), m.clone());
        a.set(a.get() + 1);
        glib::timeout_add_local_once(Duration::from_millis(50), move || {
            container.move_to(&item, position as usize);
            m.set(m.get() + 1);
        });
        true
    });
    w.step(&s, "an app that moves later", || {
        let link = s.tabs.tab_link(&one).unwrap();
        let members = s.tabs.linked_tabs(&link);
        let last = s.items().len() - 1;
        container_move_later(&s.container, &members[0], last);
        wait_for("the app's moves", || asked.get() > 0 && made.get() == asked.get());
    });
    assert!(units_whole(&s), "{:?}", s.titles());
    s.container.disconnect(handler);

    // A sort decides the order: a unit it splits comes apart instead.
    w.step(&s, "sorted", || {
        s.container.set_sort_func(|a, b| {
            let n = |i: &AnimatedContainerItem| i.child().and_downcast::<gtk::Label>().unwrap().label().parse::<i32>().unwrap_or(99);
            n(a).cmp(&n(b))
        });
    });
    assert!(units_whole(&s), "{:?}", s.titles());
    s.container.unset_sort_func();
    drop(w);
    s.window.destroy();
}

/// What an app does when it keeps the order itself and moves later: the move it makes.
fn container_move_later(container: &AnimatedContainer, item: &AnimatedContainerItem, to: usize) {
    let (container, item) = (container.clone(), item.clone());
    glib::timeout_add_local_once(Duration::from_millis(10), move || container.move_to(&item, to));
}

/// The same with a bound model: a change of the model that splits a unit (a move in one
/// `items-changed`, a remove and an insert, an item inserted inside) is put right in the
/// model before the strip is laid out, so the model's order and the strip's agree, and
/// no frame shows the unit apart.
fn joined_tabs_never_shown_apart_with_a_model() {
    let store = gio::ListStore::new::<gtk::StringObject>();
    for k in 0..7 {
        store.append(&gtk::StringObject::new(&k.to_string()));
    }
    let s = bound_strip(&store, 1000);
    let w = UnitWatch::new(&s);
    w.step(&s, "join", || {
        s.tabs.link_tabs(&[s.tab("1"), s.tab("2")]).unwrap();
    });
    assert_eq!(store_titles(&store), ["0", "1", "2", "3", "4", "5", "6"]);
    let object = |t: &str| (0..store.n_items()).find_map(|k| store.item(k).and_downcast::<gtk::StringObject>().filter(|o| o.string() == t)).unwrap();
    let position = |t: &str| store_titles(&store).iter().position(|x| x == t).unwrap() as u32;
    // One `items-changed` that moves a tab of the unit to the end.
    w.step(&s, "splice", || {
        let two = object("2");
        let at = position("2");
        let mut rest: Vec<gtk::StringObject> = (at + 1..store.n_items()).map(|k| store.item(k).and_downcast().unwrap()).collect();
        rest.push(two);
        store.splice(at, store.n_items() - at, &rest);
    });
    assert_eq!(store_titles(&store), ["0", "3", "4", "5", "6", "1", "2"]);
    assert_eq!(s.titles(), store_titles(&store));
    // Taken out and put back elsewhere in two changes.
    w.step(&s, "remove and insert", || {
        let one = object("1");
        store.remove(position("1"));
        store.insert(1, &one);
    });
    assert_eq!(store_titles(&store), ["0", "1", "2", "3", "4", "5", "6"]);
    assert_eq!(s.titles(), store_titles(&store));
    // A new item inside the unit goes after it, in the model too.
    w.step(&s, "insert inside", || store.insert(2, &gtk::StringObject::new("new")));
    assert_eq!(store_titles(&store), ["0", "1", "2", "new", "3", "4", "5", "6"]);
    assert_eq!(s.titles(), store_titles(&store));
    // The keyboard and the app's own moves through `reorder`.
    w.step(&s, "keyboard", || {
        assert!(s.container.reorder_step(&s.tab("0"), Navigation::Right));
        assert!(s.container.reorder_step(&s.tab("2"), Navigation::End));
    });
    assert_eq!(s.titles(), store_titles(&store));
    w.step(&s, "request_reorder", || {
        s.container.request_reorder(&s.tab("1"), 0);
    });
    assert_eq!(s.titles(), store_titles(&store));
    assert!(units_whole(&s), "{:?}", s.titles());
    // A change made while a frame is under way (in a tick callback, maybe after the
    // container's own): shown whole in that frame, the model put right after.
    w.step(&s, "in a frame", || {
        let store = store.clone();
        let done = Rc::new(Cell::new(false));
        let d = done.clone();
        s.container.add_tick_callback(move |_, _| {
            let two = (0..store.n_items()).find(|&k| store.item(k).and_downcast::<gtk::StringObject>().unwrap().string() == "2").unwrap();
            let object = store.item(two).unwrap();
            store.remove(two);
            store.append(&object);
            d.set(true);
            glib::ControlFlow::Break
        });
        wait_for("the tick", || done.get());
    });
    assert_eq!(s.titles(), store_titles(&store));
    assert!(units_whole(&s), "{:?}", s.titles());
    w.step(&s, "pin", || s.tabs.set_tab_pinned(&s.tab("2"), true));
    assert_eq!(s.titles(), store_titles(&store));
    assert_eq!(s.titles()[..2], ["1", "2"]);
    drop(w);
    s.window.destroy();
}

/// One painted frame: each child's title, where it is drawn along the row, and whether
/// it is being dragged.
type Frame = Vec<(String, f64, bool)>;

/// Where every child is drawn in every painted frame (by title, along the row), and
/// which children are being dragged then.
struct DrawLog {
    clock: gdk::FrameClock,
    handler: Option<glib::SignalHandlerId>,
    frames: Rc<RefCell<Vec<Frame>>>,
}

impl DrawLog {
    fn new(s: &Strip) -> Self {
        let clock = s.container.frame_clock().expect("a frame clock");
        let container = s.container.clone();
        let frames: Rc<RefCell<Vec<Frame>>> = Rc::default();
        let f = frames.clone();
        let handler = clock.connect_after_paint(move |_| {
            let dragged = container.dragged_children();
            let row = container
                .layout_children_items()
                .iter()
                .filter_map(|i| {
                    let title = i.child().and_downcast::<gtk::Label>()?.label().to_string();
                    let x = container.drawn_placement(i)?.rect.x;
                    Some((title, x, dragged.contains(i)))
                })
                .collect();
            f.borrow_mut().push(row);
        });
        DrawLog { clock, handler: Some(handler), frames }
    }

    fn take(&self) -> Vec<Frame> {
        self.frames.take()
    }
}

impl Drop for DrawLog {
    fn drop(&mut self) {
        if let Some(h) = self.handler.take() {
            self.clock.disconnect(h);
        }
    }
}

/// Where `title` is drawn in each of `frames` (`None` where it isn't).
fn track(frames: &[Frame], title: &str) -> Vec<Option<f64>> {
    frames.iter().map(|f| f.iter().find(|(t, _, _)| t == title).map(|(_, x, _)| *x)).collect()
}

/// From the frame a drag was let go on: each of `titles` glides from where it was drawn
/// to where it lands, in every frame: no step back, none larger than a third of the way,
/// none before the first, and it ends there.
fn glides_to(frames: &[Frame], titles: &[&str], s: &Strip) {
    for title in titles {
        let xs: Vec<f64> = track(frames, title).into_iter().flatten().collect();
        let end = s.rect(&s.tab(title)).x;
        assert!(xs.len() >= 3, "{title}: frames {xs:?}");
        let start = xs[0];
        let way = (end - start).abs();
        for pair in xs.windows(2) {
            let step = pair[1] - pair[0];
            assert!(step * (end - start).signum() >= -0.5, "{title}: no step back ({start} → {end}): {xs:?}");
            assert!(step.abs() <= way / 3.0 + 1.0, "{title}: no jump ({start} → {end}): {xs:?}");
        }
        assert!((xs[xs.len() - 1] - end).abs() < 0.5, "{title}: lands at {end}: {xs:?}");
    }
}

/// While a drag is held still (settled): its children drawn side by side, in order,
/// `gap` apart, in every frame.
fn side_by_side(frames: &[Frame], s: &Strip, gap: f64) {
    for f in frames {
        let mut run: Vec<&(String, f64, bool)> = f.iter().filter(|(_, _, d)| *d).collect();
        run.sort_by(|a, b| a.1.total_cmp(&b.1));
        for pair in run.windows(2) {
            let w = s.rect(&s.tab(&pair[0].0)).w;
            assert!((pair[1].1 - pair[0].1 - w - gap).abs() < 0.5, "drawn together: {run:?}");
        }
    }
}

/// A browser's selection dragged: pinned and other tabs, tabs of several groups and
/// whole groups gathered in one run; dropped, each lands where Chrome puts it (pinned
/// ones at the end of the pinned tabs, the others where they were dropped, joining the
/// group they lean towards or none, a group taken whole staying whole), told through
/// `tab-group-changed`; every frame checked (drawn together while held, gliding in from
/// where they were let go); Escape puts everything back; dragged out, all of them go.
fn selection_across_sections_and_groups() {
    let s = strip(9, 1500);
    s.container.set_selection_mode(gtk::SelectionMode::Multiple);
    let x_group = TabGroup::new("X", &gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
    let header = gtk::Label::builder().label("X").height_request(30).build();
    s.container.insert(&header, 3, ChildLayout::default());
    s.tabs.set_group_header(&header, Some(&x_group));
    s.tabs.set_tab_group(&s.tab("3"), Some(&x_group));
    s.tabs.set_tab_group(&s.tab("4"), Some(&x_group));
    s.tabs.set_tab_pinned(&s.tab("0"), true);
    s.tabs.set_tab_pinned(&s.tab("1"), true);
    s.settle();
    assert_eq!(s.titles(), ["0", "1", "2", "X", "3", "4", "5", "6", "7", "8"]);
    let changed: Rc<RefCell<Vec<String>>> = Rc::default();
    let c = changed.clone();
    s.tabs.connect_tab_group_changed(move |_, item| c.borrow_mut().push(item.child().and_downcast::<gtk::Label>().unwrap().label().to_string()));
    let click = |title: &str, mods: gdk::ModifierType| {
        let (x, y) = centre(&s, &s.tab(title));
        s.container.script_click(x, y, 1, mods);
    };
    let select = |titles: &[&str]| {
        click(titles[0], gdk::ModifierType::empty());
        for t in &titles[1..] {
            click(t, gdk::ModifierType::CONTROL_MASK);
        }
    };
    let group_of = |t: &str| s.tabs.tab_group(&s.tab(t)).map(|g| g.title());
    let sp = 6.0;
    let tab_w = s.rect(&s.tab("5")).w;

    // A pinned tab, a tab of group X and two others, held by tab 6, dropped past tab 7.
    select(&["1", "3", "6", "8"]);
    s.tabs.set_active_tab(&s.tab("6"));
    select(&["1", "3", "8", "6"]);
    let log = DrawLog::new(&s);
    let (x, y) = centre(&s, &s.tab("6"));
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 10.0, y));
    frames(&s.container, 2);
    assert_eq!(s.titles(), ["0", "2", "X", "4", "5", "1", "3", "6", "8", "7"], "gathered beside the held tab, pinned or not");
    s.settle_drag();
    log.take();
    s.settle_drag();
    side_by_side(&log.take(), &s, sp);
    // Over tab 7's middle: the run takes its place; nothing joins a group there.
    s.container.script_drag_to((x + tab_w * 0.9, y));
    s.settle_drag();
    assert_eq!(s.titles(), ["0", "2", "X", "4", "5", "7", "1", "3", "6", "8"]);
    log.take();
    s.container.script_drag_end(true);
    s.settle();
    assert_eq!(s.titles(), ["0", "1", "2", "X", "4", "5", "7", "3", "6", "8"], "the pinned tab at the end of the pinned tabs, the others where dropped");
    assert!(s.tabs.is_tab_pinned(&s.tab("1")) && !s.tabs.is_tab_pinned(&s.tab("3")), "pinned stays pinned");
    assert_eq!((group_of("3"), group_of("4")), (None, Some("X".into())), "tab 3 left group X");
    assert_eq!(changed.take(), ["3"]);
    glides_to(&log.take(), &["1", "3", "6", "8"], &s);
    assert_eq!(s.tabs.selected_tabs().len(), 4, "still selected");

    // Escape: every tab back where it was, in its section and group.
    select(&["2", "5"]);
    let (x, y) = centre(&s, &s.tab("5"));
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x - 10.0, y));
    frames(&s.container, 2);
    s.container.script_drag_to((x - tab_w * 1.2, y));
    s.settle_drag();
    s.container.script_drag_end(false);
    assert_eq!(s.titles(), ["0", "1", "2", "X", "4", "5", "7", "3", "6", "8"]);
    s.settle();
    assert_eq!((group_of("2"), group_of("5")), (None, None));
    assert!(changed.take().is_empty(), "nothing changed group");

    // Two tabs dropped right after group X's last tab, leaning into it: they join it.
    select(&["7", "8"]);
    let four = s.rect(&s.tab("4"));
    let eight = s.rect(&s.tab("8"));
    let (x, y) = centre(&s, &s.tab("8"));
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x - 10.0, y));
    frames(&s.container, 2);
    // (The run's start a third of a tab over tab 4's end; the held tab is the second.)
    let lead_x = four.x + four.w - tab_w / 3.0 + tab_w + sp;
    s.container.script_drag_to((x + lead_x - eight.x, y));
    s.settle_drag();
    assert_eq!(s.titles(), ["0", "1", "2", "X", "4", "7", "8", "5", "3", "6"]);
    log.take();
    s.container.script_drag_end(true);
    s.settle();
    assert_eq!(s.titles(), ["0", "1", "2", "X", "4", "7", "8", "5", "3", "6"]);
    assert_eq!((group_of("7"), group_of("8")), (Some("X".into()), Some("X".into())), "joined group X");
    assert_eq!(changed.take(), ["7", "8"]);
    glides_to(&log.take(), &["7", "8"], &s);

    // All of group X's tabs and another: the group goes whole, header and all, and stays
    // a group; the other tab joins none.
    select(&["2", "4", "7", "8"]);
    let (x, y) = centre(&s, &s.tab("2"));
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 10.0, y));
    frames(&s.container, 2);
    let header_item = s.container.item_for(&header).unwrap();
    assert!(s.container.dragged_children().contains(&header_item), "the header goes with its group");
    assert_eq!(s.titles(), ["0", "1", "2", "X", "4", "7", "8", "5", "3", "6"]);
    s.container.script_drag_to((x + tab_w * 2.6, y));
    s.settle_drag();
    log.take();
    s.container.script_drag_end(true);
    s.settle();
    assert_eq!(s.titles(), ["0", "1", "5", "3", "6", "2", "X", "4", "7", "8"]);
    assert_eq!(["2", "4", "7", "8"].map(group_of), [None, Some("X".into()), Some("X".into()), Some("X".into())]);
    assert!(changed.take().is_empty());
    glides_to(&log.take(), &["2", "4", "7", "8"], &s);

    // Dragged out with a pinned tab: all of them go to the app, in order.
    s.container.set_can_drag_out(true);
    let out: Rc<RefCell<Vec<String>>> = Rc::default();
    let o = out.clone();
    let handler = s.container.connect_drag_out(move |c, _, _, _| {
        o.replace(c.drag_out_children().iter().map(|i| i.child().and_downcast::<gtk::Label>().unwrap().label().to_string()).collect());
    });
    select(&["0", "6"]);
    let (x, y) = centre(&s, &s.tab("6"));
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x, y + 15.0));
    frames(&s.container, 2);
    s.container.script_drag_to((x, y + 300.0));
    assert_eq!(*out.borrow(), ["0", "6"]);
    s.container.disconnect(handler);
    s.settle();
    assert!(s.tabs.is_tab_pinned(&s.tab("0")), "left as it was for the app");
    assert!(changed.take().is_empty());
    s.container.set_can_drag_out(false);

    // Joined tabs in the selection stay whole in every frame, gathered, moved and landed.
    s.tabs.link_tabs(&[s.tab("5"), s.tab("3")]).unwrap();
    s.settle();
    select(&["1", "3", "7"]);
    let watch = UnitWatch::new(&s);
    let (x, y) = centre(&s, &s.tab("7"));
    watch.step(&s, "a selection with joined tabs dragged", || {
        assert!(s.container.script_drag_begin((x, y)));
        s.container.script_drag_to((x - 10.0, y));
        frames(&s.container, 2);
        assert_eq!(s.container.dragged_children().len(), 4, "tab 3 brings tab 5");
        s.container.script_drag_to((x - tab_w * 3.0, y));
        s.settle_drag();
        s.container.script_drag_end(true);
    });
    assert!(s.tabs.is_tab_pinned(&s.tab("1")) && s.titles()[1] == "1");
    assert_eq!(s.tabs.tab_link(&s.tab("5")), s.tabs.tab_link(&s.tab("3")));
    drop(watch);
    changed.take();
    drop(log);
    s.window.destroy();

    // Right to left: leaning into a group is towards its end on screen, the left.
    let s = strip(6, 1000);
    s.container.set_direction(gtk::TextDirection::Rtl);
    s.container.set_selection_mode(gtk::SelectionMode::Multiple);
    let header = gtk::Label::builder().label("X").height_request(30).build();
    s.container.insert(&header, 1, ChildLayout::default());
    s.tabs.set_group_header(&header, Some(&x_group));
    s.tabs.set_tab_group(&s.tab("1"), Some(&x_group));
    s.tabs.set_tab_group(&s.tab("2"), Some(&x_group));
    s.settle();
    let click = |title: &str, mods: gdk::ModifierType| {
        let (x, y) = centre(&s, &s.tab(title));
        s.container.script_click(x, y, 1, mods);
    };
    click("4", gdk::ModifierType::empty());
    click("5", gdk::ModifierType::CONTROL_MASK);
    // (`over`: how far the run's right end goes over tab 2's left end; the held tab is
    // the run's left one.)
    let drag_by_two = |over: f64| {
        let (two, five) = (s.rect(&s.tab("2")), s.rect(&s.tab("5")));
        let (x, y) = centre(&s, &s.tab("5"));
        assert!(s.container.script_drag_begin((x, y)));
        s.container.script_drag_to((x + 10.0, y));
        frames(&s.container, 2);
        let lead_x = two.x + over - 2.0 * five.w - sp;
        s.container.script_drag_to((x + lead_x - five.x, y));
        s.settle_drag();
        s.container.script_drag_end(true);
        s.settle();
    };
    // Next to the group but leaning away from it: none.
    drag_by_two(-tab_w / 2.0);
    assert_eq!(s.titles(), ["0", "X", "1", "2", "4", "5", "3"]);
    assert_eq!(s.tabs.tab_group(&s.tab("4")), None, "leaning away: no group");
    // Leaning in: group X.
    drag_by_two(tab_w / 3.0);
    assert_eq!(s.titles(), ["0", "X", "1", "2", "4", "5", "3"]);
    assert_eq!(s.tabs.tab_group(&s.tab("4")), Some(x_group.clone()), "joined group X");
    s.window.destroy();

    // A strip bound to a model: the model follows every landing.
    let store = gio::ListStore::new::<gtk::StringObject>();
    for k in 0..7 {
        store.append(&gtk::StringObject::new(&k.to_string()));
    }
    let s = bound_strip(&store, 1300);
    s.container.set_selection_mode(gtk::SelectionMode::Multiple);
    s.tabs.set_tab_pinned(&s.tab("0"), true);
    let y_group = TabGroup::new("Y", &gdk::RGBA::new(0.9, 0.5, 0.2, 1.0));
    s.tabs.set_tab_group(&s.tab("5"), Some(&y_group));
    s.tabs.set_tab_group(&s.tab("6"), Some(&y_group));
    s.settle();
    let click = |title: &str, mods: gdk::ModifierType| {
        let (x, y) = centre(&s, &s.tab(title));
        s.container.script_click(x, y, 1, mods);
    };
    click("0", gdk::ModifierType::empty());
    click("2", gdk::ModifierType::CONTROL_MASK);
    click("5", gdk::ModifierType::CONTROL_MASK);
    let (x, y) = centre(&s, &s.tab("2"));
    assert!(s.container.script_drag_begin((x, y)));
    s.container.script_drag_to((x + 10.0, y));
    frames(&s.container, 2);
    assert_eq!(store_titles(&store), s.titles(), "gathered in the model too");
    s.container.script_drag_to((x + tab_w * 1.5, y));
    s.settle_drag();
    s.container.script_drag_end(true);
    s.settle();
    assert_eq!(store_titles(&store), s.titles());
    assert_eq!(s.titles(), ["0", "1", "3", "2", "5", "4", "6"]);
    assert!(s.tabs.is_tab_pinned(&s.tab("0")));
    assert_eq!(s.tabs.tab_group(&s.tab("5")), None, "out of group Y (its tabs no longer together)");
    s.window.destroy();
}

/// A real pointer through the remote desktop session of a [`Keyboard`]. Each move is
/// sent as a relative motion and checked against where the window says the pointer is
/// (and corrected, should the motion have been scaled), and each move and button waits
/// until the window has it (the keyboard must watch the window, see
/// [`Keyboard::activate`]).
struct Pointer<'a> {
    keyboard: &'a Keyboard,
    window: gtk::Window,
    /// The last motion the window saw (window coordinates).
    seen: Rc<Cell<Option<(f64, f64)>>>,
}

impl<'a> Pointer<'a> {
    fn new(keyboard: &'a Keyboard, window: &gtk::Window) -> Self {
        let seen: Rc<Cell<Option<(f64, f64)>>> = Rc::default();
        let events = gtk::EventControllerLegacy::new();
        events.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (s, w) = (seen.clone(), window.clone());
        events.connect_event(move |_, event| {
            if matches!(event.event_type(), gdk::EventType::MotionNotify | gdk::EventType::ButtonPress | gdk::EventType::ButtonRelease)
                && let Some((x, y)) = event.position()
            {
                let (tx, ty) = w.surface_transform();
                s.set(Some((x - tx, y - ty)));
            }
            glib::Propagation::Proceed
        });
        window.add_controller(events);
        // (The first motions the remote desktop sends may be lost: again until one comes.)
        for _ in 0..40 {
            keyboard.send("NotifyPointerMotionRelative", &(-5000.0f64, -5000.0f64).to_variant(), false);
            keyboard.send("NotifyPointerMotionRelative", &(600.0f64, 400.0f64).to_variant(), false);
            let sent = Instant::now();
            while seen.get().is_none() && sent.elapsed() < Duration::from_millis(50) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            }
            if seen.get().is_some() {
                break;
            }
        }
        assert!(seen.get().is_some(), "the pointer never came over the window");
        Pointer { keyboard, window: window.clone(), seen }
    }

    /// Move to `to` (window coordinates): until the window has a motion there.
    fn move_in_window(&self, to: (f64, f64)) {
        for _ in 0..20 {
            let at = self.seen.get().expect("the pointer over the window");
            let (dx, dy) = (to.0 - at.0, to.1 - at.1);
            if dx.abs() < 0.75 && dy.abs() < 0.75 {
                return;
            }
            self.seen.set(None);
            self.keyboard.send("NotifyPointerMotionRelative", &(dx, dy).to_variant(), false);
            wait_for("the pointer to move", || self.seen.get().is_some());
        }
        panic!("the pointer didn't get to {to:?}: {:?}", self.seen.get());
    }

    /// Move to `p` in `widget`'s coordinates.
    fn move_to(&self, widget: &impl IsA<gtk::Widget>, p: (f64, f64)) {
        let q = widget.compute_point(&self.window, &gtk::graphene::Point::new(p.0 as f32, p.1 as f32)).expect("in the window");
        self.move_in_window((q.x() as f64, q.y() as f64));
    }

    fn button(&self, down: bool) {
        self.keyboard.send("NotifyPointerButton", &(0x110i32, down).to_variant(), true);
    }

    /// Glide to `p` in `widget`'s coordinates in steps of about 12 px, a frame of
    /// `frames_of` between them, as a hand does.
    fn glide(&self, widget: &impl IsA<gtk::Widget>, p: (f64, f64), frames_of: &impl IsA<gtk::Widget>) {
        let q = widget.compute_point(&self.window, &gtk::graphene::Point::new(p.0 as f32, p.1 as f32)).expect("in the window");
        let (from, to) = (self.seen.get().expect("the pointer over the window"), (q.x() as f64, q.y() as f64));
        let steps = ((to.0 - from.0).hypot(to.1 - from.1) / 12.0).ceil().max(1.0) as usize;
        for k in 1..=steps {
            let t = k as f64 / steps as f64;
            self.move_in_window((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
            frames(frames_of, 1);
        }
    }

    /// A hand that stops doesn't stop dead: a pixel there and back.
    fn linger(&self, frames_of: &impl IsA<gtk::Widget>) {
        let (x, y) = self.seen.get().expect("the pointer over the window");
        for dx in [1.0, 0.0] {
            self.move_in_window((x + dx, y));
            frames(frames_of, 1);
        }
    }
}

/// A strip of `n` tabs in a maximized window above an entry, with real input from the
/// headless shell's remote desktop: `None` outside the test session.
fn driven_strip(keyboard: &Keyboard, n: usize, rtl: bool) -> (Strip, gtk::Entry) {
    let container = AnimatedContainer::new();
    let tabs = TabStripLayout::new();
    container.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
    container.set_selection_mode(gtk::SelectionMode::Browse);
    container.set_reorderable(true);
    if rtl {
        container.set_direction(gtk::TextDirection::Rtl);
    }
    for k in 0..n {
        container.append(&gtk::Label::builder().label(k.to_string()).height_request(30).build(), ChildLayout::default());
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&container)
        .build();
    scrolled.child().and_downcast::<gtk::Viewport>().unwrap().set_scroll_to_focus(false);
    let entry = gtk::Entry::builder().text("some text").build();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&scrolled);
    column.append(&entry);
    let window = gtk::Window::builder().child(&column).default_width(1000).default_height(300).build();
    let any_key = Rc::new(Cell::new(false));
    let keys = gtk::EventControllerKey::new();
    let any = any_key.clone();
    keys.connect_key_pressed(move |_, _, _, _| {
        any.set(true);
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    window.maximize();
    window.present();
    wait_for("the window to show", || window.is_maximized() && container.width() > 0);
    keyboard.activate(&window, &entry, &any_key);
    let s = Strip { window, container, tabs, scrolled };
    s.settle();
    (s, entry)
}

/// A drag with the real pointer: pressed at the middle of `item`, glided by `dx` along
/// the row (and a little down, as a hand does), lingering there; the button still held.
fn press_and_glide(s: &Strip, pointer: &Pointer, item: &AnimatedContainerItem, dx: f64) -> (f64, f64) {
    let (x, y) = centre(s, item);
    pointer.move_to(&s.container, (x, y));
    pointer.button(true);
    pointer.glide(&s.container, (x + dx, y + 4.0), &s.container);
    pointer.linger(&s.container);
    s.settle_drag();
    (x, y)
}

/// A single tab (not a selection) dragged with the real pointer joins and leaves groups
/// as in Chrome (`DraggingTabsSession::CalculateGroupForDraggedTabs`): dropped between
/// two tabs of a group it joins it, dragged out past the header it leaves, at a group's
/// edge it joins by leaning in by a quarter of a tab; a pinned tab never joins one, a
/// collapsed group is passed whole. A group's header drags the whole group: it collapses
/// while dragged and opens again where it is dropped (Chrome's
/// `TabDragContextImpl::StartedDragging` / `StoppedDragging`), the active tab staying
/// the active tab; Escape puts it back. Left to right and right to left.
fn single_tabs_and_headers_dragged_like_chrome() {
    for rtl in [false, true] {
        // (A remote desktop session per window: it watches one window.)
        let Some(keyboard) = Keyboard::new() else {
            println!("not in the headless test session: skipping the real pointer");
            return;
        };
        let (s, _entry) = driven_strip(&keyboard, 7, rtl);
        let pointer = Pointer::new(&keyboard, &s.window);
        let x_group = TabGroup::new("X", &gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
        let header = gtk::Label::builder().label("X").height_request(30).build();
        s.container.insert(&header, 2, ChildLayout::default());
        s.tabs.set_group_header(&header, Some(&x_group));
        let header_item = s.container.item_for(&header).unwrap();
        s.tabs.set_tab_group(&s.tab("2"), Some(&x_group));
        s.tabs.set_tab_group(&s.tab("3"), Some(&x_group));
        s.settle();
        assert_eq!(s.titles(), ["0", "1", "X", "2", "3", "4", "5", "6"]);
        let changed: Rc<RefCell<Vec<String>>> = Rc::default();
        let c = changed.clone();
        s.tabs.connect_tab_group_changed(move |_, item| c.borrow_mut().push(item.child().and_downcast::<gtk::Label>().unwrap().label().to_string()));
        let group_of = |t: &str| s.tabs.tab_group(&s.tab(t)).map(|g| g.title().to_string());
        let w = s.rect(&s.tab("4")).w;
        let sp = 6.0;
        // Along the row: right to left, forward is to the left.
        let f = if rtl { -1.0 } else { 1.0 };

        // Tab 1 dropped a fifth of a tab past where tab 2 is (between 2 and 3): into
        // group X, every frame gliding into its place.
        let log = DrawLog::new(&s);
        let one = s.tab("1");
        let dx = s.rect(&s.tab("2")).x - s.rect(&one).x + f * w / 5.0;
        press_and_glide(&s, &pointer, &one, dx);
        assert_eq!(s.titles(), ["0", "X", "2", "1", "3", "4", "5", "6"], "rtl {rtl}");
        log.take();
        pointer.button(false);
        s.settle();
        glides_to(&log.take(), &["1"], &s);
        assert_eq!(group_of("1").as_deref(), Some("X"), "between two of its tabs: joined");
        assert_eq!(changed.take(), ["1"]);
        assert_eq!(s.container.accessible_position(&s.tab("1")), Some((3, 7)), "positions count tabs only");
        assert_eq!(s.container.accessible_position(&header_item), None);

        // Tab 2 dragged out past the header, its start over tab 0's end (not its middle):
        // out of the group, before the header.
        let two = s.tab("2");
        let zero = s.rect(&s.tab("0"));
        let start_of = |r: gtk_smth::Rect| if rtl { r.x + r.w } else { r.x };
        // (Where tab 2's start goes: 0.3 of a tab back from tab 0's end.)
        let target = start_of(zero) + f * (0.7 * w);
        let dx = target - start_of(s.rect(&two));
        press_and_glide(&s, &pointer, &two, dx);
        pointer.button(false);
        s.settle();
        assert_eq!(s.titles(), ["0", "2", "X", "1", "3", "4", "5", "6"], "rtl {rtl}");
        assert_eq!(group_of("2"), None, "out of the group");
        assert_eq!(changed.take(), ["2"]);

        // Tab 4, right after the group, leaning into it by a third of a tab: joins at its end.
        let four = s.tab("4");
        press_and_glide(&s, &pointer, &four, -f * w / 3.0);
        pointer.button(false);
        s.settle();
        assert_eq!(s.titles(), ["0", "2", "X", "1", "3", "4", "5", "6"]);
        assert_eq!(group_of("4").as_deref(), Some("X"), "leaning in at the edge: joined");
        assert_eq!(changed.take(), ["4"]);
        // Leaning out again, not as far as tab 5's middle: out of the group, in place.
        press_and_glide(&s, &pointer, &four, f * w * 0.45);
        pointer.button(false);
        s.settle();
        assert_eq!(s.titles(), ["0", "2", "X", "1", "3", "4", "5", "6"]);
        assert_eq!(group_of("4"), None, "leaning out: left");
        assert_eq!(changed.take(), ["4"]);

        // A pinned tab dragged over the group never joins it (it stays among the pinned).
        s.tabs.set_tab_pinned(&s.tab("5"), true);
        s.settle();
        assert_eq!(s.titles(), ["5", "0", "2", "X", "1", "3", "4", "6"]);
        let five = s.tab("5");
        press_and_glide(&s, &pointer, &five, f * 3.0 * w);
        pointer.button(false);
        s.settle();
        assert_eq!(s.titles(), ["5", "0", "2", "X", "1", "3", "4", "6"], "kept among the pinned");
        assert!(s.tabs.is_tab_pinned(&five) && group_of("5").is_none());
        s.tabs.set_tab_pinned(&five, false);
        s.settle();
        assert_eq!(s.titles(), ["5", "0", "2", "X", "1", "3", "4", "6"]);
        assert!(changed.take().is_empty());

        // A collapsed group is passed whole: tab 2 dragged over its header lands after
        // it, in no group.
        x_group.set_collapsed(true);
        s.settle();
        let two = s.tab("2");
        let hw = s.rect(&header_item).w;
        press_and_glide(&s, &pointer, &two, f * (hw + sp + 0.25 * w));
        pointer.button(false);
        s.settle();
        assert_eq!(s.titles(), ["5", "0", "X", "1", "3", "2", "4", "6"], "rtl {rtl}");
        assert_eq!(group_of("2"), None);
        assert!(changed.take().is_empty());
        x_group.set_collapsed(false);
        s.settle();

        // The header drags its group: collapsed while dragged, the active tab (in the
        // group) staying active; dropped past tab 4, header and tabs land there, open.
        s.tabs.set_active_tab(&s.tab("3"));
        s.settle();
        let collapses = Rc::new(Cell::new(0));
        let c = collapses.clone();
        let handler = x_group.connect_collapsed_notify(move |_| c.set(c.get() + 1));
        let (x, y) = centre(&s, &header_item);
        pointer.move_to(&s.container, (x, y));
        pointer.button(true);
        pointer.glide(&s.container, (x + f * 20.0, y + 4.0), &s.container);
        wait_for("the group to collapse", || x_group.collapsed());
        s.settle_drag();
        assert!(s.tab("1").is_hidden_by_layout() && s.tab("3").is_hidden_by_layout(), "its tabs hidden while dragged");
        assert_eq!(s.container.dragged_children().len(), 3, "the header and its two tabs");
        assert_eq!(s.tabs.active_tab().as_ref(), Some(&s.tab("3")), "the active tab stays");
        // (The header's middle over tab 4's, the strip as it is with the group collapsed;
        // it was held by its middle.)
        let (to, _) = centre(&s, &s.tab("4"));
        pointer.glide(&s.container, (to, y + 4.0), &s.container);
        pointer.linger(&s.container);
        s.settle_drag();
        assert_eq!(s.titles(), ["5", "0", "2", "4", "X", "1", "3", "6"], "rtl {rtl}");
        pointer.button(false);
        s.settle();
        assert!(!x_group.collapsed(), "open again");
        assert_eq!(collapses.get(), 2);
        assert_eq!(s.titles(), ["5", "0", "2", "4", "X", "1", "3", "6"]);
        assert_eq!((group_of("1").as_deref(), group_of("3").as_deref()), (Some("X"), Some("X")));
        assert!(!s.tab("1").is_hidden_by_layout());
        assert_eq!(s.tabs.active_tab().as_ref(), Some(&s.tab("3")));
        assert_eq!(s.container.accessible_position(&s.tab("1")), Some((5, 7)));
        assert!(changed.take().is_empty(), "no tab changed group");

        // Escape puts the group back, open.
        let (x, y) = centre(&s, &header_item);
        pointer.move_to(&s.container, (x, y));
        pointer.button(true);
        pointer.glide(&s.container, (x - f * 2.5 * w, y + 4.0), &s.container);
        wait_for("the group to collapse", || x_group.collapsed());
        s.settle_drag();
        assert_ne!(s.titles(), ["5", "0", "2", "4", "X", "1", "3", "6"]);
        keyboard.send("NotifyKeyboardKeysym", &(Keyboard::ESCAPE, true).to_variant(), false);
        keyboard.key(Keyboard::ESCAPE, false);
        wait_for("Escape to end the drag", || s.container.dragged_child().is_none());
        pointer.button(false);
        s.settle();
        assert_eq!(s.titles(), ["5", "0", "2", "4", "X", "1", "3", "6"]);
        assert!(!x_group.collapsed());
        x_group.disconnect(handler);
        drop(log);
        drop(pointer);
        s.window.destroy();
        drop(keyboard);
    }
}

/// Keyboard moves with the real keys, as Chrome's: Ctrl+Shift+Page Up/Down move only the
/// active tab, whatever else is selected (`TabStripModel::MoveTabRelative`); at a
/// group's edge one press joins the group or leaves it where the tab is, the next moves
/// on; a collapsed group is passed whole; a pinned tab is a wall; Ctrl+Shift+End takes
/// the tab to the end, out of its group (`TabStrip::MoveTabLast`). Shift+arrows in the
/// strip do the same for the focused tab (screen sides: reversed right to left), and on
/// a group's header move the group past the next tab (`TabStrip::ShiftGroupRelative`).
/// Left to right and right to left.
fn keyboard_moves_like_chrome() {
    for rtl in [false, true] {
        let Some(keyboard) = Keyboard::new() else {
            println!("not in the headless test session: skipping the real keys");
            return;
        };
        let (s, _entry) = driven_strip(&keyboard, 7, rtl);
        s.container.set_selection_mode(gtk::SelectionMode::Multiple);
        let x_group = TabGroup::new("X", &gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
        let header = gtk::Label::builder().label("X").height_request(30).build();
        s.container.insert(&header, 2, ChildLayout::default());
        s.tabs.set_group_header(&header, Some(&x_group));
        let header_item = s.container.item_for(&header).unwrap();
        s.tabs.set_tab_group(&s.tab("2"), Some(&x_group));
        s.tabs.set_tab_group(&s.tab("3"), Some(&x_group));
        s.settle();
        assert_eq!(s.titles(), ["0", "1", "X", "2", "3", "4", "5", "6"]);
        let changed: Rc<RefCell<Vec<String>>> = Rc::default();
        let c = changed.clone();
        s.tabs.connect_tab_group_changed(move |_, item| c.borrow_mut().push(item.child().and_downcast::<gtk::Label>().unwrap().label().to_string()));
        let group_of = |t: &str| s.tabs.tab_group(&s.tab(t)).map(|g| g.title().to_string());
        let title = |i: &AnimatedContainerItem| i.child().and_downcast::<gtk::Label>().unwrap().label().to_string();
        let selected = || s.tabs.selected_tabs().iter().map(title).collect::<Vec<_>>();
        let click = |t: &str, mods: gdk::ModifierType| {
            let (x, y) = centre(&s, &s.tab(t));
            s.container.script_click(x, y, 1, mods);
        };
        let (ctrl, shift) = (Keyboard::CONTROL, Keyboard::SHIFT);
        let next = || {
            keyboard.chord(&[ctrl, shift], Keyboard::PAGE_DOWN);
            s.settle();
        };
        let previous = || {
            keyboard.chord(&[ctrl, shift], Keyboard::PAGE_UP);
            s.settle();
        };
        // Shift+arrow towards the end of the order (the screen's left, right to left).
        let (on, back) = if rtl { (Keyboard::LEFT, Keyboard::RIGHT) } else { (Keyboard::RIGHT, Keyboard::LEFT) };

        // Tab 1 active, tabs 4 and 6 selected too: only tab 1 moves.
        click("4", gdk::ModifierType::empty());
        click("6", gdk::ModifierType::CONTROL_MASK);
        click("1", gdk::ModifierType::CONTROL_MASK);
        s.settle();
        assert_eq!(selected(), ["1", "4", "6"]);
        assert_eq!(s.tabs.active_tab().as_ref(), Some(&s.tab("1")));
        // At the group's start: into it, where it is (after the header).
        next();
        assert_eq!(s.titles(), ["0", "X", "1", "2", "3", "4", "5", "6"], "rtl {rtl}");
        assert_eq!(group_of("1").as_deref(), Some("X"));
        assert_eq!(changed.take(), ["1"]);
        assert_eq!(selected(), ["1", "4", "6"], "the selection stays");
        // Through the group.
        next();
        next();
        assert_eq!(s.titles(), ["0", "X", "2", "3", "1", "4", "5", "6"]);
        assert!(changed.take().is_empty());
        // At its end: out of it, where it is; then on past tab 4.
        next();
        assert_eq!(s.titles(), ["0", "X", "2", "3", "1", "4", "5", "6"]);
        assert_eq!(group_of("1"), None);
        assert_eq!(changed.take(), ["1"]);
        next();
        assert_eq!(s.titles(), ["0", "X", "2", "3", "4", "1", "5", "6"]);
        assert_eq!(s.container.accessible_position(&s.tab("1")), Some((5, 7)));
        // Back: past tab 4, into the group at its end where it is.
        previous();
        previous();
        assert_eq!(s.titles(), ["0", "X", "2", "3", "1", "4", "5", "6"]);
        assert_eq!(group_of("1").as_deref(), Some("X"));
        assert_eq!(changed.take(), ["1"]);
        assert_eq!(selected(), ["1", "4", "6"]);

        // A collapsed group is passed whole: tab 4 goes before its header.
        click("4", gdk::ModifierType::empty());
        x_group.set_collapsed(true);
        s.settle();
        previous();
        assert_eq!(s.titles(), ["0", "4", "X", "2", "3", "1", "5", "6"], "rtl {rtl}");
        assert_eq!(group_of("4"), None);
        assert!(changed.take().is_empty());
        // A pinned tab is a wall: nothing moves.
        s.tabs.set_tab_pinned(&s.tab("0"), true);
        s.settle();
        previous();
        assert_eq!(s.titles(), ["0", "4", "X", "2", "3", "1", "5", "6"]);
        // Ctrl+Shift+End: to the end.
        keyboard.chord(&[ctrl, shift], Keyboard::END);
        s.settle();
        assert_eq!(s.titles(), ["0", "X", "2", "3", "1", "5", "6", "4"]);
        x_group.set_collapsed(false);
        s.settle();

        // Shift+arrows on the focused tab: tab 3 (in the group, not the active tab).
        s.tab("3").grab_focus();
        keyboard.chord(&[shift], on);
        s.settle();
        assert_eq!(s.titles(), ["0", "X", "2", "1", "3", "5", "6", "4"], "rtl {rtl}");
        keyboard.chord(&[shift], on);
        s.settle();
        assert_eq!(group_of("3"), None, "out at the group's end");
        assert_eq!(changed.take(), ["3"]);
        keyboard.chord(&[shift], back);
        s.settle();
        assert_eq!(group_of("3").as_deref(), Some("X"), "and in again");
        assert_eq!(changed.take(), ["3"]);
        assert_eq!(s.titles(), ["0", "X", "2", "1", "3", "5", "6", "4"]);
        // Shift+Home: the start of the unpinned tabs, out of the group.
        keyboard.chord(&[shift], Keyboard::HOME);
        s.settle();
        assert_eq!(s.titles(), ["0", "3", "X", "2", "1", "5", "6", "4"]);
        assert_eq!(group_of("3"), None);
        assert_eq!(changed.take(), ["3"]);
        // The header: the group passes tab 5, then back.
        header_item.grab_focus();
        keyboard.chord(&[shift], on);
        s.settle();
        assert_eq!(s.titles(), ["0", "3", "5", "X", "2", "1", "6", "4"], "rtl {rtl}");
        keyboard.chord(&[shift], back);
        s.settle();
        assert_eq!(s.titles(), ["0", "3", "X", "2", "1", "5", "6", "4"]);
        assert!(changed.take().is_empty());
        assert_eq!(s.container.accessible_position(&s.tab("2")), Some((3, 7)));
        s.window.destroy();
        drop(keyboard);
    }
}

/// A dragged selection of pinned and other tabs, with the real pointer, as Chrome moves
/// it (`TabStripModel::MoveSelectedTabsTo` on every move): while it is held, the pinned
/// one has its gap at the end of the pinned tabs and the other its gap among the others,
/// where the run is, and both are drawn together at the pointer; dropped, each glides
/// into its gap. And Chrome's rule against jitter (`DraggingTabsSession::MoveAttachedImpl`)
/// for every drag: once a tab took another's place, it takes it back only after the
/// pointer moved 16 px (for a full-width tab) from where that happened. Left to right and
/// right to left.
fn mixed_selection_and_the_16_px_rule_like_chrome() {
    for rtl in [false, true] {
        let Some(keyboard) = Keyboard::new() else {
            println!("not in the headless test session: skipping the real pointer");
            return;
        };
        let (s, _entry) = driven_strip(&keyboard, 7, rtl);
        let pointer = Pointer::new(&keyboard, &s.window);
        let f = if rtl { -1.0 } else { 1.0 };
        let sp = 6.0;
        // Along the row from its start (right to left: from the right edge).
        let width = s.container.width() as f64;
        let along = |x: f64, w: f64| if rtl { width - x - w } else { x };
        let start = |t: &str| {
            let r = s.rect(&s.tab(t));
            along(r.x, r.w)
        };
        let end = |t: &str| start(t) + s.rect(&s.tab(t)).w;
        let drawn = |t: &str| along(s.container.position_of(&s.tab(t)).unwrap().0, s.rect(&s.tab(t)).w);

        // Chrome's 16 px: tab 3 dragged on until it takes tab 4's place, then back by
        // less than the threshold (it stays), then by more (it goes back).
        let three = s.tab("3");
        let (x, y) = centre(&s, &three);
        pointer.move_to(&s.container, (x, y));
        pointer.button(true);
        let mut px = x;
        while s.titles()[3] == "3" {
            px += f * 2.0;
            pointer.move_to(&s.container, (px, y + 4.0));
            frames(&s.container, 1);
            assert!((px - x).abs() < s.rect(&three).w * 2.0, "took no place");
        }
        assert_eq!(s.titles(), ["0", "1", "2", "4", "3", "5", "6"], "rtl {rtl}");
        // (The child at the place it would take back: tab 4, a full tab.)
        let threshold = (s.rect(&s.tab("4")).w / 220.0 * 16.0).round();
        pointer.move_to(&s.container, (px - f * (threshold - 4.0), y + 4.0));
        s.settle_drag();
        assert_eq!(s.titles(), ["0", "1", "2", "4", "3", "5", "6"], "within {threshold} px: stays");
        pointer.move_to(&s.container, (px - f * (threshold + 4.0), y + 4.0));
        s.settle_drag();
        assert_eq!(s.titles(), ["0", "1", "2", "3", "4", "5", "6"], "past {threshold} px: back");
        pointer.button(false);
        s.settle();

        // Tabs 0, 1 and 2 pinned; pinned tab 0 and tab 5 selected, tab 5 dragged.
        s.container.set_selection_mode(gtk::SelectionMode::Multiple);
        for t in ["0", "1", "2"] {
            s.tabs.set_tab_pinned(&s.tab(t), true);
        }
        s.settle();
        let click = |t: &str, mods: gdk::ModifierType| {
            let (x, y) = centre(&s, &s.tab(t));
            s.container.script_click(x, y, 1, mods);
        };
        click("5", gdk::ModifierType::empty());
        click("0", gdk::ModifierType::CONTROL_MASK);
        s.settle();
        let (w, p) = (s.rect(&s.tab("4")).w, s.rect(&s.tab("0")).w);
        let five = s.tab("5");
        // Back by 1.3 tabs: the run's nearest place is before tab 4.
        press_and_glide(&s, &pointer, &five, -f * 1.3 * w);
        assert_eq!(s.titles(), ["1", "2", "3", "0", "5", "4", "6"], "rtl {rtl}: the run together in the order");
        // Laid out where they would land: a gap at the end of the pinned tabs for tab 0
        // and one before tab 4 for tab 5.
        assert!((start("3") - (end("2") + sp + p + sp)).abs() < 0.5, "rtl {rtl}: the pinned gap: {} {}", end("2"), start("3"));
        assert!((start("4") - (end("3") + sp + w + sp)).abs() < 0.5, "rtl {rtl}: the other gap: {} {}", end("3"), start("4"));
        // Drawn together at the pointer.
        assert!((drawn("5") - (drawn("0") + p + sp)).abs() < 0.5, "rtl {rtl}: side by side: {} {}", drawn("0"), drawn("5"));
        let log = DrawLog::new(&s);
        pointer.button(false);
        s.settle();
        assert_eq!(s.titles(), ["1", "2", "0", "3", "5", "4", "6"], "rtl {rtl}");
        assert!(s.tabs.is_tab_pinned(&s.tab("0")) && !s.tabs.is_tab_pinned(&five));
        glides_to(&log.take(), &["0", "5"], &s);
        assert_eq!(s.container.accessible_position(&five), Some((5, 7)));
        drop(log);
        drop(pointer);
        s.window.destroy();
        drop(keyboard);
    }
}

/// The place between the pinned tabs and a group's header, with the real pointer and
/// keys, as Chrome reaches it: a tab dragged back past the header of the group right
/// after the pinned tabs leaves the group (or passes it) and lands before the header,
/// after the pinned tabs (`DraggingTabsSession::CalculateGroupForDraggedTabs`: the
/// dragged tab is drawn over the pinned tabs, so it gets past the group's edge); a
/// single tab, one from inside the group, several selected tabs, a collapsed group,
/// and Ctrl+Shift+Page Up and Shift+arrows. Left to right and right to left.
fn before_a_group_after_the_pinned_tabs_like_chrome() {
    for rtl in [false, true] {
        let Some(keyboard) = Keyboard::new() else {
            println!("not in the headless test session: skipping the real pointer");
            return;
        };
        let (s, _entry) = driven_strip(&keyboard, 7, rtl);
        s.container.set_selection_mode(gtk::SelectionMode::Multiple);
        let pointer = Pointer::new(&keyboard, &s.window);
        let x_group = TabGroup::new("X", &gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
        let header = gtk::Label::builder().label("X").height_request(30).build();
        s.container.insert(&header, 1, ChildLayout::default());
        s.tabs.set_group_header(&header, Some(&x_group));
        s.tabs.set_tab_group(&s.tab("1"), Some(&x_group));
        s.tabs.set_tab_group(&s.tab("2"), Some(&x_group));
        s.tabs.set_tab_pinned(&s.tab("0"), true);
        s.settle();
        let start = ["0", "X", "1", "2", "3", "4", "5", "6"];
        assert_eq!(s.titles(), start);
        let changed: Rc<RefCell<Vec<String>>> = Rc::default();
        let c = changed.clone();
        s.tabs.connect_tab_group_changed(move |_, item| c.borrow_mut().push(item.child().and_downcast::<gtk::Label>().unwrap().label().to_string()));
        let group_of = |t: &str| s.tabs.tab_group(&s.tab(t)).map(|g| g.title().to_string());
        let click = |t: &str, mods: gdk::ModifierType| {
            let (x, y) = centre(&s, &s.tab(t));
            s.container.script_click(x, y, 1, mods);
        };
        // Back to the strip's start (over the pinned tab), held there, let go.
        let width = s.container.width() as f64;
        let far_back = |t: &str| {
            let item = s.tab(t);
            let to = if rtl { width - 4.0 } else { 4.0 };
            press_and_glide(&s, &pointer, &item, to - centre(&s, &item).0);
            let held = s.titles();
            pointer.button(false);
            s.settle();
            held
        };
        // (Put back: the tab dragged to after the group, by the API.)
        let put_back = |order: &[&str]| {
            for (n, t) in order.iter().enumerate() {
                let item = if *t == "X" { s.container.item_for(&header).unwrap() } else { s.tab(t) };
                if s.items()[n] != item {
                    s.container.move_to(&item.child().unwrap(), n);
                }
            }
            s.settle();
            assert_eq!(s.titles(), order);
        };

        // A single tab from after the group: passes it, lands before its header.
        click("3", gdk::ModifierType::empty());
        let held = far_back("3");
        assert_eq!(held, ["0", "3", "X", "1", "2", "4", "5", "6"], "rtl {rtl}: held before the header");
        assert_eq!(s.titles(), ["0", "3", "X", "1", "2", "4", "5", "6"], "rtl {rtl}: a single tab");
        assert_eq!(group_of("3"), None);
        assert!(changed.take().is_empty());
        assert_eq!(s.container.accessible_position(&s.tab("3")), Some((2, 7)));
        put_back(&start);

        // The group's first tab: out of it, before the header.
        click("1", gdk::ModifierType::empty());
        far_back("1");
        assert_eq!(s.titles(), ["0", "1", "X", "2", "3", "4", "5", "6"], "rtl {rtl}: out of the group");
        assert_eq!(group_of("1"), None);
        assert_eq!(changed.take(), ["1"]);
        s.tabs.set_tab_group(&s.tab("1"), Some(&x_group));
        changed.take();
        put_back(&start);

        // Several selected tabs: tabs 3 and 4, tab 4 dragged.
        click("3", gdk::ModifierType::empty());
        click("4", gdk::ModifierType::CONTROL_MASK);
        far_back("4");
        assert_eq!(s.titles(), ["0", "3", "4", "X", "1", "2", "5", "6"], "rtl {rtl}: a selection");
        assert_eq!((group_of("3"), group_of("4")), (None, None));
        assert!(changed.take().is_empty());
        put_back(&start);

        // A collapsed group: passed whole, the tab before its header.
        x_group.set_collapsed(true);
        s.settle();
        click("3", gdk::ModifierType::empty());
        far_back("3");
        assert_eq!(s.titles(), ["0", "3", "X", "1", "2", "4", "5", "6"], "rtl {rtl}: a collapsed group");
        assert_eq!(group_of("3"), None);
        assert!(changed.take().is_empty());
        x_group.set_collapsed(false);
        s.settle();
        put_back(&start);

        // The keys: Ctrl+Shift+Page Up from after the group joins it, passes its tabs,
        // leaves it before the header; the pinned tab is a wall.
        click("3", gdk::ModifierType::empty());
        s.settle();
        for _ in 0..4 {
            keyboard.chord(&[Keyboard::CONTROL, Keyboard::SHIFT], Keyboard::PAGE_UP);
            s.settle();
        }
        assert_eq!(s.titles(), ["0", "3", "X", "1", "2", "4", "5", "6"], "rtl {rtl}: Ctrl+Shift+Page Up");
        assert_eq!(group_of("3"), None);
        assert_eq!(changed.take(), ["3", "3"]);
        keyboard.chord(&[Keyboard::CONTROL, Keyboard::SHIFT], Keyboard::PAGE_UP);
        s.settle();
        assert_eq!(s.titles(), ["0", "3", "X", "1", "2", "4", "5", "6"], "the pinned tab is a wall");
        put_back(&start);
        // Shift+arrows on the focused tab (screen sides: reversed right to left).
        let back = if rtl { Keyboard::RIGHT } else { Keyboard::LEFT };
        s.tab("4").grab_focus();
        for _ in 0..5 {
            keyboard.chord(&[Keyboard::SHIFT], back);
            s.settle();
        }
        assert_eq!(s.titles(), ["0", "4", "X", "1", "2", "3", "5", "6"], "rtl {rtl}: Shift+arrows");
        assert_eq!(group_of("4"), None);
        assert_eq!(changed.take(), ["4", "4"]);
        drop(pointer);
        s.window.destroy();
        drop(keyboard);
    }
}

/// The container's drawing at a point (container coordinates): RGBA, 0 to 1.
fn colour_at(container: &AnimatedContainer, x: f64, y: f64) -> [f64; 4] {
    let paintable = gtk::WidgetPaintable::new(Some(container));
    let (w, h) = (paintable.intrinsic_width(), paintable.intrinsic_height());
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, w as f64, h as f64);
    let node = snapshot.to_node().expect("drawn");
    let renderer = container.native().and_then(|n| n.renderer()).expect("a renderer");
    let texture = renderer.render_texture(&node, Some(&gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32)));
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    let bounds = container.compute_bounds(container).unwrap();
    let at = (y - bounds.y() as f64) as usize * stride + (x - bounds.x() as f64) as usize * 4;
    [0, 1, 2, 3].map(|k| bytes[at + k] as f64 / 255.0)
}

/// What a dragged-out tab needs to come back: the widget, its index, and its part of the
/// drag icon (from the run's left edge, whatever the direction).
struct Part {
    widget: gtk::Widget,
    index: usize,
    offset: f64,
    width: f64,
}

/// A drag of several tabs out of the strip: its `DragReturn`, the tabs, the run's box and
/// where the pointer holds the run.
type DraggedOut = (gtk_smth::DragReturn, Vec<Part>, gtk_smth::Rect, (f64, f64));

/// The colour each part of the stand-in drag icon is drawn in.
const PART_COLOURS: [(f64, f64, f64); 4] = [(1.0, 0.0, 0.0), (0.0, 0.8, 0.0), (0.0, 0.0, 1.0), (1.0, 0.0, 1.0)];

/// Several tabs dragged out of the strip (a pinned tab, two joined tabs and a selected
/// one) and the drag cancelled: each comes back from its part of the drag icon
/// (`DragReturn::departure_part`). At reduced motion each fades in at its place while its
/// part of the drag icon's picture fades out where it was drawn, checked every frame: one
/// picture a tab, in its part's box and colour, fading out as the tab fades in. At full
/// motion they fly (no picture is kept), with animations off they are just back. Left to
/// right and right to left (the run's parts counted from its left edge).
fn drag_return_parts_crossfade() {
    let settings = gtk::Settings::default().unwrap();
    let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") else { return };
    if !settings.is_gtk_enable_animations() {
        return;
    }
    let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
    let before = settings.property_value("gtk-interface-reduced-motion");
    for (direction, level) in [(gtk::TextDirection::Ltr, "reduced"), (gtk::TextDirection::Rtl, "reduced"), (gtk::TextDirection::Ltr, "full"), (gtk::TextDirection::Rtl, "off")] {
        let name = format!("{level} {direction:?}");
        // (Before the strip: the setting reloads the theme, which may move it in its
        // window.)
        if level == "reduced" {
            settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        }
        let s = strip(5, 1200);
        s.tabs.set_expand_tabs(false);
        s.tabs.set_max_tab_width(150);
        s.container.set_direction(direction);
        s.container.set_selection_mode(gtk::SelectionMode::Multiple);
        s.tabs.set_tab_pinned(&s.tab("4"), true);
        s.tabs.link_tabs(&[s.tab("0"), s.tab("1")]).unwrap();
        s.settle();
        let click = |title: &str, mods: gdk::ModifierType| {
            let (x, y) = centre(&s, &s.tab(title));
            s.container.script_click(x, y, 1, mods);
        };
        click("4", gdk::ModifierType::empty());
        click("0", gdk::ModifierType::CONTROL_MASK);
        click("2", gdk::ModifierType::CONTROL_MASK);
        s.settle();
        // Dragged out by tab 2: the run of four, with its box and where the pointer holds it.
        s.container.set_can_drag_out(true);
        let out: Rc<RefCell<Option<DraggedOut>>> = Rc::default();
        let o = out.clone();
        s.container.connect_drag_out(move |c, item, x, y| {
            let items = c.drag_out_children();
            let all = c.layout_children();
            let rects: Vec<gtk_smth::Rect> = items.iter().map(|i| c.drawn_placement(i).unwrap().rect).collect();
            let left = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
            let right = rects.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
            let held = rects[items.iter().position(|i| i == item).unwrap()];
            let hotspot = c.drag_out_hotspot().unwrap();
            let run = gtk_smth::Rect::new(left, held.y, right - left, held.h);
            let run_hotspot = (hotspot.0 + held.x - left, hotspot.1);
            let back = gtk_smth::DragReturn::new(c, x, y, run_hotspot, (run.w, run.h));
            let parts: Vec<Part> = items
                .iter()
                .zip(&rects)
                .map(|(i, r)| {
                    let widget = i.child().unwrap();
                    let index = all.iter().position(|w| w == &widget).unwrap();
                    Part { widget, index, offset: r.x - left, width: r.w }
                })
                .collect();
            for p in &parts {
                c.remove(&p.widget);
            }
            o.replace(Some((back, parts, run, run_hotspot)));
        });
        let (x, y) = centre(&s, &s.tab("2"));
        assert!(s.container.script_drag_begin((x, y)));
        s.container.script_drag_to((x, y + 15.0));
        frames(&s.container, 2);
        s.container.script_drag_to((x, y + 300.0));
        let (back, parts, run, run_hotspot) = out.take().unwrap_or_else(|| panic!("{name}: dragged out"));
        let titles: Vec<String> = parts.iter().map(|p| p.widget.downcast_ref::<gtk::Label>().unwrap().label().to_string()).collect();
        assert_eq!(titles, ["4", "0", "1", "2"], "{name}: the pinned, joined and selected tabs, in order");
        s.settle();
        // The drag icon: each part in a colour of its own, side by side as on the strip.
        let icon = gtk::DrawingArea::builder().width_request(run.w as i32).height_request(run.h as i32).build();
        let boxes: Vec<(f64, f64)> = parts.iter().map(|p| (p.offset, p.width)).collect();
        icon.set_draw_func(move |_, cr, _, h| {
            for (k, (offset, width)) in boxes.iter().enumerate() {
                let (r, g, b) = PART_COLOURS[k];
                cr.set_source_rgb(r, g, b);
                cr.rectangle(*offset, 0.0, *width, h as f64);
                cr.fill().unwrap();
            }
        });
        let icon_window = gtk::Window::builder().child(&icon).decorated(false).build();
        icon_window.present();
        wait_for("the icon drawn", || icon.is_mapped());
        frames(&icon, 2);
        // Let go where no tab is: right of them, or left of them right to left.
        let left = if direction == gtk::TextDirection::Rtl { 50.0 } else { s.container.width() as f64 - run.w - 50.0 };
        back.moved(&s.container, left + run_hotspot.0, run.y + run_hotspot.1);
        if level == "off" {
            settings.set_gtk_enable_animations(false);
        }
        back.icon_ended(&icon);
        icon_window.destroy();
        let from: Vec<gtk_smth::Rect> = parts.iter().map(|p| gtk_smth::Rect::new(left + p.offset, run.y, p.width, run.h)).collect();
        // (A departure's box is in its window's coordinates.)
        let whole = back.departure().expect("a departure").bounds();
        for p in &parts {
            let d = back.departure_part((p.offset, 0.0), (p.width, run.h)).expect("a part");
            let b = d.bounds();
            assert!((b.x - whole.x - p.offset).abs() < 0.5 && (b.y - whole.y).abs() < 0.5 && (b.w - p.width).abs() < 0.5, "{name}: {b:?} in {whole:?}");
            s.container.insert_from(&p.widget, p.index as i32, ChildLayout::default(), d);
        }
        frames(&s.container, 1);
        match level {
            "full" => {
                assert_eq!(s.container.n_fading(), 0, "{name}: no picture kept");
                assert!(parts.iter().all(|p| s.container.is_flying(&p.widget)), "{name}: they fly back");
            }
            "off" => {
                assert_eq!(s.container.n_fading(), 0, "{name}: no picture");
                assert!(!s.container.is_animating(), "{name}: just back");
                settings.set_gtk_enable_animations(true);
            }
            _ => {
                // Every frame: a picture a tab in its part's box, fading out as the tabs
                // fade in at their places; in the first, each in its part's colour.
                let at_place = |p: &Part| {
                    let r = s.container.drawn_placement(&p.widget).unwrap().rect;
                    let n = s.container.layout_children().iter().position(|w| w == &p.widget).unwrap();
                    let home = s.container.final_rects()[n].unwrap();
                    (r.x - home.x).abs() < 0.5 && (r.y - home.y).abs() < 0.5
                };
                let mut last = vec![(f64::INFINITY, 0.0); parts.len()];
                let mut first = true;
                // (Tab 3, which moved back as well, crossfades from where it was too.)
                let at_parts = || {
                    let pictures = s.container.fading_pictures();
                    pictures.into_iter().filter(|(r, _)| from.iter().any(|f| (r.x - f.x).abs() < 0.5 && (r.y - f.y).abs() < 0.5)).collect::<Vec<_>>()
                };
                while !at_parts().is_empty() {
                    let pictures = at_parts();
                    assert_eq!(pictures.len(), parts.len(), "{name}: one picture a tab: {pictures:?} from {from:?}");
                    for (k, (f, p)) in from.iter().zip(&parts).enumerate() {
                        let (r, shown) = pictures.iter().find(|(r, _)| (r.x - f.x).abs() < 0.5).copied().unwrap_or_else(|| panic!("{name}: a picture at {f:?}: {pictures:?}"));
                        assert!((r.y - f.y).abs() < 0.5 && (r.w - f.w).abs() < 0.5, "{name}: in its part's box: {r:?} {f:?}");
                        assert!(!s.container.is_flying(&p.widget) && at_place(p), "{name}: the tab at its place");
                        let tab = s.container.shown_fraction(&p.widget).unwrap();
                        assert!(shown <= last[k].0 + 1e-6 && tab >= last[k].1 - 1e-6, "{name}: one way: picture {shown} after {}, tab {tab} after {}", last[k].0, last[k].1);
                        last[k] = (shown, tab);
                        if first {
                            assert!(shown > 0.5 && tab < 0.5, "{name}: the crossfade begins: picture {shown}, tab {tab}");
                            let c = colour_at(&s.container, f.x + f.w / 2.0, f.y + f.h / 2.0);
                            let (er, eg, eb) = PART_COLOURS[k];
                            let off = (c[0] - er * c[3]).abs().max((c[1] - eg * c[3]).abs()).max((c[2] - eb * c[3]).abs());
                            assert!(c[3] > 0.5 && off < 0.15, "{name}: part {k} drawn in its colour: {c:?}");
                        }
                    }
                    first = false;
                    frames(&s.container, 1);
                }
                assert!(!first, "{name}: drawn fading");
                s.settle();
                assert!(parts.iter().all(|p| s.container.shown_fraction(&p.widget) == Some(1.0) && at_place(p)), "{name}: back, whole");
                settings.set_property_from_value("gtk-interface-reduced-motion", &before);
            }
        }
        s.settle();
        let titles: Vec<String> = s.titles();
        assert_eq!(titles.len(), 5, "{name}: all back");
        s.window.destroy();
    }
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    let before = LOGGED.lock().unwrap().len();
    f();
    // (What is pending runs: a complaint from an idle callback is counted too.)
    pending();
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
    let tests: [(&str, fn()); 33] = [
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
        ("right_to_left_scrolling", right_to_left_scrolling),
        ("swapping_layouts_and_selectable", swapping_layouts_and_selectable),
        ("timing_like_libadwaita", timing_like_libadwaita),
        ("drop_from_outside", drop_from_outside),
        ("drop_into_a_model", drop_into_a_model),
        ("drag_out_source_side", drag_out_source_side),
        ("shortcut_flags", shortcut_flags),
        ("shortcuts_one_by_one", shortcuts_one_by_one),
        ("escape_with_the_focus_outside", escape_with_the_focus_outside),
        ("joined_tabs", joined_tabs),
        ("multiple_selection_like_a_browser", multiple_selection_like_a_browser),
        ("drop_many_from_outside", drop_many_from_outside),
        ("joined_tabs_never_shown_apart", joined_tabs_never_shown_apart),
        ("joined_tabs_never_shown_apart_with_a_model", joined_tabs_never_shown_apart_with_a_model),
        ("selection_across_sections_and_groups", selection_across_sections_and_groups),
        ("single_tabs_and_headers_dragged_like_chrome", single_tabs_and_headers_dragged_like_chrome),
        ("keyboard_moves_like_chrome", keyboard_moves_like_chrome),
        ("mixed_selection_and_the_16_px_rule_like_chrome", mixed_selection_and_the_16_px_rule_like_chrome),
        ("before_a_group_after_the_pinned_tabs_like_chrome", before_a_group_after_the_pinned_tabs_like_chrome),
        ("drag_return_parts_crossfade", drag_return_parts_crossfade),
    ];
    let only = std::env::args().nth(1);
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let mut complaints = gtk_complaints(test);
        // Changing the motion settings reloads the theme (a theme the test session can't
        // find complains then).
        if name == "drag_return_parts_crossfade" {
            complaints.retain(|c| !c.contains("Theme parser error"));
        }
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
    if only.is_some() {
        return;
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
