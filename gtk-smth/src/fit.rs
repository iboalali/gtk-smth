//! How content laid out at one size is fitted into a box of another: the fits of
//! [`SizeMode::Scale`](crate::SizeMode::Scale) and of a shared element in flight.

use gtk::glib;

/// How a child in [`SizeMode::Scale`](crate::SizeMode::Scale) is fitted into its animated
/// box, like Jetpack Compose's `ContentScale`. The child is laid out at its final size;
/// while it moves, that layout is scaled by this rule into the box drawn now and placed by
/// the container's `scale-xalign` / `scale-yalign` (what sticks out is clipped to the box).
/// A [`SharedElement`](crate::SharedElement) in flight is fitted the same way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, glib::Enum)]
#[enum_type(name = "SmthScaleFit")]
pub enum ScaleFit {
    /// Stretched to the box on both axes (the aspect ratio changes).
    Fill,
    /// Scaled uniformly to the box's width (Compose's default for `ScaleToBounds`): text
    /// keeps its proportions, the height follows. The default.
    #[default]
    FillWidth,
    /// Scaled uniformly to the box's height.
    FillHeight,
    /// Scaled uniformly to fit inside the box (letterboxed).
    Contain,
    /// Scaled uniformly to cover the box (cropped).
    Cover,
}

/// Content scaled into a box: the scale on each axis and where its top left corner goes
/// in the box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fitted {
    pub(crate) sx: f64,
    pub(crate) sy: f64,
    pub(crate) dx: f64,
    pub(crate) dy: f64,
}

impl Fitted {
    /// Whether it is the content as it is (no scale, no offset worth drawing).
    pub(crate) fn is_identity(&self) -> bool {
        (self.sx - 1.0).abs() < 1e-4 && (self.sy - 1.0).abs() < 1e-4 && self.dx.abs() < 0.01 && self.dy.abs() < 0.01
    }

    /// Whether content of size `content` sticks out of a box of size `bounds` by more
    /// than half a pixel (allocations are whole pixels; less is not worth a clip).
    pub(crate) fn overflows(&self, content: (f64, f64), bounds: (f64, f64)) -> bool {
        self.dx < -0.5 || self.dy < -0.5 || self.dx + content.0 * self.sx > bounds.0 + 0.5 || self.dy + content.1 * self.sy > bounds.1 + 0.5
    }
}

impl ScaleFit {
    /// The scale and offset that put content of size `content` into a box of size
    /// `bounds` with this fit, aligned by `align` (0 = left/top, 1 = right/bottom).
    pub(crate) fn place(self, content: (f64, f64), bounds: (f64, f64), align: (f64, f64)) -> Fitted {
        const MIN: f64 = 1e-3;
        let (cw, ch) = (content.0.max(1.0), content.1.max(1.0));
        let (rx, ry) = ((bounds.0 / cw).max(MIN), (bounds.1 / ch).max(MIN));
        let (sx, sy) = match self {
            ScaleFit::Fill => (rx, ry),
            ScaleFit::FillWidth => (rx, rx),
            ScaleFit::FillHeight => (ry, ry),
            ScaleFit::Contain => (rx.min(ry), rx.min(ry)),
            ScaleFit::Cover => (rx.max(ry), rx.max(ry)),
        };
        let dx = (bounds.0 - cw * sx) * align.0;
        let dy = (bounds.1 - ch * sy) * align.1;
        Fitted { sx, sy, dx, dy }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_fits_like_compose() {
        let tuple = |f: Fitted| (f.sx, f.sy, f.dx, f.dy);
        // Content 200×100 into a box 100×100, centred.
        let at = |fit: ScaleFit| tuple(fit.place((200.0, 100.0), (100.0, 100.0), (0.5, 0.5)));
        assert_eq!(at(ScaleFit::Fill), (0.5, 1.0, 0.0, 0.0));
        assert_eq!(at(ScaleFit::FillWidth), (0.5, 0.5, 0.0, 25.0), "half as tall, centred down");
        assert_eq!(at(ScaleFit::FillHeight), (1.0, 1.0, -50.0, 0.0), "sticks out on both sides");
        assert_eq!(at(ScaleFit::Contain), (0.5, 0.5, 0.0, 25.0));
        assert_eq!(at(ScaleFit::Cover), (1.0, 1.0, -50.0, 0.0));
        // Aligned to the start and the bottom.
        assert_eq!(tuple(ScaleFit::Contain.place((200.0, 100.0), (100.0, 100.0), (0.0, 1.0))), (0.5, 0.5, 0.0, 50.0));
        // A box with no height yet (a child growing in): never a zero scale.
        let f = ScaleFit::Fill.place((200.0, 100.0), (100.0, 0.0), (0.5, 0.5));
        assert!(f.sx > 0.0 && f.sy > 0.0);
    }

    #[test]
    fn overflow_and_identity() {
        let cover = ScaleFit::Cover.place((200.0, 100.0), (100.0, 100.0), (0.5, 0.0));
        assert!(cover.overflows((200.0, 100.0), (100.0, 100.0)));
        let contain = ScaleFit::Contain.place((200.0, 100.0), (100.0, 100.0), (0.5, 0.5));
        assert!(!contain.overflows((200.0, 100.0), (100.0, 100.0)));
        assert!(ScaleFit::Fill.place((80.0, 60.0), (80.0, 60.0), (0.0, 0.0)).is_identity());
        assert!(!contain.is_identity());
    }
}
