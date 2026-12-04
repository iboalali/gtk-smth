//! The animated numbers of something in flight, shared by `AnimatedContainer` (a child on
//! its way to where the layout puts it) and the shared element transitions of
//! `TransitionLayer`: a box on four channels, and a layout's transform and opacity on
//! eleven, each retargeted without losing its place or speed, and started from where a
//! [`Departure`](crate::Departure) left.

use crate::channel::Channel;
use crate::layout_manager::{ChildPlacement, ChildTransform, Rect};
use crate::motion::Curve;

/// A box (x, y, width, height) on four channels.
#[derive(Clone, Debug)]
pub(crate) struct BoxChannels {
    pub(crate) x: Channel,
    pub(crate) y: Channel,
    pub(crate) w: Channel,
    pub(crate) h: Channel,
}

impl BoxChannels {
    pub(crate) fn at_rest(r: Rect) -> Self {
        Self { x: Channel::at_rest(r.x), y: Channel::at_rest(r.y), w: Channel::at_rest(r.w), h: Channel::at_rest(r.h) }
    }

    /// At `from` with `velocity` (x, y, width, height per second) at `now`, heading for
    /// `target`: how something arrives from where it was drawn, carrying its speed.
    pub(crate) fn moving(curve: Curve, now: f64, target: Rect, from: Rect, velocity: [f64; 4]) -> Self {
        Self {
            x: Channel::moving(curve, now, target.x, from.x, velocity[0]),
            y: Channel::moving(curve, now, target.y, from.y, velocity[1]),
            w: Channel::moving(curve, now, target.w, from.w, velocity[2]),
            h: Channel::moving(curve, now, target.h, from.h, velocity[3]),
        }
    }

    /// At rest at `from`, then sent to `target` at `now`.
    pub(crate) fn starting(curve: Curve, now: f64, from: Rect, target: Rect) -> Self {
        let mut channels = Self::at_rest(from);
        channels.retarget(curve, now, target);
        channels
    }

    pub(crate) fn rect_at(&self, now: f64) -> Rect {
        Rect { x: self.x.value(now), y: self.y.value(now), w: self.w.value(now), h: self.h.value(now) }
    }

    pub(crate) fn target(&self) -> Rect {
        Rect { x: self.x.target(), y: self.y.target(), w: self.w.target(), h: self.h.target() }
    }

    /// The speed of each channel (x, y, width, height per second).
    pub(crate) fn velocity(&self, now: f64) -> [f64; 4] {
        [self.x.velocity(now), self.y.velocity(now), self.w.velocity(now), self.h.velocity(now)]
    }

    /// Head for `target` from wherever each channel is at `now`; true if any changed.
    pub(crate) fn retarget(&mut self, curve: Curve, now: f64, target: Rect) -> bool {
        // Every channel is retargeted (no short circuit).
        let changed = [
            self.x.retarget(curve, now, target.x),
            self.y.retarget(curve, now, target.y),
            self.w.retarget(curve, now, target.w),
            self.h.retarget(curve, now, target.h),
        ];
        changed.contains(&true)
    }

    pub(crate) fn is_settled(&self, now: f64) -> bool {
        self.x.is_settled(now) && self.y.is_settled(now) && self.w.is_settled(now) && self.h.is_settled(now)
    }

    /// Whether the size has arrived (the box may still move).
    pub(crate) fn size_settled(&self, now: f64) -> bool {
        self.w.is_settled(now) && self.h.is_settled(now)
    }

    /// The same motion moved by (`dx`, `dy`).
    pub(crate) fn shift(&mut self, dx: f64, dy: f64) {
        self.x.shift(dx);
        self.y.shift(dy);
    }

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = &mut Channel> {
        [&mut self.x, &mut self.y, &mut self.w, &mut self.h].into_iter()
    }
}

/// The animated parts of a child's placement besides its box: its transform (without the
/// pivot, which isn't animated) and its opacity, in units where the springs' settle
/// threshold (0.1) is fine enough: degrees ×10, scale and opacity ×1000.
pub(crate) const N_TF: usize = 11;
const TF_UNITS: [f64; N_TF] = [1.0, 1.0, 10.0, 1000.0, 1000.0, 10.0, 10.0, 10.0, 10.0, 1.0, 1000.0];

fn tf_values(p: &ChildPlacement) -> [f64; N_TF] {
    let t = &p.transform;
    let raw = [t.translate_x, t.translate_y, t.rotation, t.scale_x, t.scale_y, t.skew_x, t.skew_y, t.rotation_x, t.rotation_y, t.perspective, p.opacity];
    std::array::from_fn(|i| raw[i] * TF_UNITS[i])
}

/// The transform and opacity for channel values (in units), with a pivot.
fn tf_from(values: [f64; N_TF], origin: (f64, f64)) -> (ChildTransform, f64) {
    let v: [f64; N_TF] = std::array::from_fn(|i| values[i] / TF_UNITS[i]);
    let t = ChildTransform {
        translate_x: v[0],
        translate_y: v[1],
        rotation: v[2],
        scale_x: v[3],
        scale_y: v[4],
        skew_x: v[5],
        skew_y: v[6],
        rotation_x: v[7],
        rotation_y: v[8],
        perspective: v[9].max(0.0),
        origin_x: origin.0,
        origin_y: origin.1,
    };
    (t, v[10].clamp(0.0, 1.0))
}

/// A layout's transform and opacity for a child, on channels (see [`N_TF`]).
#[derive(Clone, Debug)]
pub(crate) struct TransformChannels([Channel; N_TF]);

impl TransformChannels {
    /// No transform, fully opaque.
    pub(crate) fn identity() -> Self {
        Self::at_rest(&ChildPlacement::new(Rect::default()))
    }

    /// At rest at `p`'s transform and opacity.
    pub(crate) fn at_rest(p: &ChildPlacement) -> Self {
        Self(tf_values(p).map(Channel::at_rest))
    }

    /// Head for the transform and opacity of `p` (true if anything changed).
    pub(crate) fn retarget(&mut self, curve: Curve, now: f64, p: &ChildPlacement) -> bool {
        let mut changed = false;
        for (channel, target) in self.0.iter_mut().zip(tf_values(p)) {
            changed |= channel.retarget(curve, now, target);
        }
        changed
    }

    /// Whether it is heading for something other than `p`'s transform and opacity.
    pub(crate) fn differs(&self, p: &ChildPlacement) -> bool {
        self.0.iter().zip(tf_values(p)).any(|(c, t)| c.target() != t)
    }

    /// Carry on from `state` (what [`capture`](Self::capture) gave where it left) towards
    /// `p`.
    pub(crate) fn arrive(&mut self, curve: Curve, now: f64, p: &ChildPlacement, state: &[(f64, f64)]) {
        for ((channel, target), &(value, velocity)) in self.0.iter_mut().zip(tf_values(p)).zip(state) {
            *channel = Channel::moving(curve, now, target, value, velocity);
        }
    }

    /// Every channel's value and speed at `now` (in units), for a
    /// [`Departure`](crate::Departure).
    pub(crate) fn capture(&self, now: f64) -> Vec<(f64, f64)> {
        self.0.iter().map(|c| (c.value(now), c.velocity(now))).collect()
    }

    /// The transform (around the pivot `origin`) and the opacity at `now`.
    pub(crate) fn at(&self, now: f64, origin: (f64, f64)) -> (ChildTransform, f64) {
        tf_from(std::array::from_fn(|i| self.0[i].value(now)), origin)
    }

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = &mut Channel> {
        self.0.iter_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Preset;

    #[test]
    fn arrives_from_where_it_was_with_its_speed() {
        let curve: Curve = Preset::Smooth.into();
        let from = Rect::new(10.0, 20.0, 100.0, 50.0);
        let target = Rect::new(300.0, 20.0, 200.0, 50.0);
        let b = BoxChannels::moving(curve, 1.0, target, from, [500.0, 0.0, 0.0, -40.0]);
        assert_eq!(b.rect_at(1.0), from);
        let v = b.velocity(1.0);
        assert!((v[0] - 500.0).abs() < 1e-6 && (v[3] + 40.0).abs() < 1e-6, "{v:?}");
        assert_eq!(b.target(), target);
        assert!(!b.is_settled(1.0) && b.is_settled(11.0));
        assert!(b.y.is_settled(1.0), "a channel with nowhere to go is at rest");
        assert!(!b.size_settled(1.0) && b.size_settled(11.0));
    }

    #[test]
    fn retarget_keeps_place_and_speed() {
        let curve: Curve = Preset::Layout.into();
        let mut b = BoxChannels::starting(curve, 0.0, Rect::new(0.0, 0.0, 10.0, 10.0), Rect::new(100.0, 0.0, 10.0, 10.0));
        let (at, v) = (b.rect_at(0.1), b.velocity(0.1));
        assert!(v[0] > 1.0);
        assert!(b.retarget(curve, 0.1, Rect::new(100.0, 80.0, 30.0, 10.0)));
        assert!(!b.retarget(curve, 0.1, Rect::new(100.0, 80.0, 30.0, 10.0)), "the same target changes nothing");
        let after = b.rect_at(0.1);
        assert!((after.x - at.x).abs() < 1e-9 && (after.y - at.y).abs() < 1e-9);
        assert!((b.velocity(0.1)[0] - v[0]).abs() < 1e-6);
        b.shift(5.0, -5.0);
        assert!((b.rect_at(0.1).x - at.x - 5.0).abs() < 1e-9);
        assert_eq!(b.target(), Rect::new(105.0, 75.0, 30.0, 10.0));
    }

    #[test]
    fn transform_channels_round_trip() {
        let mut p = ChildPlacement::new(Rect::default());
        p.transform.rotation = 30.0;
        p.transform.scale_x = 0.5;
        p.opacity = 0.25;
        let tf = TransformChannels::at_rest(&p);
        let (t, opacity) = tf.at(0.0, (0.5, 1.0));
        assert!((t.rotation - 30.0).abs() < 1e-9 && (t.scale_x - 0.5).abs() < 1e-9 && (opacity - 0.25).abs() < 1e-9);
        assert_eq!((t.origin_x, t.origin_y), (0.5, 1.0));
        assert!(!tf.differs(&p));
        assert!(TransformChannels::identity().differs(&p));
        // Arriving: from the captured state towards the identity.
        let curve: Curve = Preset::Smooth.into();
        let mut arriving = TransformChannels::identity();
        arriving.arrive(curve, 2.0, &ChildPlacement::new(Rect::default()), &tf.capture(0.0));
        assert!((arriving.at(2.0, (0.5, 0.5)).0.rotation - 30.0).abs() < 1e-9);
        assert!(arriving.at(12.0, (0.5, 0.5)).0.rotation.abs() < 0.01);
    }
}
