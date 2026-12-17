//! Ids: a number per object from one counter per process, given on first sight, kept on
//! the object (qdata) and never reused.

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::{glib, prelude::*};

const KEY: &str = "gtk-smth-agent-id";

#[derive(Default)]
struct Registry {
    /// The last id given (ids start at 1).
    last: u64,
    objects: HashMap<u64, glib::WeakRef<glib::Object>>,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::default();
}

/// The id of `object`, given now if it has none.
pub fn id_of(object: &impl IsA<glib::Object>) -> u64 {
    let object = object.as_ref();
    // SAFETY: only this module sets the key, always to a `u64`.
    if let Some(id) = unsafe { object.data::<u64>(KEY).map(|p| *p.as_ref()) } {
        return id;
    }
    REGISTRY.with_borrow_mut(|r| {
        r.last += 1;
        let id = r.last;
        // SAFETY: as above.
        unsafe { object.set_data(KEY, id) };
        r.objects.insert(id, object.downgrade());
        id
    })
}

/// What an id stands for.
pub enum Lookup {
    Live(glib::Object),
    /// Given once; its object is gone.
    Gone,
    /// Never given.
    Unknown,
}

pub fn lookup(id: u64) -> Lookup {
    REGISTRY.with_borrow_mut(|r| match r.objects.get(&id).map(|w| w.upgrade()) {
        Some(Some(o)) => Lookup::Live(o),
        Some(None) => {
            r.objects.remove(&id);
            Lookup::Gone
        }
        None if id >= 1 && id <= r.last => Lookup::Gone,
        None => Lookup::Unknown,
    })
}

/// Forget the objects that are gone (their ids still answer `gone`).
pub fn prune() {
    REGISTRY.with_borrow_mut(|r| r.objects.retain(|_, w| w.upgrade().is_some()));
}
