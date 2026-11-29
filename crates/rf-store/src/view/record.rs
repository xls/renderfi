//! One record of a live query as a renderfi record signal.

use crate::live::{LiveQuery, Subscription};
use renderfi::{Ui, Value};
use std::sync::Arc;

/// Keeps the first row of a live query in the signals below `path`: the
/// field `title` is the signal `<path>.title`, so `{selected.title}` in
/// markup shows it. For a detail panel: a query for one key, or a sorted
/// query whose first row is the one to show.
///
/// A change writes only the fields that have another value: only their
/// readers run. When the query has no row, the signals have no value.
pub struct RecordView {
    sub: Subscription,
    path: String,
    names: Arc<[Arc<str>]>,
    /// What the signals hold now, per field.
    shown: Vec<Value>,
}

impl RecordView {
    /// Fill the signals below `path` with the first row of the query, and follow it.
    pub fn new(ui: &mut Ui, live: &LiveQuery, path: &str) -> RecordView {
        let names = live.field_names();
        let mut v = RecordView { sub: live.subscribe(), path: path.to_string(), shown: vec![Value::Null; names.len()], names };
        v.show(ui);
        v
    }

    /// Write the fields of the first row that differ from what is shown.
    fn show(&mut self, ui: &mut Ui) -> bool {
        let first = self.sub.query().get(0);
        let mut changed = false;
        for (i, name) in self.names.iter().enumerate() {
            let now = first.as_ref().and_then(|r| r.values().get(i).cloned()).unwrap_or(Value::Null);
            if self.shown[i] != now {
                ui.set_data(&format!("{}.{name}", self.path), now.clone());
                self.shown[i] = now;
                changed = true;
            }
        }
        changed
    }

    /// Apply the query's changes to the signals. Returns true if a field changed.
    pub fn sync(&mut self, ui: &mut Ui) -> bool {
        if self.sub.take().is_empty() {
            return false;
        }
        self.show(ui)
    }

    /// The path of the record signal.
    pub fn path(&self) -> &str {
        &self.path
    }
}
