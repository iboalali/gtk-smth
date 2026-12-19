//! The walk: a window's widgets as nodes with their role, name, states, values and box,
//! pruned for reading, with what gtk-smth is moving.

use std::collections::HashMap;

use gtk::{glib, graphene, prelude::*};
use gtk_smth::introspect::{self, Motion, MotionKind, WidgetFacts};

use crate::a11y;
use crate::ids::id_of;

/// What to keep.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Every mapped widget, none left out.
    pub all: bool,
    /// Nodes outside the window or their scrolled view, marked `offscreen`.
    pub offscreen: bool,
    /// Levels below the window (`None`: all).
    pub depth: Option<usize>,
    /// Nodes no input reaches now (behind a modal dialog, under a modal window, outside
    /// an open popover), marked `inert`; left out without it.
    pub inert: bool,
}

/// One node of the tree.
pub struct Node {
    pub id: u64,
    pub object: glib::Object,
    pub widget: Option<gtk::Widget>,
    pub role: String,
    pub name: String,
    /// Where the name came from: `labelled-by`, `label`, `content`, `tooltip`, `title`
    /// (a window), or empty.
    pub name_from: &'static str,
    /// x, y, width, height in window logical pixels.
    pub rect: [f64; 4],
    pub states: Vec<&'static str>,
    pub values: Vec<(&'static str, String)>,
    /// Index into the snapshot's motions.
    pub motion: Option<usize>,
    pub children: Vec<Node>,
    /// Children left out below `depth`.
    pub cut: usize,
}

/// A window read once.
pub struct Snapshot {
    pub root: Node,
    pub scale: f64,
    pub motions: Vec<Motion>,
    /// Whether each motion is shown on its node's line (else under `moving:`).
    pub inline: Vec<bool>,
    /// Ids of the nodes shown, by object address: what flights and free animations name.
    pub shown: HashMap<usize, u64>,
    pub settle: crate::settle::State,
    /// What blocks input to part of the window, if anything.
    pub modality: Modality,
    /// Inert nodes left out (without `inert`).
    pub inert_left_out: usize,
    /// How long the walk took (ms).
    pub ms: f64,
}

/// What blocks input to part of a window now: a modal window over it, an open popover
/// that closes on a click outside (`autohide`: GTK's modal popover, which takes the
/// keyboard and a click outside only closes it), or the widgets a toolkit put out of
/// both the pointer's and the keyboard's reach (`can-target` and `can-focus` both off on
/// them or above them, within their surface: what libadwaita does to the content under
/// an open `AdwDialog`, and to a dialog under another).
pub struct Modality {
    /// A modal window over this one (transient for it): the whole window is inert.
    pub window: Option<gtk::Window>,
    /// The topmost open autohide popover: what is outside it (but the widgets it sits
    /// in) is inert.
    pub popover: Option<gtk::Popover>,
    /// The popover and the widgets it sits in, by address.
    popover_path: std::collections::HashSet<usize>,
    /// The topmost open dialog that isn't inert itself (an `AdwDialog`), named in the
    /// tree's header.
    pub dialog: Option<gtk::Widget>,
}

impl Modality {
    /// What blocks input in `window` now.
    pub fn of(window: &gtk::Window) -> Modality {
        let modal = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Window>().ok())
            .filter(|w| w != window && w.is_mapped() && w.is_modal())
            .find(|w| {
                let mut t = w.transient_for();
                let mut steps = 0;
                while let Some(p) = t {
                    if &p == window {
                        return true;
                    }
                    steps += 1;
                    if steps > 16 {
                        break;
                    }
                    t = p.transient_for();
                }
                false
            });
        // The topmost open autohide popover: the last one in drawing order (a submenu's
        // after its menu's).
        let mut popover = None;
        fn popovers(w: &gtk::Widget, out: &mut Option<gtk::Popover>) {
            let mut c = w.first_child();
            while let Some(child) = c {
                c = child.next_sibling();
                if !child.is_mapped() {
                    continue;
                }
                if let Some(p) = child.downcast_ref::<gtk::Popover>()
                    && p.is_visible()
                    && p.is_autohide()
                {
                    *out = Some(p.clone());
                }
                popovers(&child, out);
            }
        }
        popovers(window.upcast_ref(), &mut popover);
        let mut popover_path = std::collections::HashSet::new();
        if let Some(p) = &popover {
            let mut w = Some(p.clone().upcast::<gtk::Widget>());
            while let Some(x) = w {
                popover_path.insert(addr(&x));
                w = x.parent();
            }
        }
        let mut m = Modality {
            window: modal,
            popover,
            popover_path,
            dialog: None,
        };
        if let Some(dialog_type) = glib::Type::from_name("AdwDialog") {
            fn dialogs(w: &gtk::Widget, t: glib::Type, out: &mut Vec<gtk::Widget>) {
                let mut c = w.first_child();
                while let Some(child) = c {
                    c = child.next_sibling();
                    if !child.is_mapped() || child.is::<gtk::Native>() {
                        continue;
                    }
                    if child.type_().is_a(t) {
                        out.push(child.clone());
                    }
                    dialogs(&child, t, out);
                }
            }
            let mut found = Vec::new();
            dialogs(window.upcast_ref(), dialog_type, &mut found);
            m.dialog = found.into_iter().rev().find(|d| !m.is_inert(d));
        }
        m
    }

    /// Whether any input reaches `w` (a widget of this window) now: `true` when none does.
    pub fn is_inert(&self, w: &gtk::Widget) -> bool {
        if self.window.is_some() {
            return true;
        }
        if let Some(p) = &self.popover
            && !self.popover_path.contains(&addr(w))
            && !w.is_ancestor(p)
        {
            return true;
        }
        let (mut target, mut focus) = (true, true);
        let mut x = Some(w.clone());
        while let Some(v) = x {
            if v.is::<gtk::Native>() {
                break;
            }
            target &= v.can_target();
            focus &= v.can_focus();
            x = v.parent();
        }
        !target && !focus
    }

    /// What blocks the rest, as the header says it (`[77] dialog "Settings"`).
    pub fn blocker(&self, snap_shown: &HashMap<usize, u64>) -> Option<String> {
        let describe = |w: &gtk::Widget, kind: &str| {
            let id = snap_shown
                .get(&addr(w))
                .copied()
                .unwrap_or_else(|| id_of(w));
            let title = w
                .downcast_ref::<gtk::Window>()
                .and_then(|w| w.title())
                .map(|t| t.to_string())
                .or_else(|| {
                    (w.find_property("title")
                        .is_some_and(|p| p.value_type() == String::static_type()))
                    .then(|| w.property::<Option<String>>("title"))
                    .flatten()
                })
                .filter(|t| !t.is_empty());
            match title {
                Some(t) => format!("[{id}] {kind} {}", quote(&t)),
                None => format!("[{id}] {kind}"),
            }
        };
        if let Some(w) = &self.window {
            return Some(describe(w.upcast_ref(), "window"));
        }
        if let Some(p) = &self.popover {
            return Some(describe(p.upcast_ref(), "popover"));
        }
        self.dialog.as_ref().map(|d| describe(d, "dialog"))
    }
}

fn addr(o: &impl IsA<glib::Object>) -> usize {
    o.as_ref().as_ptr() as usize
}

struct Ctx {
    root: gtk::Widget,
    opts: Options,
    /// Every widget of the window by address (labelled-by names objects by address).
    widgets: HashMap<usize, gtk::Widget>,
    by_widget: HashMap<usize, usize>,
    by_item: HashMap<usize, usize>,
    used: Vec<bool>,
    /// Widgets an `AnimatedContainerItem` wraps whose item's node stands for them.
    merged: std::collections::HashSet<usize>,
    modality: Modality,
    /// Inert nodes left out.
    inert_left_out: usize,
}

/// The nearest node kept above: what it says, and its box.
struct Parent {
    name: String,
    rect: [f64; 4],
    /// Its name and placeholder: a label saying either is left out.
    said: Vec<String>,
}

fn same_box(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 0.5)
}

/// Roles with nothing to say by themselves: left out unless they have a name, a motion
/// or something else to show.
fn is_plain(role: &str) -> bool {
    matches!(role, "generic" | "group" | "none" | "presentation")
}

/// Roles a user acts on: one without a name is `unlabeled`.
pub fn is_interactive(role: &str) -> bool {
    matches!(
        role,
        "button"
            | "toggle-button"
            | "checkbox"
            | "switch"
            | "radio"
            | "link"
            | "menu-item"
            | "menu-item-checkbox"
            | "menu-item-radio"
            | "tab"
            | "combo-box"
            | "slider"
            | "spin-button"
            | "text-box"
            | "search-box"
    )
}

/// How GTK names a role: its table in `gtkatcontext.c` (ARIA 5.2.8.4–6). A role named by
/// its author takes the label property and the labelled-by relation; one named from its
/// content takes its children's text; a prohibited one has no name at all.
#[derive(Clone, Copy, PartialEq)]
enum Naming {
    Prohibited,
    Author,
    AuthorAndContent,
}

fn no_area(r: [f64; 4]) -> bool {
    r[2] <= 0.0 || r[3] <= 0.0
}

fn naming(role: gtk::AccessibleRole) -> Naming {
    use gtk::AccessibleRole as R;
    match role {
        R::Caption
        | R::Command
        | R::Composite
        | R::Generic
        | R::Input
        | R::Landmark
        | R::Legend
        | R::None
        | R::Paragraph
        | R::Presentation
        | R::Range
        | R::Section
        | R::SectionHead
        | R::Select
        | R::Structure => Naming::Prohibited,
        R::Button
        | R::Cell
        | R::Checkbox
        | R::ColumnHeader
        | R::Comment
        | R::GridCell
        | R::Heading
        | R::Label
        | R::Link
        | R::MenuItem
        | R::MenuItemCheckbox
        | R::MenuItemRadio
        | R::Option
        | R::Radio
        | R::Row
        | R::RowHeader
        | R::Switch
        | R::Tab
        | R::Tooltip
        | R::TreeItem
        | R::Widget => Naming::AuthorAndContent,
        _ => Naming::Author,
    }
}

/// ARIA's subclasses of `range`: they add their value to a name they are part of.
fn is_range(role: gtk::AccessibleRole) -> bool {
    use gtk::AccessibleRole as R;
    matches!(
        role,
        R::Meter | R::ProgressBar | R::Scrollbar | R::Slider | R::SpinButton
    )
}

/// A button inside a wrapper that carries the name (`gtk_at_context_is_nested_button`):
/// GTK names it as the wrapper.
fn is_nested_button(w: &gtk::Widget) -> bool {
    let Some(parent) = w.parent() else {
        return false;
    };
    (w.is::<gtk::ToggleButton>()
        && (parent.is::<gtk::DropDown>() || parent.is::<gtk::MenuButton>()))
        || (w.is::<gtk::Button>()
            && (parent.is::<gtk::ColorDialogButton>()
                || parent.is::<gtk::FontDialogButton>()
                || parent.is::<gtk::ScaleButton>()))
}

/// Whether a mapped widget is drawn at all: not at opacity 0 and of some size.
fn drawn(w: &gtk::Widget) -> bool {
    w.is_mapped() && w.opacity() > 0.0 && w.width() > 0 && w.height() > 0
}

/// Whether `w` holds a password (or any text it doesn't show): a `GtkPasswordEntry`, or
/// an editable whose text is invisible (`visibility` off on it or on the `GtkText` it
/// delegates to: `AdwPasswordEntryRow`, a bare `GtkText`) or whose purpose is a password
/// or a PIN. Its text is never read out, only that there is some.
pub fn hides_text(w: &gtk::Widget) -> bool {
    if w.is::<gtk::PasswordEntry>() {
        return true;
    }
    let hidden = |o: &gtk::Editable| {
        if let Some(t) = o.downcast_ref::<gtk::Text>() {
            !gtk::Text::is_visible(t)
                || matches!(
                    t.input_purpose(),
                    gtk::InputPurpose::Password | gtk::InputPurpose::Pin
                )
        } else if let Some(e) = o.downcast_ref::<gtk::Entry>() {
            !EntryExt::is_visible(e)
                || matches!(
                    e.input_purpose(),
                    gtk::InputPurpose::Password | gtk::InputPurpose::Pin
                )
        } else {
            o.is::<gtk::PasswordEntry>()
        }
    };
    let mut e = w.dynamic_cast_ref::<gtk::Editable>().cloned();
    let mut steps = 0;
    while let Some(x) = e {
        if hidden(&x) {
            return true;
        }
        steps += 1;
        if steps > 8 {
            break;
        }
        e = x.delegate();
    }
    false
}

/// A bare `GtkText` that no editable around it stands for (GtkEntry, GtkSpinButton,
/// GtkSearchEntry, `AdwEntryRow` and the other editables delegate to their own
/// `GtkText`, and are the text box themselves): GTK gives it no role (`none`), so it is
/// nowhere in the accessible tree but its placeholder label. The agent shows it as a
/// text box.
pub fn bare_text(w: &gtk::Widget) -> Option<&gtk::Text> {
    let text = w.downcast_ref::<gtk::Text>()?;
    if text.accessible_role() != gtk::AccessibleRole::None {
        return None;
    }
    let mut a = w.parent();
    while let Some(p) = a {
        if let Some(e) = p.dynamic_cast_ref::<gtk::Editable>() {
            let mut d = e.delegate();
            let mut steps = 0;
            while let Some(x) = d {
                if x.upcast_ref::<glib::Object>() == text.upcast_ref::<glib::Object>() {
                    return None;
                }
                steps += 1;
                if steps > 8 {
                    break;
                }
                d = x.delegate();
            }
        }
        a = p.parent();
    }
    Some(text)
}

impl Ctx {
    fn new(root: &gtk::Widget, opts: Options, motions: &[Motion], modality: Modality) -> Self {
        let mut widgets = HashMap::new();
        fn all(w: &gtk::Widget, out: &mut HashMap<usize, gtk::Widget>) {
            out.insert(addr(w), w.clone());
            let mut c = w.first_child();
            while let Some(child) = c {
                all(&child, out);
                c = child.next_sibling();
            }
        }
        all(root, &mut widgets);
        let mut by_widget = HashMap::new();
        let mut by_item = HashMap::new();
        for (k, m) in motions.iter().enumerate() {
            // (A flight's widget is its source, named under `moving:`.)
            if matches!(
                m.kind,
                MotionKind::Flight { .. } | MotionKind::Free | MotionKind::Leave
            ) {
                continue;
            }
            if let Some(w) = &m.widget {
                by_widget.entry(addr(w)).or_insert(k);
            }
            if let Some(i) = &m.model_item {
                by_item.entry(addr(i)).or_insert(k);
            }
        }
        Ctx {
            root: root.clone(),
            opts,
            widgets,
            by_widget,
            by_item,
            used: vec![false; motions.len()],
            merged: Default::default(),
            modality,
            inert_left_out: 0,
        }
    }

    fn bounds(&self, w: &gtk::Widget) -> [f64; 4] {
        let b = bounds_in(w, &self.root).unwrap_or_else(|| graphene::Rect::new(0.0, 0.0, 0.0, 0.0));
        rect(&b)
    }

    /// GTK's accessible name of `a` (`gtk_at_context_get_name`): step 1 and the nested
    /// button rule, then the text alternative.
    fn name(&self, a: &gtk::Accessible) -> (String, &'static str) {
        self.name_as(a, a.accessible_role())
    }

    /// `name`, for `a` taken as `role` (a bare `GtkText` shown as a text box).
    fn name_as(&self, a: &gtk::Accessible, role: gtk::AccessibleRole) -> (String, &'static str) {
        if naming(role) == Naming::Prohibited {
            return (String::new(), "");
        }
        let mut a = a.clone();
        let mut role = role;
        for _ in 0..2 {
            match a
                .downcast_ref::<gtk::Widget>()
                .filter(|w| is_nested_button(w))
                .and_then(|_| a.accessible_parent())
            {
                Some(parent) => {
                    role = parent.accessible_role();
                    a = parent;
                }
                None => break,
            }
        }
        let mut res = String::new();
        let from = self.text(&a, Some(role), false, false, &mut Vec::new(), &mut res, 0);
        (res, from)
    }

    /// `gtk_at_context_get_text_accumulate`, step by step: appends `a`'s text alternative
    /// to `res` and says where it came from.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &self,
        a: &gtk::Accessible,
        role: Option<gtk::AccessibleRole>,
        is_ref: bool,
        is_child: bool,
        seen: &mut Vec<usize>,
        res: &mut String,
        depth: usize,
    ) -> &'static str {
        fn append(res: &mut String, text: &str) {
            if !res.is_empty() {
                res.push(' ');
            }
            res.push_str(text);
        }
        if depth > 32 {
            return "";
        }
        // 2.A: hidden, unless referred to.
        if !is_ref && a11y::state_on(a, gtk::AccessibleState::Hidden) == Some(true) {
            return "";
        }
        let role = role.unwrap_or_else(|| a.accessible_role());
        let widget = a.downcast_ref::<gtk::Widget>();
        if naming(role) != Naming::Prohibited {
            // 2.B: labelled-by.
            if !is_ref
                && let Some(addrs) =
                    a11y::relation_addresses(a, gtk::AccessibleRelation::LabelledBy)
            {
                for address in addrs {
                    if seen.contains(&address) {
                        continue;
                    }
                    seen.push(address);
                    if let Some(w) = self.widgets.get(&address) {
                        self.text(w.upcast_ref(), None, true, false, seen, res, depth + 1);
                    }
                }
                return "labelled-by";
            }
            // 2.C: the label property.
            if let Some(label) =
                a11y::string_property(a, gtk::AccessibleProperty::Label).filter(|l| !l.is_empty())
            {
                append(res, &label);
                return "label";
            }
        }
        // 2.E: an embedded control adds its value.
        if is_ref || is_child {
            if role == gtk::AccessibleRole::TextBox {
                // (A password's text never goes into a name.)
                if let Some(text) = a
                    .downcast_ref::<gtk::Editable>()
                    .filter(|e| !hides_text(e.upcast_ref()))
                    .map(|e| e.text())
                    .filter(|t| !t.trim().is_empty())
                {
                    append(res, &text);
                }
                return "content";
            }
            if is_range(role) {
                if let Some(v) = a11y::string_property(a, gtk::AccessibleProperty::ValueText) {
                    append(res, &v);
                } else if let Some(v) = a11y::number_property(a, gtk::AccessibleProperty::ValueNow)
                {
                    append(res, &v);
                }
                return "content";
            }
        }
        // 2.F: the children's text. Unlike GTK's own steps (which walk every child the
        // accessible `hidden` state doesn't hide), not a popover or other surface (a
        // menu button's open menu isn't its name) and not a child that isn't drawn (at
        // opacity 0, or of no size).
        if (naming(role) == Naming::AuthorAndContent || is_ref || is_child)
            && let Some(w) = widget
        {
            let mut s = String::new();
            let mut c = w.first_child();
            while let Some(child) = c {
                c = child.next_sibling();
                if child.is::<gtk::Native>() || !drawn(&child) {
                    continue;
                }
                self.text(
                    child.upcast_ref(),
                    None,
                    false,
                    true,
                    seen,
                    &mut s,
                    depth + 1,
                );
            }
            if !s.is_empty() {
                append(res, &s);
                return "content";
            }
        }
        // 2.I: the tooltip.
        if let Some(t) = widget
            .and_then(|w| w.tooltip_text())
            .filter(|t| !t.trim().is_empty())
        {
            append(res, &t);
            return "tooltip";
        }
        ""
    }

    /// Whether a mapped widget inside `w` has a size.
    fn any_area(&self, w: &gtk::Widget) -> bool {
        let mut c = w.first_child();
        while let Some(child) = c {
            if child.is_mapped() && (!no_area(self.bounds(&child)) || self.any_area(&child)) {
                return true;
            }
            c = child.next_sibling();
        }
        false
    }

    fn walk(
        &mut self,
        w: &gtk::Widget,
        clip: [f64; 4],
        parent: &Parent,
        depth: usize,
    ) -> (Vec<Node>, usize) {
        let mut out = Vec::new();
        let mut cut = 0;
        let mut c = w.first_child();
        while let Some(child) = c {
            c = child.next_sibling();
            if !child.is_mapped() {
                continue;
            }
            let r = self.bounds(&child);
            // A popover is drawn by its own surface: its own clip.
            let own_clip = if child.is::<gtk::Native>() {
                r
            } else if child.overflow() == gtk::Overflow::Hidden {
                intersect(clip, r)
            } else {
                clip
            };
            // Outside the clip, or of no size with nothing of size inside (a closed search
            // bar): not on screen.
            let offscreen = !child.is::<gtk::Native>()
                && (!overlaps(r, clip)
                    || (no_area(r)
                        && (child.overflow() == gtk::Overflow::Hidden || !self.any_area(&child))));
            if offscreen && !self.opts.offscreen {
                continue;
            }
            let mut node = self.node(&child, r);
            if offscreen {
                node.states.push("offscreen");
            }
            // An `AnimatedContainerItem` and the widget it wraps are one node, with the
            // widget's id: the widget is what the app moves to another container (where a
            // new item wraps it). The item's line stands for a plain widget (a card's box);
            // the widget's line, with the item's motion and selection, for any other.
            let merged_away = self.merged.remove(&addr(&child));
            let mut item_lifted = false;
            if !self.opts.all
                && let Some(inner) = child
                    .downcast_ref::<gtk_smth::AnimatedContainerItem>()
                    .and_then(|i| i.child())
                    .filter(|i| i.is_mapped())
            {
                if is_plain(&a11y::role_nick(inner.accessible_role())) {
                    if node.id == id_of(&child) {
                        node.id = id_of(&inner);
                    }
                    self.merged.insert(addr(&inner));
                } else {
                    item_lifted = true;
                }
            }
            // A label saying what its parent's name or placeholder says already.
            let label_said = node.role == "label"
                && parent
                    .said
                    .iter()
                    .any(|said| contains_words(said, &node.name));
            // The same control again inside itself (a drop-down's button: its box and name),
            // or a plain box saying its parent's name again (a tab's content).
            let repeated = !node.name.is_empty()
                && node.name == parent.name
                && (same_box(node.rect, parent.rect) || is_plain(&node.role))
                && node.motion.is_none();
            // An image without a name is decoration.
            let decoration = node.role == "img" && node.name.is_empty();
            let shown = self.opts.all
                || (!label_said
                    && !repeated
                    && !decoration
                    && !merged_away
                    && !item_lifted
                    && (!is_plain(&node.role)
                        || !node.name.is_empty()
                        || node.motion.is_some()
                        || !node.values.is_empty()
                        || node.states.contains(&"selected")));
            // What no input reaches now (behind a modal dialog): left out unless asked for.
            let hide_inert = node.states.contains(&"inert") && !self.opts.inert && !self.opts.all;
            if shown && hide_inert {
                self.inert_left_out += 1;
            }
            let keep = shown && !hide_inert;
            let (kids, kids_cut) = if keep {
                let mut said = vec![node.name.clone()];
                said.extend(
                    node.values
                        .iter()
                        .filter(|(k, _)| *k == "placeholder")
                        .map(|(_, v)| v.clone()),
                );
                let me = Parent {
                    name: node.name.clone(),
                    rect: node.rect,
                    said,
                };
                self.walk(&child, own_clip, &me, depth + 1)
            } else {
                self.walk(&child, own_clip, parent, depth)
            };
            if keep {
                if self.opts.depth.is_some_and(|d| depth >= d) {
                    cut += 1;
                    continue;
                }
                if let Some(m) = node.motion {
                    self.used[m] = true;
                }
                node.children = kids;
                node.cut = kids_cut;
                // A canvas's boxes (`register_bounds`) are its children.
                if let Some(facts) = introspect::widget_facts(&child) {
                    self.add_boxes(&mut node, &facts, own_clip);
                }
                out.push(node);
            } else if label_said && kids.is_empty() {
                // Its text is the parent's name already.
            } else {
                out.extend(kids);
                cut += kids_cut;
            }
        }
        (out, cut)
    }

    fn add_boxes(&self, node: &mut Node, facts: &WidgetFacts, clip: [f64; 4]) {
        for b in &facts.bounds {
            let r = rect(&b.rect);
            let offscreen = !overlaps(r, clip);
            if offscreen && !self.opts.offscreen {
                continue;
            }
            let (name, from) = self.name(&b.accessible);
            let role = a11y::role_nick(b.role);
            let mut states = Vec::new();
            if b.hidden {
                states.push("flying");
            }
            if offscreen {
                states.push("offscreen");
            }
            if name.is_empty() && is_interactive(&role) {
                states.push("unlabeled");
            }
            let mut values = Vec::new();
            if let Some(k) = &b.key {
                values.push(("key", k.clone()));
            }
            node.children.push(Node {
                id: id_of(&b.accessible),
                object: b.accessible.clone().upcast(),
                widget: None,
                role,
                name,
                name_from: from,
                rect: r,
                states,
                values,
                motion: None,
                children: Vec::new(),
                cut: 0,
            });
        }
    }

    fn node(&self, w: &gtk::Widget, r: [f64; 4]) -> Node {
        let facts = introspect::widget_facts(w);
        let model_item = facts
            .as_ref()
            .and_then(|f| f.model_item.as_ref().map(|(o, _)| o.clone()));
        let id = model_item.as_ref().map_or_else(|| id_of(w), id_of);
        let bare = bare_text(w);
        let role = if bare.is_some() {
            "text-box".to_string()
        } else {
            a11y::role_nick(w.accessible_role())
        };
        let (name, name_from) = match w.downcast_ref::<gtk::Window>() {
            Some(win) => match self.name(w.upcast_ref()) {
                (n, f) if !n.is_empty() => (n, f),
                _ => (
                    win.title().map(|t| t.to_string()).unwrap_or_default(),
                    "title",
                ),
            },
            None if bare.is_some() => self.name_as(w.upcast_ref(), gtk::AccessibleRole::TextBox),
            None => self.name(w.upcast_ref()),
        };
        // (A widget an `AnimatedContainerItem` wraps moves with its item.)
        let item = w
            .parent()
            .filter(|p| p.is::<gtk_smth::AnimatedContainerItem>());
        let motion = self
            .by_widget
            .get(&addr(w))
            .or_else(|| model_item.as_ref().and_then(|i| self.by_item.get(&addr(i))))
            .or_else(|| item.and_then(|i| self.by_widget.get(&addr(&i))))
            .copied();
        let mut states = states(w, &role, &name, facts.as_ref());
        if bare.is_some() {
            // (Shown as a text box, but nowhere in the accessible tree.)
            states.push("role-none");
        }
        if self.modality.is_inert(w) {
            states.push("inert");
        }
        let mut values = values(w, &role, &name);
        if let Some(t) = bare
            && !values.iter().any(|(k, _)| *k == "placeholder")
            && let Some(p) = t.placeholder_text().filter(|p| !p.is_empty())
        {
            values.push(("placeholder", p.to_string()));
        }
        Node {
            id,
            object: w.clone().upcast(),
            widget: Some(w.clone()),
            states,
            values,
            role,
            name,
            name_from,
            rect: r,
            motion,
            children: Vec::new(),
            cut: 0,
        }
    }
}

fn states(
    w: &gtk::Widget,
    role: &str,
    name: &str,
    facts: Option<&WidgetFacts>,
) -> Vec<&'static str> {
    let mut s = Vec::new();
    // The window's focus widget, also while the window isn't the active one (GTK's
    // `has-focus` is false then): keys the agent presses go to it. A text box whose
    // inner text widget has it is focused, as GTK tells assistive technologies
    // (`gtk_editable_delegate_get_accessible_platform_state`).
    let focus = w.root().and_then(|r| gtk::prelude::RootExt::focus(&r));
    let delegate = w
        .dynamic_cast_ref::<gtk::Editable>()
        .and_then(|e| e.delegate())
        .and_then(|d| d.dynamic_cast::<gtk::Widget>().ok())
        .filter(|d| d != w);
    if w.has_focus()
        || focus.as_ref().is_some_and(|f| f == w)
        || delegate.is_some_and(|d| d.has_focus() || focus.is_some_and(|f| f == d))
    {
        s.push("focused");
    }
    if !w.is_sensitive() || a11y::state_on(w, gtk::AccessibleState::Disabled) == Some(true) {
        s.push("disabled");
    }
    match a11y::state(w, gtk::AccessibleState::Checked).as_deref() {
        Some("true") => s.push("checked"),
        Some("mixed") => s.push("mixed"),
        _ => {}
    }
    match a11y::state(w, gtk::AccessibleState::Pressed).as_deref() {
        Some("true") => s.push("pressed"),
        Some("mixed") => s.push("mixed"),
        _ => {}
    }
    let selected = a11y::state_on(w, gtk::AccessibleState::Selected) == Some(true)
        || facts.and_then(|f| f.item).is_some_and(|(sel, _)| sel);
    if selected {
        s.push("selected");
    }
    match a11y::state(w, gtk::AccessibleState::Expanded).as_deref() {
        Some("true") => s.push("expanded"),
        Some("false") => s.push("collapsed"),
        _ => {}
    }
    if a11y::state_on(w, gtk::AccessibleState::Busy) == Some(true) {
        s.push("busy");
    }
    if a11y::state(w, gtk::AccessibleState::Invalid).is_some_and(|v| v != "false") {
        s.push("invalid");
    }
    if hides_text(w) {
        s.push("password");
    }
    if w.has_default() {
        s.push("default");
    }
    if w.downcast_ref::<gtk::Window>()
        .is_some_and(|win| win.is_modal())
    {
        s.push("modal");
    }
    if facts.is_some_and(|f| f.recycled) {
        s.push("recycled");
    }
    if name.is_empty() && is_interactive(role) {
        s.push("unlabeled");
    }
    s
}

fn values(w: &gtk::Widget, role: &str, name: &str) -> Vec<(&'static str, String)> {
    let mut v = Vec::new();
    if let Some(e) = w.dynamic_cast_ref::<gtk::Editable>()
        && matches!(
            role,
            "text-box" | "search-box" | "spin-button" | "combo-box"
        )
    {
        let hidden = hides_text(w);
        v.push((
            "text",
            if hidden && !e.text().is_empty() {
                "•••".into()
            } else {
                truncate(&e.text(), 40)
            },
        ));
    } else if let Some(t) = w.downcast_ref::<gtk::TextView>() {
        let b = t.buffer();
        v.push((
            "text",
            truncate(&b.text(&b.start_iter(), &b.end_iter(), false), 40),
        ));
    }
    if let Some(p) =
        a11y::string_property(w, gtk::AccessibleProperty::Placeholder).filter(|p| !p.is_empty())
    {
        v.push(("placeholder", p));
    }
    if let Some(sb) = w.downcast_ref::<gtk::Scrollbar>() {
        let a = sb.adjustment();
        v.push((
            "value",
            format!(
                "{}/{}..{} page {}",
                fmt_num(a.value()),
                fmt_num(a.lower()),
                fmt_num(a.upper()),
                fmt_num(a.page_size())
            ),
        ));
    } else if w.parent().is_some_and(|p| p.is::<gtk::Scrollbar>()) {
        // (A scrollbar's own range: the scrollbar says it.)
    } else if let Some(r) = w.dynamic_cast_ref::<gtk::Range>() {
        let a = r.adjustment();
        v.push((
            "value",
            format!(
                "{}/{}..{}",
                fmt_num(a.value()),
                fmt_num(a.lower()),
                fmt_num(a.upper())
            ),
        ));
    } else if let Some(s) = w.downcast_ref::<gtk::SpinButton>() {
        let a = s.adjustment();
        v.push((
            "value",
            format!(
                "{}/{}..{}",
                fmt_num(a.value()),
                fmt_num(a.lower()),
                fmt_num(a.upper())
            ),
        ));
    } else if let Some(p) = w.downcast_ref::<gtk::ProgressBar>() {
        v.push(("value", format!("{}/0..1", fmt_num(p.fraction()))));
    } else if let Some(l) = w.downcast_ref::<gtk::LevelBar>() {
        v.push((
            "value",
            format!(
                "{}/{}..{}",
                fmt_num(l.value()),
                fmt_num(l.min_value()),
                fmt_num(l.max_value())
            ),
        ));
    }
    if let Some(s) = w.dynamic_cast_ref::<gtk::Scrollable>() {
        let mut parts = Vec::new();
        for (axis, adj) in [("x", s.hadjustment()), ("y", s.vadjustment())] {
            if let Some(a) = adj
                && a.upper() - a.lower() > a.page_size() + 0.5
            {
                parts.push(format!(
                    "{axis} {}/{} page {}",
                    fmt_num(a.value()),
                    fmt_num(a.upper() - a.lower()),
                    fmt_num(a.page_size())
                ));
            }
        }
        if !parts.is_empty() {
            v.push(("scroll", parts.join(" ")));
        }
    }
    let model = if let Some(l) = w.downcast_ref::<gtk::ListView>() {
        l.model().map(|m| m.upcast::<gtk::gio::ListModel>())
    } else if let Some(g) = w.downcast_ref::<gtk::GridView>() {
        g.model().map(|m| m.upcast())
    } else if let Some(c) = w.downcast_ref::<gtk::ColumnView>() {
        c.model().map(|m| m.upcast())
    } else {
        None
    };
    if let Some(m) = model {
        v.push(("rows", m.n_items().to_string()));
    }
    if name.is_empty()
        && matches!(role, "button" | "toggle-button" | "link" | "menu-item")
        && let Some(icon) = icon_only(w)
    {
        v.push(("icon", icon));
    }
    v
}

/// The icon of a control that shows an icon and no text.
fn icon_only(w: &gtk::Widget) -> Option<String> {
    fn find(w: &gtk::Widget, icon: &mut Option<String>) -> bool {
        // (false: there is text.)
        let mut c = w.first_child();
        while let Some(child) = c {
            c = child.next_sibling();
            if !child.is_mapped() {
                continue;
            }
            if child
                .downcast_ref::<gtk::Label>()
                .is_some_and(|l| !l.text().is_empty())
            {
                return false;
            }
            if let Some(img) = child.downcast_ref::<gtk::Image>()
                && icon.is_none()
            {
                *icon = img.icon_name().map(|n| n.to_string());
            }
            if !find(&child, icon) {
                return false;
            }
        }
        true
    }
    let mut icon = None;
    (find(w, &mut icon)).then_some(icon).flatten()
}

fn rect(b: &graphene::Rect) -> [f64; 4] {
    [
        b.x() as f64,
        b.y() as f64,
        b.width() as f64,
        b.height() as f64,
    ]
}

/// `w`'s bounds in `root`'s coordinates (`root` a window), popups included.
///
/// For a widget in a popover (another native, with a surface of its own)
/// `gtk_widget_compute_bounds` against the window leaves out the popover's surface
/// transform (where its widget sits in its surface: the arrow's and shadow's room), so
/// it comes out that far off (6 px up for a drop-down's popover in Adwaita). So such a
/// widget is measured in its own native, placed where the popup's surface is
/// (`gdk_popup_get_position_x`/`_y`, relative to its parent surface) and its widget in it.
pub fn bounds_in(w: &gtk::Widget, root: &gtk::Widget) -> Option<graphene::Rect> {
    let native = w.native()?;
    let root_native = root.dynamic_cast_ref::<gtk::Native>()?;
    if native.upcast_ref::<gtk::Widget>() == root {
        return w.compute_bounds(root);
    }
    let b = w.compute_bounds(&native)?;
    let (x, y) = native_origin(&native, root_native)?;
    Some(graphene::Rect::new(
        b.x() + x as f32,
        b.y() + y as f32,
        b.width(),
        b.height(),
    ))
}

/// Where surface `s` (`root` or a popup opened from it, however deep) is in `root`'s
/// surface coordinates: the popups' positions relative to their parents added up.
pub fn surface_in(s: &gtk::gdk::Surface, root: &gtk::gdk::Surface) -> Option<(f64, f64)> {
    if s == root {
        return Some((0.0, 0.0));
    }
    let popup = s.dynamic_cast_ref::<gtk::gdk::Popup>()?;
    let (x, y) = surface_in(&popup.parent()?, root)?;
    Some((x + popup.position_x() as f64, y + popup.position_y() as f64))
}

/// Where `native`'s widget origin is in `root`'s coordinates: its surface's place in
/// the root's surface (through the popups' parents) and each one's surface transform.
fn native_origin(native: &gtk::Native, root: &gtk::Native) -> Option<(f64, f64)> {
    let (sx, sy) = surface_in(&native.surface()?, &root.surface()?)?;
    let (nx, ny) = native.surface_transform();
    let (rx, ry) = root.surface_transform();
    Some((sx + nx - rx, sy + ny - ry))
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

/// Whether `r` shows inside `clip` (an empty box: whether its corner is inside).
fn overlaps(r: [f64; 4], clip: [f64; 4]) -> bool {
    let inside_x = r[0] < clip[0] + clip[2] && r[0] + r[2].max(0.5) > clip[0];
    let inside_y = r[1] < clip[1] + clip[3] && r[1] + r[3].max(0.5) > clip[1];
    inside_x && inside_y && clip[2] > 0.0 && clip[3] > 0.0
}

/// Whether every word of `part` is in `whole` (a label whose text its parent's name
/// already says).
fn contains_words(whole: &str, part: &str) -> bool {
    !part.is_empty() && whole.contains(part.trim())
}

pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n - 1).collect();
        t.push('…');
        t
    }
}

pub fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Reads `window` once.
pub fn snapshot(window: &gtk::Window, opts: Options, quiet_ms: u64) -> Snapshot {
    let start = std::time::Instant::now();
    crate::settle::hook(window);
    let motions = introspect::motions(window);
    let root_widget = window.upcast_ref::<gtk::Widget>();
    let mut ctx = Ctx::new(root_widget, opts, &motions, Modality::of(window));
    let r = [0.0, 0.0, window.width() as f64, window.height() as f64];
    let mut root = ctx.node(root_widget, r);
    let top = Parent {
        name: root.name.clone(),
        rect: root.rect,
        said: vec![root.name.clone()],
    };
    let (children, cut) = ctx.walk(root_widget, r, &top, 0);
    root.children = children;
    root.cut = cut;
    let mut shown = HashMap::new();
    fn collect(n: &Node, shown: &mut HashMap<usize, u64>) {
        shown.insert(addr(&n.object), n.id);
        for c in &n.children {
            collect(c, shown);
        }
    }
    collect(&root, &mut shown);
    let inline = ctx.used.clone();
    let inert_left_out = ctx.inert_left_out;
    let modality = ctx.modality;
    let scale = window
        .surface()
        .map_or(window.scale_factor() as f64, |s| s.scale());
    let settle = crate::settle::state(window, quiet_ms);
    crate::settle::hook_popovers(window);
    Snapshot {
        root,
        scale,
        motions,
        inline,
        shown,
        settle,
        modality,
        inert_left_out,
        ms: start.elapsed().as_secs_f64() * 1000.0,
    }
}

impl Snapshot {
    /// The id under which `object` (or the nearest shown ancestor of a widget) is shown.
    pub fn shown_id(&self, object: &glib::Object) -> Option<u64> {
        if let Some(id) = self.shown.get(&addr(object)) {
            return Some(*id);
        }
        let mut w = object.downcast_ref::<gtk::Widget>()?.parent();
        while let Some(p) = w {
            if let Some(id) = self.shown.get(&addr(&p)) {
                return Some(*id);
            }
            w = p.parent();
        }
        None
    }

    /// Every node, depth first, with its depth and its ancestors' indices.
    pub fn flat(&self) -> Vec<(&Node, usize, Vec<&Node>)> {
        fn go<'a>(
            n: &'a Node,
            depth: usize,
            path: &mut Vec<&'a Node>,
            out: &mut Vec<(&'a Node, usize, Vec<&'a Node>)>,
        ) {
            out.push((n, depth, path.clone()));
            path.push(n);
            for c in &n.children {
                go(c, depth + 1, path, out);
            }
            path.pop();
        }
        let mut out = Vec::new();
        go(&self.root, 0, &mut Vec::new(), &mut out);
        out
    }

    pub fn find_id(&self, id: u64) -> Option<&Node> {
        self.flat()
            .into_iter()
            .map(|(n, _, _)| n)
            .find(|n| n.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A password's text is never read out, whatever holds it; other text is.
    #[test]
    fn passwords_are_never_read() {
        // (Only this test uses GTK here; without a display it has nothing to check.)
        // SAFETY: before GTK starts a thread that reads the environment.
        unsafe { std::env::set_var("GSETTINGS_BACKEND", "memory") };
        if gtk::init().is_err() {
            return;
        }
        let secret = "hunter2";
        let entry = |visible: bool, purpose: gtk::InputPurpose| -> gtk::Widget {
            let e = gtk::Entry::builder()
                .visibility(visible)
                .input_purpose(purpose)
                .build();
            e.set_text(secret);
            e.upcast()
        };
        let text = |visible: bool, purpose: gtk::InputPurpose| -> gtk::Widget {
            let t = gtk::Text::builder()
                .visibility(visible)
                .input_purpose(purpose)
                .build();
            t.set_text(secret);
            t.upcast()
        };
        let password = gtk::PasswordEntry::new();
        password.set_show_peek_icon(true);
        password.set_text(secret);
        let hidden: [gtk::Widget; 5] = [
            password.upcast(),
            entry(false, gtk::InputPurpose::FreeForm),
            entry(true, gtk::InputPurpose::Password),
            text(false, gtk::InputPurpose::FreeForm),
            text(true, gtk::InputPurpose::Pin),
        ];
        for w in &hidden {
            assert!(hides_text(w), "{}", w.type_().name());
            let v = values(w, "text-box", "");
            assert!(
                v.iter().all(|(_, s)| !s.contains(secret)) && v.contains(&("text", "•••".into())),
                "{}: {v:?}",
                w.type_().name()
            );
            assert!(states(w, "text-box", "x", None).contains(&"password"));
        }
        for w in [
            entry(true, gtk::InputPurpose::FreeForm),
            text(true, gtk::InputPurpose::Email),
        ] {
            assert!(!hides_text(&w));
            assert!(values(&w, "text-box", "").contains(&("text", secret.into())));
        }
    }
}
