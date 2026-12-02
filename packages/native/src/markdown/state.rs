//! State of the interactive figures (stepper positions, picked choices,
//! expanded code), keyed by block id. Kept for the life of the process so it
//! survives switching sessions, the way the web keeps it in component state
//! and localStorage.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static STORE: RefCell<HashMap<String, Box<dyn Any>>> = RefCell::new(HashMap::new());
}

pub fn get<T: Clone + Default + 'static>(key: &str) -> T {
    STORE.with(|s| s.borrow().get(key).and_then(|v| v.downcast_ref::<T>()).cloned().unwrap_or_default())
}

pub fn set<T: 'static>(key: &str, value: T) {
    STORE.with(|s| s.borrow_mut().insert(key.to_owned(), Box::new(value)));
}
