//! Memory reports of a `Ui` (`Ui::memory_usage`, `Ui::memory_snapshot`)
//! and the `RF_MEMORY_LOG` summary.
//!
//! Nothing here runs unless someone asks: the sizes come from the
//! capacities of the `Ui`'s vectors and maps at the moment of the call.
//! The process's counters (`rf_util::mem::Counter`: GPU memory, the
//! renderers' glyph and image caches) are added to every report.
//!
//! Categories (`group/name`):
//!
//! - `nodes/tree`, `nodes/names`: the node tree, atoms and class lists.
//! - `styles/computed` (styles shared by nodes count once),
//!   `styles/cascade`, `styles/variables`, `styles/stylesheets`.
//! - `layout/boxes`, `layout/cache`.
//! - `display/list`, `display/kept pieces`, `display/layer pictures`,
//!   `display/drawings`: a list shared by several counts once, at the
//!   first of these that holds it (widgets first, then drawings, kept
//!   pieces, layer pictures, the list).
//! - `text/layouts`, `text/font data` (fonts on the heap), `text/font
//!   files` (fonts mapped from their files: pages the system can drop).
//! - `images/decoded` (app images by name), `images/vectors` (SVG).
//! - `widgets/state`: native widgets by type: their struct, what
//!   `NativeWidget::heap_bytes` says and their caches.
//! - `data/bindings`: data values, bindings and lists.
//! - `data/virtual lists`: the measures and places of the rows of virtual lists.
//! - Counters of the process: `text/glyph masks (cpu)`, `images/cpu
//!   renderer copies`, `gpu/vulkan/images` and the like.

use crate::Ui;
use rf_util::FastSet;
use rf_util::mem::{Monitor, Snapshot, Usage, bytes_text, change_text, map_bytes, vec_bytes};
use rf_util::time::Instant;

impl Ui {
    /// Bytes per category of this `Ui` and of the process's memory
    /// counters (see `rf_util::mem`). Costs a walk over the nodes and the
    /// caches: call it now and then (a profiler samples a few times a
    /// second), not in every frame.
    pub fn memory_usage(&self) -> Usage {
        self.memory_report(false).usage
    }

    /// [`Ui::memory_usage`] with details: nodes by type, images and vector
    /// images by name, widgets by type. Compare two with
    /// `Snapshot::diff`. `time` is [`Ui::now`].
    pub fn memory_snapshot(&self) -> Snapshot {
        self.memory_report(true)
    }

    fn memory_report(&self, details: bool) -> Snapshot {
        let mut out = Snapshot { time: self.now(), ..Snapshot::default() };
        self.ctx.memory(&mut out, details);
        // lists shared by several owners count once
        let mut seen: FastSet<usize> = FastSet::default();

        // native widgets, by type
        let native = self.native.borrow();
        let mut widgets = native.table_bytes();
        let instances = native.memory(&mut seen);
        for &(node, bytes) in &instances {
            widgets += bytes;
            if details {
                let name = self.ctx.type_info(node).and_then(|t| self.ctx.atom_name(t.name));
                out.detail("widgets/state", name.as_deref().unwrap_or("?"), bytes, 1);
            }
        }
        out.usage.add("widgets/state", widgets, instances.len());
        drop(native);

        // canvas drawings
        let mut drawings = map_bytes(&self.drawings);
        for (name, d) in &self.drawings {
            let bytes = d.memory(&mut seen) + name.capacity();
            drawings += bytes;
            if details {
                out.detail("display/drawings", name, bytes, 1);
            }
        }
        out.usage.add("display/drawings", drawings, self.drawings.len());

        // styles, layout, text layouts, the display list
        self.frame.memory(&mut out, &mut seen);
        let rules: usize = self.sheets.iter().map(|(_, s)| s.rules.len()).sum();
        let sheet_bytes: usize = self
            .sheets
            .iter()
            .map(|(name, s)| {
                let rules: usize = s.rules.iter().map(|r| size_of::<rf_markup::Rule>() + vec_bytes(&r.selectors) + r.declarations.iter().map(|d| size_of::<rf_markup::Declaration>() + d.name.capacity() + d.value.capacity()).sum::<usize>()).sum();
                name.capacity() + rules + vec_bytes(&s.keyframes)
            })
            .sum();
        out.usage.add("styles/stylesheets", sheet_bytes + vec_bytes(&self.sheets), rules);

        // fonts: on the heap, or mapped from their files
        let (heap, mapped, fonts) = self.fonts.memory();
        out.usage.add("text/font data", heap, fonts);
        out.usage.add("text/font files", mapped, 0);

        // app images, each picture once
        let mut pictures: FastSet<usize> = FastSet::default();
        let mut image_bytes = map_bytes(&self.images);
        let mut images = 0;
        for (name, image) in &self.images {
            let bytes = if pictures.insert(std::sync::Arc::as_ptr(image) as usize) { size_of::<rf_render::Image>() + vec_bytes(&image.pixels) } else { 0 };
            image_bytes += bytes + name.capacity();
            images += 1;
            if details {
                out.detail("images/decoded", name, bytes, 1);
            }
        }
        out.usage.add("images/decoded", image_bytes, images);
        let vectors = self.vectors.memory();
        out.usage.add("images/vectors", vectors.iter().map(|v| v.1).sum(), vectors.len());
        if details {
            for (name, bytes) in &vectors {
                out.detail("images/vectors", name, *bytes, 1);
            }
        }

        let (data, values) = self.signals.memory();
        out.usage.add("data/bindings", data, values);
        // virtual lists: measures and places of rows (virtual_list.rs)
        let virt: Vec<usize> = self.data.repeats.values().flatten().filter_map(|r| r.virt.as_ref().map(|v| v.heap_bytes())).collect();
        if !virt.is_empty() {
            out.usage.add("data/virtual lists", virt.iter().sum(), virt.len());
        }

        out.usage.add_counters();
        out.usage.heap = rf_trace::heap();
        out
    }

    /// A number that changes whenever the UI did work that may change its
    /// memory: its nodes, their properties or the styles changed. A memory
    /// sample is "idle" when this did not move since the last one.
    pub fn activity(&self) -> u64 {
        self.ctx.structure_version().wrapping_add(self.ctx.paint_version()).wrapping_add(self.style_version())
    }

    /// Print a memory summary to stderr every `seconds` (`None`: never).
    /// The default comes from the environment variable `RF_MEMORY_LOG`:
    /// the seconds between summaries (`on` or any other text: 5).
    pub fn set_memory_log(&mut self, seconds: Option<f64>) {
        self.memory_log = seconds.map(|s| Box::new(MemoryLog::new(s)));
    }

    pub(crate) fn memory_log_tick(&mut self) {
        let Some(log) = &self.memory_log else { return };
        if Instant::now() < log.next {
            return;
        }
        let (usage, activity, now) = (self.memory_usage(), self.activity(), self.now());
        let log = self.memory_log.as_mut().expect("checked above");
        eprintln!("{}", log.summary(now, &usage, activity));
    }
}

/// The state of `RF_MEMORY_LOG`.
pub(crate) struct MemoryLog {
    every: f64,
    next: Instant,
    monitor: Monitor,
    /// [`Ui::activity`] at the last summary.
    activity: Option<u64>,
    last_total: Option<u64>,
}

impl MemoryLog {
    fn new(seconds: f64) -> MemoryLog {
        MemoryLog { every: seconds.max(0.1), next: Instant::now(), monitor: Monitor::new(3600.0), activity: None, last_total: None }
    }

    /// `RF_MEMORY_LOG` set: a log with its period.
    pub(crate) fn from_env() -> Option<Box<MemoryLog>> {
        // (`1` is "on": every 5 seconds)
        let seconds = match rf_util::env::number::<f64>("RF_MEMORY_LOG")? {
            s if s <= 0.0 => return None,
            1.0 => 5.0,
            s => s,
        };
        Some(Box::new(MemoryLog::new(seconds)))
    }

    fn summary(&mut self, now: f64, usage: &Usage, activity: u64) -> String {
        self.next = Instant::now() + std::time::Duration::from_secs_f64(self.every);
        let idle = self.activity == Some(activity);
        self.activity = Some(activity);
        self.monitor.sample(now, usage, idle);
        let total = usage.total();
        let change = self.last_total.map(|t| format!(" ({} since the last)", change_text(total as i64 - t as i64))).unwrap_or_default();
        self.last_total = Some(total);
        let mut s = format!("[rf memory] {}{change}", bytes_text(total));
        if let Some(h) = usage.heap {
            s += &format!(", heap {} in {} blocks", bytes_text(h.live), h.blocks);
        }
        for (group, bytes) in usage.groups().iter().filter(|g| g.1 > 0) {
            s += &format!(" | {group} {}", bytes_text(*bytes));
        }
        for row in self.monitor.rows().iter().filter(|r| r.bytes > 0) {
            s += &format!("\n  {:<30} {:>10}  peak {:>10}  {:>11}  {:>7}", row.category, bytes_text(row.bytes), bytes_text(row.peak), change_text(row.change), row.count);
        }
        for hint in self.monitor.leak_hints() {
            s += &format!("\n  leak? {} grew {} ({:+} items) in {} idle samples", hint.category, change_text(hint.bytes), hint.count, hint.samples);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `RF_MEMORY_LOG` summary: the total and its change, a line per
    /// category, and a leak hint after idle growth.
    #[test]
    fn the_log_summary_tells_totals_changes_and_hints() {
        let mut log = MemoryLog::new(1.0);
        let mut usage = Usage::new();
        usage.add("nodes/tree", 1000, 10);
        usage.add("images/decoded", 0, 0);
        let first = log.summary(0.0, &usage, 7);
        assert!(first.starts_with("[rf memory] 1000 B | nodes 1000 B"), "{first}");
        assert!(first.contains("\n  nodes/tree "));
        let mut last = String::new();
        for i in 1..8 {
            usage.entries[1].bytes += 256;
            usage.entries[1].count += 1;
            last = log.summary(i as f64, &usage, 7);
        }
        assert!(last.contains("(+256 B since the last)"), "{last}");
        assert!(last.contains("leak? images/decoded grew +1.5 KB (+6 items) in 6 idle samples"), "{last}");
        assert!(log.next > Instant::now(), "the next summary waits");
    }

    #[test]
    fn the_log_can_be_set_in_code() {
        let mut ui = Ui::with_threads(1);
        ui.set_memory_log(Some(0.5));
        assert!(ui.memory_log.as_ref().is_some_and(|l| l.every == 0.5));
        ui.set_memory_log(None);
        assert!(ui.memory_log.is_none());
    }
}
