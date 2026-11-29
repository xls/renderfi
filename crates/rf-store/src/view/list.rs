//! A live query as a renderfi list signal (`<repeat each={path}>`).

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
        ui.set_list(&self.path, rows);
    }

    /// Apply the query's changes to the list signal. Returns true if
    /// anything changed. An insert or a remove is a splice of one row, an
    /// update writes only the fields that changed: the readers of what
    /// changed run at the next flush, and nothing else.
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
        for d in diffs {
            match d {
                Diff::Insert { index, record } => ui.splice_list(&self.path, index, 0, vec![row(&self.names, &record)]),
                Diff::Remove { index, .. } => ui.splice_list(&self.path, index, 1, Vec::new()),
                Diff::Move { from, to, .. } => ui.move_list_row(&self.path, from, to),
                Diff::Update { before, after, .. } => {
                    let changed = after.values().iter().zip(before.values()).enumerate().filter(|(_, (a, b))| a != b);
                    let fields = changed.map(|(i, (a, _))| (self.names[i].to_string(), a.clone())).collect();
                    ui.patch_row(&self.path, &path_key(after.key()), fields);
                }
                Diff::Reset => {}
            }
        }
        true
    }

    /// The data path of the list.
    pub fn path(&self) -> &str {
        &self.path
    }
}
