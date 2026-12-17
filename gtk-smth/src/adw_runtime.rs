//! What the library knows of libadwaita without linking it: types by name (or by their
//! `get_type` function, found in the process), and a few public functions looked up the
//! same way. An app that doesn't use libadwaita finds none of them, and what needs them
//! does nothing.

use gtk::{glib, prelude::*};

use crate::layout_manager::Rect;

/// A function of the libraries loaded in the process, by its name (ending in a nul).
#[cfg(target_os = "linux")]
pub(crate) fn lookup(name: &str) -> Option<*mut std::ffi::c_void> {
    debug_assert!(name.ends_with('\0'));
    unsafe extern "C" {
        fn dlsym(handle: *mut std::ffi::c_void, symbol: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    }
    // SAFETY: `RTLD_DEFAULT` (a null handle on Linux) and a nul-terminated name.
    let f = unsafe { dlsym(std::ptr::null_mut(), name.as_ptr().cast()) };
    (!f.is_null()).then_some(f)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn lookup(_name: &str) -> Option<*mut std::ffi::c_void> {
    None
}

/// A type by its name, if it is registered.
pub(crate) fn type_named(name: &str) -> Option<glib::Type> {
    glib::Type::from_name(name)
}

/// A libadwaita type by its name, registered first through its `get_type` function if
/// the library is loaded but hasn't made the type yet (`getter` ends in a nul).
pub(crate) fn adw_type(name: &str, getter: &str) -> Option<glib::Type> {
    if let Some(t) = type_named(name) {
        return Some(t);
    }
    type GetType = unsafe extern "C" fn() -> glib::ffi::GType;
    let f = lookup(getter)?;
    // SAFETY: a libadwaita `*_get_type` function: no arguments, returns a GType.
    let t = unsafe { std::mem::transmute::<*mut std::ffi::c_void, GetType>(f)() };
    // SAFETY: a GType the type system gave.
    let t: glib::Type = unsafe { glib::translate::from_glib(t) };
    (t.is_valid() && t.name() == name).then_some(t)
}

/// The `AdwDialog` (or a subclass: `AdwAlertDialog`, …) `widget` is in, if any.
pub(crate) fn dialog_of(widget: &gtk::Widget) -> Option<gtk::Widget> {
    widget.ancestor(type_named("AdwDialog")?)
}

/// How a dialog is shown: floating in the middle of the window, or as a sheet at its
/// bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SheetKind {
    Floating,
    Bottom,
}

/// The sheet `widget` is shown in, in its dialog, and of which kind.
pub(crate) fn sheet_of(widget: &gtk::Widget, dialog: &gtk::Widget) -> Option<(gtk::Widget, SheetKind)> {
    let mut at = widget.parent();
    while let Some(w) = at {
        if &w == dialog {
            return None;
        }
        let name = w.type_().name();
        if name == "AdwFloatingSheet" {
            return Some((w, SheetKind::Floating));
        }
        if type_named("AdwBottomSheet").is_some_and(|t| w.type_().is_a(t)) {
            return Some((w, SheetKind::Bottom));
        }
        at = w.parent();
    }
    None
}

/// The sheet's own child that holds the dialog (CSS name `sheet`).
pub(crate) fn sheet_bin(sheet: &gtk::Widget) -> Option<gtk::Widget> {
    let mut child = sheet.first_child();
    while let Some(c) = child {
        if c.css_name() == "sheet" {
            return Some(c);
        }
        child = c.next_sibling();
    }
    None
}

/// libadwaita's floating sheet scales the dialog from this size to its own as it opens
/// (`MIN_SCALE` in `adw-floating-sheet.c`).
const FLOATING_MIN_SCALE: f64 = 0.8;

/// How far open the sheet is: 0 closed, 1 open, beyond 1 while its spring overshoots.
///
/// libadwaita keeps this to itself; what shows it:
/// - a floating sheet makes the dialog as opaque as it is open (up to 1) and scales it
///   from 0.8 to 1 with it (an allocation transform; not with reduced motion, which only
///   fades it);
/// - a bottom sheet is an `AdwSwipeable`, whose progress is public
///   (`adw_swipeable_get_progress`); without that function, its dimming is as opaque as
///   it is open.
pub(crate) fn openness(sheet: &gtk::Widget, kind: SheetKind) -> f64 {
    let Some(bin) = sheet_bin(sheet) else { return 0.0 };
    if !bin.is_child_visible() || !sheet.is_mapped() {
        return 0.0;
    }
    match kind {
        SheetKind::Floating => {
            // (The scale where there is one: GTK keeps a widget's opacity in 8 bits. A
            // sheet the layer hides has no opacity of libadwaita's to read: unscaled at
            // full motion, it is open.)
            let faded = if is_hidden(sheet) { 1.0 } else { bin.opacity() };
            match bin.compute_bounds(sheet) {
                Some(b) if bin.width() > 0 && ((b.width() as f64 / bin.width() as f64) - 1.0).abs() > 1e-6 => {
                    ((b.width() as f64 / bin.width() as f64) - FLOATING_MIN_SCALE) / (1.0 - FLOATING_MIN_SCALE)
                }
                _ => faded,
            }
        }
        SheetKind::Bottom => {
            type Progress = unsafe extern "C" fn(*mut glib::gobject_ffi::GObject) -> f64;
            static PROGRESS: std::sync::OnceLock<Option<Progress>> = std::sync::OnceLock::new();
            let progress = PROGRESS.get_or_init(|| {
                lookup("adw_swipeable_get_progress\0")
                    // SAFETY: libadwaita's function of this signature (`adw-swipeable.h`).
                    .map(|f| unsafe { std::mem::transmute::<*mut std::ffi::c_void, Progress>(f) })
            });
            match progress {
                // SAFETY: a live `AdwBottomSheet`, which implements `AdwSwipeable`.
                Some(progress) => unsafe { progress(glib::translate::ToGlibPtr::to_glib_none(sheet.upcast_ref::<glib::Object>()).0) },
                None => {
                    let mut child = sheet.first_child();
                    while let Some(c) = child {
                        if c.css_name() == "dimming" {
                            return c.opacity();
                        }
                        child = c.next_sibling();
                    }
                    1.0
                }
            }
        }
    }
}

/// Whether the sheet is open, or opening (its `open` property).
pub(crate) fn is_open(sheet: &gtk::Widget) -> bool {
    sheet.find_property("open").is_some() && sheet.property::<bool>("open")
}

/// How a sheet draws its dialog now against where the dialog rests once the sheet is
/// open and still: the floating sheet scales it about the sheet's middle, the bottom
/// sheet slides it up from the window's bottom edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SheetMotion {
    scale: f64,
    about: (f64, f64),
    dy: f64,
}

impl SheetMotion {
    /// Where a box the sheet draws at `r` (the sheet's coordinates) is at rest.
    pub(crate) fn rest(&self, r: Rect) -> Rect {
        let (cx, cy) = self.about;
        Rect::new(cx + (r.x - cx) / self.scale, cy + (r.y - cy) / self.scale + self.dy, r.w / self.scale, r.h / self.scale)
    }
}

/// How `sheet` draws its dialog now (see [`SheetMotion`]), if that can be told:
/// - a floating sheet scales the dialog's sheet about its own middle
///   (`adw_floating_sheet_size_allocate`), so the scale is the sheet's drawn width
///   against its own;
/// - a bottom sheet slides it up to the window's bottom edge
///   (`adw_bottom_sheet_size_allocate`), and beyond open its spring stretches it taller
///   (its content laid out taller): then it rests `rest_height` tall, the height it had
///   when it was last at most open, and while it is stretched by half a pixel or more
///   where its content rests can't be told.
pub(crate) fn sheet_motion(sheet: &gtk::Widget, kind: SheetKind, rest_height: &std::cell::Cell<Option<f64>>) -> Option<SheetMotion> {
    let bin = sheet_bin(sheet).filter(|b| b.is_child_visible() && b.width() > 0 && b.height() > 0)?;
    let b = bin.compute_bounds(sheet)?;
    match kind {
        SheetKind::Floating => {
            let scale = b.width() as f64 / bin.width() as f64;
            (scale > 0.0).then_some(SheetMotion { scale, about: (sheet.width() as f64 / 2.0, sheet.height() as f64 / 2.0), dy: 0.0 })
        }
        SheetKind::Bottom => {
            let height = bin.height() as f64;
            if openness(sheet, kind) <= 1.0 {
                rest_height.set(Some(height));
            } else if rest_height.get().is_none_or(|h| (height - h).abs() >= 0.5) {
                return None;
            }
            Some(SheetMotion { scale: 1.0, about: (0.0, 0.0), dy: (sheet.height() as f64 - height) - b.y() as f64 })
        }
    }
}

/// Whether `sheet` draws its dialog where it rests (`motion`, see [`sheet_motion`]),
/// within half a device pixel (`device`: device pixels per unit).
pub(crate) fn drawn_at_rest(sheet: &gtk::Widget, motion: Option<SheetMotion>, device: f64) -> bool {
    let (Some(motion), Some(b)) = (motion, sheet_bin(sheet).and_then(|bin| bin.compute_bounds(sheet))) else { return false };
    let drawn = Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64);
    let rest = motion.rest(drawn);
    [rest.x - drawn.x, rest.y - drawn.y, rest.w - drawn.w, rest.h - drawn.h].iter().all(|d| d.abs() * device < 0.5)
}

/// The qdata key on a sheet the layer hides: its own opacity of libadwaita's when it was
/// hidden.
const HIDDEN_KEY: &str = "smth-sheet-hidden";

/// Whether the layer hides `sheet` (see [`hide_sheet`]).
pub(crate) fn is_hidden(sheet: &gtk::Widget) -> bool {
    // SAFETY: only `hide_sheet` sets this key, always to an `f64`.
    unsafe { sheet.data::<f64>(HIDDEN_KEY).is_some() }
}

/// Hide `sheet`'s dialog, with the sheet's own background, outline and shadow (not its
/// dimming), or show it again as libadwaita has it (`hide`: false). Called in every
/// frame while it is hidden, from the layer's snapshot, before the dialogs are drawn:
/// a floating sheet's spring sets the sheet's opacity in every frame it moves, in the
/// frame's update, and the snapshot that follows draws what is set here. Shown again,
/// a floating sheet has the opacity its spring last set, which is how far open it is
/// (up to 1; 0 once closed); a bottom sheet (whose opacity libadwaita sets only at
/// reduced motion) the one it had.
pub(crate) fn hide_sheet(sheet: &gtk::Widget, kind: SheetKind, hide: bool) {
    let Some(bin) = sheet_bin(sheet) else { return };
    if hide {
        if !is_hidden(sheet) {
            // SAFETY: the key holds an `f64` (see `is_hidden`).
            unsafe { sheet.set_data(HIDDEN_KEY, bin.opacity()) };
        }
        bin.set_opacity(0.0);
        return;
    }
    if !is_hidden(sheet) {
        return;
    }
    // (How far open it is, read while it is still marked hidden.)
    let open = openness(sheet, kind).clamp(0.0, 1.0);
    // SAFETY: the key holds an `f64` (see `is_hidden`).
    let before = unsafe { sheet.steal_data::<f64>(HIDDEN_KEY) }.unwrap_or(1.0);
    bin.set_opacity(match kind {
        SheetKind::Floating => open,
        SheetKind::Bottom => before,
    });
}
