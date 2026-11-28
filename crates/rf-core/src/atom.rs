//! Interned strings. Built-in names have fixed ids (see `builtin::atoms`).

use std::collections::HashMap;
use std::sync::Arc;

/// An interned UTF-8 string. `Atom(0)` is the invalid atom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Atom(pub u32);

impl Atom {
    pub const NONE: Atom = Atom(0);
    pub fn is_none(self) -> bool {
        self.0 == 0
    }
}

/// String <-> atom table. Strings are never freed, so an atom's string
/// stays valid (and at a stable address) for the interner's lifetime.
#[derive(Debug)]
pub struct Interner {
    map: HashMap<Arc<str>, Atom>,
    names: Vec<Arc<str>>,
}

impl Interner {
    /// An interner pre-seeded with the built-in atom table (ids are stable).
    pub fn with_builtins() -> Self {
        let mut it = Interner { map: HashMap::new(), names: Vec::new() };
        for (i, s) in crate::builtin::ATOMS.iter().enumerate() {
            let a: Arc<str> = Arc::from(*s);
            it.names.push(a.clone());
            if i > 0 {
                it.map.insert(a, Atom(i as u32));
            }
        }
        it
    }

    pub fn intern(&mut self, s: &str) -> Atom {
        if s.is_empty() {
            return Atom::NONE;
        }
        if let Some(&a) = self.map.get(s) {
            return a;
        }
        let a = Atom(self.names.len() as u32);
        let arc: Arc<str> = Arc::from(s);
        self.names.push(arc.clone());
        self.map.insert(arc, a);
        a
    }

    pub fn lookup(&self, s: &str) -> Option<Atom> {
        self.map.get(s).copied()
    }

    pub fn name(&self, a: Atom) -> Option<&Arc<str>> {
        if a.0 == 0 {
            return None;
        }
        self.names.get(a.0 as usize)
    }

    /// About the bytes the table holds: the texts and both indexes.
    pub fn heap_bytes(&self) -> usize {
        let texts: usize = self.names.iter().map(|n| n.len() + 2 * size_of::<usize>()).sum();
        texts + rf_util::mem::vec_bytes(&self.names) + rf_util::mem::map_bytes(&self.map)
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.len() <= 1
    }
}
