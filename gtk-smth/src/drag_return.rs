//! `DragReturn`: where a drag and drop's picture was last seen over the app's windows, so a
//! cancelled drag can fly the child back into its place from there.
//!
//! A child dragged out of an `AnimatedContainer` (`drag-out`) leaves it, and the drag icon
//! under the pointer carries it on. When the drag is cancelled (Escape, dropped where
//! nothing takes it, a drop refused), the app puts the child back; without help it would
//! grow in at its old place while the drag icon disappears somewhere else. With a
//! `DragReturn` the app hands the container a [`Departure`] at the drag icon's last box,
//! and the child flies from there into its place (at reduced motion it fades in there
//! while a picture of the drag icon fades out; with animations off it is just back).
//!
//! **GTK's own cancel animation.** On X11, GTK slides the drag icon back to where the
//! drag started and fades it out over half a second (`gdk_x11_drag_drop_done` when the
//! drop failed). Together with the child flying back that would be the card moving twice,
//! so [`track`](DragReturn::track) ends a cancelled drag as done (`gdk_drag_drop_done`
//! with success, before GDK's own handler asks for the animation): the icon goes at once
//! and the real child flies from where it was. On Wayland, GTK draws no animation, but
//! the compositor may: GNOME Shell (mutter's `MetaDnDActor`) slides a failed drag's icon
//! back to where the drag started and fades it out over half a second, from a frozen copy
//! the client can't take away. There the child flies from the same box under that fading
//! copy, heading the same way (the drag started next to the child's place), so the two
//! read as one motion; a drop that was refused after it was made leaves no copy (mutter
//! drops it on a performed drop).
//!
//! libadwaita's tab bar (`AdwTabBox`, 1.9) leaves GTK's animation on and opens the tab
//! again at its old place, so the icon slides back while the tab grows in.
//!
//! **Escape and failed drops on X11.** GTK's X11 drag (4.22) grabs only the pointer and
//! handles no keys, so Escape would do nothing there; [`track`](DragReturn::track) cancels
//! the drag on Escape over the window. A drop another app took and then failed
//! (`XdndFinished` without success) ends in `dnd-finished`, not `cancel`; `track` keeps
//! GDK's slide back from running then too. An app whose drag carries a type of its own
//! (nothing else can take it) treats a `dnd-finished` that none of its drop targets took
//! as a cancel and puts the child back. On Wayland GDK may also report a `cancel` after
//! `dnd-finished`, or twice: a handler acts only for the drag that is still on.
//!
//! **Dropped on nothing.** X11 tells a drop where no window is (`NoTarget`) from Escape
//! (`UserCancelled`); Wayland has a single `cancelled` event for every failed drag, and
//! GDK reports each as `Error`. GNOME's compositor (mutter) has one way out, which
//! [`with_drop_on_nothing`](DragReturn::with_drop_on_nothing) and
//! [`dropped_on_nothing`](DragReturn::dropped_on_nothing) use: a drag offering
//! `application/x-rootwindow-drop` let go over no window ends as a drop the compositor
//! took (it asks for that format, then `dnd-finished`). Nothing else in the Wayland
//! protocol tells them apart: Escape and a release over a window that doesn't take the
//! drag go through the same code in mutter (no `dnd_drop_performed`, then `cancelled`),
//! the app gets no pointer or key events during the drag, and the button state after it
//! isn't sent. A desktop an app draws as a window (Ubuntu's Desktop Icons NG extension)
//! isn't "no window": a drop there is a drop on that app's GTK window, and the child flies
//! back.
//!
//! **`NoTarget` over the app's own window on X11.** GDK's X11 drag (4.22) looks for the
//! window under the pointer only when the pointer moves (`gdk_drag_update` from its motion
//! handler), and a release is a drop only once that window has answered (`XdndStatus`);
//! any other release is a cancel with `NoTarget`. So a release that comes before that,
//! over a window that takes the drag, is `NoTarget` as well: the pointer let go right
//! after the drag began, or the app was busy and the drag's start and the release reach
//! it together (seen under Xwayland: GTK's GL renderer waiting up to a second for a frame
//! the compositor doesn't draw). An app that opens a window of its own on `NoTarget`
//! would open one for a drop on its own window. [`track`](DragReturn::track) checks where
//! the pointer is on `NoTarget`: [`dropped_on_nothing`](DragReturn::dropped_on_nothing)
//! is true only when it is over none of the app's windows, and over one of them the app
//! puts the child back as on any other cancel.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::{gdk, glib, graphene, prelude::*};

use crate::departure::Departure;
use crate::layout_manager::Rect;
use crate::motion::{self, MotionLevel};

/// Where a drag and drop's picture is, for flying a child back into its container when
/// the drag is cancelled (see the module docs above for why it ends GTK's own cancel
/// animation).
///
/// Make one in the container's `drag-out` handler, where the drag starts, and keep it
/// with the drag; [`track`](Self::track) the `gdk::Drag`; on a cancel, put the child back
/// with [`departure`](Self::departure):
///
/// ```no_run
/// # use gtk::{gdk, prelude::*};
/// # use gtk_smth::{AnimatedContainer, ChildLayout, DragReturn};
/// # fn f(container: &AnimatedContainer, card: &gtk::Widget, drag: &gdk::Drag, index: i32, x: f64, y: f64, hotspot: (f64, f64)) {
/// // In the `drag-out` handler: the card leaves, a drag and drop starts at (x, y).
/// let back = DragReturn::new(container, x, y, hotspot, (card.width() as f64, card.height() as f64));
/// container.remove(card);
/// back.track(drag);
/// let (container, card) = (container.clone(), card.clone());
/// drag.connect_cancel(move |_, _| {
///     // Back into its old place, flying from where the pointer let it go.
///     match back.departure() {
///         Some(d) => container.insert_from(&card, index, ChildLayout::default(), d),
///         None => container.insert(&card, index, ChildLayout::default()),
///     };
/// });
/// # }
/// ```
///
/// With a bound model, put the item back inside
/// [`AnimatedContainer::arrive_with`](crate::AnimatedContainer::arrive_with).
///
/// The pointer is followed over every window of the app (a `GtkDropControllerMotion` on
/// each while the drag is on); a drop target that moves a drop along can report it as
/// well ([`moved`](Self::moved)), as can a scripted drag. A child can only fly inside its
/// own window, so a place over another window is mapped into the window the drag started
/// in. Windows don't know where they are on screen (on Wayland nothing tells them), so
/// where another window sits is worked out when the pointer crosses into it: the point
/// where it left the last window, carried on at its speed for the time between the two
/// events, is the point where it came in. A drag cancelled over another window of the
/// app then flies back from the place it was let go, coming in from outside the window
/// if that place is outside it. When the pointer reached the other window over the
/// desktop (a gap of more than a quarter of a second), or a drag ends over the desktop or
/// another app, the last place known is kept: the child comes back in at the edge where
/// the pointer left.
#[derive(Clone)]
pub struct DragReturn {
    inner: Rc<Inner>,
}

struct Inner {
    hotspot: (f64, f64),
    size: (f64, f64),
    /// The widget the drag started over: the child flies back inside its window.
    origin: glib::WeakRef<gtk::Widget>,
    /// The pointer's last known place, in the coordinates of `origin`'s window (it may be
    /// outside that window).
    last: Cell<(f64, f64)>,
    /// Where each window of the app the pointer was seen over sits, relative to `origin`'s
    /// window (that window's offset is always 0, 0), as far as the drag has shown it.
    offsets: RefCell<Vec<Offset>>,
    /// The last place the pointer was seen, for working out where the next window sits.
    sample: RefCell<Option<Sample>>,
    /// A picture of the drag icon, taken on a cancel at reduced motion (the outgoing half
    /// of the crossfade).
    picture: RefCell<Option<gdk::Paintable>>,
    /// The controllers on the windows while the drag is on: one following the pointer,
    /// one for Escape, on each.
    watch: RefCell<Watch>,
    /// Let go over no window: the compositor asked for the "dropped on no window" format
    /// ([`with_drop_on_nothing`](DragReturn::with_drop_on_nothing)), or (X11) a cancel
    /// with `NoTarget` over none of the app's windows.
    on_nothing: Cell<bool>,
}

type Watch = Vec<(glib::WeakRef<gtk::Widget>, Vec<gtk::EventController>)>;

/// A window and where it sits relative to the drag's own window.
type Offset = (glib::WeakRef<gtk::Widget>, (f64, f64));

/// Where the pointer was last seen: over which window, where in it, when (µs) and how
/// fast it was going (px/s).
struct Sample {
    window: glib::WeakRef<gtk::Widget>,
    at: (f64, f64),
    time: i64,
    speed: (f64, f64),
}

/// The longest time between leaving one window and entering the next for the crossing to
/// tell where the next one sits: a longer gap means the pointer went over something else
/// (the desktop, another app) on the way, along a path the app never saw.
const MAX_CROSSING_US: i64 = 250_000;

impl Drop for Inner {
    fn drop(&mut self) {
        unwatch(&self.watch);
    }
}

fn unwatch(watch: &RefCell<Watch>) {
    for (widget, controllers) in watch.take() {
        if let Some(widget) = widget.upgrade() {
            for controller in &controllers {
                widget.remove_controller(controller);
            }
        }
    }
}

impl Inner {
    /// The drag ended (a cancel, or a drop that may still put the child back): stop
    /// following it, and at reduced motion keep a picture of the drag icon for the
    /// crossfade.
    fn ended(&self, drag: &gdk::Drag) {
        self.keep_picture(gtk::DragIcon::for_drag(drag).child());
        unwatch(&self.watch);
    }

    /// At reduced motion, keep a picture of `icon` (the drag icon's child) for the
    /// crossfade, unless one is kept already.
    fn keep_picture(&self, icon: Option<gtk::Widget>) {
        let reduced = self.origin.upgrade().is_some_and(|w| motion::level(&w) == MotionLevel::Reduced);
        if reduced
            && self.picture.borrow().is_none()
            && let Some(icon) = icon
        {
            self.picture.replace(crate::departure::texture_of(&icon));
        }
    }

    /// Where `window` sits relative to the origin's window, if known.
    fn offset_of(&self, window: &gtk::Widget) -> Option<(f64, f64)> {
        if self.origin.upgrade().and_then(|o| o.root()).is_some_and(|r| r.upcast_ref::<gtk::Widget>() == window) {
            return Some((0.0, 0.0));
        }
        self.offsets.borrow().iter().find(|(w, _)| w.upgrade().as_ref() == Some(window)).map(|(_, o)| *o)
    }

    fn set_offset(&self, window: &gtk::Widget, offset: (f64, f64)) {
        let mut offsets = self.offsets.borrow_mut();
        offsets.retain(|(w, _)| w.upgrade().is_some_and(|w| &w != window));
        offsets.push((window.downgrade(), offset));
    }

    /// The pointer is at `at` in `window`'s coordinates, now.
    fn seen(&self, window: &gtk::Widget, at: (f64, f64)) {
        self.seen_at(window, at, glib::monotonic_time());
    }

    fn seen_at(&self, window: &gtk::Widget, at: (f64, f64), time: i64) {
        let mut sample = self.sample.borrow_mut();
        let mut speed = (0.0, 0.0);
        if let Some(prev) = sample.as_ref()
            && let Some(prev_window) = prev.window.upgrade()
        {
            let dt = (time - prev.time).max(0) as f64 / 1e6;
            if &prev_window == window {
                // The speed, smoothed over the last few events.
                if dt > 0.0 {
                    let v = ((at.0 - prev.at.0) / dt, (at.1 - prev.at.1) / dt);
                    speed = (0.5 * prev.speed.0 + 0.5 * v.0, 0.5 * prev.speed.1 + 0.5 * v.1);
                } else {
                    speed = prev.speed;
                }
            } else if time - prev.time <= MAX_CROSSING_US
                && let Some(from) = self.offset_of(&prev_window)
                && self.offset_of(window) != Some((0.0, 0.0))
            {
                // Crossed into another window: where it left the last one, carried on at
                // its speed, is where it came in here.
                let screen = (from.0 + prev.at.0 + prev.speed.0 * dt, from.1 + prev.at.1 + prev.speed.1 * dt);
                self.set_offset(window, (screen.0 - at.0, screen.1 - at.1));
            }
        }
        if let Some(o) = self.offset_of(window) {
            self.last.set((at.0 + o.0, at.1 + o.1));
        }
        *sample = Some(Sample { window: window.downgrade(), at, time, speed });
    }
}

impl std::fmt::Debug for DragReturn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DragReturn").field("pointer", &self.inner.last.get()).field("hotspot", &self.inner.hotspot).field("size", &self.inner.size).finish()
    }
}

impl DragReturn {
    /// A drag that starts with the pointer at `(x, y)` in `widget`'s coordinates (the
    /// container's, in its `drag-out` handler), holding the child at `hotspot` (from its
    /// top left corner), the child being `size` big where it goes back to.
    pub fn new(widget: &impl IsA<gtk::Widget>, x: f64, y: f64, hotspot: (f64, f64), size: (f64, f64)) -> DragReturn {
        let widget = widget.upcast_ref::<gtk::Widget>();
        let inner = Rc::new(Inner {
            hotspot,
            size,
            origin: widget.downgrade(),
            last: Cell::new((x, y)),
            offsets: RefCell::default(),
            sample: RefCell::default(),
            picture: RefCell::default(),
            watch: RefCell::default(),
            on_nothing: Cell::new(false),
        });
        if let Some((window, at)) = in_window(widget, x, y) {
            inner.seen(&window, at);
        }
        DragReturn { inner }
    }

    /// Follow `drag`: where the pointer goes over the app's windows, until the drag
    /// ends. A cancelled drag is ended as done (`gdk::Drag::drop_done(true)`), so GTK
    /// doesn't slide its icon back while the child flies (see the module docs); at
    /// reduced motion a picture of the drag icon is kept for the crossfade. Escape over
    /// a window of the app cancels the drag (`cancel` with `UserCancelled`): on X11
    /// nothing else does. On a cancel with `NoTarget` it notes whether the pointer is over
    /// one of the app's windows, for [`dropped_on_nothing`](Self::dropped_on_nothing):
    /// call it before connecting the app's own `cancel` handler, which then sees the
    /// answer.
    pub fn track(&self, drag: &gdk::Drag) {
        let inner = &self.inner;
        unwatch(&inner.watch);
        let display = inner.origin.upgrade().map(|w| WidgetExt::display(&w));
        let mut watch = Watch::new();
        for window in gtk::Window::list_toplevels().into_iter().filter_map(|w| w.downcast::<gtk::Window>().ok()) {
            if display.as_ref().is_some_and(|d| &WidgetExt::display(&window) != d) {
                continue;
            }
            let controllers = watch_window(inner, &window, drag);
            watch.push((window.upcast_ref::<gtk::Widget>().downgrade(), controllers));
        }
        inner.watch.replace(watch);
        let weak: Weak<Inner> = Rc::downgrade(inner);
        drag.connect_cancel(move |drag, reason| {
            let inner = weak.upgrade();
            if let Some(inner) = &inner {
                inner.ended(drag);
            }
            // Done, as far as GDK's cancel animation goes: the child flies back instead.
            // GDK's own `cancel` handler runs after this one and its `drop_done(false)`
            // is ignored (only the first call counts). This also takes the drag icon off
            // the screen before the pointer check below.
            drag.drop_done(true);
            if reason == gdk::DragCancelReason::NoTarget
                && let Some(inner) = &inner
            {
                // GDK's X11 drag says `NoTarget` for a release over a window it hasn't
                // looked up yet too (see the module docs): only over none of the app's
                // windows is it a drop on nothing.
                inner.on_nothing.set(!pointer_over_app(drag));
            }
        });
        let weak: Weak<Inner> = Rc::downgrade(inner);
        drag.connect_dnd_finished(move |drag| {
            if let Some(inner) = weak.upgrade() {
                inner.ended(drag);
            }
            // On X11 a drop the target took and then failed (XdndFinished without
            // success) ends here too, not in `cancel`, and GDK would slide its icon back
            // after this handler; the app puts the child back instead (see the type's
            // docs). After a drop that worked this is what GDK does anyway.
            drag.drop_done(true);
        });
    }

    /// The pointer is at `(x, y)` in `widget`'s coordinates: for a drop target's motion,
    /// or a scripted drag. ([`track`](Self::track) follows it over the app's windows by
    /// itself.)
    pub fn moved(&self, widget: &impl IsA<gtk::Widget>, x: f64, y: f64) {
        if let Some((window, at)) = in_window(widget.upcast_ref(), x, y) {
            self.inner.seen(&window, at);
        }
    }

    /// The box the child was last drawn in under the pointer, in the coordinates of the
    /// widget the drag started over (the one given to [`new`](Self::new)). Over another
    /// window it is mapped into that widget's window, so it may lie outside it.
    pub fn bounds(&self) -> Rect {
        let (x, y) = self.inner.last.get();
        let (x, y) = self.inner.origin.upgrade().and_then(|o| from_window(&o, x, y)).unwrap_or((x, y));
        let (hx, hy) = self.inner.hotspot;
        Rect::new(x - hx, y - hy, self.inner.size.0, self.inner.size.1)
    }

    /// Where the child flies back from: the drag icon's last box, as a [`Departure`] for
    /// [`AnimatedContainer::insert_from`](crate::AnimatedContainer::insert_from) or
    /// [`arrive_with`](crate::AnimatedContainer::arrive_with). Take it when the drag is
    /// cancelled (a departure is only good for a moment). `None` if the widget the drag
    /// started over is gone or out of its window.
    pub fn departure(&self) -> Option<Departure> {
        let origin = self.inner.origin.upgrade()?;
        Departure::from_bounds(&origin, self.bounds(), self.inner.picture.borrow().clone())
    }

    /// Where one of several children the drag carries flies back from (joined tabs, or
    /// selected tabs, side by side in the drag icon; see
    /// [`AnimatedContainer::drag_out_children`](crate::AnimatedContainer::drag_out_children)):
    /// the part of the drag icon's last box at `offset` from its top left corner, `size`
    /// big. Give the box of the whole run as `size` to [`new`](Self::new). The offset is
    /// from the left whatever the text direction: in a right-to-left strip the first
    /// child is the part on the right. At reduced motion the child fades in at its place
    /// while its part of the drag icon's picture fades out where it was drawn, as one
    /// child does with [`departure`](Self::departure): the part is cut from the picture
    /// of the whole drag icon, scaled to the run's box as that one is.
    pub fn departure_part(&self, offset: (f64, f64), size: (f64, f64)) -> Option<Departure> {
        let origin = self.inner.origin.upgrade()?;
        let b = self.bounds();
        let picture = self.inner.picture.borrow().as_ref().and_then(|p| part_of(p, (b.w, b.h), offset, size, &origin));
        Departure::from_bounds(&origin, Rect::new(b.x + offset.0, b.y + offset.1, size.0, size.1), picture)
    }

    /// The drag ended with `icon` as the drag icon's child: at reduced motion a picture
    /// of it is kept for the crossfade, as [`track`](Self::track) keeps one. For tests and
    /// scripted drags (they have no `gdk::Drag`).
    #[doc(hidden)]
    pub fn icon_ended(&self, icon: &impl IsA<gtk::Widget>) {
        self.inner.keep_picture(Some(icon.as_ref().clone()));
    }

    /// `content` with one more format that tells a drop on no window at all from the
    /// other ways a drag ends, for [`dropped_on_nothing`](Self::dropped_on_nothing): give
    /// the result to `gdk::Drag::begin`.
    ///
    /// On Wayland every failed drag ends in the same `cancel` (`Error`): Escape, a drop
    /// where nothing takes it and a refused drop alike, so an app can't open "dropped
    /// outside" in a window of its own from that. GNOME's compositor has a way: when a
    /// drag that offers `application/x-rootwindow-drop` is let go over no window (the
    /// desktop, the shell's top bar), it takes the drop itself, asks for that format and
    /// ends the drag as done (`dnd-finished`, no `cancel`), and that request is what this
    /// notices. `GtkNotebook` detaches its tabs that way. Over a window it changes
    /// little: GTK windows (every `GtkWindow`, this app's or another's) take that format
    /// where nothing else takes the drag and do nothing with it, so a drop there ends in
    /// `dnd-finished` instead of `cancel`; the app treats a `dnd-finished` none of its
    /// drop targets took as a cancel. Other windows refuse it as before. Compositors
    /// without this (and X11) never ask for it: there a drop on nothing is a `cancel`
    /// with `NoTarget` on X11, and `Error` on Wayland, as without it.
    ///
    /// A desktop drawn by an app's window is such a window, not nothing: with Ubuntu's
    /// Desktop Icons NG extension (`ding@rastersoft.com`, a GTK window under the others)
    /// a drop on the desktop is a drop on another app's GTK window, and Wayland doesn't
    /// say which client took it, so the child flies back (as `GtkNotebook`'s detach
    /// does). The top bar, and the desktop without such an extension, are nothing.
    pub fn with_drop_on_nothing(&self, content: &impl IsA<gdk::ContentProvider>) -> gdk::ContentProvider {
        let nothing: gdk::ContentProvider = glib::Object::new::<on_nothing::OnNothing>().upcast();
        let weak = Rc::downgrade(&self.inner);
        nothing.downcast_ref::<on_nothing::OnNothing>().expect("made above").set_asked(move || {
            if let Some(inner) = weak.upgrade() {
                inner.on_nothing.set(true);
            }
        });
        gdk::ContentProvider::new_union(&[content.as_ref().clone(), nothing])
    }

    /// Whether the drag was let go over no window at all. Read it in `dnd-finished` and
    /// in `cancel`. In `dnd-finished`: the compositor asked for the format
    /// [`with_drop_on_nothing`](Self::with_drop_on_nothing) adds (only GNOME's compositor
    /// asks, see there). In a `cancel` with `gdk::DragCancelReason::NoTarget` (X11): the
    /// pointer is over none of the app's windows. X11 says `NoTarget` for a release over
    /// another app's window that takes no drags as well, which counts as nothing here, as
    /// it does for `GtkNotebook`; over one of the app's own windows the drop was meant for
    /// that window, but GDK never got as far as asking it (see the module docs), and this
    /// is false. Needs [`track`](Self::track) connected before the app's `cancel` handler.
    pub fn dropped_on_nothing(&self) -> bool {
        self.inner.on_nothing.get()
    }

    /// A cancel with `NoTarget` while the pointer is over `surface` (`None`: over no
    /// surface of the app), as [`track`](Self::track) notes it: for tests.
    #[doc(hidden)]
    pub fn no_target_over(&self, surface: Option<&gdk::Surface>) {
        self.inner.on_nothing.set(!surface.is_some_and(is_app_window));
    }

    /// A cancel of `drag` with `NoTarget` while the pointer is over `surface`, with the
    /// same check [`track`](Self::track) makes (the drag's icon doesn't count): for tests.
    #[doc(hidden)]
    pub fn no_target_over_during(&self, drag: &gdk::Drag, surface: Option<&gdk::Surface>) {
        self.inner.on_nothing.set(!over_app(drag, surface));
    }

    /// Where the pointer was seen at `(x, y)` in `window`'s coordinates `time` µs ago
    /// (`glib::monotonic_time`): for tests of the crossing between windows.
    #[doc(hidden)]
    pub fn seen_at(&self, window: &impl IsA<gtk::Widget>, x: f64, y: f64, time: i64) {
        self.inner.seen_at(window.upcast_ref(), (x, y), time);
    }
}

/// The window `widget` is in, and `(x, y)` in `widget`'s coordinates in that window's.
fn in_window(widget: &gtk::Widget, x: f64, y: f64) -> Option<(gtk::Widget, (f64, f64))> {
    let root = widget.root()?.upcast::<gtk::Widget>();
    let p = widget.compute_point(&root, &graphene::Point::new(x as f32, y as f32))?;
    Some((root, (p.x() as f64, p.y() as f64)))
}

/// `(x, y)` in the coordinates of `widget`'s window, in `widget`'s.
fn from_window(widget: &gtk::Widget, x: f64, y: f64) -> Option<(f64, f64)> {
    let root = widget.root()?;
    let p = root.compute_point(widget, &graphene::Point::new(x as f32, y as f32))?;
    Some((p.x() as f64, p.y() as f64))
}

/// The part of `picture` (drawn `whole` big) at `offset` from its top left corner, `size`
/// big: a texture, drawn at `widget`'s scale.
fn part_of(picture: &gdk::Paintable, whole: (f64, f64), offset: (f64, f64), size: (f64, f64), widget: &gtk::Widget) -> Option<gdk::Paintable> {
    if size.0 < 1.0 || size.1 < 1.0 {
        return None;
    }
    let snapshot = gtk::Snapshot::new();
    snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, size.0 as f32, size.1 as f32));
    snapshot.translate(&graphene::Point::new(-offset.0 as f32, -offset.1 as f32));
    picture.snapshot(&snapshot, whole.0, whole.1);
    snapshot.pop();
    let image = snapshot.to_paintable(Some(&graphene::Size::new(size.0 as f32, size.1 as f32)))?;
    Some(crate::list_animator::to_texture(&image, size.0, size.1, 1.0, widget).unwrap_or(image))
}

/// Follow the pointer over `window` while `drag` is on, and cancel the drag on Escape
/// there; the controllers, for taking them off again.
fn watch_window(inner: &Rc<Inner>, window: &gtk::Window, drag: &gdk::Drag) -> Vec<gtk::EventController> {
    let controller = gtk::DropControllerMotion::new();
    // Before any drop target below sees it (and whether or not one takes it).
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(inner);
    let follow = move |c: &gtk::DropControllerMotion, x: f64, y: f64| {
        if let (Some(inner), Some(w)) = (weak.upgrade(), c.widget()) {
            inner.seen(&w, (x, y));
        }
    };
    controller.connect_enter(follow.clone());
    controller.connect_motion(follow);
    window.add_controller(controller.clone());
    // Escape cancels. On Wayland the compositor holds the keyboard during a drag and
    // cancels it itself; GTK's X11 drag grabs only the pointer and has no keyboard
    // handling (GTK 4.22), so there Escape reaches the focused window and nothing else
    // would end the drag.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak_drag = drag.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key != gdk::Key::Escape {
            return glib::Propagation::Proceed;
        }
        match weak_drag.upgrade() {
            Some(drag) => {
                cancel(&drag);
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    });
    window.add_controller(keys.clone());
    vec![controller.upcast(), keys.upcast()]
}

/// Whether the pointer that drives `drag` is over one of the app's windows (on its
/// display), not counting the drag's icon.
fn pointer_over_app(drag: &gdk::Drag) -> bool {
    // The seat's pointer: GDK's X11 drag follows it whatever device began the drag.
    let Some(pointer) = drag.display().default_seat().and_then(|s| s.pointer()) else { return false };
    let (surface, _, _) = pointer.surface_at_position();
    over_app(drag, surface.as_ref())
}

/// Whether `surface` is one of the app's windows, not counting `drag`'s icon.
fn over_app(drag: &gdk::Drag, surface: Option<&gdk::Surface>) -> bool {
    let Some(surface) = surface else { return false };
    // `gdk_drag_get_surface` is the surface the drag started from, one of the app's
    // windows; the icon is `drag_surface` (GDK's) or the `GtkDragIcon`'s.
    let icon = gtk::DragIcon::for_drag(drag).surface();
    if drag.drag_surface().as_ref() == Some(surface) || icon.as_ref() == Some(surface) {
        return false;
    }
    is_app_window(surface)
}

/// Whether `surface` is (or belongs to, as a popup) one of the app's windows.
fn is_app_window(surface: &gdk::Surface) -> bool {
    let mut surface = surface.clone();
    while let Some(popup) = surface.downcast_ref::<gdk::Popup>() {
        let Some(parent) = popup.parent() else { break };
        surface = parent;
    }
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .any(|w| w.is_visible() && w.surface().as_ref() == Some(&surface))
}

/// Cancel `drag` as Escape would: its `cancel` signal with
/// `GDK_DRAG_CANCEL_USER_CANCELLED`, GDK's own handler ending the drag after the app's.
/// GDK has no public call for this; emitting the signal is what its backends do.
fn cancel(drag: &gdk::Drag) {
    drag.emit_by_name::<()>("cancel", &[&gdk::DragCancelReason::UserCancelled]);
}

/// The content provider for [`DragReturn::with_drop_on_nothing`]: one format, written as
/// nothing, noting that it was asked for.
mod on_nothing {
    use std::cell::RefCell;
    use std::future::Future;
    use std::pin::Pin;

    use gtk::{gdk, gio, glib, subclass::prelude::*};

    /// The format GNOME's compositor asks for when a drag is let go over no window.
    const MIME_TYPE: &str = "application/x-rootwindow-drop";

    glib::wrapper! {
        pub struct OnNothing(ObjectSubclass<imp::OnNothing>) @extends gdk::ContentProvider;
    }

    impl OnNothing {
        pub(super) fn set_asked(&self, asked: impl Fn() + 'static) {
            self.imp().asked.replace(Some(Box::new(asked)));
        }
    }

    mod imp {
        use super::*;

        #[derive(Default)]
        pub struct OnNothing {
            pub(super) asked: RefCell<Option<Box<dyn Fn()>>>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for OnNothing {
            const NAME: &'static str = "SmthDropOnNothing";
            type Type = super::OnNothing;
            type ParentType = gdk::ContentProvider;
        }

        impl ObjectImpl for OnNothing {}

        impl ContentProviderImpl for OnNothing {
            fn formats(&self) -> gdk::ContentFormats {
                gdk::ContentFormats::new(&[MIME_TYPE])
            }

            fn write_mime_type_future(&self, mime_type: &str, _stream: &gio::OutputStream, _io_priority: glib::Priority) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>> + 'static>> {
                if mime_type == MIME_TYPE
                    && let Some(asked) = self.asked.borrow().as_ref()
                {
                    asked();
                }
                // Nothing to write: the request is the message.
                Box::pin(std::future::ready(Ok(())))
            }
        }
    }
}
