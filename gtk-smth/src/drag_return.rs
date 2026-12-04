//! `DragReturn`: where a drag and drop's picture was last seen over the app's window, so a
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

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gtk::{gdk, glib, prelude::*};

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
/// The pointer is followed over the window the drag started in (a
/// `GtkDropControllerMotion` on it while the drag is on); a drop target that moves a
/// drop along can report it as well ([`moved`](Self::moved)), as can a scripted drag.
/// Once the pointer leaves that window its last place there is kept, so a drag cancelled
/// over another window or the desktop comes back in at the edge where it left (a child
/// can't fly outside its window).
#[derive(Clone)]
pub struct DragReturn {
    inner: Rc<Inner>,
}

struct Inner {
    hotspot: (f64, f64),
    size: (f64, f64),
    /// The pointer's last place, in this widget's coordinates.
    last: RefCell<(glib::WeakRef<gtk::Widget>, f64, f64)>,
    /// A picture of the drag icon, taken on a cancel at reduced motion (the outgoing half
    /// of the crossfade).
    picture: RefCell<Option<gdk::Paintable>>,
    /// The controllers on the window while the drag is on: one following the pointer,
    /// one for Escape.
    watch: RefCell<Option<(glib::WeakRef<gtk::Widget>, Vec<gtk::EventController>)>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        unwatch(&self.watch);
    }
}

fn unwatch(watch: &RefCell<Option<(glib::WeakRef<gtk::Widget>, Vec<gtk::EventController>)>>) {
    if let Some((widget, controllers)) = watch.take()
        && let Some(widget) = widget.upgrade()
    {
        for controller in &controllers {
            widget.remove_controller(controller);
        }
    }
}

impl std::fmt::Debug for DragReturn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (_, x, y) = &*self.inner.last.borrow();
        f.debug_struct("DragReturn").field("pointer", &(x, y)).field("hotspot", &self.inner.hotspot).field("size", &self.inner.size).finish()
    }
}

impl DragReturn {
    /// A drag that starts with the pointer at `(x, y)` in `widget`'s coordinates (the
    /// container's, in its `drag-out` handler), holding the child at `hotspot` (from its
    /// top left corner), the child being `size` big where it goes back to.
    pub fn new(widget: &impl IsA<gtk::Widget>, x: f64, y: f64, hotspot: (f64, f64), size: (f64, f64)) -> DragReturn {
        DragReturn {
            inner: Rc::new(Inner {
                hotspot,
                size,
                last: RefCell::new((widget.upcast_ref::<gtk::Widget>().downgrade(), x, y)),
                picture: RefCell::default(),
                watch: RefCell::default(),
            }),
        }
    }

    /// Follow `drag`: where the pointer goes over the window the drag started in, until
    /// the drag ends. A cancelled drag is ended as done (`gdk::Drag::drop_done(true)`),
    /// so GTK doesn't slide its icon back while the child flies (see the module docs);
    /// at reduced motion a picture of the drag icon is kept for the crossfade. Escape
    /// over the window cancels the drag (`cancel` with `UserCancelled`): on X11 nothing
    /// else does.
    pub fn track(&self, drag: &gdk::Drag) {
        let inner = &self.inner;
        unwatch(&inner.watch);
        let start = inner.last.borrow().0.upgrade();
        if let Some(root) = start.as_ref().and_then(|w| w.root()) {
            let root = root.upcast::<gtk::Widget>();
            let controller = gtk::DropControllerMotion::new();
            // Before any drop target below sees it (and whether or not one takes it).
            controller.set_propagation_phase(gtk::PropagationPhase::Capture);
            let weak = Rc::downgrade(inner);
            let follow = move |c: &gtk::DropControllerMotion, x: f64, y: f64| {
                if let (Some(inner), Some(w)) = (weak.upgrade(), c.widget()) {
                    *inner.last.borrow_mut() = (w.downgrade(), x, y);
                }
            };
            controller.connect_enter(follow.clone());
            controller.connect_motion(follow);
            root.add_controller(controller.clone());
            // Escape cancels. On Wayland the compositor holds the keyboard during a drag
            // and cancels it itself; GTK's X11 drag grabs only the pointer and has no
            // keyboard handling (GTK 4.22), so there Escape reaches the window and nothing
            // else would end the drag.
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
            root.add_controller(keys.clone());
            inner.watch.replace(Some((root.downgrade(), vec![controller.upcast(), keys.upcast()])));
        }
        let weak: Weak<Inner> = Rc::downgrade(inner);
        drag.connect_cancel(move |drag, _| {
            if let Some(inner) = weak.upgrade() {
                let reduced = inner.last.borrow().0.upgrade().is_some_and(|w| motion::level(&w) == MotionLevel::Reduced);
                if reduced && let Some(child) = gtk::DragIcon::for_drag(drag).child() {
                    inner.picture.replace(crate::departure::texture_of(&child));
                }
                unwatch(&inner.watch);
            }
            // Done, as far as GDK's cancel animation goes: the child flies back instead.
            // GDK's own `cancel` handler runs after this one and its `drop_done(false)`
            // is ignored (only the first call counts).
            drag.drop_done(true);
        });
        let weak: Weak<Inner> = Rc::downgrade(inner);
        drag.connect_dnd_finished(move |drag| {
            if let Some(inner) = weak.upgrade() {
                unwatch(&inner.watch);
            }
            // On X11 a drop the target took and then failed (XdndFinished without
            // success) ends here too, not in `cancel`, and GDK would slide its icon back
            // after this handler; the app puts the child back instead (see the type's
            // docs). After a drop that worked this is what GDK does anyway.
            drag.drop_done(true);
        });
    }

    /// The pointer is at `(x, y)` in `widget`'s coordinates: for a drop target's motion,
    /// or a scripted drag. ([`track`](Self::track) follows it over the window by itself.)
    pub fn moved(&self, widget: &impl IsA<gtk::Widget>, x: f64, y: f64) {
        *self.inner.last.borrow_mut() = (widget.upcast_ref::<gtk::Widget>().downgrade(), x, y);
    }

    /// The box the child was last drawn in under the pointer, in the coordinates of the
    /// widget the pointer was last seen over.
    pub fn bounds(&self) -> Rect {
        let (_, x, y) = *self.inner.last.borrow();
        let (hx, hy) = self.inner.hotspot;
        Rect::new(x - hx, y - hy, self.inner.size.0, self.inner.size.1)
    }

    /// Where the child flies back from: the drag icon's last box, as a [`Departure`] for
    /// [`AnimatedContainer::insert_from`](crate::AnimatedContainer::insert_from) or
    /// [`arrive_with`](crate::AnimatedContainer::arrive_with). Take it when the drag is
    /// cancelled (a departure is only good for a moment). `None` if the widget the pointer
    /// was last seen over is gone or out of its window.
    pub fn departure(&self) -> Option<Departure> {
        let widget = self.inner.last.borrow().0.upgrade()?;
        Departure::from_bounds(&widget, self.bounds(), self.inner.picture.borrow().clone())
    }
}

/// Cancel `drag` as Escape would: its `cancel` signal with
/// `GDK_DRAG_CANCEL_USER_CANCELLED`, GDK's own handler ending the drag after the app's.
/// GDK has no public call for this; emitting the signal is what its backends do.
fn cancel(drag: &gdk::Drag) {
    drag.emit_by_name::<()>("cancel", &[&gdk::DragCancelReason::UserCancelled]);
}
