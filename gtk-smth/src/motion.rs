//! Motion presets and reduced motion.
//!
//! [`Preset`] names the springs an app is likely to want: the ones [`AnimatedContainer`]
//! uses by default, a smooth one without overshoot, and Material 3's motion scheme
//! springs (standard and expressive, spatial and effects, fast, default and slow), so a
//! Linux app can move like its Android version.
//!
//! [`level`] is the one switch for how much an app should animate. It follows two GTK
//! settings: `gtk-enable-animations` (off: [`MotionLevel::Off`]) and, on GTK 4.20 and
//! later, `gtk-interface-reduced-motion` (reduce: [`MotionLevel::Reduced`]). Everything in
//! this crate follows it: [`AnimatedContainer`] and [`SpringAnimation`] move only at
//! [`MotionLevel::Full`] and otherwise jump to their targets. An app that draws its own
//! content can do the same, or crossfade instead of moving at
//! [`MotionLevel::Reduced`].
//!
//! ```no_run
//! use gtk_smth::motion::{self, MotionLevel, Preset};
//! use gtk_smth::spring::SpringAnimation;
//!
//! # fn f(area: &gtk::DrawingArea) {
//! let offset = SpringAnimation::new(area, 0.0);
//! offset.set_params(Preset::StandardSpatialDefault.params());
//! if motion::level(area) == MotionLevel::Reduced {
//!     // fade the new page in instead of sliding it
//! }
//! # }
//! ```
//!
//! [`AnimatedContainer`]: crate::AnimatedContainer
//! [`SpringAnimation`]: crate::spring::SpringAnimation

use gtk::{glib, prelude::*};

use crate::spring::SpringParams;

/// How much an app should animate, from the GTK settings (see [`level`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionLevel {
    /// Animate as designed.
    Full,
    /// The user asked for less motion (`gtk-interface-reduced-motion` is `reduce`): no
    /// movement across the screen; crossfades or no animation.
    Reduced,
    /// Animations are off (`gtk-enable-animations` is false): change at once.
    Off,
}

/// The `GtkReducedMotion` value that asks for less motion (`GTK_REDUCED_MOTION_REDUCE`).
const REDUCED_MOTION_REDUCE: i32 = 1;
const REDUCED_MOTION: &str = "gtk-interface-reduced-motion";

/// How much to animate according to `settings`.
pub fn level_for_settings(settings: &gtk::Settings) -> MotionLevel {
    if !settings.is_gtk_enable_animations() {
        return MotionLevel::Off;
    }
    // GTK 4.20 and later; read by name, so this works with any gtk4-rs feature level.
    if settings.find_property(REDUCED_MOTION).is_some() {
        let value = settings.property_value(REDUCED_MOTION);
        if glib::EnumValue::from_value(&value).is_some_and(|(_, v)| v.value() == REDUCED_MOTION_REDUCE) {
            return MotionLevel::Reduced;
        }
    }
    MotionLevel::Full
}

/// How much `widget` should animate, from its display's settings.
pub fn level(widget: &impl IsA<gtk::Widget>) -> MotionLevel {
    level_for_settings(&widget.as_ref().settings())
}

/// Calls `f` with the new level whenever one of the settings behind [`level`] changes on
/// `widget`'s display. The handlers live as long as the settings object (the display).
pub fn connect_level_changed<F: Fn(MotionLevel) + 'static>(widget: &impl IsA<gtk::Widget>, f: F) {
    let settings = widget.as_ref().settings();
    let f = std::rc::Rc::new(f);
    let mut names = vec!["gtk-enable-animations"];
    if settings.find_property(REDUCED_MOTION).is_some() {
        names.push(REDUCED_MOTION);
    }
    for name in names {
        let f = f.clone();
        settings.connect_notify_local(Some(name), move |settings, _| f(level_for_settings(settings)));
    }
}

/// Named springs.
///
/// The Material 3 values are the motion scheme springs of Jetpack Compose's Material 3
/// (`MotionScheme.standard()` and `MotionScheme.expressive()`): *spatial* springs move
/// things (position, size, rotation), *effects* springs change colour and opacity and
/// never overshoot. Material 3 has no separate effects springs for the expressive
/// scheme: it uses the standard ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Preset {
    /// [`AnimatedContainer`](crate::AnimatedContainer)'s default for layout changes: damping
    /// ratio 0.75, stiffness 300 (a little bounce).
    Layout,
    /// [`AnimatedContainer`](crate::AnimatedContainer)'s default for drag to reorder and the
    /// drop, like SwiftUI's `spring(duration: 0.4, bounce: 0.05)`.
    Reorder,
    /// Critically damped, stiffness 300: no overshoot ([`SpringParams::default`]).
    Smooth,
    /// Material 3 standard, spatial, fast: damping 0.9, stiffness 1400.
    StandardSpatialFast,
    /// Material 3 standard, spatial, default: damping 0.9, stiffness 700.
    StandardSpatialDefault,
    /// Material 3 standard, spatial, slow: damping 0.9, stiffness 300.
    StandardSpatialSlow,
    /// Material 3 effects, fast: damping 1, stiffness 3800.
    StandardEffectsFast,
    /// Material 3 effects, default: damping 1, stiffness 1600.
    StandardEffectsDefault,
    /// Material 3 effects, slow: damping 1, stiffness 800.
    StandardEffectsSlow,
    /// Material 3 expressive, spatial, fast: damping 0.6, stiffness 800.
    ExpressiveSpatialFast,
    /// Material 3 expressive, spatial, default: damping 0.8, stiffness 380.
    ExpressiveSpatialDefault,
    /// Material 3 expressive, spatial, slow: damping 0.8, stiffness 200.
    ExpressiveSpatialSlow,
}

impl Preset {
    /// Every preset, in the order above.
    pub const ALL: [Preset; 12] = [
        Preset::Layout,
        Preset::Reorder,
        Preset::Smooth,
        Preset::StandardSpatialFast,
        Preset::StandardSpatialDefault,
        Preset::StandardSpatialSlow,
        Preset::StandardEffectsFast,
        Preset::StandardEffectsDefault,
        Preset::StandardEffectsSlow,
        Preset::ExpressiveSpatialFast,
        Preset::ExpressiveSpatialDefault,
        Preset::ExpressiveSpatialSlow,
    ];

    /// The spring (mass 1).
    pub fn params(self) -> SpringParams {
        let (damping, stiffness) = match self {
            Preset::Layout => (0.75, 300.0),
            Preset::Reorder => return SpringParams::with_duration(0.4, 0.05),
            Preset::Smooth => (1.0, 300.0),
            Preset::StandardSpatialFast => (0.9, 1400.0),
            Preset::StandardSpatialDefault => (0.9, 700.0),
            Preset::StandardSpatialSlow => (0.9, 300.0),
            Preset::StandardEffectsFast => (1.0, 3800.0),
            Preset::StandardEffectsDefault => (1.0, 1600.0),
            Preset::StandardEffectsSlow => (1.0, 800.0),
            Preset::ExpressiveSpatialFast => (0.6, 800.0),
            Preset::ExpressiveSpatialDefault => (0.8, 380.0),
            Preset::ExpressiveSpatialSlow => (0.8, 200.0),
        };
        SpringParams::new(damping, 1.0, stiffness)
    }

    /// A short name for menus and logs, such as "Expressive spatial default".
    pub fn label(self) -> &'static str {
        match self {
            Preset::Layout => "Layout",
            Preset::Reorder => "Reorder",
            Preset::Smooth => "Smooth",
            Preset::StandardSpatialFast => "Standard spatial fast",
            Preset::StandardSpatialDefault => "Standard spatial default",
            Preset::StandardSpatialSlow => "Standard spatial slow",
            Preset::StandardEffectsFast => "Standard effects fast",
            Preset::StandardEffectsDefault => "Standard effects default",
            Preset::StandardEffectsSlow => "Standard effects slow",
            Preset::ExpressiveSpatialFast => "Expressive spatial fast",
            Preset::ExpressiveSpatialDefault => "Expressive spatial default",
            Preset::ExpressiveSpatialSlow => "Expressive spatial slow",
        }
    }
}

impl From<Preset> for SpringParams {
    fn from(preset: Preset) -> Self {
        preset.params()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_defaults_match_their_presets() {
        assert_eq!(Preset::Layout.params().parts(), (0.75, 1.0, 300.0));
        let (damping, mass, stiffness) = Preset::Reorder.params().parts();
        assert!((damping - 0.95).abs() < 1e-12 && mass == 1.0);
        // The container's reorder-spring-stiffness default.
        assert!((stiffness - 246.740_110_027_233_96).abs() < 1e-9);
        assert_eq!(Preset::Smooth.params(), SpringParams::default());
    }
}
