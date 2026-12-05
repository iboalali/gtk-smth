//! The container transform: what a [`SharedElement`](crate::SharedElement) in
//! [`SharedMode::Bounds`] looks like on the way, as pure functions of how far it is open.
//!
//! One rounded box goes from the smaller end's box (closed: a list row, a button) to the
//! larger end's (open: the page it becomes). Both ends' contents are drawn in it, each
//! scaled to the box ([`FitMode`]) and clipped by it, one fading into the other
//! ([`FadeMode`]); under it a scrim darkens what is behind and a shadow lifts it. This is
//! Material's container transform, with its numbers.
//!
//! **Openness.** Everything here is a function of one number: 0 at the closed end, 1 at
//! the open end. Opening runs it up and closing runs it down, so the way back is the way
//! there in reverse, a swipe can scrub it, and a transition that is turned around in the
//! middle goes on from the look it has. (Material tunes the return with ranges of its
//! own; here the return is the mirror, which is what makes it seekable.)

use gtk::{gdk, glib};

use crate::layout_manager::Rect;
use crate::motion::Curve;
use crate::timed::{Easing, TimedParams};

/// How a [`SharedElement`](crate::SharedElement) flies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthSharedMode")]
#[non_exhaustive]
pub enum SharedMode {
    /// One content (the larger end's) moves and is scaled from one box to the other: for
    /// two ends that show the same thing (a thumbnail and its photo, a title). The
    /// default.
    #[default]
    Element,
    /// The container transform: both ends' contents fade into each other inside one
    /// moving rounded box, for two ends that look different (a list row and the page it
    /// opens, a button and the editor it becomes). See [`ContainerTransform`].
    Bounds,
}

/// How a [`TransitionLayer`](crate::TransitionLayer) draws the container transform's
/// scrim and shadow when it is rendered in software (GTK's Cairo renderer,
/// `GSK_RENDERER=cairo`): the layer's
/// [`software-effects`](crate::TransitionLayer::set_software_effects). With a GPU
/// renderer both are the full look; there the scrim and the shadow cost next to nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthSharedEffects")]
#[non_exhaustive]
pub enum SharedEffects {
    /// The look as designed, pixel for pixel what the renderer draws for it: the
    /// shadow blurred for the box's exact place, size, corners and strength in every
    /// frame. The default.
    #[default]
    Full,
    /// The same scrim, and the same shadow kept from frame to frame: put on whole device
    /// pixels (up to half a pixel from the box's edge), its corner radius on quarter
    /// pixels and its strength by making kept pixels fainter, so that it is blurred once
    /// per radius instead of in every frame. A few pixels differ by a few steps of 255
    /// (up to 16 under the box's corners); for machines that render in software and
    /// have little time to spare.
    Light,
}

/// How the two contents of a container transform fade into each other. The fade runs
/// over the transform's [fade range](ProgressRanges::fade).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthFadeMode")]
#[non_exhaustive]
pub enum FadeMode {
    /// The open end's content fades in above the closed end's, which stays as it is
    /// beneath: nothing behind the box ever shows through. The default (and Material's).
    #[default]
    In,
    /// The closed end's content fades out above the open end's.
    Out,
    /// Both at once: one fades out while the other fades in. What is behind the box
    /// shows through in the middle unless the transform has a
    /// [colour](ContainerTransform::color).
    Cross,
    /// One after the other: the closed end's content fades out over the first 35 % of
    /// the range, then the open end's fades in. For two contents that would look wrong
    /// mixed (two blocks of text); wants a [colour](ContainerTransform::color) behind
    /// them.
    Through,
}

impl FadeMode {
    /// Where in the fade range [`Through`](Self::Through) changes from one content to
    /// the other (Material's).
    pub const THROUGH_THRESHOLD: f64 = 0.35;

    /// The opacity of the closed end's content and of the open end's, `fraction` of the
    /// way through the fade (0 to 1).
    pub fn opacities(self, fraction: f64) -> (f64, f64) {
        let t = fraction.clamp(0.0, 1.0);
        match self {
            FadeMode::In => (1.0, t),
            FadeMode::Out => (1.0 - t, 1.0),
            FadeMode::Cross => (1.0 - t, t),
            FadeMode::Through => {
                let k = Self::THROUGH_THRESHOLD;
                (1.0 - (t / k).min(1.0), ((t - k) / (1.0 - k)).max(0.0))
            }
        }
    }

    /// Whether the open end's content is drawn above the closed end's.
    pub(crate) fn open_on_top(self) -> bool {
        self != FadeMode::Out
    }
}

/// How the two contents of a container transform are scaled into the moving box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthFitMode")]
#[non_exhaustive]
pub enum FitMode {
    /// [`Width`](Self::Width) if the open end, scaled to the closed end's width, is at
    /// least as tall as the closed end (a row opening into a page); otherwise
    /// [`Height`](Self::Height). The default.
    #[default]
    Auto,
    /// Both contents are as wide as the box, from its top; the box's height goes from
    /// the one's to the other's and cuts off the taller one.
    Width,
    /// Both contents are as tall as the box, centred across; the box's width goes from
    /// the one's to the other's and cuts off the wider one on both sides.
    Height,
}

impl FitMode {
    /// What `Auto` means for a closed end and an open end of these sizes (width,
    /// height); `Width` and `Height` are themselves.
    pub fn resolve(self, closed: (f64, f64), open: (f64, f64)) -> FitMode {
        match self {
            FitMode::Auto => {
                if open.0 <= 0.0 || open.1 * closed.0 / open.0 >= closed.1 {
                    FitMode::Width
                } else {
                    FitMode::Height
                }
            }
            fit => fit,
        }
    }

    /// Content of `size` in the box `rect`: the scale and where its top left corner
    /// goes. (`self` is `Width` or `Height`.)
    pub(crate) fn place(self, size: (f64, f64), rect: Rect) -> (f64, f64, f64) {
        match self {
            FitMode::Height if size.1 > 0.0 => {
                let scale = rect.h / size.1;
                (scale, rect.x + (rect.w - size.0 * scale) / 2.0, rect.y)
            }
            _ if size.0 > 0.0 => (rect.w / size.0, rect.x, rect.y),
            _ => (1.0, rect.x, rect.y),
        }
    }
}

/// A part of a container transform's way, in openness: from `start` to `end`, both
/// between 0 (closed) and 1 (open).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressRange {
    /// Where it begins.
    pub start: f64,
    /// Where it ends.
    pub end: f64,
}

impl ProgressRange {
    /// All the way.
    pub const FULL: ProgressRange = ProgressRange::new(0.0, 1.0);

    /// From `start` to `end`.
    pub const fn new(start: f64, end: f64) -> Self {
        ProgressRange { start, end }
    }

    /// How far through the range `openness` is: 0 before it, 1 after it.
    pub fn fraction(&self, openness: f64) -> f64 {
        if self.end <= self.start {
            return if openness >= self.end { 1.0 } else { 0.0 };
        }
        ((openness - self.start) / (self.end - self.start)).clamp(0.0, 1.0)
    }
}

/// Which part of the way each part of a container transform takes. The default is
/// Material's: the contents fade over the first quarter, the box's shape (its corners)
/// changes over the first three quarters, its size all the way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressRanges {
    /// The contents fade into each other ([`FadeMode`]).
    pub fade: ProgressRange,
    /// The box goes from the closed end's width to the open end's (its height with
    /// [`FitMode::Height`]).
    pub scale: ProgressRange,
    /// The box lets go of the closed end's proportions: its height (its width with
    /// [`FitMode::Height`]) goes from what fits the one content to what fits the other.
    pub scale_mask: ProgressRange,
    /// The corner radius goes from the closed end's to the open end's.
    pub shape_mask: ProgressRange,
}

impl Default for ProgressRanges {
    fn default() -> Self {
        ProgressRanges { fade: ProgressRange::new(0.0, 0.25), scale: ProgressRange::FULL, scale_mask: ProgressRange::FULL, shape_mask: ProgressRange::new(0.0, 0.75) }
    }
}

/// The look of a container transform: what a [`SharedElement`](crate::SharedElement) in
/// [`SharedMode::Bounds`] is drawn like between its two ends. The defaults are
/// Material's.
///
/// The closed end is the smaller of the two elements, the open end the larger; the look
/// is the open end's if that is in `Bounds` mode, else the closed end's (so a page can
/// say how it opens whatever row it opens from, or a row how it opens whatever comes).
/// The corner radius goes from the closed element's
/// [`radius`](crate::SharedElement::set_radius) to the open one's.
///
/// ```
/// use gtk_smth::{ContainerTransform, FadeMode};
///
/// let look = ContainerTransform::default().with_fade(FadeMode::Through).with_elevation(false);
/// assert_eq!(look.opacities(0.0), (1.0, 0.0));
/// assert_eq!(look.opacities(1.0), (0.0, 1.0));
/// ```
///
/// GObject type: `SmthContainerTransform` (boxed).
#[derive(Clone, Copy, Debug, PartialEq, glib::Boxed)]
#[boxed_type(name = "SmthContainerTransform")]
#[non_exhaustive]
pub struct ContainerTransform {
    /// How the two contents fade into each other.
    pub fade: FadeMode,
    /// How they are scaled into the box.
    pub fit: FitMode,
    /// What darkens everything behind the box, at its strongest when it is open
    /// (Material's 32 % black by default); `None` for no scrim.
    pub scrim: Option<gdk::RGBA>,
    /// A shadow under the box while it is on the way.
    pub elevation: bool,
    /// The box's own background, drawn under both contents: what shows when neither
    /// content covers it ([`FadeMode::Through`] and [`FadeMode::Cross`] in the middle,
    /// contents without a background of their own). None by default.
    pub color: Option<gdk::RGBA>,
    /// Which part of the way each part of it takes.
    pub ranges: ProgressRanges,
}

impl Default for ContainerTransform {
    fn default() -> Self {
        ContainerTransform {
            fade: FadeMode::In,
            fit: FitMode::Auto,
            scrim: Some(Self::SCRIM),
            elevation: true,
            color: None,
            ranges: ProgressRanges::default(),
        }
    }
}

impl ContainerTransform {
    /// Material's scrim: black at 32 %.
    pub const SCRIM: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.32);

    /// How long Material's container transform takes (seconds).
    pub const MATERIAL_DURATION: f64 = 0.3;

    /// Material's motion for a container transform: 300 ms on the emphasized curve. For
    /// [`SharedTransition::set_curve`](crate::SharedTransition::set_curve), in place of
    /// the default (libadwaita's navigation spring) in an app that moves like Material.
    /// (A transition that follows a navigation view moves with the view, whatever its
    /// curve.)
    pub fn material_curve() -> Curve {
        Curve::Timed(TimedParams::new(Self::MATERIAL_DURATION, Easing::EMPHASIZED))
    }

    /// The same with another fade mode.
    pub fn with_fade(mut self, fade: FadeMode) -> Self {
        self.fade = fade;
        self
    }

    /// The same with another fit mode.
    pub fn with_fit(mut self, fit: FitMode) -> Self {
        self.fit = fit;
        self
    }

    /// The same with another scrim (`None`: no scrim).
    pub fn with_scrim(mut self, scrim: Option<gdk::RGBA>) -> Self {
        self.scrim = scrim;
        self
    }

    /// The same with or without the shadow.
    pub fn with_elevation(mut self, elevation: bool) -> Self {
        self.elevation = elevation;
        self
    }

    /// The same with a background colour of its own (or none).
    pub fn with_color(mut self, color: Option<gdk::RGBA>) -> Self {
        self.color = color;
        self
    }

    /// The same with other progress ranges.
    pub fn with_ranges(mut self, ranges: ProgressRanges) -> Self {
        self.ranges = ranges;
        self
    }

    /// The box between `closed` and `open` at `openness` (0: `closed`, 1: `open`).
    ///
    /// Its top and its centre across go straight from the one to the other. With
    /// [`FitMode::Width`] its width goes from the closed end's to the open end's over
    /// the [`scale`](ProgressRanges::scale) range, and its height from what the closed
    /// content is at that width to what the open content is, over the
    /// [`scale_mask`](ProgressRanges::scale_mask) range. [`FitMode::Height`] is the same
    /// with width and height changing places.
    pub fn bounds(&self, closed: Rect, open: Rect, openness: f64) -> Rect {
        let o = openness;
        let scale = self.ranges.scale.fraction(o);
        let mask = self.ranges.scale_mask.fraction(o);
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let centre = mix(closed.x + closed.w / 2.0, open.x + open.w / 2.0, o);
        let top = mix(closed.y, open.y, o);
        if closed.w <= 0.0 || closed.h <= 0.0 || open.w <= 0.0 || open.h <= 0.0 {
            let (w, h) = (mix(closed.w, open.w, scale), mix(closed.h, open.h, scale));
            return Rect::new(centre - w / 2.0, top, w, h);
        }
        let (w, h) = match self.fit.resolve((closed.w, closed.h), (open.w, open.h)) {
            FitMode::Height => {
                let h = mix(closed.h, open.h, scale);
                (mix(closed.w * h / closed.h, open.w * h / open.h, mask), h)
            }
            _ => {
                let w = mix(closed.w, open.w, scale);
                (w, mix(closed.h * w / closed.w, open.h * w / open.w, mask))
            }
        };
        Rect::new(centre - w / 2.0, top, w, h)
    }

    /// The corner radius at `openness`, between the closed end's and the open end's.
    pub fn radius(&self, closed: f64, open: f64, openness: f64) -> f64 {
        closed + (open - closed) * self.ranges.shape_mask.fraction(openness)
    }

    /// The opacity of the closed end's content and of the open end's at `openness`.
    pub fn opacities(&self, openness: f64) -> (f64, f64) {
        self.fade.opacities(self.ranges.fade.fraction(openness))
    }

    /// The scrim's colour at `openness`: its own, as strong as the box is open. `None`
    /// when there is nothing to draw.
    pub fn scrim_at(&self, openness: f64) -> Option<gdk::RGBA> {
        let scrim = self.scrim?;
        let alpha = scrim.alpha() * openness.clamp(0.0, 1.0) as f32;
        (alpha > 0.0).then(|| gdk::RGBA::new(scrim.red(), scrim.green(), scrim.blue(), alpha))
    }

    /// How strong the shadow is at `openness` (0 to 1): none at either end, where the
    /// element is drawn in its place again (flat, or with whatever shadow it has
    /// there), all of it in between.
    pub fn lift(&self, openness: f64) -> f64 {
        if !self.elevation {
            return 0.0;
        }
        (openness.min(1.0 - openness) / LIFT).clamp(0.0, 1.0)
    }
}

/// The part of the way, at each end, over which the shadow comes and goes.
const LIFT: f64 = 0.15;

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn near_rect(a: Rect, b: Rect) -> bool {
        near(a.x, b.x) && near(a.y, b.y) && near(a.w, b.w) && near(a.h, b.h)
    }

    #[test]
    fn ranges_are_fractions() {
        let r = ProgressRange::new(0.2, 0.6);
        assert_eq!(r.fraction(0.0), 0.0);
        assert_eq!(r.fraction(0.2), 0.0);
        assert!(near(r.fraction(0.4), 0.5));
        assert_eq!(r.fraction(0.6), 1.0);
        assert_eq!(r.fraction(1.0), 1.0);
        assert_eq!(ProgressRange::FULL.fraction(0.37), 0.37);
        // An empty range is a step.
        let step = ProgressRange::new(0.5, 0.5);
        assert_eq!((step.fraction(0.49), step.fraction(0.5)), (0.0, 1.0));
        // Material's.
        let d = ProgressRanges::default();
        assert_eq!((d.fade.start, d.fade.end), (0.0, 0.25));
        assert_eq!((d.shape_mask.start, d.shape_mask.end), (0.0, 0.75));
        assert_eq!(d.scale, ProgressRange::FULL);
        assert_eq!(d.scale_mask, ProgressRange::FULL);
    }

    #[test]
    fn fade_modes() {
        assert_eq!(FadeMode::In.opacities(0.0), (1.0, 0.0));
        assert_eq!(FadeMode::In.opacities(0.5), (1.0, 0.5));
        assert_eq!(FadeMode::In.opacities(1.0), (1.0, 1.0));
        assert_eq!(FadeMode::Out.opacities(0.0), (1.0, 1.0));
        assert_eq!(FadeMode::Out.opacities(0.25), (0.75, 1.0));
        assert_eq!(FadeMode::Out.opacities(1.0), (0.0, 1.0));
        assert_eq!(FadeMode::Cross.opacities(0.25), (0.75, 0.25));
        // Through: the one is gone before the other comes.
        assert_eq!(FadeMode::Through.opacities(0.0), (1.0, 0.0));
        let (closed, open) = FadeMode::Through.opacities(0.175);
        assert!(near(closed, 0.5) && open == 0.0);
        assert_eq!(FadeMode::Through.opacities(0.35), (0.0, 0.0));
        let (closed, open) = FadeMode::Through.opacities(0.675);
        assert!(closed == 0.0 && near(open, 0.5));
        assert_eq!(FadeMode::Through.opacities(1.0), (0.0, 1.0));
        // Outside the range nothing goes on changing.
        assert_eq!(FadeMode::Cross.opacities(-1.0), (1.0, 0.0));
        assert_eq!(FadeMode::Cross.opacities(2.0), (0.0, 1.0));
        // Only `Out` has the closed content on top.
        assert!(FadeMode::In.open_on_top() && FadeMode::Cross.open_on_top() && FadeMode::Through.open_on_top());
        assert!(!FadeMode::Out.open_on_top());
        // Every mode shows the closed end at 0 and the open end at 1, whatever is on top.
        for mode in [FadeMode::In, FadeMode::Out, FadeMode::Cross, FadeMode::Through] {
            let (closed, open) = mode.opacities(0.0);
            assert!(closed == 1.0 && (open == 0.0 || !mode.open_on_top()), "{mode:?} closed");
            let (closed, open) = mode.opacities(1.0);
            assert!(open == 1.0 && (closed == 0.0 || mode.open_on_top()), "{mode:?} open");
        }
    }

    #[test]
    fn the_fade_takes_its_range() {
        let look = ContainerTransform::default();
        // In, over the first quarter.
        assert_eq!(look.opacities(0.0), (1.0, 0.0));
        let (closed, open) = look.opacities(0.125);
        assert!(closed == 1.0 && near(open, 0.5));
        assert_eq!(look.opacities(0.25), (1.0, 1.0));
        assert_eq!(look.opacities(0.9), (1.0, 1.0));
        let late = look.with_fade(FadeMode::Cross).with_ranges(ProgressRanges { fade: ProgressRange::new(0.5, 1.0), ..Default::default() });
        assert_eq!(late.opacities(0.5), (1.0, 0.0));
        assert_eq!(late.opacities(0.75), (0.5, 0.5));
    }

    #[test]
    fn fit_modes() {
        // A row opening into a page: the page at the row's width is taller.
        assert_eq!(FitMode::Auto.resolve((400.0, 60.0), (400.0, 700.0)), FitMode::Width);
        // A tall chip opening into a wide, low banner: at the chip's width the banner
        // would be lower than the chip.
        assert_eq!(FitMode::Auto.resolve((50.0, 100.0), (600.0, 200.0)), FitMode::Height);
        assert_eq!(FitMode::Width.resolve((50.0, 100.0), (600.0, 200.0)), FitMode::Width);
        assert_eq!(FitMode::Height.resolve((400.0, 60.0), (400.0, 700.0)), FitMode::Height);
        // By width: as wide as the box, from its top left.
        let rect = Rect::new(10.0, 20.0, 200.0, 90.0);
        assert_eq!(FitMode::Width.place((400.0, 700.0), rect), (0.5, 10.0, 20.0));
        // By height: as tall as the box, centred across.
        let (scale, x, y) = FitMode::Height.place((600.0, 180.0), rect);
        assert!(near(scale, 0.5) && near(x, 10.0 + (200.0 - 300.0) / 2.0) && y == 20.0);
    }

    #[test]
    fn the_box_by_width() {
        let look = ContainerTransform::default();
        let closed = Rect::new(20.0, 300.0, 400.0, 60.0);
        let open = Rect::new(0.0, 0.0, 800.0, 600.0);
        assert!(near_rect(look.bounds(closed, open, 0.0), closed));
        assert!(near_rect(look.bounds(closed, open, 1.0), open));
        // Half way: half way across and down, 600 wide; the row is 90 high at that
        // width and the page 450, and the box is half way between them.
        let half = look.bounds(closed, open, 0.5);
        assert!(near_rect(half, Rect::new(310.0 - 300.0, 150.0, 600.0, 270.0)), "{half:?}");
        // The contents: both as wide as the box.
        assert_eq!(FitMode::Width.place((400.0, 60.0), half).0, 1.5);
        assert_eq!(FitMode::Width.place((800.0, 600.0), half).0, 0.75);
        // The way back is the same boxes.
        for n in 0..=10 {
            let o = n as f64 / 10.0;
            let there = look.bounds(closed, open, o);
            let back = look.bounds(closed, open, 1.0 - (1.0 - o));
            assert!(near_rect(there, back));
            assert!(there.w >= 400.0 - 1e-9 && there.w <= 800.0 + 1e-9 && there.h >= 60.0 - 1e-9 && there.h <= 600.0 + 1e-9, "{there:?}");
        }
    }

    #[test]
    fn the_box_by_height() {
        let look = ContainerTransform::default();
        let closed = Rect::new(100.0, 100.0, 50.0, 100.0);
        let open = Rect::new(0.0, 0.0, 600.0, 200.0);
        assert!(near_rect(look.bounds(closed, open, 0.0), closed));
        assert!(near_rect(look.bounds(closed, open, 1.0), open));
        // Half way: 150 high; the chip is 75 wide at that height and the banner 450.
        let half = look.bounds(closed, open, 0.5);
        assert!(near_rect(half, Rect::new((125.0 + 300.0) / 2.0 - 262.5 / 2.0, 50.0, 262.5, 150.0)), "{half:?}");
    }

    #[test]
    fn the_box_takes_its_ranges() {
        // The width in the first half, the proportions in the second.
        let ranges = ProgressRanges { scale: ProgressRange::new(0.0, 0.5), scale_mask: ProgressRange::new(0.5, 1.0), ..Default::default() };
        let look = ContainerTransform::default().with_ranges(ranges);
        let closed = Rect::new(0.0, 0.0, 400.0, 60.0);
        let open = Rect::new(0.0, 0.0, 800.0, 600.0);
        // Half way it is as wide as the page and still has the row's proportions.
        let half = look.bounds(closed, open, 0.5);
        assert!(near(half.w, 800.0) && near(half.h, 120.0), "{half:?}");
        let later = look.bounds(closed, open, 0.75);
        assert!(near(later.w, 800.0) && near(later.h, 360.0), "{later:?}");
        assert!(near_rect(look.bounds(closed, open, 1.0), open));
        // An end without a size: a plain box between the two.
        let nothing = Rect::new(10.0, 10.0, 0.0, 0.0);
        let half = ContainerTransform::default().bounds(nothing, open, 0.5);
        assert!(near(half.w, 400.0) && near(half.h, 300.0), "{half:?}");
    }

    #[test]
    fn corners_scrim_and_shadow() {
        let look = ContainerTransform::default();
        // The corners over the first three quarters.
        assert_eq!(look.radius(12.0, 0.0, 0.0), 12.0);
        assert!(near(look.radius(12.0, 0.0, 0.375), 6.0));
        assert_eq!(look.radius(12.0, 0.0, 0.75), 0.0);
        assert_eq!(look.radius(12.0, 0.0, 1.0), 0.0);
        // The scrim: as strong as the box is open, nothing when it is closed.
        assert_eq!(look.scrim_at(0.0), None);
        let half = look.scrim_at(0.5).expect("a scrim");
        assert!((half.alpha() - 0.16).abs() < 1e-6 && half.red() == 0.0);
        assert!((look.scrim_at(1.0).expect("a scrim").alpha() - 0.32).abs() < 1e-6);
        assert!((look.scrim_at(3.0).expect("a scrim").alpha() - 0.32).abs() < 1e-6);
        assert_eq!(look.with_scrim(None).scrim_at(0.5), None);
        // The shadow: none at the ends.
        assert_eq!(look.lift(0.0), 0.0);
        assert_eq!(look.lift(1.0), 0.0);
        assert_eq!(look.lift(0.5), 1.0);
        assert!(near(look.lift(0.075), 0.5) && near(look.lift(0.925), 0.5));
        assert_eq!(look.with_elevation(false).lift(0.5), 0.0);
        // Material's motion.
        match ContainerTransform::material_curve() {
            Curve::Timed(p) => assert_eq!((p.duration(), p.easing()), (0.3, Easing::EMPHASIZED)),
            other => panic!("{other:?}"),
        }
    }
}
