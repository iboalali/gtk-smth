//! Motion toggles for the demos' scripted runs: a timed curve instead of the springs, and
//! slow first frames on purpose, to see what gtk-smth's frame-pacing guard prevents.
//!
//! `SMTH_REDUCED_MOTION=1` asks GTK for reduced motion ([`reduced_motion_from_env`]).
//! `SMTH_TIMED=<ms>[,<easing>]` runs the container or list animator on a timed curve
//! ([`timed_from_env`]); the easing is a preset's label in lower case with dashes, such as
//! `emphasized` (the default), `standard-decelerate` or `ease-in-out`.
//!
//! A real app's first frame of an animation is often slow: it built the widgets the change
//! brought in, or decoded a picture. [`SlowStart`] stands in for that: whenever a watched
//! animation starts, the frame that first shows it sleeps for a while (after painting, so
//! the next frame comes that much later). With the guard on, the animation carries on
//! from its start after the pause; with it off
//! (`gtk_smth::__private::set_frame_pacing_guard(false)`), it skips ahead by the pause.
//!
//! `SMTH_SLOW_FIRST_FRAME=<ms>` turns it on in the demos that use it;
//! `SMTH_PACING_GUARD=0` turns the guard off.
//!
//! `SMTH_SOFTWARE_EFFECTS=light` draws the container transform's scrim and shadow the
//! lighter way with software rendering ([`software_effects_from_env`]).
//!
//! `SMTH_RASTER_CACHE=0` draws moving children live with software rendering instead of
//! from cached images, and `SMTH_SCALED_CACHE=0` draws children scaled while they move
//! (`scale`) live instead of from a texture of their drawing ([`raster_cache_from_env`]),
//! for measuring. `SMTH_SCALED_SHADOWS=0` draws their blurred shadows live with Cairo
//! (GSK's way at every scale) instead of from images (and with it a container
//! transform's own shadow blurred again in every frame); `SMTH_KEPT_SHADOWS=0` only the
//! latter ([`kept_shadows_line`] says what was drawn which way). `SMTH_OCCLUSION=0` draws
//! the whole page under a whole-page container transform's scrim, also where its opaque
//! box covers it ([`occlusion_line`]).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk_smth::motion::EasingPreset;
use gtk_smth::timed::TimedParams;

/// `SMTH_REDUCED_MOTION=1`: ask GTK for reduced motion (GTK ≥ 4.20), so the container
/// and the list animator crossfade instead of moving.
pub fn reduced_motion_from_env() {
    if std::env::var_os("SMTH_REDUCED_MOTION").is_some()
        && let Some(settings) = gtk::Settings::default()
        && let Some(pspec) = settings.find_property("gtk-interface-reduced-motion")
        && let Some(class) = gtk::glib::EnumClass::with_type(pspec.value_type())
        && let Some(value) = class.to_value(1)
    {
        settings.set_property_from_value("gtk-interface-reduced-motion", &value);
    }
}

/// `SMTH_TIMED=<ms>[,<easing>]`, if set (see the module docs).
pub fn timed_from_env() -> Option<TimedParams> {
    let value = std::env::var("SMTH_TIMED").ok()?;
    let mut parts = value.split(',');
    let ms: f64 = parts.next()?.trim().parse().ok()?;
    let easing = match parts.next() {
        None => EasingPreset::Emphasized,
        Some(name) => {
            let name = name.trim().to_lowercase();
            let found = EasingPreset::ALL.into_iter().find(|p| p.label().to_lowercase().replace(' ', "-") == name);
            match found {
                Some(p) => p,
                None => {
                    eprintln!("SMTH_TIMED: no easing called {name:?}; using emphasized");
                    EasingPreset::Emphasized
                }
            }
        }
    };
    Some(TimedParams::new(ms / 1000.0, easing.easing()?))
}

/// `SMTH_RASTER_CACHE=0`: with software rendering, draw moving children live every frame
/// instead of from an image of their drawing. `SMTH_SCALED_CACHE=0`: draw children scaled
/// while they move live every frame. `SMTH_SCALED_SHADOWS=0`: with Cairo, draw their
/// blurred shadows live (not from images). `SMTH_KEPT_SHADOWS=0`: with Cairo, blur a
/// container transform's own shadow again in every frame. `SMTH_OCCLUSION=0`: draw the
/// whole page under a whole-page container transform's scrim, also under its box;
/// `SMTH_OCCLUSION_CHECK=1`: render each frame where some of it is left out both ways
/// and count the bytes that differ ([`occlusion_line`]).
pub fn raster_cache_from_env() {
    if std::env::var("SMTH_RASTER_CACHE").is_ok_and(|v| v == "0") {
        gtk_smth::__private::set_raster_cache(false);
    }
    if std::env::var("SMTH_SCALED_CACHE").is_ok_and(|v| v == "0") {
        gtk_smth::__private::set_scaled_cache(false);
    }
    if std::env::var("SMTH_SCALED_SHADOWS").is_ok_and(|v| v == "0") {
        gtk_smth::__private::set_scaled_shadows(false);
    }
    if std::env::var("SMTH_KEPT_SHADOWS").is_ok_and(|v| v == "0") {
        gtk_smth::__private::set_kept_box_shadows(false);
    }
    if std::env::var("SMTH_OCCLUSION").is_ok_and(|v| v == "0") {
        gtk_smth::__private::set_occlusion(false);
    }
    if std::env::var("SMTH_OCCLUSION_CHECK").is_ok_and(|v| v == "1") {
        gtk_smth::__private::set_occlusion_check(true);
    }
}

/// How much of the page under a whole-page container transform's scrim was left out
/// because the box covers it (`SMTH_OCCLUSION=0` turns that off). `None` when nothing
/// was.
pub fn occlusion_line() -> Option<String> {
    let (frames, nodes) = gtk_smth::__private::occlusion_counts();
    let (checked, differed, most) = gtk_smth::__private::occlusion_check_counts();
    let check = if checked > 0 { format!("; checked {checked} frames, {differed} differed (at most {most} bytes)") } else { String::new() };
    let boxes = gtk_smth::__private::occlusion_box_counts();
    let boxes = if boxes > 0 { format!(" ({boxes} times in the box itself, under its upper end)") } else { String::new() };
    (frames > 0).then(|| format!("page under the box: {nodes} nodes left out in {frames} frames{boxes}{check}"))
}

/// With the Cairo renderer, how a container transform's own shadow (the full look) was
/// drawn: from references kept from frame to frame, how many of those were rendered,
/// and how often it was blurred again in its frame because one wasn't there yet. `None`
/// when no shadow was drawn either way.
pub fn kept_shadows_line() -> Option<String> {
    let (rendered, kept, waited, us) = gtk_smth::__private::kept_box_shadows();
    (rendered + kept + waited > 0).then(|| format!("box shadows: {kept} drawn from kept references, {waited} blurred in their frame while references were rendered ({rendered} rendered between frames, {:.1} ms)", us as f64 / 1000.0))
}

/// How long the first frame of each animation takes (0: as long as it takes).
#[derive(Default)]
pub struct SlowStart {
    ms: Cell<u64>,
}

impl SlowStart {
    /// From `SMTH_SLOW_FIRST_FRAME` (and `SMTH_PACING_GUARD=0` turns the guard off).
    pub fn from_env() -> Rc<Self> {
        if std::env::var("SMTH_PACING_GUARD").is_ok_and(|v| v == "0") {
            gtk_smth::__private::set_frame_pacing_guard(false);
        }
        let ms = std::env::var("SMTH_SLOW_FIRST_FRAME").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        Rc::new(Self { ms: Cell::new(ms) })
    }

    pub fn set_ms(&self, ms: u64) {
        self.ms.set(ms);
    }

    pub fn ms(&self) -> u64 {
        self.ms.get()
    }

    /// Sleep now if on (call it where the first frame of an animation is drawn).
    pub fn stall(&self) {
        let ms = self.ms.get();
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }

    /// Watch `widget`'s frame clock (once it is realized): after painting the first frame
    /// in which `is_animating` turned true, stall.
    pub fn watch(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>, is_animating: impl Fn() -> bool + 'static) {
        let this = self.clone();
        let is_animating = Rc::new(is_animating);
        let connect = move |widget: &gtk::Widget| {
            let Some(clock) = widget.frame_clock() else { return };
            let (this, is_animating) = (this.clone(), is_animating.clone());
            let was = Cell::new(false);
            clock.connect_after_paint(move |_| {
                let now = is_animating();
                if now && !was.get() {
                    this.stall();
                }
                was.set(now);
            });
        };
        let widget = widget.as_ref();
        if widget.is_realized() {
            connect(widget);
        } else {
            let done = Cell::new(false);
            widget.connect_realize(move |w| {
                if !done.replace(true) {
                    connect(w);
                }
            });
        }
    }
}

/// `SMTH_SOFTWARE_EFFECTS=light` (or `full`, the default): how `layer` draws the
/// container transform's scrim and shadow when it is rendered in software
/// ([`gtk_smth::TransitionLayer::set_software_effects`]).
pub fn software_effects_from_env(layer: &gtk_smth::TransitionLayer) {
    match std::env::var("SMTH_SOFTWARE_EFFECTS").as_deref() {
        Ok("light") => layer.set_software_effects(gtk_smth::SharedEffects::Light),
        Ok("full") | Err(_) => layer.set_software_effects(gtk_smth::SharedEffects::Full),
        Ok(other) => eprintln!("SMTH_SOFTWARE_EFFECTS: {other}? (light or full)"),
    }
}
