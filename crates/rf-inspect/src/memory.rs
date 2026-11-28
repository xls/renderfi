//! The protocol's `Memory` domain: where the app's memory goes
//! (`Memory.getUsage`), snapshots with details (`Memory.snapshot`) and
//! what grew between two (`Memory.diff`). See `Ui::memory_usage`.
//!
//! The agent keeps a `Monitor` that each `Memory.getUsage` samples: the
//! answer has the peak of every category and its change since the first
//! call, and leak hints (categories that only grew while the UI was idle).

use crate::agent::{Agent, Error, Outcome, Params};
use renderfi::Ui;
use renderfi::mem::{Monitor, Snapshot, changes_json};
use rf_util::Json;

/// Snapshots kept per connection; the oldest goes first.
const KEEP: usize = 16;

/// What the agent keeps for the `Memory` domain.
#[derive(Default)]
pub(crate) struct MemoryState {
    snapshots: Vec<(u64, Snapshot)>,
    next_id: u64,
    /// The monitor and `Ui::activity` at its last sample.
    monitor: Option<(Monitor, u64)>,
}

fn snapshot_summary(id: u64, s: &Snapshot) -> Json {
    Json::obj([("snapshotId", id.into()), ("time", s.time.into()), ("total", s.usage.total().into()), ("details", s.details.len().into())])
}

impl Agent {
    /// The methods of the `Memory` domain. `None`: `method` is not one of them.
    pub(crate) fn memory_call(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Option<Result<Outcome, Error>> {
        let p = Params(params);
        let done = match method {
            "Memory.getUsage" => {
                let usage = ui.memory_usage();
                let activity = ui.activity();
                let (monitor, last) = self.memory.monitor.get_or_insert_with(|| (Monitor::new(600.0), activity));
                let idle = *last == activity;
                *last = activity;
                monitor.sample(ui.now(), &usage, idle);
                let mut j = usage.to_json();
                let rows = monitor.rows().into_iter().map(|r| {
                    Json::obj([("category", r.category.into()), ("bytes", r.bytes.into()), ("count", r.count.into()), ("peak", r.peak.into()), ("change", (r.change as f64).into())])
                });
                j.set("rows", Json::arr(rows));
                let hints = monitor.leak_hints().into_iter().map(|h| {
                    Json::obj([("category", h.category.into()), ("samples", h.samples.into()), ("bytes", (h.bytes as f64).into()), ("count", (h.count as f64).into())])
                });
                j.set("leakHints", Json::arr(hints));
                if p.flag("text", false) {
                    j.set("text", usage.summary());
                }
                Ok(j)
            }
            "Memory.snapshot" => {
                let snapshot = ui.memory_snapshot();
                let m = &mut self.memory;
                m.next_id += 1;
                let mut j = snapshot_summary(m.next_id, &snapshot);
                if p.flag("details", false) {
                    j.set("snapshot", snapshot.to_json());
                }
                m.snapshots.push((m.next_id, snapshot));
                if m.snapshots.len() > KEEP {
                    m.snapshots.remove(0);
                }
                Ok(j)
            }
            "Memory.getSnapshots" => Ok(Json::obj([("snapshots", Json::arr(self.memory.snapshots.iter().map(|(id, s)| snapshot_summary(*id, s))))])),
            "Memory.diff" => (|| {
                let find = |id: u64| self.memory.snapshots.iter().find(|s| s.0 == id).map(|s| &s.1).ok_or_else(|| Error::params(format!("no snapshot {id} (Memory.getSnapshots lists them)")));
                let from = params.get("from").as_u64().or_else(|| self.memory.snapshots.last().map(|s| s.0)).ok_or_else(|| Error::params("take a snapshot first (Memory.snapshot)"))?;
                let now;
                let to = match params.get("to").as_u64() {
                    Some(id) => find(id)?,
                    None => {
                        now = ui.memory_snapshot();
                        &now
                    }
                };
                let before = find(from)?;
                let limit = params.get("limit").as_u64().unwrap_or(100) as usize;
                let changes = before.diff(to);
                let grew: i64 = to.usage.total() as i64 - before.usage.total() as i64;
                let shown = &changes[..changes.len().min(limit)];
                Ok(Json::obj([("from", from.into()), ("total", (grew as f64).into()), ("changes", changes_json(shown)), ("more", (changes.len() - shown.len()).into())]))
            })(),
            _ => return None,
        };
        Some(done.map(Outcome::Done))
    }
}
