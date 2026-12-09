//! Motion presets, reduced motion, and the animation clock.
//!
//! [`Preset`] names the springs an app is likely to want: the ones [`AnimatedContainer`]
//! uses by default, a smooth one without overshoot, and Material 3's motion scheme
//! springs (standard and expressive, spatial and effects, fast, default and slow), so a
//! Linux app can move like its Android version. [`EasingPreset`] and [`DurationToken`]
//! are the named curves and durations for [timed animations](crate::timed) (Material 3's
//! and CSS's); [`Curve`] is either kind, for the container and [`ListAnimator`].
//!
//! [`level`] is the one switch for how much an app should animate. It follows two GTK
//! settings: `gtk-enable-animations` (off: [`MotionLevel::Off`]) and, on GTK 4.20 and
//! later, `gtk-interface-reduced-motion` (reduce: [`MotionLevel::Reduced`]). Everything in
//! this crate follows it: [`AnimatedContainer`] and [`ListAnimator`] move only at
//! [`MotionLevel::Full`], crossfade at [`MotionLevel::Reduced`] and change at once with
//! animations off; [`SpringAnimation`] and [`TimedAnimation`] run at `Full` (and, for a
//! [`MotionKind::Effect`], at `Reduced`) and otherwise jump to their targets. An app that
//! draws its own content can do the same: crossfade instead of moving at
//! [`MotionLevel::Reduced`].
//!
//! [`AnimationClock`] is the time those animations run on, for apps that step values by
//! hand: frame time from a widget's frame clock, starting with the first frame that shows
//! a change, so a slow first frame doesn't make anything jump.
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
//! [`ListAnimator`]: crate::ListAnimator
//! [`SpringAnimation`]: crate::spring::SpringAnimation
//! [`TimedAnimation`]: crate::timed::TimedAnimation

use std::sync::atomic::{AtomicBool, Ordering};

use gtk::{gdk, glib, prelude::*};

use crate::spring::SpringParams;
use crate::timed::{Easing, TimedParams};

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
/// `widget`'s display.
///
/// The settings object belongs to the display and outlives every window, so the handlers
/// stay connected until [`LevelChangedHandler::disconnect`] is called: a page or window
/// that listens disconnects when it goes away (in its `dispose`, or relm4's `shutdown`),
/// or its closure stays on the settings for as long as the display is open. Like glib's
/// [`SignalHandlerId`](glib::SignalHandlerId), dropping the handle does *not* disconnect:
/// a handle that disconnected on drop would turn a forgotten `let _ =` into a listener
/// that never fires, which is harder to notice than one that stays.
pub fn connect_level_changed<F: Fn(MotionLevel) + 'static>(widget: &impl IsA<gtk::Widget>, f: F) -> LevelChangedHandler {
    let settings = widget.as_ref().settings();
    let f = std::rc::Rc::new(f);
    let mut names = vec!["gtk-enable-animations"];
    if settings.find_property(REDUCED_MOTION).is_some() {
        names.push(REDUCED_MOTION);
    }
    let ids = names
        .into_iter()
        .map(|name| {
            let f = f.clone();
            settings.connect_notify_local(Some(name), move |settings, _| f(level_for_settings(settings)))
        })
        .collect();
    LevelChangedHandler { settings: settings.downgrade(), ids }
}

/// The handlers [`connect_level_changed`] connected; [`disconnect`](Self::disconnect)
/// takes them off the settings. Dropping it leaves them connected.
#[derive(Debug)]
pub struct LevelChangedHandler {
    settings: glib::WeakRef<gtk::Settings>,
    ids: Vec<glib::SignalHandlerId>,
}

impl LevelChangedHandler {
    /// Disconnects the handlers: the closure is never called again and is dropped.
    pub fn disconnect(self) {
        if let Some(settings) = self.settings.upgrade() {
            for id in self.ids {
                settings.disconnect(id);
            }
        }
    }
}

/// Named springs.
///
/// The Material 3 values are the motion scheme springs of Jetpack Compose's Material 3
/// (`MotionScheme.standard()` and `MotionScheme.expressive()`, from `StandardMotionTokens`
/// and `ExpressiveMotionTokens`; checked against AndroidX): *spatial* springs move things
/// (position, size, rotation), *effects* springs change colour and opacity and never
/// overshoot. The expressive scheme has effects tokens of its own, with the same values
/// as the standard ones, so there is one set of effects presets.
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
    /// libadwaita's page transition (`AdwNavigationView`): critically damped, stiffness
    /// 1000. The default of a [`SharedTransition`](crate::SharedTransition), so shared
    /// elements move like a navigation.
    Navigation,
}

impl Preset {
    /// Every preset, in the order above.
    pub const ALL: [Preset; 13] = [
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
        Preset::Navigation,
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
            Preset::Navigation => (1.0, 1000.0),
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
            Preset::Navigation => "Navigation",
        }
    }
}

impl From<Preset> for SpringParams {
    fn from(preset: Preset) -> Self {
        preset.params()
    }
}

/// What an animation is, for [`level`]: whether it still runs at reduced motion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionKind {
    /// Something moves, grows or turns: runs only at [`MotionLevel::Full`].
    #[default]
    Movement,
    /// Opacity or colour changes, nothing moves: runs at [`MotionLevel::Full`] and
    /// [`MotionLevel::Reduced`] (a crossfade is what reduced motion asks for).
    Effect,
}

impl MotionKind {
    /// Whether an animation of this kind runs at `level`.
    pub fn animates_at(self, level: MotionLevel) -> bool {
        match level {
            MotionLevel::Full => true,
            MotionLevel::Reduced => self == MotionKind::Effect,
            MotionLevel::Off => false,
        }
    }
}

/// Named easing curves, as a GObject enum (`SmthEasingPreset`) for properties and `.ui`
/// files. [`easing`](Self::easing) gives the curve; the values are on [`Easing`]'s
/// constants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "SmthEasingPreset")]
#[non_exhaustive]
pub enum EasingPreset {
    /// [`Easing::LINEAR`].
    Linear,
    /// [`Easing::STANDARD`].
    Standard,
    /// [`Easing::STANDARD_ACCELERATE`].
    StandardAccelerate,
    /// [`Easing::STANDARD_DECELERATE`].
    StandardDecelerate,
    /// [`Easing::EMPHASIZED`].
    #[default]
    Emphasized,
    /// [`Easing::EMPHASIZED_ACCELERATE`].
    EmphasizedAccelerate,
    /// [`Easing::EMPHASIZED_DECELERATE`].
    EmphasizedDecelerate,
    /// [`Easing::LEGACY`].
    Legacy,
    /// [`Easing::LEGACY_ACCELERATE`].
    LegacyAccelerate,
    /// [`Easing::LEGACY_DECELERATE`].
    LegacyDecelerate,
    /// [`Easing::EASE`].
    Ease,
    /// [`Easing::EASE_IN`].
    EaseIn,
    /// [`Easing::EASE_OUT`].
    EaseOut,
    /// [`Easing::EASE_IN_OUT`].
    EaseInOut,
    /// Read only: what `timed-easing` reports for a curve set from code
    /// (`set_timed` with an [`Easing`] that is none of these presets). Setting it changes
    /// nothing; the curve stays. An arbitrary curve has no GObject form (a `.ui` file names
    /// a preset), so it is set from code only, and this value says so.
    Custom,
}

impl EasingPreset {
    /// Every preset with a curve, in the order above (without `Custom`).
    pub const ALL: [EasingPreset; 14] = [
        EasingPreset::Linear,
        EasingPreset::Standard,
        EasingPreset::StandardAccelerate,
        EasingPreset::StandardDecelerate,
        EasingPreset::Emphasized,
        EasingPreset::EmphasizedAccelerate,
        EasingPreset::EmphasizedDecelerate,
        EasingPreset::Legacy,
        EasingPreset::LegacyAccelerate,
        EasingPreset::LegacyDecelerate,
        EasingPreset::Ease,
        EasingPreset::EaseIn,
        EasingPreset::EaseOut,
        EasingPreset::EaseInOut,
    ];

    /// The curve (`None` for `Custom`).
    pub fn easing(self) -> Option<Easing> {
        Some(match self {
            EasingPreset::Linear => Easing::LINEAR,
            EasingPreset::Standard => Easing::STANDARD,
            EasingPreset::StandardAccelerate => Easing::STANDARD_ACCELERATE,
            EasingPreset::StandardDecelerate => Easing::STANDARD_DECELERATE,
            EasingPreset::Emphasized => Easing::EMPHASIZED,
            EasingPreset::EmphasizedAccelerate => Easing::EMPHASIZED_ACCELERATE,
            EasingPreset::EmphasizedDecelerate => Easing::EMPHASIZED_DECELERATE,
            EasingPreset::Legacy => Easing::LEGACY,
            EasingPreset::LegacyAccelerate => Easing::LEGACY_ACCELERATE,
            EasingPreset::LegacyDecelerate => Easing::LEGACY_DECELERATE,
            EasingPreset::Ease => Easing::EASE,
            EasingPreset::EaseIn => Easing::EASE_IN,
            EasingPreset::EaseOut => Easing::EASE_OUT,
            EasingPreset::EaseInOut => Easing::EASE_IN_OUT,
            EasingPreset::Custom => return None,
        })
    }

    /// The preset for a curve (`Custom` if it is none of them).
    pub fn for_easing(easing: Easing) -> Self {
        Self::ALL.into_iter().find(|p| p.easing() == Some(easing)).unwrap_or(EasingPreset::Custom)
    }

    /// A short name for menus and logs, such as "Emphasized decelerate".
    pub fn label(self) -> &'static str {
        match self {
            EasingPreset::Linear => "Linear",
            EasingPreset::Standard => "Standard",
            EasingPreset::StandardAccelerate => "Standard accelerate",
            EasingPreset::StandardDecelerate => "Standard decelerate",
            EasingPreset::Emphasized => "Emphasized",
            EasingPreset::EmphasizedAccelerate => "Emphasized accelerate",
            EasingPreset::EmphasizedDecelerate => "Emphasized decelerate",
            EasingPreset::Legacy => "Legacy",
            EasingPreset::LegacyAccelerate => "Legacy accelerate",
            EasingPreset::LegacyDecelerate => "Legacy decelerate",
            EasingPreset::Ease => "Ease",
            EasingPreset::EaseIn => "Ease in",
            EasingPreset::EaseOut => "Ease out",
            EasingPreset::EaseInOut => "Ease in-out",
            EasingPreset::Custom => "Custom",
        }
    }
}

/// Material 3's duration tokens (`MotionTokens.Duration*`, checked against AndroidX and
/// material-web). Material pairs short durations with small changes (a switch, a fade)
/// and long ones with large or full-screen changes; its emphasized transitions commonly
/// use 150, 300 and 450 ms (`Short3`, `Medium2`, `Long1`) or 500 ms (`Long2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum DurationToken {
    Short1,
    Short2,
    Short3,
    Short4,
    Medium1,
    Medium2,
    Medium3,
    Medium4,
    Long1,
    Long2,
    Long3,
    Long4,
    ExtraLong1,
    ExtraLong2,
    ExtraLong3,
    ExtraLong4,
}

impl DurationToken {
    /// Every token, shortest first.
    pub const ALL: [DurationToken; 16] = [
        DurationToken::Short1,
        DurationToken::Short2,
        DurationToken::Short3,
        DurationToken::Short4,
        DurationToken::Medium1,
        DurationToken::Medium2,
        DurationToken::Medium3,
        DurationToken::Medium4,
        DurationToken::Long1,
        DurationToken::Long2,
        DurationToken::Long3,
        DurationToken::Long4,
        DurationToken::ExtraLong1,
        DurationToken::ExtraLong2,
        DurationToken::ExtraLong3,
        DurationToken::ExtraLong4,
    ];

    /// The duration in milliseconds: 50, 100, 150, 200 (short 1–4), 250 … 400 (medium),
    /// 450 … 600 (long), 700 … 1000 (extra long).
    pub fn millis(self) -> u32 {
        let n = self as u32;
        match n {
            0..=11 => 50 * (n + 1),
            _ => 700 + 100 * (n - 12),
        }
    }

    /// The duration in seconds.
    pub fn seconds(self) -> f64 {
        self.millis() as f64 / 1000.0
    }

    /// A short name, such as "Medium 2 (300 ms)".
    pub fn label(self) -> String {
        let n = self as u32;
        let (group, k) = match n {
            0..=3 => ("Short", n + 1),
            4..=7 => ("Medium", n - 3),
            8..=11 => ("Long", n - 7),
            _ => ("Extra long", n - 11),
        };
        format!("{group} {k} ({} ms)", self.millis())
    }
}

/// How something animates: on a spring (no fixed duration; keeps its speed through
/// retargets) or on a timed curve (a duration and an easing; retargets add a curve on top,
/// see [`timed`](crate::timed#retargeting-mid-flight)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// A spring.
    Spring(SpringParams),
    /// A timed curve.
    Timed(TimedParams),
}

impl Curve {
    /// The same for fading: a spring without overshoot (damping ratio at least 1), or the
    /// same timed curve.
    pub fn for_fading(self) -> Curve {
        match self {
            Curve::Spring(p) => {
                let (damping, mass, stiffness) = p.parts();
                Curve::Spring(SpringParams::new(damping.max(1.0), mass, stiffness))
            }
            timed => timed,
        }
    }
}

impl From<SpringParams> for Curve {
    fn from(params: SpringParams) -> Self {
        Curve::Spring(params)
    }
}

impl From<Preset> for Curve {
    fn from(preset: Preset) -> Self {
        Curve::Spring(preset.params())
    }
}

impl From<TimedParams> for Curve {
    fn from(params: TimedParams) -> Self {
        Curve::Timed(params)
    }
}

/// Whether the frame-pacing guard is on (only the demos turn it off, to show the jump).
static PACING_GUARD: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_pacing_guard(on: bool) {
    PACING_GUARD.store(on, Ordering::Relaxed);
}

/// Used when the frame clock doesn't know the refresh rate (µs; 60 Hz).
const DEFAULT_FRAME_INTERVAL: i64 = 16_667;

/// Animation time in seconds, from a widget's frame clock: what [`SpringAnimation`],
/// [`TimedAnimation`], [`AnimatedContainer`] and [`ListAnimator`] run on, for apps that
/// step [`SpringValue`]s or [`TimedValue`]s by hand.
///
/// Call [`tick`](Self::tick) in the tick callback and use the time it returns;
/// [`started`](Self::started) when something starts or retargets; and
/// [`stopped`](Self::stopped) when the tick callback ends (no time passes until the next
/// tick, so a pause between animations doesn't count).
///
/// **Frame pacing.** The frame that first shows a change is often slow: the app built
/// widgets for it, decoded a picture, laid out a long text. With plain frame time the
/// next frame would then be that much further along, and the animation would skip its
/// start. Here time starts with the first frame that shows the change: after
/// [`started`](Self::started), the next two frame intervals count at most one refresh
/// interval each (one covers the frame the change was made in, one the frame it was first
/// drawn in, whichever was slow). Other animations on the same clock hold still for that
/// moment instead of jumping, like Android's `ValueAnimator` moves its start time past a
/// slow first frame.
///
/// [`SpringAnimation`]: crate::spring::SpringAnimation
/// [`TimedAnimation`]: crate::timed::TimedAnimation
/// [`AnimatedContainer`]: crate::AnimatedContainer
/// [`ListAnimator`]: crate::ListAnimator
/// [`SpringValue`]: crate::spring::SpringValue
/// [`TimedValue`]: crate::timed::TimedValue
#[derive(Clone, Debug)]
pub struct AnimationClock {
    now: f64,
    /// The same time without the pacing guard: how far the frame clock went.
    unpaced: f64,
    last_frame: Option<i64>,
    guard: u8,
    time_scale: f64,
}

impl Default for AnimationClock {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimationClock {
    /// A clock at 0 s, waiting for its first tick, at real-time speed.
    pub fn new() -> Self {
        Self { now: 0.0, unpaced: 0.0, last_frame: None, guard: 0, time_scale: 1.0 }
    }

    /// The time (seconds) as of the last tick.
    pub fn now(&self) -> f64 {
        self.now
    }

    /// The time (seconds) as of the last tick as the frame clock counts it: what an
    /// animation that runs on plain frame time (libadwaita's) moved by, slow frames
    /// and all. Starts with [`now`](Self::now) and only gets ahead of it.
    pub(crate) fn unpaced_now(&self) -> f64 {
        self.unpaced
    }

    /// The frame clock's time of the last tick (µs), while ticks come.
    pub(crate) fn last_frame(&self) -> Option<i64> {
        self.last_frame
    }

    /// Speed: 1 is real time, 0.2 slow motion, 0 holds time still.
    pub fn set_time_scale(&mut self, scale: f64) {
        self.time_scale = scale.max(0.0);
    }

    /// See [`set_time_scale`](Self::set_time_scale).
    pub fn time_scale(&self) -> f64 {
        self.time_scale
    }

    /// Something starts or retargets now: the first frame that shows it doesn't count
    /// longer than one refresh interval (see the type's docs).
    pub fn started(&mut self) {
        self.guard = 2;
    }

    /// The tick callback ends: no time passes until the next [`tick`](Self::tick).
    pub fn stopped(&mut self) {
        self.last_frame = None;
    }

    /// Advance to the frame clock's current frame; returns the time.
    pub fn tick(&mut self, frame_clock: &gdk::FrameClock) -> f64 {
        let frame_time = frame_clock.frame_time();
        let (interval, _) = frame_clock.refresh_info(frame_time);
        self.tick_at(frame_time, if interval > 0 { interval } else { DEFAULT_FRAME_INTERVAL })
    }

    /// Advance to a frame at `frame_time`, with frames `frame_interval` apart (both in
    /// microseconds, as `GdkFrameClock` gives them); returns the time.
    pub fn tick_at(&mut self, frame_time: i64, frame_interval: i64) -> f64 {
        if let Some(last) = self.last_frame {
            let mut elapsed = (frame_time - last).max(0);
            self.unpaced += elapsed as f64 / 1e6 * self.time_scale;
            // (A second tick in the same frame is not the next frame.)
            if self.guard > 0 && elapsed > 0 {
                self.guard -= 1;
                if PACING_GUARD.load(Ordering::Relaxed) {
                    elapsed = elapsed.min(frame_interval.max(1));
                }
            }
            self.now += elapsed as f64 / 1e6 * self.time_scale;
        }
        self.last_frame = Some(frame_time);
        self.now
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

    #[test]
    fn material_values() {
        // Checked against AndroidX's StandardMotionTokens / ExpressiveMotionTokens.
        let parts = |p: Preset| {
            let (d, m, s) = p.params().parts();
            (d, m, s)
        };
        assert_eq!(parts(Preset::StandardSpatialFast), (0.9, 1.0, 1400.0));
        assert_eq!(parts(Preset::StandardSpatialDefault), (0.9, 1.0, 700.0));
        assert_eq!(parts(Preset::StandardSpatialSlow), (0.9, 1.0, 300.0));
        assert_eq!(parts(Preset::StandardEffectsFast), (1.0, 1.0, 3800.0));
        assert_eq!(parts(Preset::StandardEffectsDefault), (1.0, 1.0, 1600.0));
        assert_eq!(parts(Preset::StandardEffectsSlow), (1.0, 1.0, 800.0));
        assert_eq!(parts(Preset::ExpressiveSpatialFast), (0.6, 1.0, 800.0));
        assert_eq!(parts(Preset::ExpressiveSpatialDefault), (0.8, 1.0, 380.0));
        assert_eq!(parts(Preset::ExpressiveSpatialSlow), (0.8, 1.0, 200.0));
        // MotionTokens.Duration*.
        let ms: Vec<u32> = DurationToken::ALL.iter().map(|d| d.millis()).collect();
        assert_eq!(ms, [50, 100, 150, 200, 250, 300, 350, 400, 450, 500, 550, 600, 700, 800, 900, 1000]);
        assert_eq!(DurationToken::Medium2.label(), "Medium 2 (300 ms)");
        assert_eq!(DurationToken::ExtraLong4.label(), "Extra long 4 (1000 ms)");
        for p in EasingPreset::ALL {
            assert_eq!(EasingPreset::for_easing(p.easing().unwrap()), p, "{p:?}");
        }
        assert_eq!(EasingPreset::for_easing(Easing::CubicBezier(0.1, 0.2, 0.3, 0.4)), EasingPreset::Custom);
    }

    #[test]
    fn kinds_follow_the_level() {
        assert!(MotionKind::Movement.animates_at(MotionLevel::Full));
        assert!(!MotionKind::Movement.animates_at(MotionLevel::Reduced));
        assert!(MotionKind::Effect.animates_at(MotionLevel::Reduced));
        assert!(!MotionKind::Effect.animates_at(MotionLevel::Off));
    }

    const FRAME: i64 = 16_667;

    #[test]
    fn a_slow_first_frame_does_not_count() {
        // Started, then the frame that shows it takes 300 ms (layout and paint).
        let mut clock = AnimationClock::new();
        clock.started();
        assert_eq!(clock.tick_at(1_000_000, FRAME), 0.0, "time starts with the first tick");
        let t1 = clock.tick_at(1_000_000 + 300_000 + FRAME, FRAME);
        assert!((t1 - FRAME as f64 / 1e6).abs() < 1e-9, "one frame, not 317 ms: {t1}");
        let t2 = clock.tick_at(1_000_000 + 300_000 + 2 * FRAME, FRAME);
        assert!((t2 - 2.0 * FRAME as f64 / 1e6).abs() < 1e-9, "{t2}");
        // From then on, real time: a later slow frame counts.
        let t3 = clock.tick_at(1_000_000 + 300_000 + 2 * FRAME + 100_000, FRAME);
        assert!((t3 - t2 - 0.1).abs() < 1e-9);
        // Without the guard: the slow frame counts in full (what libadwaita's page did).
        assert!((clock.unpaced_now() - (0.3 + 2.0 * FRAME as f64 / 1e6 + 0.1)).abs() < 1e-9, "{}", clock.unpaced_now());
    }

    #[test]
    fn a_retarget_in_a_running_clock_is_guarded_too() {
        let mut clock = AnimationClock::new();
        clock.tick_at(0, FRAME);
        clock.tick_at(FRAME, FRAME);
        let before = clock.now();
        // Retargeted in this frame's layout, which is slow; then a normal frame.
        clock.started();
        let t = clock.tick_at(FRAME + 250_000, FRAME);
        assert!((t - before - FRAME as f64 / 1e6).abs() < 1e-9);
        let t = clock.tick_at(2 * FRAME + 250_000, FRAME);
        assert!((t - before - 2.0 * FRAME as f64 / 1e6).abs() < 1e-9);
        // Normal frames are untouched; time scale applies.
        clock.set_time_scale(0.5);
        let t0 = clock.now();
        let t = clock.tick_at(3 * FRAME + 250_000, FRAME);
        assert!((t - t0 - 0.5 * FRAME as f64 / 1e6).abs() < 1e-9);
        // Stopped: the pause doesn't count.
        clock.stopped();
        let t0 = clock.now();
        assert_eq!(clock.tick_at(10_000_000, FRAME), t0);
    }
}
