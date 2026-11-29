//! Views: a live query shown in a widget, kept up to date by its diffs.
//!
//! Each view subscribes to a live query. Call its `sync` once per frame,
//! after [`crate::Store::apply`]: it takes the diffs and changes only the
//! rows they name.
//!
//! - [`ListView`]: a renderfi list signal, for `<repeat each={path}>`
//!   (feature `ui`). Inserted rows are built, removed rows destroyed,
//!   moved rows moved, and a changed field sets only the properties bound
//!   to it. Expressions over the list (`len(tasks)`, `count(tasks,
//!   "done")`) follow by themselves.
//! - [`RecordView`]: the first row of a query as a record signal
//!   (`{selected.title}`), for a detail panel.
//! - [`GridView`] (feature `widgets`): a data grid whose source is the
//!   live query itself. The grid reads only the rows in view; a change
//!   outside the view costs no paint.
//! - [`TreeView`] (feature `widgets`): a tree view, with a parent field
//!   giving the tree.
//! - [`ChartView`] (feature `charts`): one series of a chart from two
//!   fields (x and y). A changed y costs O(log n).

mod list;
pub use list::ListView;
mod record;
pub use record::RecordView;

#[cfg(feature = "widgets")]
mod grid;
#[cfg(feature = "widgets")]
pub use grid::GridView;

#[cfg(feature = "widgets")]
mod tree;
#[cfg(feature = "widgets")]
pub use tree::TreeView;

#[cfg(feature = "charts")]
mod chart;
#[cfg(feature = "charts")]
pub use chart::ChartView;

use crate::model::Key;

/// A record key as a data path segment: letters, digits, `_` and `-` stay;
/// any other byte becomes `_` and two hex digits.
pub fn path_key(key: &Key) -> String {
    let text = key.as_text();
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return text.into_owned();
    }
    let mut out = String::with_capacity(text.len() + 4);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' {
            out.push(b as char);
        } else {
            out.push_str(&format!("_{b:02x}"));
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}
