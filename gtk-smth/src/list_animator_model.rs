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

use std::cell::RefCell;
use std::rc::Rc;

use gtk::{gio, glib, prelude::*, subclass::prelude::*};

/// One `items-changed` of the wrapped model, as the animator sees it before the list view
/// does: the items as they were and the ones that come in.
pub(crate) struct Change<'a> {
    /// The items before the change (what the list view still shows).
    pub(crate) before: &'a [glib::Object],
    pub(crate) position: u32,
    pub(crate) removed: u32,
    pub(crate) added: &'a [glib::Object],
}

type ChangeHook = Rc<dyn Fn(&Change<'_>)>;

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
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ListAnimatorModel {
        const NAME: &'static str = "SmthListAnimatorModel";
        type Type = super::ListAnimatorModel;
        type Interfaces = (gio::ListModel, gtk::SelectionModel, gtk::SectionModel);
    }

    #[glib::derived_properties]
    impl ObjectImpl for ListAnimatorModel {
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
            match self.selection() {
                Some(s) => s.selection_in_range(position, n_items),
                None => gtk::Bitset::new_empty(),
            }
        }

        fn is_selected(&self, position: u32) -> bool {
            self.selection().is_some_and(|s| s.is_selected(position))
        }

        fn select_all(&self) -> bool {
            self.selection().is_some_and(|s| s.select_all())
        }

        fn select_item(&self, position: u32, unselect_rest: bool) -> bool {
            self.selection().is_some_and(|s| s.select_item(position, unselect_rest))
        }

        fn select_range(&self, position: u32, n_items: u32, unselect_rest: bool) -> bool {
            self.selection().is_some_and(|s| s.select_range(position, n_items, unselect_rest))
        }

        fn set_selection(&self, selected: &gtk::Bitset, mask: &gtk::Bitset) -> bool {
            self.selection().is_some_and(|s| s.set_selection(selected, mask))
        }

        fn unselect_all(&self) -> bool {
            self.selection().is_some_and(|s| s.unselect_all())
        }

        fn unselect_item(&self, position: u32) -> bool {
            self.selection().is_some_and(|s| s.unselect_item(position))
        }

        fn unselect_range(&self, position: u32, n_items: u32) -> bool {
            self.selection().is_some_and(|s| s.unselect_range(position, n_items))
        }
    }

    impl SectionModelImpl for ListAnimatorModel {
        fn section(&self, position: u32) -> (u32, u32) {
            if let Some(sections) = self.model.borrow().as_ref().and_then(|m| m.dynamic_cast_ref::<gtk::SectionModel>()) {
                return sections.section(position);
            }
            // Like gtk_list_model_get_section() for a model without sections.
            let n = self.n_items();
            if position >= n { (n, u32::MAX) } else { (0, n) }
        }
    }

    impl ListAnimatorModel {
        fn selection(&self) -> Option<gtk::SelectionModel> {
            self.model.borrow().as_ref().and_then(|m| m.clone().downcast::<gtk::SelectionModel>().ok())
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
            self.model.replace(model.clone());
            let added: Vec<glib::Object> = model.as_ref().map(|m| m.iter::<glib::Object>().filter_map(Result::ok).collect()).unwrap_or_default();
            let removed = self.items.borrow().len() as u32;
            self.apply(0, removed, added);

            if let Some(model) = &model {
                let weak = obj.downgrade();
                let mut ids = vec![model.connect_items_changed(move |model, position, removed, added| {
                    if let Some(obj) = weak.upgrade() {
                        let added = (position..position + added).filter_map(|i| model.item(i)).collect();
                        obj.imp().apply(position, removed, added);
                    }
                })];
                if let Some(selection) = model.dynamic_cast_ref::<gtk::SelectionModel>() {
                    let weak = obj.downgrade();
                    ids.push(selection.connect_selection_changed(move |_, position, n| {
                        if let Some(obj) = weak.upgrade() {
                            obj.selection_changed(position, n);
                        }
                    }));
                }
                if let Some(sections) = model.dynamic_cast_ref::<gtk::SectionModel>() {
                    let weak = obj.downgrade();
                    ids.push(sections.connect_sections_changed(move |_, position, n| {
                        if let Some(obj) = weak.upgrade() {
                            obj.sections_changed(position, n);
                        }
                    }));
                }
                self.handlers.replace(ids);
            }
            obj.notify_model();
        }

        /// Tell the animator, then take the change over and pass it on.
        fn apply(&self, position: u32, removed: u32, added: Vec<glib::Object>) {
            if removed == 0 && added.is_empty() {
                return;
            }
            let hook = self.hook.borrow().clone();
            if let Some(hook) = hook
                && !self.in_hook.get()
            {
                self.in_hook.set(true);
                let before = self.items.borrow();
                hook(&Change { before: &before, position, removed, added: &added });
                drop(before);
                self.in_hook.set(false);
            }
            let n_added = added.len() as u32;
            {
                let mut items = self.items.borrow_mut();
                let start = (position as usize).min(items.len());
                let end = (start + removed as usize).min(items.len());
                items.splice(start..end, added);
            }
            self.obj().items_changed(position, removed, n_added);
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
    /// was drawn. The original model is [`model`](Self::model).
    pub struct ListAnimatorModel(ObjectSubclass<imp::ListAnimatorModel>)
        @implements gio::ListModel, gtk::SelectionModel, gtk::SectionModel;
}

impl ListAnimatorModel {
    /// A pass-through model around `model`.
    pub fn new(model: Option<&impl IsA<gio::ListModel>>) -> Self {
        glib::Object::builder().property("model", model.map(|m| m.as_ref().clone())).build()
    }

    pub(crate) fn set_hook(&self, hook: Option<ChangeHook>) {
        self.imp().hook.replace(hook);
    }

    /// The items as the list view has them (cheap: the list keeps them).
    pub(crate) fn items(&self) -> std::cell::Ref<'_, Vec<glib::Object>> {
        self.imp().items.borrow()
    }
}

impl Default for ListAnimatorModel {
    fn default() -> Self {
        glib::Object::new()
    }
}
