//! `ListAnimatorModel`: the model a [`ListAnimator`](crate::ListAnimator) puts between a
//! `GtkListView` / `GtkGridView` and the app's selection model.
//!
//! It passes everything through: items, `items-changed`, the selection (it is a
//! `GtkSelectionModel` that forwards to the wrapped one, or selects nothing if the wrapped
//! model isn't one, like `GtkNoSelection`) and sections (a `GtkSectionModel` that forwards,
//! or one section for everything, which is what GTK's own selection models do for a model
//! without sections). What it adds is a moment *before* the list view hears of a change:
//! the animator notes where every row is drawn and takes pictures of them, then the change
//! goes on to the list view. It also keeps the items it has handed out, so it can say which
//! items a change removed (they are gone from the wrapped model by then).
//!
//! While a drag and drop hovers over the list ([`ListAnimator::begin_drop`](crate::ListAnimator::begin_drop))
//! it also holds a run of stand-in items that aren't in the wrapped model: the list view
//! makes rows for them (the gap the drop opens) and the animator keeps those rows empty.
//! Positions are mapped around them: the selection, sections and the wrapped model's
//! changes all go by the wrapped model's positions, the list view sees the stand-ins too.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::{gio, glib, prelude::*, subclass::prelude::*};

/// One `items-changed` of the wrapped model, as the animator sees it before the list view
/// does: the items as they were and the ones that come in.
pub(crate) struct Change<'a> {
    pub(crate) position: u32,
    /// The items it takes out (the list view still shows them).
    pub(crate) removed: &'a [glib::Object],
    pub(crate) added: &'a [glib::Object],
}

type ChangeHook = Rc<dyn Fn(&Change<'_>)>;

/// Which section the stand-ins of a drop belong to (with a sectioned model).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Join {
    /// The section of the item before them.
    Prev,
    /// The section of the item after them.
    Next,
    /// A section of their own.
    Own,
}

/// The stand-ins of a drop: in the list before the wrapped model's item `at`.
pub(crate) struct Gap {
    pub(crate) at: u32,
    pub(crate) items: Vec<glib::Object>,
    pub(crate) join: Join,
}

impl Gap {
    fn k(&self) -> u32 {
        self.items.len() as u32
    }

    /// The list's position of the wrapped model's `i`.
    fn outer(&self, i: u32) -> u32 {
        if i < self.at { i } else { i + self.k() }
    }

    /// The wrapped model's position of the list's `o`; `None` for a stand-in.
    fn inner(&self, o: u32) -> Option<u32> {
        if o < self.at {
            Some(o)
        } else if o < self.at + self.k() {
            None
        } else {
            Some(o - self.k())
        }
    }

    /// The list's position for the start of a section of the wrapped model at `s`.
    fn section_start(&self, s: u32) -> u32 {
        if s < self.at || (s == self.at && self.join == Join::Next) { s } else { s + self.k() }
    }

    /// The list's position for the end of a section of the wrapped model at `e`.
    fn section_end(&self, e: u32) -> u32 {
        if e < self.at || (e == self.at && self.join != Join::Prev) { e } else { e.saturating_add(self.k()) }
    }
}

mod imp {
    use std::cell::Cell;

    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::ListAnimatorModel)]
    pub struct ListAnimatorModel {
        /// The wrapped model: usually a `GtkSelectionModel` (`GtkSingleSelection`,
        /// `GtkMultiSelection`, ...) over the app's model.
        #[property(get, set = Self::set_model, nullable, explicit_notify)]
        pub(super) model: RefCell<Option<gio::ListModel>>,
        pub(super) handlers: RefCell<Vec<glib::SignalHandlerId>>,
        /// The items as handed out to the list view, in order.
        pub(super) items: RefCell<Vec<glib::Object>>,
        pub(super) hook: RefCell<Option<ChangeHook>>,
        /// Inside the hook (a change made from it is passed on without asking it again).
        pub(super) in_hook: Cell<bool>,
        /// The stand-ins of a drop, if one hovers over the list.
        pub(super) gap: RefCell<Option<Gap>>,
        /// `n-items`: the wrapped model's count (without the stand-ins).
        pub(super) n_real: Cell<u32>,
        /// The count (stand-ins and all) when `n-items` was last notified: what the list
        /// view read then.
        pub(super) n_told: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ListAnimatorModel {
        const NAME: &'static str = "SmthListAnimatorModel";
        type Type = super::ListAnimatorModel;
        type Interfaces = (gio::ListModel, gtk::SelectionModel, gtk::SectionModel);
    }

    impl ObjectImpl for ListAnimatorModel {
        // (By hand for `n-items`: a derived getter would hide `ListModelExt::n_items`.)
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: std::sync::OnceLock<Vec<glib::ParamSpec>> = std::sync::OnceLock::new();
            PROPERTIES.get_or_init(|| {
                let mut v = Self::derived_properties().to_vec();
                v.push(glib::ParamSpecUInt::builder("n-items").read_only().explicit_notify().build());
                v
            })
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "n-items" => self.n_real.get().to_value(),
                _ => self.derived_property(id, pspec),
            }
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn dispose(&self) {
            self.disconnect_model();
        }
    }

    impl ListModelImpl for ListAnimatorModel {
        fn item_type(&self) -> glib::Type {
            self.model.borrow().as_ref().map_or(glib::Object::static_type(), |m| m.item_type())
        }

        fn n_items(&self) -> u32 {
            self.items.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.items.borrow().get(position as usize).cloned()
        }
    }

    impl SelectionModelImpl for ListAnimatorModel {
        fn selection_in_range(&self, position: u32, n_items: u32) -> gtk::Bitset {
            let Some(s) = self.selection() else { return gtk::Bitset::new_empty() };
            let gap = self.gap.borrow();
            let Some(gap) = gap.as_ref() else { return s.selection_in_range(position, n_items) };
            // The wrapped model's positions in the range, moved past the stand-ins.
            let (lo, hi) = self.inner_range(gap, position, n_items);
            let set = s.selection_in_range(lo, hi - lo);
            set.splice(gap.at, 0, gap.k());
            set
        }

        fn is_selected(&self, position: u32) -> bool {
            let Some(position) = self.to_inner(position) else { return false };
            self.selection().is_some_and(|s| s.is_selected(position))
        }

        fn select_all(&self) -> bool {
            self.selection().is_some_and(|s| s.select_all())
        }

        fn select_item(&self, position: u32, unselect_rest: bool) -> bool {
            let Some(position) = self.to_inner(position) else { return false };
            self.selection().is_some_and(|s| s.select_item(position, unselect_rest))
        }

        fn select_range(&self, position: u32, n_items: u32, unselect_rest: bool) -> bool {
            let (lo, n) = self.inner_span(position, n_items);
            self.selection().is_some_and(|s| s.select_range(lo, n, unselect_rest))
        }

        fn set_selection(&self, selected: &gtk::Bitset, mask: &gtk::Bitset) -> bool {
            let Some(s) = self.selection() else { return false };
            match self.gap.borrow().as_ref() {
                Some(gap) => {
                    // The stand-ins' bits out, the rest moved back.
                    let (selected, mask) = (selected.copy(), mask.copy());
                    selected.splice(gap.at, gap.k(), 0);
                    mask.splice(gap.at, gap.k(), 0);
                    s.set_selection(&selected, &mask)
                }
                None => s.set_selection(selected, mask),
            }
        }

        fn unselect_all(&self) -> bool {
            self.selection().is_some_and(|s| s.unselect_all())
        }

        fn unselect_item(&self, position: u32) -> bool {
            let Some(position) = self.to_inner(position) else { return false };
            self.selection().is_some_and(|s| s.unselect_item(position))
        }

        fn unselect_range(&self, position: u32, n_items: u32) -> bool {
            let (lo, n) = self.inner_span(position, n_items);
            self.selection().is_some_and(|s| s.unselect_range(lo, n))
        }
    }

    impl SectionModelImpl for ListAnimatorModel {
        fn section(&self, position: u32) -> (u32, u32) {
            let n = self.n_items();
            if position >= n {
                return (n, u32::MAX);
            }
            let model = self.model.borrow();
            let Some(sections) = model.as_ref().and_then(|m| m.dynamic_cast_ref::<gtk::SectionModel>()) else {
                // Like gtk_list_model_get_section() for a model without sections.
                return (0, n);
            };
            let gap = self.gap.borrow();
            let Some(gap) = gap.as_ref() else { return sections.section(position) };
            let inner = match gap.inner(position) {
                Some(i) => i,
                None => match gap.join {
                    Join::Own => return (gap.at, gap.at + gap.k()),
                    Join::Prev if gap.at > 0 => gap.at - 1,
                    _ => gap.at,
                },
            };
            let inner_n = n - gap.k();
            if inner >= inner_n {
                // (No item after the stand-ins: theirs is the last section.)
                return (gap.at, n);
            }
            let (s, e) = sections.section(inner);
            (gap.section_start(s), gap.section_end(e).min(n))
        }
    }

    impl ListAnimatorModel {
        fn selection(&self) -> Option<gtk::SelectionModel> {
            self.model.borrow().as_ref().and_then(|m| m.clone().downcast::<gtk::SelectionModel>().ok())
        }

        /// The wrapped model's position of the list's `position`; `None` for a stand-in.
        pub(super) fn to_inner(&self, position: u32) -> Option<u32> {
            match self.gap.borrow().as_ref() {
                Some(gap) => gap.inner(position),
                None => Some(position),
            }
        }

        /// The wrapped model's positions `[lo, hi)` among the list's `n` from `position`.
        fn inner_range(&self, gap: &Gap, position: u32, n: u32) -> (u32, u32) {
            let inner = |o: u32| if o < gap.at { o } else { o.saturating_sub(gap.k()).max(gap.at) };
            let lo = inner(position);
            (lo, inner(position.saturating_add(n)).max(lo))
        }

        /// [`inner_range`](Self::inner_range) as a start and a count.
        fn inner_span(&self, position: u32, n: u32) -> (u32, u32) {
            match self.gap.borrow().as_ref() {
                Some(gap) => {
                    let (lo, hi) = self.inner_range(gap, position, n);
                    (lo, hi - lo)
                }
                None => (position, n),
            }
        }

        /// The list's range for the wrapped model's `n` items from `position`.
        pub(super) fn outer_range(&self, position: u32, n: u32) -> (u32, u32) {
            match self.gap.borrow().as_ref() {
                Some(gap) if n > 0 => {
                    let lo = gap.outer(position);
                    (lo, gap.outer(position + n - 1) + 1 - lo)
                }
                _ => (position, n),
            }
        }

        /// A change of the wrapped model, passed on around the stand-ins.
        fn apply_inner(&self, position: u32, removed: u32, added: Vec<glib::Object>) {
            let gap = self.gap.borrow().as_ref().map(|g| (g.at, g.k()));
            let Some((at, k)) = gap else { return self.apply(position, removed, added) };
            let n_added = added.len() as u32;
            if position >= at {
                // After them (an insert right at them too).
                self.apply(position + k, removed, added);
            } else if position + removed <= at {
                // Before them: they move along.
                if let Some(g) = self.gap.borrow_mut().as_mut() {
                    g.at = at - removed + n_added;
                }
                self.apply(position, removed, added);
            } else {
                // Around them: they stay, after what comes in.
                let stand_ins = self.gap.borrow().as_ref().map(|g| g.items.clone()).unwrap_or_default();
                if let Some(g) = self.gap.borrow_mut().as_mut() {
                    g.at = position + n_added;
                }
                let mut added = added;
                added.extend(stand_ins);
                self.apply(position, removed + k, added);
            }
        }

        fn disconnect_model(&self) {
            if let Some(model) = self.model.borrow().as_ref() {
                for id in self.handlers.take() {
                    model.disconnect(id);
                }
            }
        }

        fn set_model(&self, model: Option<gio::ListModel>) {
            if *self.model.borrow() == model {
                return;
            }
            let obj = self.obj();
            if model.as_ref().is_some_and(|m| m == obj.upcast_ref::<gio::ListModel>()) {
                glib::g_critical!("ListAnimator", "a ListAnimatorModel can't wrap itself");
                return;
            }
            self.disconnect_model();
            // (A drop over the list ends with the model: the animator cancels it first.)
            self.gap.take();
            self.model.replace(model.clone());
            let added: Vec<glib::Object> = model.as_ref().map(|m| m.iter::<glib::Object>().filter_map(Result::ok).collect()).unwrap_or_default();
            let removed = self.items.borrow().len() as u32;
            self.apply(0, removed, added);

            if let Some(model) = &model {
                let weak = obj.downgrade();
                let mut ids = vec![model.connect_items_changed(move |model, position, removed, added| {
                    if let Some(obj) = weak.upgrade() {
                        let added = (position..position + added).filter_map(|i| model.item(i)).collect();
                        obj.imp().apply_inner(position, removed, added);
                    }
                })];
                if let Some(selection) = model.dynamic_cast_ref::<gtk::SelectionModel>() {
                    let weak = obj.downgrade();
                    ids.push(selection.connect_selection_changed(move |_, position, n| {
                        if let Some(obj) = weak.upgrade() {
                            let (position, n) = obj.imp().outer_range(position, n);
                            obj.selection_changed(position, n);
                        }
                    }));
                }
                if let Some(sections) = model.dynamic_cast_ref::<gtk::SectionModel>() {
                    let weak = obj.downgrade();
                    ids.push(sections.connect_sections_changed(move |_, position, n| {
                        if let Some(obj) = weak.upgrade() {
                            let (position, n) = obj.imp().outer_range(position, n);
                            obj.sections_changed(position, n);
                        }
                    }));
                }
                self.handlers.replace(ids);
            }
            obj.notify_model();
        }

        /// Tell the animator, then take the change over and pass it on.
        pub(super) fn apply(&self, position: u32, removed: u32, added: Vec<glib::Object>) {
            if removed == 0 && added.is_empty() {
                return;
            }
            let hook = self.hook.borrow().clone();
            if let Some(hook) = hook
                && !self.in_hook.get()
            {
                self.in_hook.set(true);
                let items = self.items.borrow();
                let start = (position as usize).min(items.len());
                let end = (start + removed as usize).min(items.len());
                hook(&Change { position, removed: &items[start..end], added: &added });
                drop(items);
                self.in_hook.set(false);
            }
            let n_added = added.len() as u32;
            {
                let mut items = self.items.borrow_mut();
                let start = (position as usize).min(items.len());
                let end = (start + removed as usize).min(items.len());
                items.splice(start..end, added);
            }
            let obj = self.obj();
            obj.items_changed(position, removed, n_added);
            self.notify_n_items();
        }

        /// `n-items`, as GTK's list models notify it: a list view hears of it and gives
        /// every row it has the new set size for screen readers (without it they kept the
        /// old one). It counts the wrapped model's items, so a drop's stand-ins coming and
        /// going don't change it: the rows keep the set size without the gap. (The list view
        /// reads the count with the stand-ins; told while they were in, it is told again
        /// once they leave.)
        fn notify_n_items(&self) {
            let obj = self.obj();
            let real = obj.n_inner();
            let all = self.items.borrow().len() as u32;
            let changed = real != self.n_real.replace(real);
            if changed || (self.gap.borrow().is_none() && all != self.n_told.get()) {
                self.n_told.set(all);
                obj.notify("n-items");
            }
        }
    }
}

glib::wrapper! {
    /// The model [`ListAnimator`](crate::ListAnimator) sets on the list view it animates,
    /// around the list view's own model (see [`ListAnimator::set_list`](crate::ListAnimator::set_list)).
    ///
    /// It passes the wrapped model through unchanged: items, changes, the selection (it is a
    /// `GtkSelectionModel` that forwards to the wrapped one; over a model that isn't one it
    /// selects nothing, like `GtkNoSelection`) and sections (a `GtkSectionModel` that
    /// forwards; one section for everything otherwise, as GTK's selection models do). It
    /// hears of every change before the list view, so the animator can note where each row
    /// was drawn. The original model is [`model`](Self::model). Its read-only `n-items`
    /// property is the wrapped model's count, notified when it changes (the list view
    /// then gives every row the new set size for screen readers).
    ///
    /// While a drag and drop hovers over the list
    /// ([`ListAnimator::begin_drop`](crate::ListAnimator::begin_drop)) it also holds the
    /// drop's stand-in items, which aren't in the wrapped model: the list view makes the
    /// gap's rows for them. Its positions then count them; the selection, the sections
    /// and the wrapped model's changes are passed on around them.
    pub struct ListAnimatorModel(ObjectSubclass<imp::ListAnimatorModel>)
        @implements gio::ListModel, gtk::SelectionModel, gtk::SectionModel;
}

/// The wrapped model's items as the list shows them: the list's items in two parts, before
/// and after the stand-ins of a drop (see [`ListAnimatorModel::with_inner_items`]).
#[derive(Clone, Copy)]
pub(crate) struct InnerItems<'a> {
    head: &'a [glib::Object],
    tail: &'a [glib::Object],
}

impl<'a> InnerItems<'a> {
    pub(crate) fn len(&self) -> usize {
        self.head.len() + self.tail.len()
    }

    /// The item at `i` (`i` below [`len`](Self::len)).
    pub(crate) fn get(&self, i: usize) -> &'a glib::Object {
        if i < self.head.len() { &self.head[i] } else { &self.tail[i - self.head.len()] }
    }

    pub(crate) fn contains(&self, item: &glib::Object) -> bool {
        self.head.contains(item) || self.tail.contains(item)
    }

    /// The index of the first item `pred` is false for, the items ordered so that it is
    /// true for all before it (a binary search, as `slice::partition_point`).
    pub(crate) fn partition_point(&self, mut pred: impl FnMut(&glib::Object) -> bool) -> usize {
        let (mut lo, mut hi) = (0, self.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if pred(self.get(mid)) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

impl ListAnimatorModel {
    /// A pass-through model around `model`.
    pub fn new(model: Option<&impl IsA<gio::ListModel>>) -> Self {
        glib::Object::builder().property("model", model.map(|m| m.as_ref().clone())).build()
    }

    pub(crate) fn set_hook(&self, hook: Option<ChangeHook>) {
        self.imp().hook.replace(hook);
    }

    /// The wrapped model's item count (the list's, without the stand-ins of a drop).
    pub(crate) fn n_inner(&self) -> u32 {
        let imp = self.imp();
        imp.items.borrow().len() as u32 - imp.gap.borrow().as_ref().map_or(0, Gap::k)
    }

    /// The stand-ins' place: before the wrapped model's item `at`.
    pub(crate) fn gap_at(&self) -> Option<u32> {
        self.imp().gap.borrow().as_ref().map(|g| g.at)
    }

    /// The list's position of the wrapped model's `position`.
    pub(crate) fn outer_position(&self, position: u32) -> u32 {
        self.imp().gap.borrow().as_ref().map_or(position, |g| g.outer(position))
    }

    /// The stand-ins' section.
    pub(crate) fn gap_join(&self) -> Option<Join> {
        self.imp().gap.borrow().as_ref().map(|g| g.join)
    }

    /// The wrapped model's position of the list's `position`; `None` for a stand-in.
    pub(crate) fn inner_position(&self, position: u32) -> Option<u32> {
        self.imp().to_inner(position)
    }

    /// `f` of the wrapped model's items as the list shows them (without the stand-ins),
    /// borrowed: not copied for every pointer motion of a drop.
    pub(crate) fn with_inner_items<R>(&self, f: impl FnOnce(InnerItems) -> R) -> R {
        let imp = self.imp();
        let items = imp.items.borrow();
        let gap = imp.gap.borrow();
        f(match gap.as_ref() {
            Some(g) => InnerItems { head: &items[..g.at as usize], tail: &items[(g.at + g.k()) as usize..] },
            None => InnerItems { head: &items, tail: &[] },
        })
    }

    /// Put the stand-ins `items` into the list before the wrapped model's item `at`, or
    /// move them there (a change taking them out and one putting them in), or (`None`)
    /// take them out. A new `join` changes their section.
    pub(crate) fn set_gap(&self, gap: Option<(u32, Vec<glib::Object>, Join)>) {
        let imp = self.imp();
        let old = imp.gap.borrow().as_ref().map(|g| (g.at, g.items.clone(), g.join));
        match (&old, &gap) {
            (Some((a, items, j)), Some((b, new_items, nj))) if a == b && items == new_items => {
                if j != nj {
                    if let Some(g) = imp.gap.borrow_mut().as_mut() {
                        g.join = *nj;
                    }
                    // Their section and the ones on either side.
                    let lo = a.saturating_sub(1);
                    let hi = (a + items.len() as u32 + 1).min(self.n_items());
                    self.sections_changed(lo, hi - lo);
                }
                return;
            }
            _ => {}
        }
        if let Some((at, items, _)) = old {
            imp.gap.take();
            imp.apply(at, items.len() as u32, Vec::new());
            self.headers_changed(at);
        }
        if let Some((at, items, join)) = gap {
            let at = at.min(self.n_inner());
            if items.is_empty() {
                return;
            }
            imp.gap.replace(Some(Gap { at, items: items.clone(), join }));
            imp.apply(at, 0, items);
            self.headers_changed(at);
        }
    }

    /// The stand-ins went in or out before the wrapped model's item `at`. GTK 4.22 binds
    /// a section's header again only when an item is added at its start, and moves the
    /// start and end of only the first header it shows: the header of the section the
    /// stand-ins started would keep a stand-in when they leave, and the others their old
    /// start and end. The sections from theirs on changed for it, which binds those
    /// headers again (and nothing else).
    fn headers_changed(&self, at: u32) {
        let n = self.n_items();
        if n == 0 || !self.imp().model.borrow().as_ref().is_some_and(|m| m.is::<gtk::SectionModel>()) {
            return;
        }
        let (start, _) = self.section(at.saturating_sub(1).min(n - 1));
        self.sections_changed(start, n - start);
    }
}

impl Default for ListAnimatorModel {
    fn default() -> Self {
        glib::Object::new()
    }
}
