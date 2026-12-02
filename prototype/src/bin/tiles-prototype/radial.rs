//! `RadialLayout`: an app's own layout for `AnimatedLayout`, far from a grid, written
//! with nothing but the public interface (`AnimatedLayoutManager` and
//! `AnimatedLayoutManagerImpl`), the way any app would.
//!
//! The children stand on a ring seen from slightly above, like a carousel: the one in
//! front is big, sharp and on top; the further back, the smaller, more transparent and
//! further down in the drawing order, each turned (a 3D tilt) to face the middle. The
//! selected child comes to the front, so clicking a card or moving the cursor with the
//! arrow keys turns the ring; the container animates every child's box, transform,
//! opacity and drawing order with its springs, and retargets when it turns again
//! mid-flight.
//!
//! What it uses from the interface: `measure` (a constant size), `allocate` (a box, a
//! transform with a pivot, an opacity and a drawing order per child), `features`
//! (selection and reordering, no rubber band or spans), and the default keyboard
//! navigation and roles (a list).

use std::cell::{Cell, RefCell};

use gtk::{glib, prelude::*, subclass::prelude::*};
use gtk_smth_prototype::animated_layout::AnimatedLayout;
use gtk_smth_prototype::layout_manager::{
    AnimatedLayoutManager, AnimatedLayoutManagerExt, AnimatedLayoutManagerImpl, Arrangement, ChildPlacement, ChildTransform,
    LayoutChildren, LayoutFeatures, Rect,
};

/// The widest a card gets on the ring.
const CARD_WIDTH: i32 = 240;
/// How flat the ring looks (its height over its width).
const FLATTEN: f64 = 0.32;

/// Where child `k` of `n` stands when child `front` is in front, the ring turned by
/// `turn` degrees more: its angle (0 is the front, clockwise from above) and how near it
/// is (1 in front, 0 at the back).
pub fn ring_position(k: usize, n: usize, front: usize, turn: f64) -> (f64, f64) {
    let step = 360.0 / n.max(1) as f64;
    // Shortest way round from the front child, so the ring turns the short way.
    let mut offset = (k as f64 - front as f64) * step + turn;
    offset = (offset + 180.0).rem_euclid(360.0) - 180.0;
    let nearness = (offset.to_radians().cos() + 1.0) / 2.0;
    (offset, nearness)
}

mod imp {
    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::RadialLayout)]
    pub struct RadialLayout {
        /// The ring's radius in pixels.
        #[property(get, set = Self::set_radius, minimum = 50.0, maximum = 5000.0, default = 300.0)]
        pub(super) radius: Cell<f64>,
        /// Extra turn in degrees, on top of bringing the selected child to the front.
        #[property(get, set = Self::set_turn, minimum = -3600.0, maximum = 3600.0, default = 0.0)]
        pub(super) turn: Cell<f64>,
        /// The container whose selection we follow.
        pub(super) watched: RefCell<Option<(glib::WeakRef<AnimatedLayout>, glib::SignalHandlerId)>>,
        /// The front child last time (it stays in front when nothing new is selected, and
        /// when children move).
        pub(super) front: RefCell<Option<gtk::Widget>>,
        /// The children selected last time: the one newly selected comes to the front.
        pub(super) selected: RefCell<Vec<gtk::Widget>>,
    }

    impl Default for RadialLayout {
        fn default() -> Self {
            Self { radius: Cell::new(300.0), turn: Cell::new(0.0), watched: RefCell::default(), front: RefCell::default(), selected: RefCell::default() }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RadialLayout {
        const NAME: &'static str = "DemoRadialLayout";
        type Type = super::RadialLayout;
        type ParentType = AnimatedLayoutManager;
    }

    #[glib::derived_properties]
    impl ObjectImpl for RadialLayout {
        fn dispose(&self) {
            self.front.take();
            self.selected.take();
            if let Some((container, handler)) = self.watched.take()
                && let Some(container) = container.upgrade()
            {
                container.disconnect(handler);
            }
        }
    }

    impl RadialLayout {
        fn set_radius(&self, radius: f64) {
            if self.radius.replace(radius) != radius {
                self.obj().layout_changed();
            }
        }

        fn set_turn(&self, turn: f64) {
            if self.turn.replace(turn) != turn {
                self.obj().layout_changed();
            }
        }

        /// Follow the selection of the container we serve: a newly selected child turns
        /// to the front.
        fn watch(&self, container: &AnimatedLayout) {
            let same = self.watched.borrow().as_ref().and_then(|(c, _)| c.upgrade()).is_some_and(|c| &c == container);
            if same {
                return;
            }
            if let Some((old, handler)) = self.watched.take()
                && let Some(old) = old.upgrade()
            {
                old.disconnect(handler);
            }
            let layout = self.obj().downgrade();
            let handler = container.connect_selected_children_changed(move |_| {
                if let Some(layout) = layout.upgrade() {
                    layout.layout_changed();
                }
            });
            self.watched.replace(Some((container.downgrade(), handler)));
        }

        /// Each card's size: its natural width up to `CARD_WIDTH`, its height for that.
        fn card_size(children: &LayoutChildren, k: usize) -> (i32, i32) {
            let (min_w, nat_w) = children.plain(k, gtk::Orientation::Horizontal);
            let w = nat_w.min(CARD_WIDTH).max(min_w);
            let (min_h, nat_h) = children.measure(k, gtk::Orientation::Vertical, w);
            (w, nat_h.max(min_h).min(220).max(min_h))
        }

        fn largest_card(children: &LayoutChildren) -> (i32, i32) {
            (0..children.len()).map(|k| Self::card_size(children, k)).fold((0, 0), |(a, b), (w, h)| (a.max(w), b.max(h)))
        }
    }

    impl AnimatedLayoutManagerImpl for RadialLayout {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, children: &LayoutChildren, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32) {
            let (w, h) = Self::largest_card(children);
            let r = self.radius.get();
            let size = match orientation {
                gtk::Orientation::Horizontal => 2.0 * r + w as f64,
                _ => 2.0 * r * FLATTEN + h as f64 * 1.2,
            };
            (size.ceil() as i32, size.ceil() as i32)
        }

        fn allocate(&self, children: &LayoutChildren, width: i32, height: i32) -> Arrangement {
            self.watch(children.container());
            let n = children.len();
            // The child selected last comes to the front (with several selected, the one
            // that joined the selection).
            let widgets: Vec<gtk::Widget> =
                (0..n).filter(|&k| children.item(k).is_selected()).map(|k| children.item(k).clone().upcast()).collect();
            let before = self.selected.replace(widgets.clone());
            if let Some(w) = widgets.iter().find(|w| !before.contains(w)) {
                self.front.replace(Some(w.clone()));
            }
            let front = {
                let front = self.front.borrow();
                (0..n).find(|&k| front.as_ref() == Some(children.item(k).upcast_ref())).unwrap_or(0)
            };
            let r = self.radius.get();
            let (cx, cy) = (width as f64 / 2.0, height as f64 / 2.0);
            let placements = (0..n)
                .map(|k| {
                    let (angle, near) = ring_position(k, n, front, self.turn.get());
                    let (w, h) = Self::card_size(children, k);
                    let (w, h) = (w as f64, h as f64);
                    let x = cx + r * angle.to_radians().sin();
                    let y = cy + r * FLATTEN * angle.to_radians().cos();
                    let transform = ChildTransform {
                        scale_x: 0.55 + 0.45 * near,
                        scale_y: 0.55 + 0.45 * near,
                        // Face the middle of the ring.
                        rotation_y: -angle.to_radians().sin() * 40.0,
                        perspective: 900.0,
                        ..ChildTransform::IDENTITY
                    };
                    ChildPlacement::new(Rect::new(x - w / 2.0, y - h / 2.0, w, h))
                        .with_transform(transform)
                        .with_opacity(0.3 + 0.7 * near)
                        .with_z((near * 1000.0).round() as i32)
                })
                .collect();
            Arrangement::new(placements)
        }

        fn features(&self) -> LayoutFeatures {
            LayoutFeatures::SELECTION | LayoutFeatures::REORDER | LayoutFeatures::LIST_SEMANTICS
        }
    }
}

glib::wrapper! {
    /// Children on a ring, the selected one in front (an app's own layout).
    pub struct RadialLayout(ObjectSubclass<imp::RadialLayout>) @extends AnimatedLayoutManager;
}

impl Default for RadialLayout {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl RadialLayout {
    pub fn new() -> Self {
        Self::default()
    }
}
