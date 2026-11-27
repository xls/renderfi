//! What the memory pane shows: the app's memory by category with peaks and
//! changes, a history of the total, snapshots and their diff, leak hints,
//! and the allocations per zone (with rf-trace's feature `alloc`). No UI
//! code: the `profiler-memory` widget paints this.
//!
//! The viewer samples the app's `Ui::memory_usage` twice a second while
//! it is open and not paused. A sample is idle when `Ui::activity` did not
//! move since the one before: counts that only grow in idle samples are
//! leak hints.

use renderfi::Ui;
use renderfi::mem::{Change, LeakHint, Monitor, Row, Snapshot, Usage};

/// Seconds between two samples.
pub const SAMPLE_EVERY: f64 = 0.5;

/// What the memory pane lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoryView {
    /// The categories: bytes, peak, change since the viewer opened, count.
    #[default]
    Table,
    /// What grew from the last snapshot to the diff.
    Diff,
    /// Allocations per zone in the frames on show (rf-trace's feature `alloc`).
    Allocs,
}

/// The memory pane's state.
pub struct MemoryModel {
    pub monitor: Monitor,
    /// `Ui::activity` at the last sample.
    activity: Option<u64>,
    /// The newest sample.
    pub usage: Usage,
    pub hints: Vec<LeakHint>,
    /// The snapshot to compare with.
    pub snapshot: Option<Snapshot>,
    /// The last diff: the times of both snapshots, and what changed.
    pub diff: Option<(f64, f64, Vec<Change>)>,
    pub view: MemoryView,
    /// `Ui::now` of the last sample.
    pub sampled: f64,
}

impl Default for MemoryModel {
    fn default() -> Self {
        MemoryModel { monitor: Monitor::new(600.0), activity: None, usage: Usage::default(), hints: Vec::new(), snapshot: None, diff: None, view: MemoryView::Table, sampled: f64::MIN }
    }
}

impl MemoryModel {
    /// Sample the app's memory now.
    pub fn sample(&mut self, app: &Ui) {
        let usage = app.memory_usage();
        let activity = app.activity();
        let idle = self.activity == Some(activity);
        self.activity = Some(activity);
        self.sampled = app.now();
        self.monitor.sample(self.sampled, &usage, idle);
        self.hints = self.monitor.leak_hints();
        self.usage = usage;
    }

    /// The categories that hold something, the largest first.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = self.monitor.rows().into_iter().filter(|r| r.bytes > 0 || r.peak > 0).collect();
        rows.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.category.cmp(&b.category)));
        rows
    }

    /// True when `category` has a leak hint.
    pub fn hinted(&self, category: &str) -> bool {
        self.hints.iter().any(|h| h.category == category)
    }

    /// Take the snapshot the next diff compares with.
    pub fn take_snapshot(&mut self, app: &Ui) {
        self.snapshot = Some(app.memory_snapshot());
    }

    /// Compare the snapshot with the app now, and show the diff. Without a
    /// snapshot this takes one first (the diff is then empty).
    pub fn diff_now(&mut self, app: &Ui) {
        let now = app.memory_snapshot();
        let before = self.snapshot.get_or_insert_with(|| now.clone());
        self.diff = Some((before.time, now.time, before.diff(&now)));
        self.view = MemoryView::Diff;
    }
}
