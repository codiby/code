//! Parse results kept per distinct source text. A message's text is
//! re-rendered every frame it is on screen but changes far less often, so
//! fence splitting, figure grammars and syntax tokens are worked out once.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Entries kept before the cache starts over.
const CAP: usize = 8000;

thread_local! {
    static MEMO: RefCell<HashMap<(&'static str, u64), Rc<dyn Any>>> = RefCell::new(HashMap::new());
}

pub fn hash(parts: &[&str]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in parts {
        p.hash(&mut h);
    }
    h.finish()
}

/// `f(source)`, computed once per (`kind`, `source`).
pub fn memo<T: 'static>(kind: &'static str, source: &str, f: impl FnOnce(&str) -> T) -> Rc<T> {
    memo_key(kind, hash(&[source]), || f(source))
}

/// `f()`, computed once per (`kind`, `key`).
pub fn memo_key<T: 'static>(kind: &'static str, key: u64, f: impl FnOnce() -> T) -> Rc<T> {
    if let Some(hit) = MEMO.with(|m| m.borrow().get(&(kind, key)).cloned()).and_then(|v| v.downcast::<T>().ok()) {
        return hit;
    }
    let v = Rc::new(f());
    MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() >= CAP {
            m.clear();
        }
        m.insert((kind, key), v.clone() as Rc<dyn Any>);
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::prelude::v1::test;

    #[test]
    fn computes_once_per_source_and_kind() {
        let calls = Cell::new(0);
        let f = |s: &str| {
            calls.set(calls.get() + 1);
            s.len()
        };
        assert_eq!(*memo("t-len", "abc", f), 3);
        assert_eq!(*memo("t-len", "abc", f), 3);
        assert_eq!(calls.get(), 1);
        assert_eq!(*memo("t-len", "abcd", f), 4);
        assert_eq!(*memo("t-len2", "abc", f), 3);
        assert_eq!(calls.get(), 3);
    }
}
