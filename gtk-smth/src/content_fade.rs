//! How a child of an [`AnimatedContainer`](crate::AnimatedContainer) whose content changes
//! while it moves goes from its old look to its new one: [`ContentFade`].

use gtk::glib;

use crate::container_transform::FadeMode;

/// How the old look of a child and its new look fade into each other when its content
/// changes while it moves: the container's and the item's `content-fade`.
///
/// The old look is a picture of the child as it was last drawn; the new look is the child
/// as its size mode draws it now (live, or its picture with `move-as-picture`). Both are
/// drawn in the child's moving box through the same fit, so they line up. The modes are
/// the container transform's [`FadeMode`]s, the old look in the place of the closed end
/// and the new look in the place of the open end: Compose's `sharedBounds` with its
/// enter and exit fades, Material's container transform fade modes.
///
/// What starts a crossfade (only while the mode isn't [`None`](Self::None)):
///
/// - a move that changes the child's size: from its look at the start to its look at the
///   end (the `Scale` and `Clip` size modes lay a child out at its final size from the
///   start, so its new look would otherwise show at once, scaled or cut off; the `Clip`
///   mode lays it out at its final size from the start also while it shrinks, instead of
///   jumping to it when it settles);
/// - with `move-as-picture`, content that changes while the child moves: its picture
///   fades into a new one (content that keeps changing is drawn live from its second
///   change on, fading in from the pictures);
/// - [`AnimatedContainer::crossfade_content`](crate::AnimatedContainer::crossfade_content),
///   for content that changes at any other moment (a card that switches to another look
///   at a width while it reflows).
///
/// The crossfade runs on the container's curve for fading (its change curve without
/// overshoot), from the moment its content changed; a child that settles before it ends
/// keeps fading in place. Another change in the middle of it fades from what is drawn
/// then (the two looks as they are mixed), so nothing jumps. At reduced motion a child
/// doesn't move (it crossfades from its old place to its new one, its old look with
/// it), and [`AnimatedContainer::crossfade_content`](crate::AnimatedContainer::crossfade_content)
/// still crossfades; with animations off the new look is there at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthContentFade")]
#[non_exhaustive]
pub enum ContentFade {
    /// No crossfade: content that changes shows at once (live) or when the child settles
    /// (as a picture). The default.
    #[default]
    None,
    /// The new look fades in above the old one, which stays as it is beneath: nothing
    /// behind the child shows through ([`FadeMode::In`], Material's default).
    In,
    /// The old look fades out above the new one ([`FadeMode::Out`]).
    Out,
    /// Both at once: the old look fades out while the new one fades in
    /// ([`FadeMode::Cross`]). What is behind the child shows through a little in the
    /// middle.
    Cross,
    /// One after the other: the old look fades out over the first 35 % of the crossfade,
    /// then the new one fades in ([`FadeMode::Through`]). For two looks that would look
    /// wrong mixed (two blocks of text).
    Through,
}

impl ContentFade {
    /// The container transform's fade mode it is, or `None` for [`ContentFade::None`].
    pub fn fade_mode(self) -> Option<FadeMode> {
        match self {
            ContentFade::None => None,
            ContentFade::In => Some(FadeMode::In),
            ContentFade::Out => Some(FadeMode::Out),
            ContentFade::Cross => Some(FadeMode::Cross),
            ContentFade::Through => Some(FadeMode::Through),
        }
    }

    /// The opacity of the old look and of the new look, `fraction` of the way through the
    /// crossfade (0 to 1); `(0, 1)` for [`ContentFade::None`] (only the new look).
    pub fn opacities(self, fraction: f64) -> (f64, f64) {
        self.fade_mode().map_or((0.0, 1.0), |m| m.opacities(fraction))
    }

    /// Whether the new look is drawn above the old one.
    pub fn new_on_top(self) -> bool {
        self.fade_mode().is_none_or(FadeMode::open_on_top)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opacities_like_the_fade_modes() {
        assert_eq!(ContentFade::None.opacities(0.3), (0.0, 1.0));
        for mode in [ContentFade::In, ContentFade::Out, ContentFade::Cross, ContentFade::Through] {
            // Every mode starts on the old look as it is (`Out`: on top of the new one,
            // whole beneath it) and ends on the new one, so a crossfade begun from what
            // is drawn doesn't jump.
            let start = if mode == ContentFade::Out { (1.0, 1.0) } else { (1.0, 0.0) };
            assert_eq!(mode.opacities(0.0), start, "{mode:?} at the start");
            let (old, new) = mode.opacities(1.0);
            assert!(new == 1.0 && (old == 0.0 || mode == ContentFade::In), "{mode:?} at the end: {old} {new}");
            assert_eq!(mode.opacities(0.4), mode.fade_mode().unwrap().opacities(0.4));
        }
        let (old, new) = ContentFade::Cross.opacities(0.25);
        assert!((old + new - 1.0).abs() < 1e-12);
        let (old, new) = ContentFade::Through.opacities(0.2);
        assert!(old > 0.0 && new == 0.0, "through: one after the other");
        assert!(ContentFade::In.new_on_top() && !ContentFade::Out.new_on_top());
    }
}
