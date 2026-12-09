//! `ArrivalOptions`: how one row flying into a list run by a `ListAnimator` is drawn,
//! where it differs from the animator's own options (as an `AnimatedContainerItem` can
//! differ from its container).

use crate::{ContentFade, ScaleFit, SizeMode};

/// How one item flying into a list run by a [`ListAnimator`](crate::ListAnimator) is
/// sized and drawn, where it differs from the animator: each option that is `None` is the
/// animator's (its `size-mode`, `scale-fit`, `scale-xalign`, `scale-yalign`,
/// `move-as-picture` and `content-fade` properties), as an
/// [`AnimatedContainerItem`](crate::AnimatedContainerItem)'s own `size-mode` overrides
/// its container's.
///
/// An item gets its options when its flight into the list starts, from the animator's
/// [`set_arrival_options_func`](crate::ListAnimator::set_arrival_options_func) (asked for
/// every item that flies in, however it comes: from a container, another list, a drop)
/// and then from its [`Departure`](crate::Departure)
/// ([`with_arrival_options`](crate::Departure::with_arrival_options)), the function's
/// choice first. It keeps them until it lands, sent on mid-flight included: a departure
/// taken from a row still flying in carries the row's options to where it goes next.
///
/// ```
/// use gtk_smth::{ArrivalOptions, ContentFade, SizeMode};
/// let options = ArrivalOptions::new().with_size_mode(SizeMode::Scale).with_content_fade(ContentFade::Cross);
/// assert_eq!(options.size_mode, Some(SizeMode::Scale));
/// assert_eq!(options.move_as_picture, None);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ArrivalOptions {
    /// How the row is sized while it flies (the animator's `size-mode`).
    pub size_mode: Option<SizeMode>,
    /// How a scaled row is fitted into its box (`scale-fit`).
    pub scale_fit: Option<ScaleFit>,
    /// Where a scaled row sits across, 0 to 1, the start edge 0 (`scale-xalign`).
    pub scale_xalign: Option<f64>,
    /// Where a scaled row sits down, 0 to 1 (`scale-yalign`).
    pub scale_yalign: Option<f64>,
    /// Drawn from a texture while it flies (`move-as-picture`).
    pub move_as_picture: Option<bool>,
    /// How its old look fades into the row's (`content-fade`).
    pub content_fade: Option<ContentFade>,
}

impl ArrivalOptions {
    /// No option of its own: everything is the animator's.
    pub fn new() -> Self {
        Self::default()
    }

    /// With its own size mode.
    pub fn with_size_mode(mut self, mode: SizeMode) -> Self {
        self.size_mode = Some(mode);
        self
    }

    /// With its own fit for [`SizeMode::Scale`].
    pub fn with_scale_fit(mut self, fit: ScaleFit) -> Self {
        self.scale_fit = Some(fit);
        self
    }

    /// With its own place across for [`SizeMode::Scale`] (clamped to 0 to 1).
    pub fn with_scale_xalign(mut self, align: f64) -> Self {
        self.scale_xalign = Some(align.clamp(0.0, 1.0));
        self
    }

    /// With its own place down for [`SizeMode::Scale`] (clamped to 0 to 1).
    pub fn with_scale_yalign(mut self, align: f64) -> Self {
        self.scale_yalign = Some(align.clamp(0.0, 1.0));
        self
    }

    /// Drawn from a texture while it flies, or not, whatever the animator says.
    pub fn with_move_as_picture(mut self, picture: bool) -> Self {
        self.move_as_picture = Some(picture);
        self
    }

    /// With its own content fade.
    pub fn with_content_fade(mut self, fade: ContentFade) -> Self {
        self.content_fade = Some(fade);
        self
    }

    /// Whether every option is the animator's.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// These options, with each one not set taken from `other`.
    pub fn or(self, other: ArrivalOptions) -> ArrivalOptions {
        ArrivalOptions {
            size_mode: self.size_mode.or(other.size_mode),
            scale_fit: self.scale_fit.or(other.scale_fit),
            scale_xalign: self.scale_xalign.or(other.scale_xalign),
            scale_yalign: self.scale_yalign.or(other.scale_yalign),
            move_as_picture: self.move_as_picture.or(other.move_as_picture),
            content_fade: self.content_fade.or(other.content_fade),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_options_come_from_the_other() {
        let own = ArrivalOptions::new().with_size_mode(SizeMode::Scale).with_scale_xalign(2.0);
        let other = ArrivalOptions::new().with_size_mode(SizeMode::ReflowAll).with_content_fade(ContentFade::Cross);
        let both = own.or(other);
        assert_eq!(both.size_mode, Some(SizeMode::Scale));
        assert_eq!(both.scale_xalign, Some(1.0));
        assert_eq!(both.content_fade, Some(ContentFade::Cross));
        assert_eq!(both.move_as_picture, None);
        assert!(ArrivalOptions::new().is_empty() && !both.is_empty());
    }
}
