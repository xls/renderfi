//! The history of the router: entries with what each screen looked like
//! when the user left it (scroll places, the focused node).

use crate::path::Location;

/// One entry of the history (one page the user saw).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub location: Location,
    /// A number of its own (`history.state.key` of React Router).
    pub key: u64,
    /// The app's state for this entry (`history.pushState(state, ...)`),
    /// as text. The router does not read it.
    pub state: Option<String>,
    /// Scroll places when the user left, by node place (see `crate::place`).
    pub(crate) scroll: Vec<(String, f32, f32)>,
    /// The focused node when the user left.
    pub(crate) focus: Option<String>,
}

/// The entries and where the user is among them.
#[derive(Clone, Debug, Default)]
pub struct History {
    entries: Vec<Entry>,
    index: usize,
    next_key: u64,
}

impl History {
    fn entry(&mut self, location: Location) -> Entry {
        self.next_key += 1;
        Entry { location, key: self.next_key, state: None, scroll: Vec::new(), focus: None }
    }

    /// Add an entry after the current one; the entries after it go (as
    /// `history.pushState`).
    pub fn push(&mut self, location: Location) {
        let e = self.entry(location);
        if self.entries.is_empty() {
            self.entries.push(e);
            self.index = 0;
            return;
        }
        self.entries.truncate(self.index + 1);
        self.entries.push(e);
        self.index += 1;
    }

    /// Change the current entry (as `history.replaceState`).
    pub fn replace(&mut self, location: Location) {
        let e = self.entry(location);
        match self.entries.get_mut(self.index) {
            Some(cur) => *cur = e,
            None => self.entries.push(e),
        }
    }

    /// Move by `delta` entries (as `history.go`). None, and no move, when
    /// that leaves the list.
    pub fn go(&mut self, delta: i32) -> Option<&Entry> {
        let to = self.index as i64 + delta as i64;
        if delta == 0 || to < 0 || to >= self.entries.len() as i64 {
            return None;
        }
        self.index = to as usize;
        self.entries.get(self.index)
    }

    /// Make entry `index` the current one with this location (a browser
    /// moved there: its `popstate`). Entries it does not know are added.
    pub(crate) fn set_at(&mut self, index: usize, location: Location) {
        while self.entries.len() <= index {
            let e = self.entry(Location::root());
            self.entries.push(e);
        }
        self.index = index;
        if self.entries[index].location != location {
            let e = self.entry(location);
            self.entries[index] = e;
        }
    }

    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.index)
    }

    pub(crate) fn current_mut(&mut self) -> Option<&mut Entry> {
        self.entries.get_mut(self.index)
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn can_go_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_replace_and_go() {
        let mut h = History::default();
        let l = Location::parse;
        h.push(l("/a"));
        h.push(l("/b"));
        h.push(l("/c"));
        assert_eq!((h.index(), h.len()), (2, 3));
        assert_eq!(h.go(-2).unwrap().location.path, "/a");
        assert!(h.go(-1).is_none());
        assert!(h.can_go_forward() && !h.can_go_back());
        // a push in the middle drops the entries after it
        h.push(l("/d"));
        assert_eq!(h.entries().iter().map(|e| e.location.path.as_str()).collect::<Vec<_>>(), ["/a", "/d"]);
        h.replace(l("/e"));
        assert_eq!(h.current().unwrap().location.path, "/e");
        assert_eq!(h.len(), 2);
        assert!(h.go(1).is_none());
        // a browser that moved to an entry the router has not seen
        h.set_at(4, l("/x"));
        assert_eq!((h.index(), h.len(), h.current().unwrap().location.path.as_str()), (4, 5, "/x"));
    }
}
