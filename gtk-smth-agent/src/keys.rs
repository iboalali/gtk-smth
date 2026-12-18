//! Keys pressed by the agent: what a key press would run, found without an event.
//!
//! GTK 4 doesn't let an app make a key event, so a key is carried out the way GTK's own
//! propagation would reach a shortcut for it: the shortcut controllers along the focus
//! chain (the widget classes' key bindings are among them), in GTK's order: the capture
//! phase from the window down to the focus widget, then the target and bubble phases
//! back up, with the shortcuts of `managed` and `global` scope at the window (or the
//! popover) that manages them. The first shortcut whose trigger matches the key and
//! whose action runs (`gtk_shortcut_action_activate`) takes it, as in
//! `gtk_shortcut_controller_run_controllers`. Key controllers (`GtkEventControllerKey`)
//! and input methods can't be reached without a real event: a key only they would take
//! (a letter typed into a text box) is `needs-real-input`.

use gtk::{gdk, prelude::*};

/// The modifiers a shortcut is matched on.
fn mask() -> gdk::ModifierType {
    gdk::ModifierType::SHIFT_MASK
        | gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SUPER_MASK
        | gdk::ModifierType::HYPER_MASK
        | gdk::ModifierType::META_MASK
}

/// One key: a key value and the modifiers held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub keyval: gdk::Key,
    pub modifiers: gdk::ModifierType,
}

impl Key {
    /// `"Escape"`, `"ctrl+a"`, `"shift+Tab"`, `"ctrl+shift+Page_Down"`, `"alt+1"`, or
    /// GTK's own form (`"<Control>a"`). Modifiers: `ctrl`/`control`/`primary`, `shift`,
    /// `alt`, `super`, `hyper`, `meta`; key names are GDK's (`Return`, `space`, `Left`,
    /// `Page_Up`, `F5`, a letter).
    pub fn parse(text: &str) -> Result<Key, String> {
        let t = text.trim();
        if t.starts_with('<') {
            return gtk::accelerator_parse(t)
                .map(|(keyval, modifiers)| Key { keyval, modifiers })
                .ok_or_else(|| format!("{t:?} isn't a key GTK knows"));
        }
        let mut modifiers = gdk::ModifierType::empty();
        let parts: Vec<&str> = t.split('+').collect();
        // ("ctrl++" or "+" is the plus key.)
        let (mods, name) = match parts.as_slice() {
            [.., "", ""] => (&parts[..parts.len() - 2], "plus"),
            [rest @ .., last] => (rest, *last),
            [] => return Err("no key".into()),
        };
        for m in mods {
            modifiers |= match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "primary" => gdk::ModifierType::CONTROL_MASK,
                "shift" => gdk::ModifierType::SHIFT_MASK,
                "alt" => gdk::ModifierType::ALT_MASK,
                "super" => gdk::ModifierType::SUPER_MASK,
                "hyper" => gdk::ModifierType::HYPER_MASK,
                "meta" => gdk::ModifierType::META_MASK,
                other => return Err(format!("unknown modifier {other:?} in {t:?}")),
            };
        }
        let keyval = gdk::Key::from_name(name)
            .or_else(|| {
                // (`enter`, `esc`, `escape`: a few names in any case.)
                let lower = name.to_ascii_lowercase();
                let fixed = match lower.as_str() {
                    "enter" | "return" => "Return",
                    "esc" | "escape" => "Escape",
                    "tab" => "Tab",
                    "space" => "space",
                    "backspace" => "BackSpace",
                    "delete" | "del" => "Delete",
                    "home" => "Home",
                    "end" => "End",
                    "pageup" | "page_up" => "Page_Up",
                    "pagedown" | "page_down" => "Page_Down",
                    "up" => "Up",
                    "down" => "Down",
                    "left" => "Left",
                    "right" => "Right",
                    _ => return None,
                };
                gdk::Key::from_name(fixed)
            })
            .filter(|k| *k != gdk::Key::VoidSymbol)
            .ok_or_else(|| format!("{name:?} isn't a key name GDK knows (in {t:?})"))?;
        Ok(Key { keyval, modifiers })
    }

    /// The key as GTK writes it (`<Control>a`).
    pub fn label(&self) -> String {
        gtk::accelerator_name(self.keyval, self.modifiers).to_string()
    }

    fn same_keyval(a: gdk::Key, b: gdk::Key) -> bool {
        let tab = |k: gdk::Key| {
            if k == gdk::Key::ISO_Left_Tab {
                gdk::Key::Tab
            } else {
                k.to_lower()
            }
        };
        tab(a) == tab(b)
    }

    /// Whether `trigger` takes this key (`gdk_key_event_matches`, for a key made of a
    /// key value and modifiers; a mnemonic with the controller's mnemonic modifiers).
    pub fn matches(&self, trigger: &gtk::ShortcutTrigger, mnemonic: gdk::ModifierType) -> bool {
        let mods = self.modifiers & mask();
        if let Some(t) = trigger.downcast_ref::<gtk::KeyvalTrigger>() {
            let mut want = t.modifiers() & mask();
            let mut have = mods;
            // (A trigger on an upper-case letter or `ISO_Left_Tab` has Shift in its key.)
            if t.keyval() != t.keyval().to_lower() || t.keyval() == gdk::Key::ISO_Left_Tab {
                want |= gdk::ModifierType::SHIFT_MASK;
            }
            if self.keyval != self.keyval.to_lower() || self.keyval == gdk::Key::ISO_Left_Tab {
                have |= gdk::ModifierType::SHIFT_MASK;
            }
            return Self::same_keyval(t.keyval(), self.keyval) && want == have;
        }
        if let Some(t) = trigger.downcast_ref::<gtk::MnemonicTrigger>() {
            return mods == mnemonic & mask() && Self::same_keyval(t.keyval(), self.keyval);
        }
        if let Some(t) = trigger.downcast_ref::<gtk::AlternativeTrigger>() {
            return self.matches(&t.first(), mnemonic) || self.matches(&t.second(), mnemonic);
        }
        false
    }
}

/// What a key press reached.
pub enum Pressed {
    /// A shortcut took it: its controller's widget, what it showed as, and the app's own
    /// key controllers it went past on the way, which a real key meets first and might
    /// stop at (GTK's and libadwaita's own let such keys through).
    Shortcut {
        widget: gtk::Widget,
        trigger: String,
        action: String,
        passed: Vec<Passed>,
    },
    /// No shortcut, but key controllers on the way: only a real key reaches them.
    KeyControllers(usize),
    /// Nothing on the way takes this key (a real one would do nothing either).
    Nothing,
}

/// The managers of shortcuts (a window, a popover: `GtkShortcutManager`) and the
/// controllers of `managed` (their nearest manager) and `global` (the root) scope.
struct NonLocal {
    /// (manager, controller) for managed ones; the root for global ones.
    by_manager: Vec<(gtk::Widget, gtk::ShortcutController)>,
}

fn controllers(w: &gtk::Widget) -> Vec<gtk::EventController> {
    let list = w.observe_controllers();
    (0..list.n_items())
        .filter_map(|k| list.item(k).and_downcast::<gtk::EventController>())
        .collect()
}

/// GTK's own controllers on a manager that run the managed and global shortcuts: they
/// are taken from where they come from instead.
fn is_manager_controller(c: &gtk::EventController) -> bool {
    c.name()
        .is_some_and(|n| n.starts_with("gtk-shortcut-manager-"))
}

fn non_local(root: &gtk::Widget) -> NonLocal {
    let mut by_manager = Vec::new();
    fn go(
        w: &gtk::Widget,
        root: &gtk::Widget,
        out: &mut Vec<(gtk::Widget, gtk::ShortcutController)>,
    ) {
        if !w.is_mapped() {
            return;
        }
        for c in controllers(w) {
            let Some(sc) = c.downcast_ref::<gtk::ShortcutController>() else {
                continue;
            };
            if is_manager_controller(&c) {
                continue;
            }
            let manager = match sc.scope() {
                gtk::ShortcutScope::Managed => {
                    let mut m = w.parent();
                    while let Some(p) = &m {
                        if p.is::<gtk::ShortcutManager>() {
                            break;
                        }
                        m = p.parent();
                    }
                    m.unwrap_or_else(|| root.clone())
                }
                gtk::ShortcutScope::Global => root.clone(),
                _ => continue,
            };
            out.push((manager, sc.clone()));
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            go(&child, root, out);
            c = child.next_sibling();
        }
    }
    go(root, root, &mut by_manager);
    NonLocal { by_manager }
}

/// Runs the first shortcut of `controller` that takes `key` (all its matches in turn
/// until one's action runs, as GTK does; `exclusive` when there is one).
fn run(key: &Key, controller: &gtk::ShortcutController) -> Option<(gtk::Widget, String, String)> {
    let widget = controller.widget()?;
    if !widget.is_sensitive() || !widget.is_mapped() {
        return None;
    }
    let mnemonic = controller.mnemonics_modifiers();
    let model = controller.upcast_ref::<gtk::gio::ListModel>();
    let matching: Vec<gtk::Shortcut> = (0..model.n_items())
        .filter_map(|k| model.item(k).and_downcast::<gtk::Shortcut>())
        .filter(|s| s.trigger().is_some_and(|t| key.matches(&t, mnemonic)))
        .collect();
    let flags = if matching.len() == 1 {
        gtk::ShortcutActionFlags::EXCLUSIVE
    } else {
        gtk::ShortcutActionFlags::empty()
    };
    for s in matching {
        let Some(action) = s.action() else { continue };
        if action.activate(flags, &widget, s.arguments().as_ref()) {
            let trigger = s
                .trigger()
                .map(|t| t.to_str().to_string())
                .unwrap_or_default();
            return Some((widget, trigger, action.to_str().to_string()));
        }
    }
    None
}

fn is_key_controller(c: &gtk::EventController) -> bool {
    c.is::<gtk::EventControllerKey>() || c.is::<gtk::EventControllerLegacy>()
}

/// A key controller of the app's own that a real key would have met before the
/// shortcut that took it.
pub struct Passed {
    pub widget: gtk::Widget,
    pub phase: gtk::PropagationPhase,
}

impl Passed {
    pub fn describe(&self) -> String {
        format!(
            "[{}] {} ({})",
            crate::ids::id_of(&self.widget),
            self.widget.type_().name(),
            match self.phase {
                gtk::PropagationPhase::Capture => "capture",
                gtk::PropagationPhase::Target => "target",
                _ => "bubble",
            }
        )
    }
}

thread_local! {
    /// How many key controllers a new widget of each stock type has (its toolkit's own).
    static STOCK_KEYS: std::cell::RefCell<std::collections::HashMap<gtk::glib::Type, usize>> =
        Default::default();
}

/// How many of `w`'s first key controllers are its toolkit's own: as many as a new
/// widget of its nearest GTK or libadwaita type has (they are added when a widget is
/// made, before an app can add any; an app's subclass counts as the type it derives
/// from). Counted once per type, on a widget made and dropped for it.
fn stock_key_controllers(w: &gtk::Widget) -> usize {
    use gtk::glib;
    let mut t = w.type_();
    while !(t.name().starts_with("Gtk") || t.name().starts_with("Adw")) {
        match t.parent() {
            Some(p) => t = p,
            None => return 0,
        }
    }
    if let Some(n) = STOCK_KEYS.with_borrow(|m| m.get(&t).copied()) {
        return n;
    }
    // SAFETY: a valid type id.
    let is_abstract = unsafe {
        glib::gobject_ffi::g_type_test_flags(
            glib::translate::IntoGlib::into_glib(t),
            glib::gobject_ffi::G_TYPE_FLAG_ABSTRACT,
        ) != glib::ffi::GFALSE
    };
    let n = if is_abstract || !t.is_a(gtk::Widget::static_type()) {
        0
    } else {
        let fresh = glib::Object::with_type(t);
        let fresh = fresh.downcast::<gtk::Widget>().expect("a widget type");
        let n = controllers(&fresh)
            .iter()
            .filter(|c| is_key_controller(c))
            .count();
        if let Some(win) = fresh.downcast_ref::<gtk::Window>() {
            win.destroy();
        }
        n
    };
    STOCK_KEYS.with_borrow_mut(|m| m.insert(t, n));
    n
}

/// Whether `c`, a key controller of `w`, is one the app added (not its toolkit's own:
/// one GTK names `gtk-…`, or within the number a new widget of its type has).
fn is_apps(w: &gtk::Widget, c: &gtk::EventController) -> bool {
    if c.name()
        .is_some_and(|n| n.starts_with("gtk-") || n.starts_with("adw-"))
    {
        return false;
    }
    let own = controllers(w)
        .iter()
        .filter(|x| is_key_controller(x))
        .position(|x| x == c)
        .unwrap_or(0);
    own >= stock_key_controllers(w)
}

/// Presses `key` with `focus` as the focus widget of `root` (a window; `focus` the
/// window itself when nothing has the focus).
pub fn press(key: &Key, root: &gtk::Widget, focus: &gtk::Widget) -> Pressed {
    let mut chain = vec![focus.clone()];
    let mut w = focus.parent();
    while let Some(p) = w {
        chain.push(p.clone());
        if &p == root {
            break;
        }
        w = p.parent();
    }
    let others = non_local(root);
    let managed_at = |manager: &gtk::Widget, phase: gtk::PropagationPhase| {
        others
            .by_manager
            .iter()
            .filter(move |(m, c)| m == manager && c.propagation_phase() == phase)
            .map(|(_, c)| c.clone())
            .collect::<Vec<_>>()
    };
    let mut passed = 0;
    let mut apps: Vec<Passed> = Vec::new();
    let found = |c: &gtk::ShortcutController, apps: &mut Vec<Passed>| {
        run(key, c).map(|(widget, trigger, action)| Pressed::Shortcut {
            widget,
            trigger,
            action,
            passed: std::mem::take(apps),
        })
    };
    // Capture: from the root down to the focus widget.
    for w in chain.iter().rev() {
        if !w.is_sensitive() {
            continue;
        }
        for c in controllers(w) {
            if c.propagation_phase() != gtk::PropagationPhase::Capture || is_manager_controller(&c)
            {
                continue;
            }
            if let Some(sc) = c.downcast_ref::<gtk::ShortcutController>() {
                if sc.scope() == gtk::ShortcutScope::Local
                    && let Some(p) = found(sc, &mut apps)
                {
                    return p;
                }
            } else if is_key_controller(&c) {
                passed += 1;
                if is_apps(w, &c) {
                    apps.push(Passed {
                        widget: w.clone(),
                        phase: c.propagation_phase(),
                    });
                }
            }
        }
        for sc in managed_at(w, gtk::PropagationPhase::Capture) {
            if let Some(p) = found(&sc, &mut apps) {
                return p;
            }
        }
    }
    // Target and bubble: from the focus widget up.
    for (k, w) in chain.iter().enumerate() {
        if !w.is_sensitive() {
            continue;
        }
        for c in controllers(w) {
            let phase = c.propagation_phase();
            let runs = phase == gtk::PropagationPhase::Bubble
                || (k == 0 && phase == gtk::PropagationPhase::Target);
            if !runs || is_manager_controller(&c) {
                continue;
            }
            if let Some(sc) = c.downcast_ref::<gtk::ShortcutController>() {
                if sc.scope() == gtk::ShortcutScope::Local
                    && let Some(p) = found(sc, &mut apps)
                {
                    return p;
                }
            } else if is_key_controller(&c) {
                passed += 1;
                if is_apps(w, &c) {
                    apps.push(Passed {
                        widget: w.clone(),
                        phase: c.propagation_phase(),
                    });
                }
            }
        }
        for sc in managed_at(w, gtk::PropagationPhase::Bubble) {
            if let Some(p) = found(&sc, &mut apps) {
                return p;
            }
        }
    }
    if passed > 0 {
        Pressed::KeyControllers(passed)
    } else {
        Pressed::Nothing
    }
}

/// The shortcuts of `w`'s own controllers (its class's key bindings among them), as
/// `trigger → action` (at most `max`), and how many there are in all.
pub fn shortcuts_of(w: &gtk::Widget, max: usize) -> (Vec<String>, usize) {
    let mut out = Vec::new();
    let mut n = 0;
    for c in controllers(w) {
        let Some(sc) = c.downcast_ref::<gtk::ShortcutController>() else {
            continue;
        };
        if is_manager_controller(&c) {
            continue;
        }
        let model = sc.upcast_ref::<gtk::gio::ListModel>();
        for k in 0..model.n_items() {
            let Some(s) = model.item(k).and_downcast::<gtk::Shortcut>() else {
                continue;
            };
            let (Some(t), Some(a)) = (s.trigger(), s.action()) else {
                continue;
            };
            if t.is::<gtk::NeverTrigger>() {
                continue;
            }
            n += 1;
            if out.len() < max {
                let scope = match sc.scope() {
                    gtk::ShortcutScope::Managed => " (managed)",
                    gtk::ShortcutScope::Global => " (global)",
                    _ => "",
                };
                let args = s.arguments().map(|v| format!(" {v}")).unwrap_or_default();
                out.push(format!("{} → {}{args}{scope}", t.to_str(), a.to_str()));
            }
        }
    }
    (out, n)
}

/// Whether `w` has a gesture of its own (a click or drag only a real pointer reaches).
pub fn has_gesture(w: &gtk::Widget) -> bool {
    controllers(w).iter().any(|c| c.is::<gtk::Gesture>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let k = Key::parse("ctrl+a").unwrap();
        assert_eq!(k.keyval, gdk::Key::a);
        assert_eq!(k.modifiers, gdk::ModifierType::CONTROL_MASK);
        let k = Key::parse("shift+Tab").unwrap();
        assert_eq!(k.keyval, gdk::Key::Tab);
        assert_eq!(k.modifiers, gdk::ModifierType::SHIFT_MASK);
        assert_eq!(Key::parse("Escape").unwrap().keyval, gdk::Key::Escape);
        assert_eq!(Key::parse("enter").unwrap().keyval, gdk::Key::Return);
        assert_eq!(Key::parse("ctrl++").unwrap().keyval, gdk::Key::plus);
        assert_eq!(
            Key::parse("ctrl+shift+Page_Down").unwrap().modifiers,
            gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK
        );
        assert!(Key::parse("ctrl+nokey").is_err());
        assert!(Key::parse("hold+a").is_err());
    }
}
