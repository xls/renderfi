//! Memory accounting: where an app's memory goes, and whether it grows.
//!
//! Two ways to count, both cheap:
//!
//! - **Counters** ([`Counter`]): a static byte and item count that the code
//!   which owns some memory changes when it makes or frees a big buffer (a
//!   GPU texture, an atlas page). Each change is one relaxed atomic add; a
//!   counter that is never changed costs nothing. An owner that knows its
//!   own size keeps a [`Gauge`]: it sets its size when it likes (once per
//!   frame) and the gauge gives the difference to the counter. A dropped
//!   gauge gives its bytes back, so counters cannot drift.
//! - **Reports**: data that one object owns (the node tree of a `Ui`) is
//!   measured only when someone asks, from the sizes of its vectors and
//!   maps. Nothing runs while nobody asks.
//!
//! [`Usage`] is the result: bytes and items per category, such as
//! `"nodes/tree"` or `"gpu/vulkan/images"` (the part before the first `/`
//! is the group). [`Usage::globals`] has all counters; `renderfi`'s
//! `Ui::memory_usage` adds what the `Ui` owns. A [`Snapshot`] also has
//! details (nodes by type, images by name) and [`Snapshot::diff`] tells
//! what grew between two. A [`Monitor`] keeps a history of totals, the
//! peak of each category, and finds counts that only grow while the UI is
//! idle ([`Monitor::leak_hints`]).
//!
//! The sizes are what the data structures hold (capacities, buffer sizes),
//! not what the allocator adds around them. The total heap of the process
//! comes from rf-trace's counting allocator (feature `alloc`), when the app
//! installs it.

use crate::Json;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

// ---- counters -------------------------------------------------------------------

/// A live byte and item count for one category, changed where the memory
/// is owned. Make it a `static`:
///
/// ```
/// use rf_util::mem::Counter;
/// static TEXTURES: Counter = Counter::new("gpu/demo/textures");
/// TEXTURES.add(4096);
/// TEXTURES.sub(4096);
/// assert_eq!((TEXTURES.bytes(), TEXTURES.count()), (0, 0));
/// ```
pub struct Counter {
    name: &'static str,
    bytes: AtomicI64,
    count: AtomicI64,
    listed: AtomicBool,
}

static COUNTERS: Mutex<Vec<&'static Counter>> = Mutex::new(Vec::new());

impl Counter {
    pub const fn new(name: &'static str) -> Counter {
        Counter { name, bytes: AtomicI64::new(0), count: AtomicI64::new(0), listed: AtomicBool::new(false) }
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// One more item of `bytes`.
    #[inline]
    pub fn add(&'static self, bytes: usize) {
        self.change(bytes as i64, 1);
    }

    /// One item of `bytes` less.
    #[inline]
    pub fn sub(&'static self, bytes: usize) {
        self.change(-(bytes as i64), -1);
    }

    /// Change the bytes and the item count by these amounts.
    #[inline]
    pub fn change(&'static self, bytes: i64, count: i64) {
        if !self.listed.load(Ordering::Relaxed) {
            self.list();
        }
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        self.count.fetch_add(count, Ordering::Relaxed);
    }

    #[cold]
    fn list(&'static self) {
        let mut all = COUNTERS.lock().unwrap_or_else(|e| e.into_inner());
        if !self.listed.swap(true, Ordering::Relaxed) {
            all.push(self);
        }
    }

    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed).max(0) as u64
    }

    pub fn count(&self) -> u64 {
        self.count.load(Ordering::Relaxed).max(0) as u64
    }
}

/// Every counter that was changed at least once.
pub fn counters() -> Vec<&'static Counter> {
    COUNTERS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// One owner's share of a [`Counter`]: the owner sets its current size and
/// the gauge adds the difference to the counter. Dropping the gauge takes
/// its share out again.
pub struct Gauge {
    counter: &'static Counter,
    bytes: usize,
    count: usize,
}

impl Gauge {
    pub const fn new(counter: &'static Counter) -> Gauge {
        Gauge { counter, bytes: 0, count: 0 }
    }

    /// The owner now holds `bytes` in `count` items. Costs nothing when
    /// nothing changed.
    #[inline]
    pub fn set(&mut self, bytes: usize, count: usize) {
        if bytes != self.bytes || count != self.count {
            self.counter.change(bytes as i64 - self.bytes as i64, count as i64 - self.count as i64);
            (self.bytes, self.count) = (bytes, count);
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

impl Drop for Gauge {
    fn drop(&mut self) {
        self.set(0, 0);
    }
}

impl std::fmt::Debug for Gauge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Gauge({}: {} bytes, {})", self.counter.name, self.bytes, self.count)
    }
}

static WATCHED: AtomicBool = AtomicBool::new(false);

/// True once something has asked for memory numbers ([`Usage::globals`]).
/// The memory of the device in bytes (RAM, not what is free), when the
/// system says: `/proc/meminfo` on Linux and Android, `hw.memsize` on
/// Apple systems. `None` elsewhere (Windows, the web). Read once per call:
/// for a setting at start (a cache's budget), not per frame.
pub fn physical_memory() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
        let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        unsafe extern "C" {
            fn sysctlbyname(name: *const std::ffi::c_char, oldp: *mut std::ffi::c_void, oldlenp: *mut usize, newp: *mut std::ffi::c_void, newlen: usize) -> std::ffi::c_int;
        }
        let mut bytes: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        // SAFETY: the name ends with a nul byte; `bytes` has room for the
        // u64 the system writes, and `len` says so.
        let r = unsafe { sysctlbyname(c"hw.memsize".as_ptr(), (&mut bytes as *mut u64).cast(), &mut len, std::ptr::null_mut(), 0) };
        (r == 0 && bytes > 0).then_some(bytes)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")))]
    {
        None
    }
}

/// Owners whose size is costly to read (a GPU driver call) update their
/// gauges only then.
#[inline]
pub fn watched() -> bool {
    WATCHED.load(Ordering::Relaxed)
}

// ---- the machine ------------------------------------------------------------------

/// The bytes of memory the machine has (RAM), when the system says it:
/// Linux and Android (`MemTotal` of `/proc/meminfo`), macOS and iOS
/// (`hw.memsize`), Windows (`GlobalMemoryStatusEx`). `None` elsewhere (a
/// web page cannot ask). Read once and kept.
pub fn system_memory() -> Option<u64> {
    static BYTES: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *BYTES.get_or_init(read_system_memory)
}

/// The number of `MemTotal:   16303428 kB` in the text of `/proc/meminfo`, in bytes.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn meminfo_total(text: &str) -> Option<u64> {
    let line = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
    let kb: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kb * 1024)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read_system_memory() -> Option<u64> {
    meminfo_total(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

#[cfg(target_vendor = "apple")]
fn read_system_memory() -> Option<u64> {
    unsafe extern "C" {
        fn sysctlbyname(name: *const std::ffi::c_char, old: *mut std::ffi::c_void, old_len: *mut usize, new: *mut std::ffi::c_void, new_len: usize) -> std::ffi::c_int;
    }
    let mut bytes = 0u64;
    let mut len = size_of::<u64>();
    // SAFETY: `hw.memsize` is a 64 bit number, and `len` says how much room there is.
    let ok = unsafe { sysctlbyname(c"hw.memsize".as_ptr(), (&mut bytes as *mut u64).cast(), &mut len, std::ptr::null_mut(), 0) };
    (ok == 0 && bytes > 0).then_some(bytes)
}

#[cfg(windows)]
fn read_system_memory() -> Option<u64> {
    /// `MEMORYSTATUSEX`.
    #[repr(C)]
    struct Status {
        length: u32,
        load: u32,
        total_physical: u64,
        rest: [u64; 6],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut Status) -> i32;
    }
    let mut status = Status { length: size_of::<Status>() as u32, load: 0, total_physical: 0, rest: [0; 6] };
    // SAFETY: the struct has the size it says.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0 && status.total_physical > 0).then_some(status.total_physical)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple", windows)))]
fn read_system_memory() -> Option<u64> {
    None
}

#[cfg(test)]
mod system_tests {
    #[test]
    fn the_memory_of_the_machine() {
        assert_eq!(super::meminfo_total("MemFree: 1 kB\nMemTotal:       16303428 kB\n"), Some(16303428 * 1024));
        assert_eq!(super::meminfo_total("MemTotal: many"), None);
        if cfg!(any(target_os = "linux", windows, target_vendor = "apple")) {
            assert!(super::system_memory().is_some_and(|m| m > 64 << 20));
        }
    }
}

// ---- sizes ------------------------------------------------------------------------

/// The bytes a vector holds (its capacity).
pub fn vec_bytes<T>(v: &Vec<T>) -> usize {
    v.capacity() * size_of::<T>()
}

/// About the bytes a hash map holds: per slot the key, the value and a
/// control byte.
pub fn map_bytes<K, V, S>(m: &std::collections::HashMap<K, V, S>) -> usize {
    m.capacity() * (size_of::<K>() + size_of::<V>() + 1)
}

/// About the bytes a hash set holds.
pub fn set_bytes<K, S>(m: &std::collections::HashSet<K, S>) -> usize {
    m.capacity() * (size_of::<K>() + 1)
}

// ---- usage ------------------------------------------------------------------------

/// Bytes and items of one category.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// `group/name`, such as `"text/glyph masks"`.
    pub category: String,
    pub bytes: u64,
    pub count: u64,
}

impl Entry {
    /// The part before the first `/`.
    pub fn group(&self) -> &str {
        self.category.split('/').next().unwrap_or("")
    }
}

/// What the process's allocator counted (rf-trace's counting allocator).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Heap {
    /// Bytes allocated and not freed.
    pub live: u64,
    /// Allocations not freed.
    pub blocks: u64,
    /// Allocations made so far.
    pub allocs: u64,
}

/// Bytes per category. See the module text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// In the order they were added; one entry per category.
    pub entries: Vec<Entry>,
    /// The whole heap, when the counting allocator is installed. It holds
    /// most of the CPU entries too, so it is not added to [`Usage::total`].
    pub heap: Option<Heap>,
}

impl Usage {
    pub fn new() -> Usage {
        Usage::default()
    }

    /// Add `bytes` and `count` to a category (made when new).
    pub fn add(&mut self, category: &str, bytes: usize, count: usize) {
        match self.entries.iter_mut().find(|e| e.category == category) {
            Some(e) => {
                e.bytes += bytes as u64;
                e.count += count as u64;
            }
            None => self.entries.push(Entry { category: category.to_string(), bytes: bytes as u64, count: count as u64 }),
        }
    }

    /// The counters of the process ([`counters`]), the ones at zero too.
    pub fn globals() -> Usage {
        WATCHED.store(true, Ordering::Relaxed);
        let mut u = Usage::new();
        u.add_counters();
        u
    }

    /// Add every counter.
    pub fn add_counters(&mut self) {
        WATCHED.store(true, Ordering::Relaxed);
        for c in counters() {
            self.add(c.name, c.bytes() as usize, c.count() as usize);
        }
    }

    pub fn get(&self, category: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.category == category)
    }

    /// All categories together.
    pub fn total(&self) -> u64 {
        self.entries.iter().map(|e| e.bytes).sum()
    }

    /// Bytes per group, largest first.
    pub fn groups(&self) -> Vec<(String, u64)> {
        let mut out: Vec<(String, u64)> = Vec::new();
        for e in &self.entries {
            match out.iter_mut().find(|g| g.0 == e.group()) {
                Some(g) => g.1 += e.bytes,
                None => out.push((e.group().to_string(), e.bytes)),
            }
        }
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// The entries sorted by category name.
    pub fn sorted(&self) -> Vec<&Entry> {
        let mut v: Vec<&Entry> = self.entries.iter().collect();
        v.sort_by(|a, b| a.category.cmp(&b.category));
        v
    }

    /// A short text: the total, then one line per category that is not empty.
    pub fn summary(&self) -> String {
        let mut s = format!("memory: {} in {} categories", bytes_text(self.total()), self.entries.iter().filter(|e| e.bytes > 0).count());
        if let Some(h) = self.heap {
            s += &format!(", heap {} in {} blocks", bytes_text(h.live), h.blocks);
        }
        for e in self.sorted() {
            if e.bytes > 0 || e.count > 0 {
                s += &format!("\n  {:<28} {:>10} {:>8}", e.category, bytes_text(e.bytes), e.count);
            }
        }
        s
    }

    pub fn to_json(&self) -> Json {
        let entries = self.entries.iter().map(|e| Json::obj([("category", e.category.as_str().into()), ("bytes", e.bytes.into()), ("count", e.count.into())]));
        let mut j = Json::obj([("total", self.total().into()), ("entries", Json::arr(entries))]);
        if let Some(h) = self.heap {
            j.set("heap", Json::obj([("live", h.live.into()), ("blocks", h.blocks.into()), ("allocs", h.allocs.into())]));
        }
        j
    }

    /// Read what [`Usage::to_json`] wrote.
    pub fn from_json(j: &Json) -> Usage {
        let entries = j
            .get("entries")
            .items()
            .iter()
            .map(|e| Entry { category: e.get("category").as_str().unwrap_or("").to_string(), bytes: e.get("bytes").as_u64().unwrap_or(0), count: e.get("count").as_u64().unwrap_or(0) })
            .collect();
        let h = j.get("heap");
        let heap = (!h.is_null()).then(|| Heap {
            live: h.get("live").as_u64().unwrap_or(0),
            blocks: h.get("blocks").as_u64().unwrap_or(0),
            allocs: h.get("allocs").as_u64().unwrap_or(0),
        });
        Usage { entries, heap }
    }
}

/// Bytes as text: `512 B`, `12.3 KB`, `4.50 MB`, `1.20 GB` (1 KB = 1024 B).
pub fn bytes_text(bytes: u64) -> String {
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", b / (1024.0 * 1024.0 * 1024.0))
    }
}

/// A signed change as text: `+1.2 KB`, `-300 B`, `0 B`.
pub fn change_text(change: i64) -> String {
    match change {
        0 => "0 B".to_string(),
        c if c > 0 => format!("+{}", bytes_text(c as u64)),
        c => format!("-{}", bytes_text(c.unsigned_abs())),
    }
}

// ---- snapshots ----------------------------------------------------------------

/// One line of detail inside a category: nodes of one type, one image.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
    pub category: String,
    /// What the line is about: a node type, an image name, a font.
    pub key: String,
    pub bytes: u64,
    pub count: u64,
}

/// The usage with details, at one moment. Take two and compare them with
/// [`Snapshot::diff`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// Seconds on the clock of whoever made it (the UI's clock).
    pub time: f64,
    pub usage: Usage,
    pub details: Vec<Detail>,
}

/// A change between two snapshots: a category (`key` empty) or a detail.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub category: String,
    pub key: String,
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub count_before: u64,
    pub count_after: u64,
}

impl Change {
    pub fn bytes(&self) -> i64 {
        self.bytes_after as i64 - self.bytes_before as i64
    }
    pub fn count(&self) -> i64 {
        self.count_after as i64 - self.count_before as i64
    }
}

impl Snapshot {
    /// Add a detail line (lines with the same category and key add up).
    pub fn detail(&mut self, category: &str, key: &str, bytes: usize, count: usize) {
        match self.details.iter_mut().find(|d| d.category == category && d.key == key) {
            Some(d) => {
                d.bytes += bytes as u64;
                d.count += count as u64;
            }
            None => self.details.push(Detail { category: category.into(), key: key.into(), bytes: bytes as u64, count: count as u64 }),
        }
    }

    /// What changed from `self` to `newer`: categories and details whose
    /// bytes or count differ, the largest growth first.
    pub fn diff(&self, newer: &Snapshot) -> Vec<Change> {
        let mut out: Vec<Change> = Vec::new();
        let mut put = |category: &str, key: &str, before: (u64, u64), after: (u64, u64)| {
            if before != after {
                out.push(Change { category: category.into(), key: key.into(), bytes_before: before.0, bytes_after: after.0, count_before: before.1, count_after: after.1 });
            }
        };
        for e in &newer.usage.entries {
            let old = self.usage.get(&e.category).map_or((0, 0), |o| (o.bytes, o.count));
            put(&e.category, "", old, (e.bytes, e.count));
        }
        for o in self.usage.entries.iter().filter(|o| newer.usage.get(&o.category).is_none()) {
            put(&o.category, "", (o.bytes, o.count), (0, 0));
        }
        // details by (category, key): a map, as there can be thousands
        let mut old: std::collections::HashMap<(&str, &str), (u64, u64)> = self.details.iter().map(|d| ((d.category.as_str(), d.key.as_str()), (d.bytes, d.count))).collect();
        for d in &newer.details {
            let before = old.remove(&(d.category.as_str(), d.key.as_str())).unwrap_or((0, 0));
            put(&d.category, &d.key, before, (d.bytes, d.count));
        }
        for d in &self.details {
            if let Some(before) = old.remove(&(d.category.as_str(), d.key.as_str())) {
                put(&d.category, &d.key, before, (0, 0));
            }
        }
        out.sort_by(|a, b| b.bytes().cmp(&a.bytes()).then_with(|| b.count().cmp(&a.count())).then_with(|| (&a.category, &a.key).cmp(&(&b.category, &b.key))));
        out
    }

    pub fn to_json(&self) -> Json {
        let details = self.details.iter().map(|d| Json::obj([("category", d.category.as_str().into()), ("key", d.key.as_str().into()), ("bytes", d.bytes.into()), ("count", d.count.into())]));
        Json::obj([("time", self.time.into()), ("usage", self.usage.to_json()), ("details", Json::arr(details))])
    }

    pub fn from_json(j: &Json) -> Snapshot {
        let details = j
            .get("details")
            .items()
            .iter()
            .map(|d| Detail {
                category: d.get("category").as_str().unwrap_or("").into(),
                key: d.get("key").as_str().unwrap_or("").into(),
                bytes: d.get("bytes").as_u64().unwrap_or(0),
                count: d.get("count").as_u64().unwrap_or(0),
            })
            .collect();
        Snapshot { time: j.get("time").as_f64().unwrap_or(0.0), usage: Usage::from_json(j.get("usage")), details }
    }
}

/// Changes as JSON (the protocol's `Memory.diff`).
pub fn changes_json(changes: &[Change]) -> Json {
    Json::arr(changes.iter().map(|c| {
        Json::obj([
            ("category", c.category.as_str().into()),
            ("key", c.key.as_str().into()),
            ("bytesBefore", c.bytes_before.into()),
            ("bytesAfter", c.bytes_after.into()),
            ("bytes", (c.bytes() as f64).into()),
            ("countBefore", c.count_before.into()),
            ("countAfter", c.count_after.into()),
            ("count", (c.count() as f64).into()),
        ])
    }))
}

// ---- monitor ------------------------------------------------------------------

/// One category as a [`Monitor`] sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub category: String,
    pub bytes: u64,
    pub count: u64,
    /// The most bytes of any sample.
    pub peak: u64,
    /// Bytes now minus bytes at the first sample (or at [`Monitor::reset_baseline`]).
    pub change: i64,
}

/// A category that only grew while the UI was idle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LeakHint {
    pub category: String,
    /// Idle samples in a row in which it grew or stayed, with growth in total.
    pub samples: usize,
    pub bytes: i64,
    pub count: i64,
}

#[derive(Clone, Debug, Default)]
struct Track {
    category: String,
    bytes: u64,
    count: u64,
    peak: u64,
    base: u64,
    /// Idle growth so far: (samples, bytes and count when it began).
    idle: Option<(usize, u64, u64)>,
}

/// Samples [`Usage`] over time: the totals as a history, the current and
/// peak bytes of each category, the change since the start, and leak hints.
#[derive(Clone, Debug)]
pub struct Monitor {
    tracks: Vec<Track>,
    /// (time, total bytes, heap live bytes or 0), oldest first.
    history: VecDeque<(f64, u64, u64)>,
    keep_seconds: f64,
    /// Idle samples in a row needed for a leak hint.
    pub hint_samples: usize,
}

impl Default for Monitor {
    fn default() -> Self {
        Monitor::new(120.0)
    }
}

impl Monitor {
    /// Keep `keep_seconds` of history.
    pub fn new(keep_seconds: f64) -> Monitor {
        Monitor { tracks: Vec::new(), history: VecDeque::new(), keep_seconds, hint_samples: 5 }
    }

    /// Add a sample at `time` (seconds). `idle`: the UI did no work since
    /// the last sample (no input, no change to its nodes or styles); only
    /// such samples count for leak hints.
    pub fn sample(&mut self, time: f64, usage: &Usage, idle: bool) {
        for e in &usage.entries {
            let i = match self.tracks.iter().position(|t| t.category == e.category) {
                Some(i) => i,
                None => {
                    self.tracks.push(Track { category: e.category.clone(), base: e.bytes, ..Track::default() });
                    self.tracks.len() - 1
                }
            };
            let t = &mut self.tracks[i];
            let fell = e.bytes < t.bytes || e.count < t.count;
            t.idle = match (idle, fell, t.idle) {
                (false, _, _) | (true, true, _) => None,
                (true, false, None) => Some((0, e.bytes, e.count)),
                (true, false, Some((n, b, c))) => Some((n + 1, b, c)),
            };
            (t.bytes, t.count) = (e.bytes, e.count);
            t.peak = t.peak.max(e.bytes);
        }
        self.history.push_back((time, usage.total(), usage.heap.map_or(0, |h| h.live)));
        while self.history.front().is_some_and(|h| h.0 < time - self.keep_seconds) {
            self.history.pop_front();
        }
    }

    /// The categories in the order they were first seen.
    pub fn rows(&self) -> Vec<Row> {
        self.tracks.iter().map(|t| Row { category: t.category.clone(), bytes: t.bytes, count: t.count, peak: t.peak, change: t.bytes as i64 - t.base as i64 }).collect()
    }

    /// (time, total bytes, heap bytes) of each sample, oldest first.
    pub fn history(&self) -> &VecDeque<(f64, u64, u64)> {
        &self.history
    }

    /// Changes count from now.
    pub fn reset_baseline(&mut self) {
        for t in &mut self.tracks {
            t.base = t.bytes;
            t.peak = t.bytes;
        }
    }

    /// Categories that grew in each of the last [`Monitor::hint_samples`]
    /// idle samples or more, and never fell meanwhile. An idle UI should
    /// not need more memory: such a count is worth a look.
    pub fn leak_hints(&self) -> Vec<LeakHint> {
        self.tracks
            .iter()
            .filter_map(|t| {
                let (n, b, c) = t.idle?;
                let (bytes, count) = (t.bytes as i64 - b as i64, t.count as i64 - c as i64);
                (n >= self.hint_samples && (bytes > 0 || count > 0)).then(|| LeakHint { category: t.category.clone(), samples: n, bytes, count })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static A: Counter = Counter::new("test/a");

    #[test]
    fn counters_and_gauges_do_not_drift() {
        let before = (A.bytes(), A.count());
        for _ in 0..1000 {
            A.add(100);
            let mut g = Gauge::new(&A);
            g.set(50, 2);
            g.set(70, 3);
            drop(g);
            A.sub(100);
        }
        assert_eq!((A.bytes(), A.count()), before);
        assert!(counters().iter().any(|c| c.name() == "test/a"));
        assert!(Usage::globals().get("test/a").is_some());
        assert!(watched());
    }

    #[test]
    fn diff_finds_growth() {
        let mut a = Snapshot::default();
        a.usage.add("nodes/tree", 1000, 10);
        a.detail("nodes/tree", "box", 600, 6);
        a.detail("nodes/tree", "text", 400, 4);
        let mut b = a.clone();
        b.usage.entries[0].bytes = 1500;
        b.usage.entries[0].count = 15;
        b.details[0].bytes = 1100;
        b.details[0].count = 11;
        b.usage.add("images/decoded", 64, 1);
        let d = a.diff(&b);
        assert_eq!((d[0].category.as_str(), d[0].key.as_str()), ("nodes/tree", ""));
        assert_eq!(d.len(), 3);
        assert!(d.iter().any(|c| c.key == "box" && c.count() == 5));
        assert!(d.iter().all(|c| c.key != "text"));
        let j = b.to_json();
        assert_eq!(Snapshot::from_json(&Json::parse(&j.to_string()).unwrap()), b);
    }

    #[test]
    fn idle_growth_is_a_hint() {
        let mut m = Monitor::new(60.0);
        let mut u = Usage::new();
        u.add("styles/computed", 100, 1);
        u.add("text/layouts", 100, 1);
        for i in 0..8 {
            u.entries[0].bytes += 10;
            u.entries[0].count += 1;
            m.sample(i as f64, &u, true);
        }
        let hints = m.leak_hints();
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].category, "styles/computed");
        // work in between ends the streak
        m.sample(9.0, &u, false);
        assert!(m.leak_hints().is_empty());
        assert_eq!(m.rows()[0].peak, 180);
        assert_eq!(m.history().len(), 9);
    }

    /// What owners run in every frame while nobody looks at memory: a
    /// relaxed load, and a gauge set to what it has. Both must cost next to
    /// nothing (about a quarter of a nanosecond in a release build; the
    /// bound is loose for slow machines and debug builds).
    #[test]
    fn the_off_path_costs_next_to_nothing() {
        static C: Counter = Counter::new("test/cost");
        let mut gauge = Gauge::new(&C);
        let n = 2_000_000u64;
        let t = crate::time::Instant::now();
        let mut seen = 0u64;
        for i in 0..n {
            seen += std::hint::black_box(WATCHED.load(Ordering::Relaxed)) as u64;
            gauge.set(std::hint::black_box(100 + (i == n) as usize), 1);
        }
        let ns = t.elapsed().as_nanos() as f64 / n as f64;
        std::hint::black_box(seen);
        assert!(ns < 20.0, "{ns} ns per frame's check");
    }

    #[test]
    fn text_of_bytes() {
        assert_eq!(bytes_text(512), "512 B");
        assert_eq!(bytes_text(2048), "2.0 KB");
        assert_eq!(change_text(-300), "-300 B");
        assert_eq!(change_text(3 << 20), "+3.00 MB");
    }
}
