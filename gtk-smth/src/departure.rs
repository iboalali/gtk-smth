//! `Departure`: where a widget was on screen before it moved to another container, so the
//! container it joins can start it there (see `AnimatedContainer`'s module docs, "Moving
//! between containers").
//!
//! The bounds are captured before the widget leaves (once it is unparented there is
//! nothing to measure) in the coordinates of its `GtkNative` (the window), and resolved by
//! the receiving container in its first layout pass while it is mapped: that is the first
//! moment its own place in the window is known (`compute_bounds` before an allocation is
//! silently 0×0 or stale). A widget leaving an `AnimatedContainer` also carries its speed
//! and the layout's transform and opacity, so a move in the middle of a flight carries on
//! without a jump.
//!
//! Hand-over within one main loop turn: a container that loses a child (and a
//! `Departure::remember`) puts the departure in a list keyed by the widget, or by the model
//! item for a bound model; a container that gains a child with the same key in the same
//! turn takes it. That is what makes `a.remove(&w); b.append(&w)`, and an item removed from
//! one list model and inserted into another, fly without any extra call. The receiver can
//! turn that off (`AnimatedContainer:accept-arrivals`), and one move can opt out
//! (`Departure::forget`).
//!
//! A `ListAnimator` takes part the same way, keyed by the model item: it leaves a
//! departure for every item its list loses whose row is drawn (the row widget is the list
//! view's and recycled, so the animator gives where it is drawn), and takes the one
//! waiting for an item its list gains.

use std::cell::{Cell, RefCell};

use gtk::{gdk, glib, graphene, prelude::*, subclass::prelude::*};

use crate::layout_manager::Rect;

/// A departure older than this when the receiver first lays out can't be trusted (the
/// window may have scrolled or changed): the child fades in instead.
const MAX_AGE_US: i64 = 1_000_000;

/// Where a widget was drawn before it moved: its box in its window, its speed, and how it
/// was drawn (transform and opacity, from an `AnimatedContainer`), plus an optional
/// picture for a crossfade.
///
/// Capture it before the widget leaves its parent, with [`capture`](Self::capture) (any
/// widget), [`from_bounds`](Self::from_bounds) (a rectangle drawn by a custom widget,
/// say a cairo canvas) or [`remember`](Self::remember) (capture, and let the next
/// [`AnimatedContainer`](crate::AnimatedContainer) the widget joins in this main loop turn
/// pick it up). Give it to the receiver with
/// [`AnimatedContainer::insert_from`](crate::AnimatedContainer::insert_from),
/// [`AnimatedContainer::arrive_with`](crate::AnimatedContainer::arrive_with) (the app or a
/// relm4 factory adds the child) or [`expect`](Self::expect) (keyed by a widget or a model
/// item). Between two `AnimatedContainer`s none of that is needed: removing a child from
/// one and adding it to another in the same turn, or moving a model item from one bound
/// model to another, hands the departure over by itself. The same goes for the list of a
/// [`ListAnimator`](crate::ListAnimator): out of one, the departure is
/// [`ListAnimator::departure`](crate::ListAnimator::departure) (or left by itself for
/// the item), into one, [`ListAnimator::arrive_with`](crate::ListAnimator::arrive_with)
/// or `expect` with the item.
#[derive(Clone, Debug)]
pub struct Departure {
    pub(crate) native: glib::WeakRef<gtk::Native>,
    /// The box in the native's coordinates, and its speed in px/s (x, y, w, h) of the
    /// native too: through the scale of the place it left (see `velocity_through`).
    pub(crate) rect: Rect,
    pub(crate) velocity: [f64; 4],
    /// The layout's transform and opacity channels (see `N_TF`, the shift and the
    /// perspective in the window's pixels) with their speeds, from an
    /// `AnimatedContainer`; `None` from anywhere else.
    pub(crate) tf: Option<Vec<(f64, f64)>>,
    /// How visible it was (percent) and how fast that changed.
    pub(crate) shown: (f64, f64),
    /// A picture of it (for the crossfade at reduced motion when nothing else draws the
    /// old place), the size it is drawn at.
    pub(crate) picture: Option<gdk::Paintable>,
    pub(crate) time: i64,
    /// The container or list it left, so the receiver can take away the fading picture
    /// left there (it flies instead).
    pub(crate) source: Option<Source>,
    /// Its content was crossfading (`content-fade`) when it left: the old look and how far
    /// the crossfade was, for the receiver to go on with it.
    pub(crate) look: Option<CarriedLook>,
    /// How a list it flies into draws it, where that differs from the list's animator
    /// (set by the app, or carried from a list it was flying into).
    pub(crate) arrival: crate::ArrivalOptions,
}

/// A content crossfade (`content-fade`) a child was in the middle of when it left: its
/// old look and how far the crossfade was, for the receiver to go on with (the new look
/// is the child, or the row, it draws).
#[derive(Clone)]
pub(crate) struct CarriedLook {
    /// The old look as it was drawn in the child's box (its coordinates; its size is the
    /// box's then), at full opacity.
    pub(crate) old: crate::picture::Picture,
    pub(crate) mode: crate::ContentFade,
    /// How far the crossfade was (0 to 1) and how fast that went (per second).
    pub(crate) progress: (f64, f64),
    /// A drop's icon: a list it flies into fades it with the row's `content-fade`
    /// (`Cross` when that is `None`) instead of `mode`.
    pub(crate) receivers_mode: bool,
}

impl std::fmt::Debug for CarriedLook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CarriedLook").field("size", &self.old.size).field("mode", &self.mode).field("progress", &self.progress).finish()
    }
}

/// Where a departure left from, when that place leaves a fading picture of it behind.
#[derive(Clone, Debug)]
pub(crate) enum Source {
    /// An `AnimatedContainer` and the widget it removed.
    Container(glib::WeakRef<gtk::Widget>, glib::WeakRef<gtk::Widget>),
    /// A `ListAnimator` and the model item whose row it was.
    List(glib::WeakRef<crate::ListAnimator>, glib::WeakRef<glib::Object>),
}

impl Departure {
    /// Where `widget` is drawn now, in its window. Call it before taking the widget out of
    /// its parent: a widget in an `AnimatedContainer` (the child or its item) gives where
    /// the container draws it right now, mid-animation, with its speed; any other gives its
    /// bounds (`gtk_widget_compute_bounds`, transforms included). With reduced motion on,
    /// it also takes a picture for the crossfade. `None` if the widget isn't shown in a
    /// window.
    pub fn capture(widget: &impl IsA<gtk::Widget>) -> Option<Departure> {
        let widget = widget.as_ref();
        if let Some((container, item)) = container_of(widget)
            && let Some(d) = container.imp().departure_of(&item)
        {
            return Some(d);
        }
        if !widget.is_mapped() {
            return None;
        }
        let native = widget.native()?;
        let b = widget.compute_bounds(&native)?;
        let picture = (crate::motion::level(widget) == crate::motion::MotionLevel::Reduced)
            .then(|| texture_of(widget))
            .flatten();
        Some(Departure {
            native: native.downgrade(),
            rect: Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64),
            velocity: [0.0; 4],
            tf: None,
            shown: (100.0, 0.0),
            picture,
            time: glib::monotonic_time(),
            source: None,
            look: None,
            arrival: crate::ArrivalOptions::default(),
        })
    }

    /// A departure from a rectangle `rect` in `widget`'s coordinates, for a source that
    /// isn't a widget of its own: an item drawn by a custom widget (a cairo canvas, a
    /// chart). `picture` is what it looked like, drawn at `rect`'s size, for the
    /// crossfade at reduced motion. `None` if `widget` isn't in a window.
    pub fn from_bounds(widget: &impl IsA<gtk::Widget>, rect: Rect, picture: Option<gdk::Paintable>) -> Option<Departure> {
        let widget = widget.as_ref();
        let native = widget.native()?;
        let m = widget.compute_transform(&native)?;
        let b = m.transform_bounds(&graphene::Rect::new(rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32));
        Some(Departure {
            native: native.downgrade(),
            rect: Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64),
            velocity: [0.0; 4],
            tf: None,
            shown: (100.0, 0.0),
            picture,
            time: glib::monotonic_time(),
            source: None,
            look: None,
            arrival: crate::ArrivalOptions::default(),
        })
    }

    /// Capture where `widget` is ([`capture`](Self::capture)) and let the next
    /// `AnimatedContainer` it joins in this main loop turn start it there: the helper for
    /// moving a widget out of a plain GTK container (a `GtkBox`, a `GtkGrid`, a
    /// `GtkListBox` row's content). Call it before removing the widget. False if the widget
    /// isn't shown.
    ///
    /// ```no_run
    /// # use gtk::prelude::*;
    /// # fn f(sidebar: &gtk::Box, card: &gtk::Widget, board: &gtk_smth::AnimatedContainer) {
    /// gtk_smth::Departure::remember(card);
    /// sidebar.remove(card);
    /// board.append(card, gtk_smth::ChildLayout::default()); // flies from the sidebar
    /// # }
    /// ```
    pub fn remember(widget: &impl IsA<gtk::Widget>) -> bool {
        match Departure::capture(widget) {
            Some(d) => {
                d.expect(widget.as_ref());
                true
            }
            None => false,
        }
    }

    /// Let the next `AnimatedContainer` child with `key` (the widget itself, or the model
    /// item it shows in a bound model) that joins in this main loop turn start from here;
    /// for the list of a [`ListAnimator`](crate::ListAnimator), the model item put into
    /// its model next. A later departure for the same key replaces this one; whatever isn't picked up is
    /// forgotten when the turn ends.
    pub fn expect(&self, key: &impl IsA<glib::Object>) {
        register(key.upcast_ref(), self.clone());
    }

    /// Drop the departure waiting for `key` (a widget, or the model item it shows in a
    /// bound model) in this main loop turn, so the `AnimatedContainer` it joins next
    /// doesn't fly it: the old container's picture of it fades out where it was and it
    /// grows in at its new place. The opt-out for one move; a receiver that never wants
    /// children flying in sets `accept-arrivals` off instead. True if one was waiting.
    ///
    /// ```no_run
    /// # fn f(inbox: &gtk_smth::AnimatedContainer, archive: &gtk_smth::AnimatedContainer, card: &gtk::Widget) {
    /// inbox.remove(card);
    /// gtk_smth::Departure::forget(card);
    /// archive.append(card, gtk_smth::ChildLayout::default()); // fades out, grows in
    /// # }
    /// ```
    pub fn forget(key: &impl IsA<glib::Object>) -> bool {
        claim(key.upcast_ref()).is_some()
    }

    /// The box it left from, in its window's coordinates (`GtkNative`).
    pub fn bounds(&self) -> Rect {
        self.rect
    }

    /// Its speed when it left (px/s, in its window's coordinates): left and top edge,
    /// width and height. Zero for a widget that wasn't moving in an `AnimatedContainer`.
    pub fn velocity(&self) -> [f64; 4] {
        self.velocity
    }

    /// The window it left from.
    pub fn native(&self) -> Option<gtk::Native> {
        self.native.upgrade()
    }

    /// The same departure with `picture` (drawn at the box's size) to crossfade from at
    /// reduced motion.
    pub fn with_picture(mut self, picture: Option<gdk::Paintable>) -> Departure {
        self.picture = picture;
        self
    }

    /// The same departure with `options` for a list run by a
    /// [`ListAnimator`](crate::ListAnimator) it flies into: how its row is sized and
    /// drawn on the way, where that differs from the animator (each option not set is
    /// the animator's; what the animator's
    /// [`set_arrival_options_func`](crate::ListAnimator::set_arrival_options_func)
    /// sets comes first). For one move, given to
    /// [`ListAnimator::arrive_with`](crate::ListAnimator::arrive_with) or
    /// [`expect`](Self::expect)ed. An `AnimatedContainer` ignores them (its item has
    /// options of its own).
    ///
    /// ```no_run
    /// # use gtk::{gio, prelude::*};
    /// # fn f(board: &gtk_smth::AnimatedContainer, card: &gtk::Widget, to: &gtk_smth::ListAnimator, store: &gio::ListStore, item: &gtk::glib::Object) {
    /// use gtk_smth::{ArrivalOptions, Departure, SizeMode};
    /// if let Some(d) = Departure::capture(card) {
    ///     let d = d.with_arrival_options(ArrivalOptions::new().with_size_mode(SizeMode::Scale));
    ///     board.remove(card);
    ///     to.arrive_with(d, || store.insert(0, item));
    /// }
    /// # }
    /// ```
    pub fn with_arrival_options(mut self, options: crate::ArrivalOptions) -> Departure {
        self.arrival = options;
        self
    }

    /// The options for a list it flies into ([`with_arrival_options`](Self::with_arrival_options));
    /// a departure taken from a row still flying into a list has that row's.
    pub fn arrival_options(&self) -> crate::ArrivalOptions {
        self.arrival
    }

    /// Whether it left `place` (an `AnimatedContainer` or a `ListAnimator`).
    pub(crate) fn left(&self, place: &gtk::Widget) -> bool {
        match &self.source {
            Some(Source::Container(c, _)) => c.upgrade().is_some_and(|c| &c == place),
            Some(Source::List(a, _)) => a.upgrade().is_some_and(|a| a.upcast_ref::<gtk::Widget>() == place),
            None => false,
        }
    }

    /// The receiver flies it: take away the fading picture the place it left would draw
    /// there, and give that picture (a texture of how it looked, drawn at the box's size),
    /// if there is one.
    pub(crate) fn take_source_picture(&self) -> Option<gdk::Paintable> {
        match self.source.as_ref()? {
            Source::Container(container, widget) => {
                let (container, widget) = (container.upgrade().and_downcast::<crate::AnimatedContainer>()?, widget.upgrade()?);
                let picture = container.imp().take_fading_picture(&widget);
                container.queue_draw();
                picture
            }
            Source::List(animator, item) => animator.upgrade()?.imp().hand_over(&item.upgrade()?),
        }
    }

    /// Whether the receiver `to` can start from here: the same window, mapped, and not
    /// too long ago.
    pub(crate) fn usable_for(&self, to: &gtk::Widget) -> bool {
        to.is_mapped()
            && self.native.upgrade().is_some_and(|n| to.native().as_ref() == Some(&n))
            && glib::monotonic_time() - self.time <= MAX_AGE_US
    }

    /// The box in `to`'s coordinates, if `to` can resolve it.
    pub(crate) fn rect_in(&self, to: &gtk::Widget) -> Option<Rect> {
        let native = self.native.upgrade()?;
        let m = native.compute_transform(to)?;
        let r = self.rect;
        let b = m.transform_bounds(&graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32));
        Some(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))
    }

    /// Its speed in `to`'s units (px/s of `to`: x, y, width, height): a receiver drawn at
    /// another scale than the window (zoomed, or inside something scaled) moves it that
    /// much slower or faster in its own coordinates. Zero if `to` can't resolve it.
    pub(crate) fn velocity_in(&self, to: &gtk::Widget) -> [f64; 4] {
        let Some(m) = self.native.upgrade().and_then(|n| n.compute_transform(to)) else { return [0.0; 4] };
        velocity_through(&m, self.rect, self.velocity)
    }

    /// The layout's transform channels it left with (see `tf`), in `to`'s units.
    pub(crate) fn tf_in(&self, to: &gtk::Widget) -> Option<Vec<(f64, f64)>> {
        let tf = self.tf.as_ref()?;
        let Some(m) = self.native.upgrade().and_then(|n| n.compute_transform(to)) else { return Some(tf.clone()) };
        let r = self.rect;
        Some(tf_through(&m, (r.x + r.w / 2.0, r.y + r.h / 2.0), tf))
    }
}

/// Where `m` puts the point (x, y), in f64 (a 3D tilt's perspective included).
fn point_through(m: &[f32; 16], x: f64, y: f64) -> Option<(f64, f64)> {
    let c = |i: usize| m[i] as f64;
    let w = x * c(3) + y * c(7) + c(15);
    if !w.is_finite() || w.abs() < 1e-9 {
        return None;
    }
    Some(((x * c(0) + y * c(4) + c(12)) / w, (y * c(5) + x * c(1) + c(13)) / w))
}

/// The bounds of the box `r` through `m`, in f64.
fn bounds_through(m: &[f32; 16], r: Rect) -> Option<Rect> {
    let corners = [(r.x, r.y), (r.x + r.w, r.y), (r.x, r.y + r.h), (r.x + r.w, r.y + r.h)];
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in corners {
        let (x, y) = point_through(m, x, y)?;
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// How fast the bounds of the box `r` move through `m` (to the coordinates `m` maps to)
/// when `r` moves at `v` (px/s: x, y, width, height): a speed carried from one widget's
/// units to another's, through a scale, a mirror, a rotation or a tilt between them.
pub(crate) fn velocity_through(m: &graphene::Matrix, r: Rect, v: [f64; 4]) -> [f64; 4] {
    // (Over a short time: exact for a plain scale or move, the speed as it is now for a
    // tilt.)
    const DT: f64 = 1e-3;
    if v == [0.0; 4] {
        return v;
    }
    let m = m.to_float();
    let later = Rect::new(r.x + v[0] * DT, r.y + v[1] * DT, r.w + v[2] * DT, r.h + v[3] * DT);
    let (Some(a), Some(b)) = (bounds_through(&m, r), bounds_through(&m, later)) else { return v };
    [(b.x - a.x) / DT, (b.y - a.y) / DT, (b.w - a.w) / DT, (b.h - a.h) / DT]
}

/// A layout's transform channels (`flight::N_TF`, as `TransformChannels::capture` gives
/// them) carried through `m` at the point `at`: the shift and its speed as a vector, the
/// perspective distance and its speed by the scale (both are pixels of the widget they
/// are in); angles, scales and the opacity have no unit.
pub(crate) fn tf_through(m: &graphene::Matrix, at: (f64, f64), tf: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let f = m.to_float();
    let Some(o) = point_through(&f, at.0, at.1) else { return tf.to_vec() };
    let vector = |dx: f64, dy: f64| point_through(&f, at.0 + dx, at.1 + dy).map(|p| (p.0 - o.0, p.1 - o.1));
    let mut out = tf.to_vec();
    if out.len() < 10 {
        return out;
    }
    // (Per unit: exact for a plain scale, the local scale for a tilt.)
    let (Some(ux), Some(uy)) = (vector(1.0, 0.0), vector(0.0, 1.0)) else { return out };
    let map = |dx: f64, dy: f64| (ux.0 * dx + uy.0 * dy, ux.1 * dx + uy.1 * dy);
    let (tx, ty) = map(tf[0].0, tf[1].0);
    let (vx, vy) = map(tf[0].1, tf[1].1);
    out[0] = (tx, vx);
    out[1] = (ty, vy);
    let scale = (ux.0 * uy.1 - ux.1 * uy.0).abs().sqrt();
    out[9] = (tf[9].0 * scale, tf[9].1 * scale);
    out
}

/// The `AnimatedContainer` and item that hold `widget` (the item itself, or its child).
pub(crate) fn container_of(widget: &gtk::Widget) -> Option<(crate::AnimatedContainer, crate::AnimatedContainerItem)> {
    if let Some(item) = widget.downcast_ref::<crate::AnimatedContainerItem>()
        && let Some(c) = item.parent().and_downcast::<crate::AnimatedContainer>()
    {
        return Some((c, item.clone()));
    }
    let item = widget.parent().and_downcast::<crate::AnimatedContainerItem>()?;
    let c = item.parent().and_downcast::<crate::AnimatedContainer>()?;
    Some((c, item))
}

/// A texture of what `widget` draws now (its last drawing: `GtkWidgetPaintable`).
pub(crate) fn texture_of(widget: &gtk::Widget) -> Option<gdk::Paintable> {
    let (w, h) = (widget.width() as f64, widget.height() as f64);
    let picture = gtk::WidgetPaintable::new(Some(widget)).current_image();
    Some(crate::list_animator::to_texture(&picture, w, h, 1.0, widget).unwrap_or(picture))
}

thread_local! {
    /// Departures waiting for a container to pick them up in this main loop turn.
    static PENDING: RefCell<Vec<(glib::WeakRef<glib::Object>, Departure)>> = const { RefCell::new(Vec::new()) };
    static CLEAR_SCHEDULED: Cell<bool> = const { Cell::new(false) };
}

/// Put `departure` up for `key` until the end of this main loop turn.
pub(crate) fn register(key: &glib::Object, departure: Departure) {
    PENDING.with_borrow_mut(|pending| {
        pending.retain(|(k, _)| k.upgrade().is_some_and(|k| &k != key));
        pending.push((key.downgrade(), departure));
    });
    if !CLEAR_SCHEDULED.replace(true) {
        glib::idle_add_local_full(glib::Priority::HIGH_IDLE, || {
            CLEAR_SCHEDULED.set(false);
            PENDING.with_borrow_mut(|p| p.clear());
            glib::ControlFlow::Break
        });
    }
}

/// Take the departure waiting for `key`, if any.
pub(crate) fn claim(key: &glib::Object) -> Option<Departure> {
    PENDING.with_borrow_mut(|pending| {
        let n = pending.iter().position(|(k, _)| k.upgrade().as_ref() == Some(key))?;
        Some(pending.remove(n).1)
    })
}

/// Take the departures waiting for any of `keys`, with their keys.
pub(crate) fn claim_any(keys: &[glib::Object]) -> Vec<(glib::Object, Departure)> {
    PENDING.with_borrow_mut(|pending| {
        if pending.is_empty() || keys.is_empty() {
            return Vec::new();
        }
        let wanted: std::collections::HashSet<usize> = keys.iter().map(|k| k.as_ptr() as usize).collect();
        let mut found = Vec::new();
        pending.retain(|(k, d)| match k.upgrade() {
            Some(k) if wanted.contains(&(k.as_ptr() as usize)) => {
                found.push((k, d.clone()));
                false
            }
            _ => true,
        });
        found
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn departures_wait_for_their_key() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().expect("the main context");
        let a: glib::Object = glib::Object::new::<glib::Object>();
        let b: glib::Object = glib::Object::new::<glib::Object>();
        let d = Departure {
            native: glib::WeakRef::new(),
            rect: Rect::new(1.0, 2.0, 3.0, 4.0),
            velocity: [0.0; 4],
            tf: None,
            shown: (100.0, 0.0),
            picture: None,
            time: 0,
            source: None,
            look: None,
            arrival: crate::ArrivalOptions::default(),
        };
        register(&a, d.clone());
        assert!(claim(&b).is_none());
        let mut later = d.clone();
        later.rect.x = 10.0;
        register(&a, later);
        assert_eq!(claim(&a).map(|d| d.rect.x), Some(10.0), "the later one replaces the earlier");
        assert!(claim(&a).is_none(), "taken once");
    }
}
