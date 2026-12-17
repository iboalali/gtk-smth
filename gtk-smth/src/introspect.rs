//! Read-only introspection for `gtk-smth-agent` (cargo feature `introspect`): what is
//! moving in a window, whether the window's gtk-smth animations have settled, and what
//! gtk-smth knows of a widget that GTK can't say. Not part of the public API: it may
//! change in any release, as `__private`. Nothing here is compiled without the feature,
//! and nothing is added to a frame's work with it: every answer is read from state the
//! widgets keep anyway, when asked.
//!
//! Boxes are in the coordinates of the root that was asked about (window logical
//! pixels), after transforms (the axis-aligned bounds of a transformed box).

use gtk::{glib, graphene, prelude::*};

use crate::layout_manager::Rect;
use crate::{
    AnimatedContainer, AnimatedContainerItem, ListAnimator, SharedElement, TransitionLayer,
};

/// Something of gtk-smth that is moving in a window now.
#[derive(Clone, Debug)]
pub struct Motion {
    pub kind: MotionKind,
    /// What moves: a container's child (its `AnimatedContainerItem`), a list row, a shared
    /// element's source (`None` for a removed child's picture, a row not built, or a
    /// free spring's widget, which is in `owner`).
    pub widget: Option<gtk::Widget>,
    /// The model item a list row (or a bound container's child) shows: rows recycle
    /// widgets, the item says which row it is.
    pub model_item: Option<glib::Object>,
    /// What animates it: the `AnimatedContainer`, the `ListAnimator`, the
    /// `TransitionLayer`, or the widget whose frame clock drives a free animation.
    pub owner: Option<gtk::Widget>,
    /// Where it was drawn in the last frame, transforms included.
    pub drawn: Option<graphene::Rect>,
    /// Where it lands, where that is known.
    pub target: Option<graphene::Rect>,
    /// 0 to 1 where the animation knows it (flights; not springs).
    pub progress: Option<f64>,
    pub opacity: f64,
    /// A shared element's key: its name, and its object (a model item) if it has one.
    pub key: Option<String>,
    pub key_item: Option<glib::Object>,
    /// A flight's two ends while they are alive: a widget, or a canvas box's accessible
    /// object (`TransitionLayer::register_bounds`).
    pub from: Option<glib::Object>,
    pub to: Option<glib::Object>,
}

impl Motion {
    pub(crate) fn new(kind: MotionKind, owner: &impl IsA<gtk::Widget>) -> Self {
        Motion {
            kind,
            widget: None,
            model_item: None,
            owner: Some(owner.as_ref().clone()),
            drawn: None,
            target: None,
            progress: None,
            opacity: 1.0,
            key: None,
            key_item: None,
            from: None,
            to: None,
        }
    }
}

/// What kind of motion.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum MotionKind {
    /// `AnimatedContainer`: to its layout's place (reorder, resize, filter, swap).
    Glide,
    /// Shown or added, growing or fading in.
    Enter,
    /// A removed or hidden child's (or row's) picture going away.
    Leave,
    /// Flying in from another container or list (`Departure`), a cancelled drag flying
    /// back (`DragReturn` hands the container a `Departure`) included.
    Arrive,
    /// Under the pointer in a reorder drag, following one, or a live drop gap.
    Dragged,
    /// `ListAnimator`: a row gliding or fading.
    Row,
    /// `ListAnimator`: a row flying in.
    RowArrive,
    /// A shared element flight.
    Flight {
        stage: FlightStage,
        container_transform: bool,
        openness: f64,
    },
    /// A child's `content-fade` crossfade (in place).
    ContentFade,
    /// A `SpringAnimation` or `TimedAnimation` on a widget's frame clock: no box.
    Free,
}

/// Where a shared element flight is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightStage {
    /// Waiting for a postponed or late target.
    Waiting,
    Flying,
    /// Fading out (it lost its target, or it was cancelled).
    Fading,
}

/// What gtk-smth knows of one widget that GTK can't say.
#[derive(Clone, Debug, Default)]
pub struct WidgetFacts {
    /// A child of an `AnimatedContainer` (the item or the widget the app added):
    /// selected, and its position in the set and the set's size as told to screen
    /// readers (layouts with list semantics).
    pub item: Option<(bool, Option<(i32, i32)>)>,
    /// The model item a row under a `ListAnimator` (or a bound container's child)
    /// shows, and its position: ids follow the item, not the recycled widget.
    pub model_item: Option<(glib::Object, u32)>,
    /// A row of a stock list view or grid view under no `ListAnimator`: the widget is
    /// recycled for other items, and nothing says which item it shows.
    pub recycled: bool,
    /// A `SharedElement`'s key (its name, and its object).
    pub shared_key: Option<(Option<String>, Option<glib::Object>)>,
    /// Boxes of a canvas (`TransitionLayer::register_bounds`): children that aren't
    /// widgets, with their accessible object, role, key and box (in the root's
    /// coordinates).
    pub bounds: Vec<CanvasBox>,
}

/// A box of a canvas, registered with `TransitionLayer::register_bounds`.
#[derive(Clone, Debug)]
pub struct CanvasBox {
    pub accessible: gtk::Accessible,
    pub role: gtk::AccessibleRole,
    pub key: Option<String>,
    pub key_item: Option<glib::Object>,
    pub rect: graphene::Rect,
    /// The layer draws it elsewhere now (it flies).
    pub hidden: bool,
}

/// Every gtk-smth widget in `root`'s window (popovers and dialogs included: they are in
/// its widget tree).
fn each_widget(root: &gtk::Widget, f: &mut impl FnMut(&gtk::Widget)) {
    f(root);
    let mut child = root.first_child();
    while let Some(c) = child {
        each_widget(&c, f);
        child = c.next_sibling();
    }
}

/// `rect` in `from`'s coordinates as a box in `root`'s.
pub(crate) fn to_root(
    from: &gtk::Widget,
    root: &gtk::Widget,
    rect: Rect,
) -> Option<graphene::Rect> {
    let t = from.compute_transform(root)?;
    Some(t.transform_bounds(&graphene::Rect::new(
        rect.x as f32,
        rect.y as f32,
        rect.w as f32,
        rect.h as f32,
    )))
}

/// Everything of gtk-smth moving in `root`'s window, popovers included.
pub fn motions(root: &impl IsA<gtk::Root>) -> Vec<Motion> {
    let root = root.as_ref().upcast_ref::<gtk::Widget>();
    let mut out = Vec::new();
    each_widget(root, &mut |w| {
        if let Some(c) = w.downcast_ref::<AnimatedContainer>() {
            c.introspect_motions(root, &mut out);
        } else if let Some(a) = w.downcast_ref::<ListAnimator>() {
            a.introspect_motions(root, &mut out);
        } else if let Some(l) = w.downcast_ref::<TransitionLayer>() {
            l.introspect_motions(root, &mut out);
        }
    });
    for widget in crate::driver::ticking() {
        if widget
            .root()
            .is_some_and(|r| r.upcast_ref::<gtk::Widget>() == root)
        {
            out.push(Motion::new(MotionKind::Free, &widget));
        }
    }
    out
}

/// Nothing of gtk-smth ticking, waiting (a flight waiting for a postponed or late
/// target) or queued (a transition begun but not drawn yet) in `root`'s window.
pub fn is_idle(root: &impl IsA<gtk::Root>) -> bool {
    let root = root.as_ref().upcast_ref::<gtk::Widget>();
    let mut busy = false;
    each_widget(root, &mut |w| {
        if busy {
            return;
        }
        if let Some(c) = w.downcast_ref::<AnimatedContainer>() {
            busy = c.introspect_busy();
        } else if let Some(a) = w.downcast_ref::<ListAnimator>() {
            busy = a.introspect_busy();
        } else if let Some(l) = w.downcast_ref::<TransitionLayer>() {
            busy = l.introspect_busy();
        }
    });
    !busy
        && !crate::driver::ticking().iter().any(|w| {
            w.root()
                .is_some_and(|r| r.upcast_ref::<gtk::Widget>() == root)
        })
}

/// What gtk-smth knows of one widget that GTK can't say (`None`: nothing).
pub fn widget_facts(widget: &impl IsA<gtk::Widget>) -> Option<WidgetFacts> {
    let widget = widget.as_ref();
    let mut facts = WidgetFacts::default();
    let mut any = false;
    // A child of an `AnimatedContainer`: the item, or the widget the app added in it.
    let item = widget
        .downcast_ref::<AnimatedContainerItem>()
        .cloned()
        .or_else(|| {
            widget
                .parent()
                .and_downcast::<AnimatedContainerItem>()
                .filter(|i| i.child().as_ref() == Some(widget))
        });
    if let Some(item) = item
        && let Some(container) = item.parent().and_downcast::<AnimatedContainer>()
    {
        facts.item = Some((item.is_selected(), container.accessible_position(&item)));
        facts.model_item = container.introspect_model_item(&item);
        any = true;
    }
    // A row of a list view or a grid view.
    if let Some(list) = widget
        .parent()
        .filter(|p| p.is::<gtk::ListView>() || p.is::<gtk::GridView>())
    {
        let animator = std::iter::successors(list.parent(), |w| w.parent())
            .filter_map(|w| w.downcast::<ListAnimator>().ok())
            .find(|a| a.list().as_ref() == Some(&list));
        match animator.and_then(|a| a.introspect_model_item(widget)) {
            Some(found) => facts.model_item = Some(found),
            None => facts.recycled = true,
        }
        any = true;
    }
    if let Some(element) = widget.downcast_ref::<SharedElement>()
        && let Some(key) = element.shared_key()
    {
        facts.shared_key = Some(key_parts(&key));
        any = true;
    }
    if let Some(root) = widget.root() {
        facts.bounds = crate::bounds_a11y::introspect_boxes(widget, root.upcast_ref());
        any |= !facts.bounds.is_empty();
    }
    any.then_some(facts)
}

/// A key's name and object.
pub(crate) fn key_parts(key: &crate::SharedKey) -> (Option<String>, Option<glib::Object>) {
    match key {
        crate::SharedKey::Name(n) => (Some(n.to_string()), None),
        crate::SharedKey::Item(o) => (None, Some(o.clone())),
        crate::SharedKey::Both(n, o) => (Some(n.to_string()), Some(o.clone())),
    }
}
