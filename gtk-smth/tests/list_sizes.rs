//! How a row flying into a stock `GtkListView` run by a `ListAnimator` is sized and
//! drawn (`size-mode`, `scale-fit`, `move-as-picture`, `content-fade`), from cards in a
//! bound `AnimatedContainer` that are wider and taller than the list's rows: cut to the
//! box (`clip`, the default), laid out at the box's size in every frame (`reflow-all`,
//! `reflow-width`), scaled into it (`scale`, right to left too), drawn from a texture
//! (new content frozen, or crossfading with `content-fade`), the card's look fading
//! into the row's, carried on mid-flight both ways, to a row not built, a row recycled
//! mid-flight (put back at its size), out of the list into a container in its own size
//! mode, a drop, a grid view's cells, reduced motion and off, and each item's own
//! options (`ArrivalOptions`: from the animator's function and the departure, several
//! items at once each in its own way, kept when sent on mid-flight, a drop of several).
//! Checked in every frame from what the
//! animator drew (`arrival_drawn`), the row's allocation and the layer's render nodes;
//! each flight lands in its row's box. Needs a display (skipped without one) and fails
//! on any GTK warning or critical. Own `main` (`harness = false`).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gio, glib, graphene, gsk, prelude::*};
use gtk_smth::__private::ArrivalDrawn;
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ArrivalOptions, ContentFade, Departure, ListAnimator, ListLayout, Rect, ScaleFit, SizeMode, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(8), "timed out waiting for {what}");
    }
}

/// Run until `n` more frames have been drawn.
fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn strings(n: usize, prefix: &str) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::StringObject>();
    for i in 0..n {
        store.append(&gtk::StringObject::new(&format!("{prefix}{i}")));
    }
    store
}

fn text(item: &glib::Object) -> String {
    item.downcast_ref::<gtk::StringObject>().unwrap().string().to_string()
}

/// A row: a label, 40 px tall.
const ROW_H: f64 = 40.0;
/// A card: 96 px tall, as wide as its column (wider than the list).
const CARD_H: i32 = 96;

fn factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&gtk::Label::builder().height_request(ROW_H as i32).xalign(0.0).build()));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let label = item.child().and_downcast::<gtk::Label>().unwrap();
        label.set_label(&text(&item.item().unwrap()));
    });
    factory
}

struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    list: ListAnimator,
    items: gio::ListStore,
    column: AnimatedContainer,
    cards: gio::ListStore,
}

fn scene() -> Scene {
    scene_with(false)
}

/// The scene, with a grid view of two columns instead of the list view (`grid`).
fn scene_with(grid: bool) -> Scene {
    let items = strings(200, "row ");
    let lv: gtk::Widget = if grid {
        let g = gtk::GridView::new(Some(gtk::SingleSelection::new(Some(items.clone()))), Some(factory()));
        g.set_max_columns(2);
        g.set_min_columns(2);
        g.upcast()
    } else {
        gtk::ListView::new(Some(gtk::SingleSelection::new(Some(items.clone()))), Some(factory())).upcast()
    };
    let scrolled = gtk::ScrolledWindow::builder().child(&lv).hscrollbar_policy(gtk::PolicyType::Never).width_request(if grid { 260 } else { 220 }).build();
    let list = ListAnimator::new();
    list.set_child(Some(&scrolled));
    list.set_list(Some(&lv));
    let cards = strings(5, "card ");
    let column = AnimatedContainer::new();
    column.set_layout(ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
    column.bind_model(Some(&cards), |o| {
        let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).height_request(CARD_H).css_classes(["card"]).build();
        card.append(&gtk::Label::builder().label(text(o)).xalign(0.0).build());
        card.append(&gtk::Label::builder().label("A longer description under the title").xalign(0.0).wrap(true).build());
        card.upcast()
    });
    let row = gtk::Box::builder().spacing(60).build();
    row.append(&list);
    row.append(&gtk::ScrolledWindow::builder().child(&column).hexpand(true).build());
    let layer = TransitionLayer::new();
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(900).default_height(520).build();
    window.present();
    wait_for("shown", || column.is_mapped() && lv.first_child().is_some() && lv.height() > 0);
    frames(&window, 3);
    wait_for("idle", || !list.is_animating() && !column.is_animating());
    Scene { window, layer, list, items, column, cards }
}

fn in_window(widget: &gtk::Widget, r: Rect, window: &gtk::Window) -> Rect {
    let p = widget.compute_point(window, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
    Rect::new(p.x() as f64, p.y() as f64, r.w, r.h)
}

fn dist(a: Rect, b: Rect) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

fn card_widget(s: &Scene, item: &glib::Object) -> gtk::Widget {
    s.column
        .layout_children()
        .into_iter()
        .find(|w| w.first_child().and_downcast::<gtk::Label>().is_some_and(|l| l.label() == text(item)))
        .expect("the card")
}

fn card_box(s: &Scene, w: &gtk::Widget) -> Rect {
    in_window(s.column.upcast_ref(), s.column.drawn_placement(w).expect("a child").rect, &s.window)
}

/// What a row's margins add to its widget's size (its outer box is what the list view
/// gives it), from a row at rest.
fn margins(s: &Scene) -> (f64, f64) {
    let first = s.items.item(0).unwrap();
    match (s.list.row_rects(&first), s.list.row_widget(&first)) {
        (Some((_, base)), Some(w)) if row_in_place(&s.list, &first) => (base.w - w.width() as f64, base.h - w.height() as f64),
        _ => (0.0, 0.0),
    }
}

fn row_in_place(a: &ListAnimator, item: &glib::Object) -> bool {
    let list = a.list().unwrap();
    a.row_widget(item).and_then(|w| w.compute_point(&list, &graphene::Point::new(0.0, 0.0))).is_some_and(|p| p.x() > -1000.0)
}

/// Count the texture nodes in `node`, and whether any transform in it scales.
fn walk(node: &gsk::RenderNode, textures: &mut Vec<usize>, scaled: &mut bool) {
    if let Some(t) = node.downcast_ref::<gsk::TextureNode>() {
        textures.push(t.texture().as_ptr() as usize);
    }
    if let Some(t) = node.downcast_ref::<gsk::TransformNode>() {
        let r = t.transform().transform_bounds(&graphene::Rect::new(0.0, 0.0, 100.0, 100.0));
        if (r.width() - 100.0).abs() > 0.5 || (r.height() - 100.0).abs() > 0.5 {
            *scaled = true;
        }
        walk(&t.child(), textures, scaled);
    } else if let Some(c) = node.downcast_ref::<gsk::ContainerNode>() {
        (0..c.n_children()).for_each(|i| walk(&c.child(i), textures, scaled));
    } else if let Some(c) = node.downcast_ref::<gsk::ClipNode>() {
        walk(&c.child(), textures, scaled);
    } else if let Some(c) = node.downcast_ref::<gsk::OpacityNode>() {
        walk(&c.child(), textures, scaled);
    }
}

/// The textures (by address) in what the layer draws in flight, and whether it scales.
fn flight_nodes(s: &Scene) -> (Vec<usize>, bool) {
    let (mut textures, mut scaled) = (Vec::new(), false);
    for node in s.layer.flight_nodes() {
        walk(&node, &mut textures, &mut scaled);
    }
    (textures, scaled)
}

/// One frame of a flight into the list: what was drawn, the row's box from the list
/// view (list coordinates) and its widget.
struct Seen {
    n: usize,
    drawn: ArrivalDrawn,
    base: Rect,
    row: Option<gtk::Widget>,
}

/// Follow `item` flying into the list frame by frame until it lands, giving each frame
/// to `check`: drawn once in every frame (by the layer, the row put aside), never
/// missing, and landing in its row's box, at its size. Returns the frames drawn.
fn fly(s: &Scene, item: &glib::Object, mut check: impl FnMut(&Seen)) -> Vec<ArrivalDrawn> {
    let mut all = Vec::new();
    let mut n = 0;
    loop {
        frames(&s.window, 1);
        n += 1;
        assert!(n < 300, "landed");
        let Some(drawn) = s.list.arrival_drawn(item) else {
            assert!(n > 1, "flying in the first frame");
            frames(&s.window, 1);
            assert_eq!(s.layer.n_flights(), 0, "landed: no flight left");
            assert!(row_in_place(&s.list, item), "the row is back in its place");
            let (_, base) = s.list.row_rects(item).expect("its row");
            let row = s.list.row_widget(item).unwrap();
            let m = margins(s);
            assert_eq!((row.width() as f64 + m.0, row.height() as f64 + m.1), (base.w, base.h), "laid out at its row's size again");
            let last = all.last().copied().map(|d: ArrivalDrawn| d.rect).expect("drawn in flight");
            assert!(dist(last, base) < 2.0 && (last.w - base.w).abs() < 2.0 && (last.h - base.h).abs() < 2.0, "lands in its row's box: {last:?} → {base:?}");
            return all;
        };
        assert_eq!(s.layer.n_flights(), 1, "frame {n}: drawn by the layer: {:?} arrivals {} column flying {:?} fading {}", s.layer.flight_bounds(), s.list.n_arrivals(), s.column.layout_children().iter().map(|w| s.column.is_flying(w)).collect::<Vec<_>>(), s.column.n_fading());
        if drawn.row {
            assert!(!row_in_place(&s.list, item), "frame {n}: the row isn't also drawn at its place");
        }
        let base = s.list.row_rects(item).map(|(_, b)| b).unwrap_or(drawn.rect);
        check(&Seen { n, drawn, base, row: s.list.row_widget(item) });
        all.push(drawn);
    }
}

/// A card from the column into the list at `at`: where it was (window coordinates).
fn card_into_list(s: &Scene, at: u32) -> (glib::Object, Rect) {
    let card = s.cards.item(0).unwrap();
    let from = card_box(s, &card_widget(s, &card));
    s.cards.remove(0);
    s.items.insert(at, &card);
    (card, from)
}

fn settle(s: &Scene) {
    // (A change starts animating in the next layout pass: a frame first.)
    frames(&s.window, 2);
    wait_for("settled", || !s.list.is_animating() && !s.column.is_animating() && s.layer.n_flights() == 0 && s.list.n_ghosts() == 0 && s.column.n_fading() == 0);
    frames(&s.window, 2);
}

fn put_back(s: &Scene) {
    // The cards back into the column (out of the list), for the next step.
    while let Some(n) = (0..s.items.n_items()).find(|&n| s.items.item(n).is_some_and(|i| text(&i).starts_with("card "))) {
        let item = s.items.item(n).unwrap();
        s.items.remove(n);
        s.cards.append(&item);
    }
    settle(s);
}

fn clip_is_the_default(s: &Scene) {
    assert_eq!(s.list.size_mode(), SizeMode::Clip);
    assert_eq!(s.list.content_fade(), ContentFade::None);
    assert!(!s.list.moves_as_picture());
    let (card, from) = card_into_list(s, 1);
    let list = s.list.list().unwrap();
    let mut first = None;
    fly(s, &card, |f| {
        if f.n == 1 {
            first = Some(in_window(&list, f.drawn.rect, &s.window));
        }
        assert!(f.drawn.row, "frame {}: its row is laid out", f.n);
        // At its own size, cut to the box: the list view's allocation, unscaled.
        assert_eq!(f.drawn.content, (f.base.w, f.base.h), "frame {}: at its row's size", f.n);
        assert_eq!(f.drawn.scale, (1.0, 1.0));
        assert_eq!(f.drawn.opacities, (0.0, 1.0), "no crossfade");
        assert!(!f.drawn.picture);
        let (textures, scaled) = flight_nodes(s);
        assert!(textures.is_empty() && !scaled, "frame {}: the live row, unscaled", f.n);
    });
    let first = first.unwrap();
    assert!(dist(first, from) < 2.0 && (first.w - from.w).abs() < 2.0 && (first.h - from.h).abs() < 2.0, "starts in the card's box: {first:?} vs {from:?}");
    settle(s);
    put_back(s);
}

fn reflow_all(s: &Scene) {
    s.list.set_size_mode(SizeMode::ReflowAll);
    let (card, from) = card_into_list(s, 1);
    let mut wider = 0;
    let frames_drawn = fly(s, &card, |f| {
        let row = f.row.as_ref().expect("its row");
        // Laid out at the box's size (never below the row's minimum), drawn unscaled.
        let min_h = row.measure(gtk::Orientation::Vertical, f.drawn.rect.w.ceil() as i32).0 as f64;
        let want = (f.drawn.rect.w.ceil(), f.drawn.rect.h.max(min_h).ceil());
        assert_eq!(f.drawn.content, want, "frame {}: laid out at the box's size", f.n);
        let m = margins(s);
        assert_eq!((row.width() as f64 + m.0, row.height() as f64 + m.1), want, "frame {}: the row's allocation", f.n);
        assert_eq!(f.drawn.scale, (1.0, 1.0));
        if f.drawn.content.0 > f.base.w + 1.0 {
            wider += 1;
        }
    });
    assert!(wider > 2, "laid out wider than its row on the way (from the card's {from:?})");
    assert!((frames_drawn[0].content.1 - from.h.ceil()).abs() < 2.0, "first frame at the card's height: {:?} vs {from:?}", frames_drawn[0].content);
    settle(s);
    put_back(s);

    // Recycled mid-flight: the row goes (scrolled away) and is put back at its own size.
    let (card, _) = card_into_list(s, 2);
    frames(&s.window, 3);
    let row = s.list.row_widget(&card).unwrap();
    assert!(row.width() as f64 > s.list.list().unwrap().width() as f64 + 1.0, "laid out wider while it flies");
    let lv = s.list.list().unwrap().downcast::<gtk::ListView>().unwrap();
    let m = margins(s);
    lv.scroll_to(150, gtk::ListScrollFlags::NONE, None);
    frames(&s.window, 2);
    assert!(s.list.arrival_rect(&card).is_some_and(|(_, to_row)| !to_row), "its row went");
    settle(s);
    let width = lv.width();
    let mut child = lv.first_child();
    while let Some(w) = child {
        if w.is_child_visible() && w.width() > 0 {
            assert_eq!(w.width() as f64 + m.0, width as f64, "every row at the list's width again");
        }
        child = w.next_sibling();
    }
    lv.scroll_to(0, gtk::ListScrollFlags::NONE, None);
    frames(&s.window, 3);
    settle(s);
    put_back(s);
    s.list.set_size_mode(SizeMode::Clip);
}

fn reflow_width(s: &Scene) {
    s.list.set_size_mode(SizeMode::ReflowWidth);
    let (card, _) = card_into_list(s, 1);
    fly(s, &card, |f| {
        // The box's width in 12 px steps; the row's height.
        let w = f.drawn.content.0;
        assert!(w >= f.drawn.rect.w - 0.01 && w - f.drawn.rect.w < 12.0 + 1.0, "frame {}: {w} for {}", f.n, f.drawn.rect.w);
        assert!((w % 12.0).abs() < 0.01 || w == f.drawn.rect.w.ceil(), "frame {}: in steps: {w}", f.n);
        assert_eq!(f.drawn.content.1, f.base.h, "frame {}: the row's height", f.n);
    });
    settle(s);
    put_back(s);
    s.list.set_size_mode(SizeMode::Clip);
}

fn scale(s: &Scene) {
    s.list.set_size_mode(SizeMode::Scale);
    assert_eq!(s.list.scale_fit(), ScaleFit::FillWidth);
    let (card, from) = card_into_list(s, 1);
    let mut larger = 0;
    let mut counts = s.list.scaled_cache_counts();
    let mut changed_at = None;
    let mut textured = 0;
    fly(s, &card, |f| {
        let row = f.row.as_ref().expect("its row");
        // Scaled, it is drawn from a texture of the row's drawing (its text isn't drawn
        // again at every scale), live only in its first frames, until the texture is
        // rendered between frames; new content is a new texture in the frame it comes;
        // at a scale of 1 it is live.
        let sx = f.drawn.rect.w / f.base.w;
        let now = s.list.scaled_cache_counts();
        if (sx - 1.0).abs() > 0.01 {
            if f.drawn.texture {
                textured += 1;
            } else {
                assert!(textured == 0 && f.n <= 3, "frame {}: from a texture at {sx}", f.n);
            }
            if changed_at == Some(f.n - 1) {
                assert!(f.drawn.texture, "frame {}: the new content from a texture", f.n);
                assert!(now.1 > counts.1, "frame {}: the new content rendered in the frame it came", f.n);
            }
            if changed_at.is_none() && textured >= 2 {
                // (A texture of the next zoom, rendered ahead between frames, may be drawn
                // for the first time here.)
                assert!(now.1 <= counts.1 + 1, "frame {}: the texture kept", f.n);
                row_label(s, &card).set_label("new content on the way");
                changed_at = Some(f.n);
            }
        }
        if (sx - 1.0).abs() < 1e-4 {
            assert!(!f.drawn.texture, "frame {}: live at a scale of 1", f.n);
        }
        counts = now;
        // Laid out once, at its row's size; scaled to the box's width.
        assert_eq!(f.drawn.content, (f.base.w, f.base.h), "frame {}", f.n);
        let m = margins(s);
        assert_eq!((row.width() as f64 + m.0, row.height() as f64 + m.1), (f.base.w, f.base.h), "frame {}: not laid out again", f.n);
        assert!((f.drawn.scale.0 - sx).abs() < 1e-6 && (f.drawn.scale.1 - sx).abs() < 1e-6, "frame {}: fill width: {:?}, {sx}", f.n, f.drawn.scale);
        if sx > 1.05 {
            larger += 1;
            assert!(flight_nodes(s).1, "frame {}: a scaling transform drawn", f.n);
        }
    });
    assert!(larger > 2, "scaled up from the card's width {from:?} on the way");
    assert!(changed_at.is_some(), "new content on the way");
    settle(s);
    put_back(s);

    // Contain, at the start edge, right to left: the row sits at the right of its box.
    s.list.set_scale_fit(ScaleFit::Contain);
    s.list.set_scale_xalign(0.0);
    let list = s.list.list().unwrap();
    list.set_direction(gtk::TextDirection::Rtl);
    frames(&s.window, 3);
    settle(s);
    let (card, _) = card_into_list(s, 1);
    fly(s, &card, |f| {
        let r = f.drawn.rect;
        let k = (r.w / f.base.w).min(r.h / f.base.h);
        assert!((f.drawn.scale.0 - k).abs() < 1e-6 && (f.drawn.scale.1 - k).abs() < 1e-6, "frame {}: contain", f.n);
        let dx = r.w - f.base.w * k;
        assert!((f.drawn.offset.0 - dx).abs() < 1e-6, "frame {}: at the right: {:?} vs {dx}", f.n, f.drawn.offset);
    });
    list.set_direction(gtk::TextDirection::Ltr);
    settle(s);
    put_back(s);
    s.list.set_scale_fit(ScaleFit::FillWidth);
    s.list.set_scale_xalign(0.5);
    s.list.set_size_mode(SizeMode::Clip);
}

/// The row's label, to give it new content while it flies.
fn row_label(s: &Scene, item: &glib::Object) -> gtk::Label {
    s.list.row_widget(item).and_then(|w| w.first_child()).and_downcast::<gtk::Label>().expect("the row's label")
}

fn as_picture(s: &Scene) {
    // Scale and a texture: one texture, the same in every frame, also when the row's
    // content changes on the way (it shows when it lands).
    s.list.set_size_mode(SizeMode::Scale);
    s.list.set_move_as_picture(true);
    let (card, _) = card_into_list(s, 1);
    let label = row_label(s, &card);
    let mut texture = None;
    fly(s, &card, |f| {
        assert!(f.drawn.picture, "frame {}: from its texture", f.n);
        let (textures, _) = flight_nodes(s);
        assert_eq!(textures.len(), 1, "frame {}: one texture", f.n);
        match texture {
            None => texture = Some(textures[0]),
            Some(t) => assert_eq!(t, textures[0], "frame {}: the same texture", f.n),
        }
        if f.n == 4 {
            label.set_label("changed on the way");
        }
        assert_eq!(f.drawn.opacities, (0.0, 1.0), "frame {}: no crossfade", f.n);
    });
    assert_eq!(row_label(s, &card).label(), "changed on the way");
    settle(s);
    put_back(s);

    // With content-fade: new content crossfades from the texture into a new one, and
    // changed again in the middle of that, from what is drawn into the live row. (An
    // item with no look where it left: a departure without a picture.)
    s.list.set_content_fade(ContentFade::Cross);
    s.list.set_size_mode(SizeMode::Clip);
    let list = s.list.list().unwrap();
    let item = gtk::StringObject::new("from nowhere");
    Departure::from_bounds(&list, Rect::new(10.0, 200.0, 200.0, 40.0), None).unwrap().expect(&item);
    s.items.insert(1, &item);
    let label = row_label(s, item.upcast_ref());
    let (mut textures_seen, mut began, mut live) = (Vec::new(), None, None);
    fly(s, item.upcast_ref(), |f| {
        let (old, new) = f.drawn.opacities;
        assert!((old + new - 1.0).abs() < 1e-6, "frame {}: cross sums to one: {old} + {new}", f.n);
        if f.n < 5 {
            assert_eq!(f.drawn.opacities, (0.0, 1.0), "frame {}: nothing to crossfade from", f.n);
            assert!(f.drawn.picture);
        }
        if f.n == 4 {
            label.set_label("new");
        }
        if f.n == 5 {
            began = Some(old);
            assert!(old > 0.9, "a new crossfade from the old texture: {old}");
            assert!(f.drawn.picture, "into a new texture");
        }
        if f.n == 7 {
            label.set_label("newer");
        }
        if f.n == 8 {
            assert!(old > 0.9, "from what was drawn: {old}");
        }
        if f.n >= 8 {
            assert!(!f.drawn.picture, "frame {}: changed again mid-crossfade: live", f.n);
            live.get_or_insert(f.n);
        }
        textures_seen.extend(flight_nodes(s).0);
    });
    assert!(began.is_some() && live.is_some(), "both changes seen in flight");
    textures_seen.sort();
    textures_seen.dedup();
    assert!(textures_seen.len() >= 2, "a new texture for the new content");
    assert_eq!(row_label(s, item.upcast_ref()).label(), "newer");
    settle(s);
    s.items.remove(1);
    settle(s);

    // A card: its look fades into the row's texture; new content in the middle of that
    // fades from what is drawn into the live row.
    let (card, _) = card_into_list(s, 1);
    let label = row_label(s, &card);
    let mut live = None;
    fly(s, &card, |f| {
        if f.n == 1 {
            assert!(f.drawn.opacities.0 > 0.9 && f.drawn.picture, "the card's look over the row's texture");
        }
        if f.n == 3 {
            label.set_label("new");
        }
        if f.n == 4 {
            assert!(f.drawn.opacities.0 > 0.9, "from what was drawn: {:?}", f.drawn.opacities);
        }
        if f.n >= 4 {
            assert!(!f.drawn.picture, "frame {}: live", f.n);
            live.get_or_insert(f.n);
        }
    });
    assert!(live.is_some());
    settle(s);
    put_back(s);
    s.list.set_move_as_picture(false);
    s.list.set_content_fade(ContentFade::None);
}

fn content_fade(s: &Scene) {
    // The card's look (taller and wider than the row) fades into the row's on the way,
    // unscaled in clip, fitted in scale; cross sums to one, the old look's share only
    // falls, and the row is drawn alone when it lands.
    for (mode, fade) in [(SizeMode::Clip, ContentFade::Cross), (SizeMode::Scale, ContentFade::Cross), (SizeMode::ReflowAll, ContentFade::Through), (SizeMode::Clip, ContentFade::In)] {
        s.list.set_size_mode(mode);
        s.list.set_content_fade(fade);
        let (card, from) = card_into_list(s, 1);
        let mut last_old = 1.0f64;
        let all = fly(s, &card, |f| {
            let (old, new) = f.drawn.opacities;
            let (size, k) = f.drawn.old.expect("an old look");
            assert!((size.0 - from.w).abs() < 1.0 && (size.1 - from.h).abs() < 1.0, "{mode:?}: the card's look, at its size: {size:?} vs {from:?}");
            match mode {
                SizeMode::Clip => assert_eq!(k, (1.0, 1.0), "unscaled in clip"),
                _ => assert!((k.0 - f.drawn.rect.w / size.0).abs() < 1e-6, "{mode:?}, frame {}: fitted to the box's width: {k:?}", f.n),
            }
            match fade {
                ContentFade::Cross => assert!((old + new - 1.0).abs() < 1e-6),
                ContentFade::In => assert_eq!(old, 1.0, "in: the old look stays whole beneath"),
                _ => assert!(old == 0.0 || new == 0.0, "through: one after the other"),
            }
            if fade != ContentFade::In {
                assert!(old <= last_old + 1e-9, "{mode:?}, frame {}: the old look only fades: {last_old} → {old}", f.n);
            }
            last_old = old;
        });
        assert!(all[0].opacities.1 < 0.2, "{mode:?}: starts on the card's look: {:?}", all[0].opacities);
        let end = all.last().unwrap().opacities;
        assert!(end.1 > 0.98 && (fade == ContentFade::In || end.0 < 0.02), "{mode:?}: ends on the row's look: {end:?}");
        settle(s);
        put_back(s);
    }
    s.list.set_size_mode(SizeMode::Clip);
    s.list.set_content_fade(ContentFade::None);
}

fn sent_on_mid_crossfade(s: &Scene) {
    // Into the list with a crossfade, and out again into the column before it lands: the
    // column goes on with the crossfade from where it was (not from the start), into the
    // card in the column's size mode.
    s.list.set_content_fade(ContentFade::Cross);
    s.column.set_content_fade(ContentFade::Cross);
    let (card, _) = card_into_list(s, 1);
    frames(&s.window, 6);
    let mid = s.list.arrival_drawn(&card).expect("flying").opacities.0;
    assert!(mid > 0.05 && mid < 0.95, "in the middle of it: {mid}");
    let n = s.items.find(&card).unwrap();
    s.items.remove(n);
    s.cards.insert(0, &card);
    let widget = card_widget(s, &card);
    assert!(s.column.is_flying(&widget));
    frames(&s.window, 1);
    assert_eq!(s.column.content_fades_begun(&widget), 1, "the crossfade went on in the column");
    let (old, _) = s.column.content_fade_drawn(&widget).expect("crossfading");
    assert!(old < mid + 0.1 && old > mid - 0.3, "from where it was: {old} after {mid}");
    settle(s);
    s.column.set_content_fade(ContentFade::None);
    s.list.set_content_fade(ContentFade::None);
}

fn out_into_a_container(s: &Scene) {
    // Out of the list into a column in its own size mode: scaled (laid out once at the
    // card's final width), and with content-fade the row's look fades into the card's.
    s.column.set_size_mode(SizeMode::Scale);
    s.column.set_content_fade(ContentFade::Cross);
    let item = s.items.item(3).unwrap();
    s.items.remove(3);
    s.cards.insert(0, &item);
    let widget = card_widget(s, &item);
    assert!(s.column.is_flying(&widget));
    frames(&s.window, 1);
    assert_eq!(s.column.content_fades_begun(&widget), 1, "the row's look fades into the card's");
    let final_w = s.column.final_rects().first().copied().flatten().map(|r| r.w).unwrap_or(0.0);
    let mut n = 0;
    while s.column.is_flying(&widget) {
        let item_w = widget.parent().unwrap().width() as f64;
        assert!((item_w - final_w.ceil()).abs() < 1.0, "frame {n}: laid out at its final width while it flies: {item_w} vs {final_w}");
        if let Some((old, new)) = s.column.content_fade_drawn(&widget) {
            assert!((old + new - 1.0).abs() < 1e-6);
        }
        frames(&s.window, 1);
        n += 1;
        assert!(n < 300);
    }
    settle(s);
    // Re-flowing: laid out at the in-between width.
    s.column.set_size_mode(SizeMode::ReflowAll);
    s.column.set_content_fade(ContentFade::None);
    let item = s.items.item(3).unwrap();
    s.items.remove(3);
    s.cards.insert(0, &item);
    let widget = card_widget(s, &item);
    frames(&s.window, 2);
    let item_w = widget.parent().unwrap().width() as f64;
    let final_w = s.column.final_rects().first().copied().flatten().map(|r| r.w).unwrap_or(0.0);
    assert!(item_w < final_w - 20.0, "re-flowed at an in-between width: {item_w} vs {final_w}");
    assert_eq!(s.column.content_fades_begun(&widget), 0, "no crossfade without content-fade");
    settle(s);
    while let Some(n) = (0..s.cards.n_items()).find(|&n| s.cards.item(n).is_some_and(|i| text(&i).starts_with("row "))) {
        let item = s.cards.item(n).unwrap();
        s.cards.remove(n);
        s.items.insert(3, &item);
    }
    settle(s);
}

fn off_screen_and_dropped(s: &Scene) {
    // Scaled into a place far down the list: no row; its picture (the card's, at the
    // card's size) is scaled by the fit, not stretched.
    s.list.set_size_mode(SizeMode::Scale);
    let (card, from) = card_into_list(s, 150);
    let mut n = 0;
    while let Some(d) = {
        frames(&s.window, 1);
        s.list.arrival_drawn(&card)
    } {
        n += 1;
        assert!(!d.row, "no row there");
        assert!((d.content.0 - from.w).abs() < 1.0 && (d.content.1 - from.h).abs() < 1.0, "the card's picture: {:?}", d.content);
        assert!((d.scale.0 - d.scale.1).abs() < 1e-9, "uniform: {:?}", d.scale);
        assert_eq!(s.layer.n_flights(), 1);
    }
    assert!(n > 2);
    settle(s);
    put_back(s);

    // A drop (from where it was let go, with its picture) in scale, with content-fade:
    // from the held box, the dropped look fading into the scaled row.
    s.list.set_content_fade(ContentFade::Cross);
    let list = s.list.list().unwrap();
    let held = Rect::new(10.0, 160.0, 300.0, 90.0);
    let dropped = gtk::StringObject::new("dropped");
    let snapshot = gtk::Snapshot::new();
    snapshot.append_color(&gtk::gdk::RGBA::RED, &graphene::Rect::new(0.0, 0.0, 300.0, 90.0));
    let picture = snapshot.to_paintable(Some(&graphene::Size::new(300.0, 90.0)));
    Departure::from_bounds(&list, held, picture).unwrap().expect(&dropped);
    s.items.insert(0, &dropped);
    let all = fly(s, dropped.upcast_ref(), |f| {
        if f.n == 1 {
            assert!(dist(f.drawn.rect, held) < 2.0 && (f.drawn.rect.w - held.w).abs() < 2.0, "from the held box: {:?}", f.drawn.rect);
        }
        assert!(f.drawn.old.is_some(), "the dropped look fades into the row");
        assert!(f.drawn.row);
        assert!((f.drawn.scale.0 - f.drawn.rect.w / f.base.w).abs() < 1e-6);
    });
    assert!(all[0].opacities.0 > 0.9);
    settle(s);
    s.items.remove(0);
    settle(s);
    s.list.set_content_fade(ContentFade::None);
    s.list.set_size_mode(SizeMode::Clip);
}

/// Follow every item of `items` flying into `list` frame by frame until all have landed,
/// giving each frame of each to `check` (with its index in `items`, what was drawn and
/// its row's box). Every item flies in the first frame.
fn fly_all(s: &Scene, list: &ListAnimator, items: &[glib::Object], mut check: impl FnMut(usize, &ArrivalDrawn, Rect, Option<gtk::Widget>)) -> Vec<usize> {
    let mut seen = vec![0; items.len()];
    for n in 0.. {
        frames(&s.window, 1);
        assert!(n < 300, "landed");
        let mut any = false;
        for (k, item) in items.iter().enumerate() {
            let Some(drawn) = list.arrival_drawn(item) else {
                assert!(n > 0, "item {k} flies in the first frame");
                continue;
            };
            any = true;
            seen[k] += 1;
            let base = list.row_rects(item).map(|(_, b)| b).unwrap_or(drawn.rect);
            check(k, &drawn, base, list.row_widget(item));
        }
        if !any {
            break;
        }
    }
    seen
}

fn is_card(item: &glib::Object, n: usize) -> bool {
    text(item) == format!("card {n}")
}

fn per_item_from_a_container(s: &Scene) {
    // The animator stays at its defaults (clip, no crossfade, live); three cards fly in
    // at once, each as the function says: card 0 scaled with contain at the end and in
    // the middle down, from a texture, crossfading; card 1 re-flowed; card 2 the
    // animator's.
    assert_eq!(s.list.size_mode(), SizeMode::Clip);
    s.list.set_arrival_options_func(|_, item| {
        if is_card(item, 0) {
            ArrivalOptions::new()
                .with_size_mode(SizeMode::Scale)
                .with_scale_fit(ScaleFit::Contain)
                .with_scale_xalign(1.0)
                .with_scale_yalign(0.5)
                .with_move_as_picture(true)
                .with_content_fade(ContentFade::Cross)
        } else if is_card(item, 1) {
            ArrivalOptions::new().with_size_mode(SizeMode::ReflowAll)
        } else {
            ArrivalOptions::new()
        }
    });
    let cards: Vec<glib::Object> = (0..3).map(|n| s.cards.item(n).unwrap()).collect();
    s.cards.splice(0, 3, &[] as &[glib::Object]);
    s.items.splice(1, 0, &cards);
    let (mut scaled, mut wider, mut textures) = (0, 0, 0);
    let seen = fly_all(s, &s.list, &cards, |k, d, base, row| match k {
        0 => {
            let r = d.rect;
            let fit = (r.w / base.w).min(r.h / base.h);
            assert!((d.scale.0 - fit).abs() < 1e-6 && (d.scale.1 - fit).abs() < 1e-6, "card 0: contain: {:?} vs {fit}", d.scale);
            assert!((d.offset.0 - (r.w - base.w * fit)).abs() < 1e-6, "card 0: at the end across: {:?}", d.offset);
            assert!((d.offset.1 - (r.h - base.h * fit) * 0.5).abs() < 1e-6, "card 0: in the middle down: {:?}", d.offset);
            assert!(d.old.is_some(), "card 0: its card's look fades into the row");
            assert!((d.opacities.0 + d.opacities.1 - 1.0).abs() < 1e-6, "card 0: cross");
            if (fit - 1.0).abs() > 0.05 {
                scaled += 1;
            }
            if d.picture {
                textures += 1;
            }
        }
        1 => {
            let row = row.expect("card 1's row");
            let min_h = row.measure(gtk::Orientation::Vertical, d.rect.w.ceil() as i32).0 as f64;
            assert_eq!(d.content, (d.rect.w.ceil(), d.rect.h.max(min_h).ceil()), "card 1: laid out at the box's size");
            assert_eq!(d.scale, (1.0, 1.0));
            assert_eq!(d.opacities, (0.0, 1.0), "card 1: no crossfade");
            if d.content.0 > base.w + 1.0 {
                wider += 1;
            }
        }
        _ => {
            assert_eq!(d.content, (base.w, base.h), "card 2: clip, at its row's size");
            assert_eq!(d.scale, (1.0, 1.0));
            assert_eq!(d.opacities, (0.0, 1.0), "card 2: no crossfade");
            assert!(!d.picture);
        }
    });
    assert!(seen.iter().all(|&n| n > 3), "each flew: {seen:?}");
    assert!(scaled > 2 && textures > 2 && wider > 2, "each in its own way: scaled {scaled}, textures {textures}, wider {wider}");
    s.list.unset_arrival_options_func();
    settle(s);
    put_back(s);

    // From the departure (`arrive_with`): its options apply where the function sets
    // none; the function's come first.
    s.list.set_arrival_options_func(|_, _| ArrivalOptions::new().with_size_mode(SizeMode::ReflowAll));
    let card = s.cards.item(0).unwrap();
    let d = Departure::capture(&card_widget(s, &card)).expect("shown").with_arrival_options(ArrivalOptions::new().with_size_mode(SizeMode::Scale).with_content_fade(ContentFade::In));
    assert_eq!(d.arrival_options().size_mode, Some(SizeMode::Scale));
    s.cards.remove(0);
    let copy = gtk::StringObject::new("card copy");
    let took = s.list.arrive_with(d, || s.items.insert(1, &copy));
    assert_eq!(took.as_ref(), Some(copy.upcast_ref::<glib::Object>()));
    fly_all(s, &s.list, &[copy.clone().upcast()], |_, d, _, row| {
        let row = row.expect("its row");
        let min_h = row.measure(gtk::Orientation::Vertical, d.rect.w.ceil() as i32).0 as f64;
        assert_eq!(d.content, (d.rect.w.ceil(), d.rect.h.max(min_h).ceil()), "the function's size mode");
        assert_eq!(d.opacities.0, 1.0, "the departure's content fade (in: the old look whole beneath)");
    });
    s.list.unset_arrival_options_func();
    settle(s);
    let n = s.items.find(&copy).unwrap();
    s.items.remove(n);
    s.cards.insert(0, &gtk::StringObject::new("card 0"));
    settle(s);
}

/// A second list next to the first, with its own animator at its defaults.
fn second_list(s: &Scene) -> (ListAnimator, gio::ListStore) {
    let items = strings(20, "other ");
    let lv = gtk::ListView::new(Some(gtk::SingleSelection::new(Some(items.clone()))), Some(factory()));
    let scrolled = gtk::ScrolledWindow::builder().child(&lv).hscrollbar_policy(gtk::PolicyType::Never).width_request(180).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&lv));
    s.layer.child().and_downcast::<gtk::Box>().unwrap().append(&animator);
    wait_for("shown", || lv.is_mapped() && lv.first_child().is_some() && lv.height() > 0);
    frames(&s.window, 3);
    (animator, items)
}

fn per_item_sent_on(s: &Scene) {
    // Card 0 flies into the list scaled and crossfading (its own options), and is sent
    // on mid-crossfade into a second list at its defaults (clip, no crossfade): it keeps
    // its choice there (scaled by the fill width, the crossfade going on).
    s.list.set_arrival_options_func(|_, item| {
        if is_card(item, 0) {
            ArrivalOptions::new().with_size_mode(SizeMode::Scale).with_content_fade(ContentFade::Cross)
        } else {
            ArrivalOptions::new()
        }
    });
    let (other, other_items) = second_list(s);
    let (card, _) = card_into_list(s, 1);
    frames(&s.window, 6);
    let mid = s.list.arrival_drawn(&card).expect("flying");
    assert!(mid.opacities.0 > 0.05 && mid.opacities.0 < 0.95, "in the middle of its crossfade: {:?}", mid.opacities);
    assert!(s.list.departure(&card).is_some_and(|d| d.arrival_options().size_mode == Some(SizeMode::Scale)), "its departure carries its options");
    // (The function no longer says anything: what follows is the carried choice.)
    s.list.unset_arrival_options_func();
    let n = s.items.find(&card).unwrap();
    s.items.remove(n);
    other_items.insert(2, &card);
    let mut first = true;
    let seen = fly_all(s, &other, std::slice::from_ref(&card), |_, d, base, _| {
        let sx = d.rect.w / base.w;
        assert!((d.scale.0 - sx).abs() < 1e-6 && (d.scale.1 - sx).abs() < 1e-6, "scaled, fill width, in the other list: {:?} vs {sx}", d.scale);
        assert!(d.old.is_some() && (d.opacities.0 + d.opacities.1 - 1.0).abs() < 1e-6, "the crossfade goes on");
        if first {
            assert!(d.opacities.0 < mid.opacities.0 + 0.1, "from where it was: {:?} after {:?}", d.opacities, mid.opacities);
            first = false;
        }
    });
    assert!(seen[0] > 2);
    settle(s);

    // Sent on mid-flight within the list (out and in again in one turn): the same.
    s.list.set_arrival_options_func(|_, item| {
        if is_card(item, 1) {
            ArrivalOptions::new().with_size_mode(SizeMode::Scale)
        } else {
            ArrivalOptions::new()
        }
    });
    let (card, _) = card_into_list(s, 1);
    frames(&s.window, 4);
    s.list.unset_arrival_options_func();
    let n = s.items.find(&card).unwrap();
    s.items.remove(n);
    s.items.insert(3, &card);
    let seen = fly_all(s, &s.list, std::slice::from_ref(&card), |_, d, base, _| {
        let sx = d.rect.w / base.w;
        assert!((d.scale.0 - sx).abs() < 1e-6, "still scaled after it was sent on: {:?} vs {sx}", d.scale);
    });
    assert!(seen[0] > 2);
    settle(s);
    let n = other_items.find(&card_named(&other_items, "card 0")).unwrap();
    let back = other_items.item(n).unwrap();
    other_items.remove(n);
    s.cards.insert(0, &back);
    settle(s);
    put_back(s);
}

fn card_named(store: &gio::ListStore, name: &str) -> glib::Object {
    (0..store.n_items()).filter_map(|n| store.item(n)).find(|i| text(i) == name).expect("the item")
}

fn per_item_drop(s: &Scene) {
    // Two items dropped at once (`begin_drop_many`) with a drop icon for the lead: the
    // lead scaled, its icon fading in its own content fade (in: the icon whole beneath);
    // the other the animator's (clip, no crossfade).
    s.list.set_arrival_options_func(|_, item| {
        if text(item) == "drop a" {
            ArrivalOptions::new().with_size_mode(SizeMode::Scale).with_content_fade(ContentFade::In)
        } else {
            ArrivalOptions::new()
        }
    });
    let list = s.list.list().unwrap();
    let row2 = s.items.item(2).unwrap();
    let (_, r) = s.list.row_rects(&row2).expect("row 2");
    let hotspot = (10.0, 10.0);
    let p = list.compute_point(&s.list, &graphene::Point::new((r.x + hotspot.0) as f32, (r.y - r.h * 0.25 + hotspot.1) as f32)).unwrap();
    let snapshot = gtk::Snapshot::new();
    snapshot.append_color(&gtk::gdk::RGBA::RED, &graphene::Rect::new(0.0, 0.0, 300.0, 90.0));
    let icon = snapshot.to_paintable(Some(&graphene::Size::new(300.0, 90.0))).unwrap();
    s.list.set_drop_icon(&icon, 300.0, 90.0);
    let stand_ins: Vec<glib::Object> = vec![gtk::StringObject::new("a").upcast(), gtk::StringObject::new("b").upcast()];
    assert!(s.list.begin_drop_many(&stand_ins, 0, p.x() as f64, p.y() as f64, hotspot));
    wait_for("open", || {
        frames(&s.window, 1);
        !s.list.is_animating()
    });
    let dropped: Vec<glib::Object> = vec![gtk::StringObject::new("drop a").upcast(), gtk::StringObject::new("drop b").upcast()];
    let took = s.list.finish_drop_many_with(|at| s.items.splice(at, 0, &dropped));
    assert_eq!(took, dropped);
    let (mut scaled, mut b_frames) = (0, 0);
    let seen = fly_all(s, &s.list, &dropped, |k, d, base, _| {
        if k == 0 {
            let sx = d.rect.w / base.w;
            assert!((d.scale.0 - sx).abs() < 1e-6, "drop a: scaled: {:?} vs {sx}", d.scale);
            if (sx - 1.0).abs() > 0.05 {
                scaled += 1;
            }
            let (size, _) = d.old.expect("drop a: the icon fades into the row");
            assert_eq!(size, (300.0, 90.0));
            assert_eq!(d.opacities.0, 1.0, "drop a: its own content fade (in)");
        } else {
            b_frames += 1;
            assert_eq!(d.scale, (1.0, 1.0), "drop b: clip");
            assert!(d.old.is_none() && d.opacities == (0.0, 1.0), "drop b: no crossfade");
        }
    });
    assert!(seen.iter().all(|&n| n > 2) && scaled > 1 && b_frames > 2, "{seen:?} {scaled}");
    s.list.unset_arrival_options_func();
    settle(s);
    for item in &dropped {
        let n = s.items.find(item).unwrap();
        s.items.remove(n);
    }
    settle(s);
}

fn in_a_grid() {
    // The same in a grid view's cells: re-flowed at the box's size, and scaled.
    let s = scene_with(true);
    s.list.set_size_mode(SizeMode::ReflowAll);
    let (card, _) = card_into_list(&s, 1);
    let mut wider = 0;
    fly(&s, &card, |f| {
        let row = f.row.as_ref().expect("its cell");
        let min_h = row.measure(gtk::Orientation::Vertical, f.drawn.rect.w.ceil() as i32).0 as f64;
        assert_eq!(f.drawn.content, (f.drawn.rect.w.ceil(), f.drawn.rect.h.max(min_h).ceil()), "frame {}: laid out at the box's size", f.n);
        let m = margins(&s);
        assert_eq!((row.width() as f64 + m.0, row.height() as f64 + m.1), f.drawn.content, "frame {}: the cell's allocation", f.n);
        if f.drawn.content.0 > f.base.w + 1.0 {
            wider += 1;
        }
    });
    assert!(wider > 2, "wider than its cell on the way");
    settle(&s);
    put_back(&s);
    s.list.set_size_mode(SizeMode::Scale);
    let (card, _) = card_into_list(&s, 3);
    fly(&s, &card, |f| {
        assert_eq!(f.drawn.content, (f.base.w, f.base.h), "frame {}: laid out once", f.n);
        assert!((f.drawn.scale.0 - f.drawn.rect.w / f.base.w).abs() < 1e-6, "frame {}: fill width", f.n);
    });
    settle(&s);
    s.window.destroy();
}

fn from_a_ui_file() {
    gtk_smth::init();
    let builder = gtk::Builder::from_string(
        r#"<interface><object class="SmthListAnimator" id="a">
            <property name="size-mode">scale</property>
            <property name="scale-fit">contain</property>
            <property name="scale-xalign">0</property>
            <property name="scale-yalign">1</property>
            <property name="move-as-picture">true</property>
            <property name="content-fade">through</property>
        </object></interface>"#,
    );
    let a: ListAnimator = builder.object("a").unwrap();
    assert_eq!((a.size_mode(), a.scale_fit(), a.scale_xalign(), a.scale_yalign()), (SizeMode::Scale, ScaleFit::Contain, 0.0, 1.0));
    assert!(a.moves_as_picture());
    assert_eq!(a.content_fade(), ContentFade::Through);
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    let n = notified.clone();
    a.connect_notify_local(None, move |_, _| n.set(n.get() + 1));
    a.set_size_mode(SizeMode::Scale);
    assert_eq!(notified.get(), 0, "no notify without a change");
    a.set_size_mode(SizeMode::ReflowWidth);
    assert_eq!(notified.get(), 1);
}

fn reduced_motion_and_off() {
    let settings = gtk::Settings::default().unwrap();
    let s = scene();
    s.list.set_size_mode(SizeMode::ReflowAll);
    s.list.set_content_fade(ContentFade::Cross);
    s.list.set_move_as_picture(true);
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        frames(&s.window, 3);
        // Nothing flies in any mode: the row fades in at its place, at its size.
        let (card, _) = card_into_list(&s, 1);
        frames(&s.window, 1);
        assert_eq!(s.list.n_arrivals(), 0, "reduced: nothing flies");
        let row = s.list.row_widget(&card).unwrap();
        let (_, base) = s.list.row_rects(&card).unwrap();
        assert!(row.opacity() < 1.0 && row_in_place(&s.list, &card), "reduced: fades in at its place");
        let m = margins(&s);
        assert_eq!((row.width() as f64 + m.0, row.height() as f64 + m.1), (base.w, base.h), "reduced: at its row's size");
        settle(&s);
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
        put_back(&s);
    }
    settings.set_gtk_enable_animations(false);
    let (card, _) = card_into_list(&s, 0);
    frames(&s.window, 1);
    assert!(s.list.n_arrivals() == 0 && !s.list.is_animating() && row_in_place(&s.list, &card), "off: it is just there");
    settings.set_gtk_enable_animations(true);
    s.window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the list size tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    if !gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations()) {
        println!("animations are off: skipping the list size tests");
        return;
    }
    type Test = (&'static str, fn(&Scene));
    let tests: [Test; 12] = [
        ("clip_is_the_default", clip_is_the_default),
        ("reflow_all", reflow_all),
        ("reflow_width", reflow_width),
        ("scale", scale),
        ("as_picture", as_picture),
        ("content_fade", content_fade),
        ("sent_on_mid_crossfade", sent_on_mid_crossfade),
        ("out_into_a_container", out_into_a_container),
        ("off_screen_and_dropped", off_screen_and_dropped),
        ("per_item_from_a_container", per_item_from_a_container),
        ("per_item_sent_on", per_item_sent_on),
        ("per_item_drop", per_item_drop),
    ];
    for (name, test) in tests {
        let complaints = gtk_complaints(|| {
            let s = scene();
            test(&s);
            s.window.destroy();
        });
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
    let complaints = gtk_complaints(from_a_ui_file);
    assert!(complaints.is_empty(), "from_a_ui_file: GTK complained: {complaints:?}");
    println!("test from_a_ui_file ... ok");
    let complaints = gtk_complaints(in_a_grid);
    assert!(complaints.is_empty(), "in_a_grid: GTK complained: {complaints:?}");
    println!("test in_a_grid ... ok");
    let mut complaints = gtk_complaints(reduced_motion_and_off);
    complaints.retain(|c| !c.contains("Theme parser error"));
    assert!(complaints.is_empty(), "reduced_motion_and_off: GTK complained: {complaints:?}");
    println!("test reduced_motion_and_off ... ok");
}
