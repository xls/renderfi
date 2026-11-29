//! A live query as a renderfi data list (`<repeat each={path}>`).

use super::path_key;
use crate::live::{Diff, LiveQuery, Subscription};
use crate::model::Record;
use renderfi::{Row, Ui};
use std::sync::Arc;

/// Shows a live query in the data list `path`. A row's key is the
/// record's key ([`path_key`]) and its fields are the record's fields, so
/// `{item.title}` inside the repeat shows the field `title`.
pub struct ListView {
    sub: Subscription,
    path: String,
    names: Arc<[Arc<str>]>,
}

fn row(names: &[Arc<str>], r: &Record) -> Row {
    Row { key: path_key(r.key()), fields: names.iter().zip(r.values()).map(|(n, v)| (n.to_string(), v.clone())).collect() }
}

impl ListView {
    /// Fill the list `path` with the query's rows, and follow it.
    pub fn new(ui: &mut Ui, live: &LiveQuery, path: &str) -> ListView {
        let sub = live.subscribe();
        let mut v = ListView { sub, path: path.to_string(), names: live.field_names() };
        v.fill(ui);
        v
    }

    fn fill(&mut self, ui: &mut Ui) {
        let rows: Vec<Row> = self.sub.query().read().iter().map(|r| row(&self.names, r)).collect();
        let errors = ui.set_list(&self.path, rows);
        self.report(ui, errors);
    }

    fn report(&self, _ui: &mut Ui, errors: Vec<(renderfi::NodeId, renderfi::Error)>) {
        if let Some((n, e)) = errors.first() {
            rf_util::log_warn!("rf-store", "list {}: node {n:?}: {e}", self.path);
        }
    }

    /// Apply the query's changes to the list. Returns true if anything changed.
    pub fn sync(&mut self, ui: &mut Ui) -> bool {
        let diffs = self.sub.take();
        if diffs.is_empty() {
            return false;
        }
        // after a reset only the whole result counts (the diffs after it
        // are in the result already)
        if diffs.iter().any(|d| matches!(d, Diff::Reset)) {
            self.fill(ui);
            return true;
        }
        let mut errors = Vec::new();
        for d in diffs {
            match d {
                Diff::Insert { index, record } => errors.extend(ui.splice_list(&self.path, index, 0, vec![row(&self.names, &record)])),
                Diff::Remove { index, .. } => errors.extend(ui.splice_list(&self.path, index, 1, Vec::new())),
                Diff::Move { from, to, .. } => ui.move_list_row(&self.path, from, to),
                Diff::Update { before, after, .. } => {
                    let key = path_key(after.key());
                    for (i, (a, b)) in after.values().iter().zip(before.values()).enumerate() {
                        if a != b {
                            errors.extend(ui.set_data(&format!("{}.{key}.{}", self.path, self.names[i]), a.clone()));
                        }
                    }
                }
                Diff::Reset => {}
            }
        }
        self.report(ui, errors);
        true
    }

    /// The data path of the list.
    pub fn path(&self) -> &str {
        &self.path
    }
}
