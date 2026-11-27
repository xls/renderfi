//! Where records go: one fixed ring buffer per thread (or lane), a registry
//! of all buffers and names, and the thread-local state of the fast path.
//!
//! A buffer has one writer (its thread) and any number of readers
//! (collectors). The writer never waits: it writes a record and then moves
//! `head`. When the ring is full the oldest records are overwritten. A
//! reader copies the records it has not seen and then checks `head` again:
//! records the writer may have reached meanwhile are dropped and counted as
//! lost.

use crate::clock;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Records per buffer (24 bytes each). The memory is only touched as
/// records are written, so a thread that makes few records costs little.
pub const RING_RECORDS: usize = 1 << 16;
/// A buffer of a finished thread stays readable this long.
const RETIRED_NS: u64 = 10_000_000_000;

pub(crate) const KIND_ZONE: u64 = 0;
pub(crate) const KIND_COUNTER: u64 = 1;
pub(crate) const KIND_EVENT: u64 = 2;
pub(crate) const KIND_FRAME: u64 = 3;
/// Ties the zone written just before it on the same lane to a frame:
/// (the zone's start in ticks, the frame number).
pub(crate) const KIND_WORK: u64 = 4;
/// The allocations inside the zone written just before it on the same
/// lane: (count, bytes). Only with the feature `alloc`.
#[cfg_attr(not(feature = "alloc"), allow(dead_code))]
pub(crate) const KIND_ALLOC: u64 = 5;

/// Frame marks made so far (see [`frame_number`]).
static FRAMES: AtomicU64 = AtomicU64::new(0);

/// What a lane of the trace shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LaneKind {
    /// A CPU thread.
    #[default]
    Thread,
    /// Work on the GPU, on the CPU's clock.
    Gpu,
    /// A tool's own work (the profiler viewer), kept apart from the app's.
    Tool,
    /// A tool's own work on the GPU, kept apart from the app's GPU time.
    GpuTool,
}

impl LaneKind {
    pub(crate) fn to_u8(self) -> u8 {
        self as u8
    }
    pub(crate) fn from_u8(v: u8) -> LaneKind {
        match v {
            1 => LaneKind::Gpu,
            2 => LaneKind::Tool,
            3 => LaneKind::GpuTool,
            _ => LaneKind::Thread,
        }
    }
}

/// One record: two numbers and `name | depth << 32 | kind << 56`.
type Slot = [AtomicU64; 3];

pub(crate) struct Buf {
    pub id: u32,
    pub kind: LaneKind,
    pub name: Mutex<String>,
    /// Records ever written. Record `i` is in slot `i % len`.
    head: AtomicU64,
    /// The ring, made with the first record: a lane that never records
    /// (tracing is off in most runs) costs no memory.
    slots: std::sync::OnceLock<Box<[Slot]>>,
    /// How many slots the ring has (a power of two).
    len: usize,
    /// When the owner ended (clock ns, never 0), or 0 while it lives.
    retired: AtomicU64,
}

pub(crate) fn meta(name: u32, depth: u16, kind: u64) -> u64 {
    name as u64 | (depth as u64) << 32 | kind << 56
}

impl Buf {
    fn new(id: u32, name: String, kind: LaneKind, records: usize) -> Buf {
        Buf { id, kind, name: Mutex::new(name), head: AtomicU64::new(0), slots: std::sync::OnceLock::new(), len: records.next_power_of_two(), retired: AtomicU64::new(0) }
    }

    #[cold]
    fn make_slots(&self) -> &[Slot] {
        self.slots.get_or_init(|| (0..self.len).map(|_| Slot::default()).collect())
    }

    /// Add a record. Only the owner calls this.
    #[inline]
    pub(crate) fn push(&self, a: u64, b: u64, meta: u64) {
        let head = self.head.load(Ordering::Relaxed);
        let slots = match self.slots.get() {
            Some(s) => &s[..],
            None => self.make_slots(),
        };
        let slot = &slots[head as usize & (self.len - 1)];
        slot[0].store(a, Ordering::Relaxed);
        slot[1].store(b, Ordering::Relaxed);
        slot[2].store(meta, Ordering::Relaxed);
        self.head.store(head + 1, Ordering::Release);
    }

    /// Copy the records from `*tail` on into `out` and move `*tail` to the
    /// end. Returns how many records were lost (overwritten before they
    /// were read).
    pub(crate) fn read(&self, tail: &mut u64, out: &mut Vec<[u64; 3]>) -> u64 {
        let len = self.len as u64;
        let head = self.head.load(Ordering::Acquire);
        // (no ring yet: nothing was written, `head` is 0)
        let slots = self.slots.get().map_or(&[][..], |s| &s[..]);
        let from = (*tail).max(head.saturating_sub(len));
        let start = out.len();
        for i in from..head {
            let slot = &slots[(i & (len - 1)) as usize];
            out.push([slot[0].load(Ordering::Relaxed), slot[1].load(Ordering::Relaxed), slot[2].load(Ordering::Relaxed)]);
        }
        // The writer may have gone on while we copied. It can be in the
        // middle of record `now`, which shares its slot with `now - len`.
        let now = self.head.load(Ordering::Acquire);
        let safe = (now + 1).saturating_sub(len).max(from);
        out.drain(start..start + (safe - from).min(head - from) as usize);
        let lost = safe.min(head) - *tail;
        *tail = head;
        lost
    }

    /// Records ever written.
    pub(crate) fn head(&self) -> u64 {
        self.head.load(Ordering::Acquire)
    }

    fn retire(&self) {
        self.retired.store(clock::now_ns().max(1), Ordering::Relaxed);
    }

    pub(crate) fn is_retired(&self) -> bool {
        self.retired.load(Ordering::Relaxed) != 0
    }
}

#[derive(Default)]
pub(crate) struct Registry {
    pub bufs: Vec<Arc<Buf>>,
    next_buf: u32,
    /// Names by id - 1.
    pub names: Vec<&'static str>,
    by_name: HashMap<&'static str, u32>,
}

static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);

pub(crate) struct RegistryGuard(MutexGuard<'static, Option<Registry>>);

impl std::ops::Deref for RegistryGuard {
    type Target = Registry;
    fn deref(&self) -> &Registry {
        self.0.as_ref().expect("made by registry()")
    }
}
impl std::ops::DerefMut for RegistryGuard {
    fn deref_mut(&mut self) -> &mut Registry {
        self.0.as_mut().expect("made by registry()")
    }
}

pub(crate) fn registry() -> RegistryGuard {
    // a panic while the lock was held leaves plain data: keep going
    let mut guard = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    guard.get_or_insert_with(Registry::default);
    RegistryGuard(guard)
}

impl Registry {
    fn add_buf(&mut self, name: Option<String>, kind: LaneKind, records: usize) -> Arc<Buf> {
        // forget the buffers of threads that ended a while ago
        let now = clock::now_ns();
        self.bufs.retain(|b| {
            let retired = b.retired.load(Ordering::Relaxed);
            retired == 0 || now.saturating_sub(retired) < RETIRED_NS
        });
        self.next_buf += 1;
        let name = name.unwrap_or_else(|| format!("thread {}", self.next_buf));
        let buf = Arc::new(Buf::new(self.next_buf, name, kind, records));
        self.bufs.push(buf.clone());
        buf
    }

    fn intern(&mut self, name: &'static str) -> u32 {
        if let Some(&id) = self.by_name.get(name) {
            return id;
        }
        self.names.push(name);
        let id = self.names.len() as u32;
        self.by_name.insert(name, id);
        id
    }
}

/// The id of a name, for [`begin`] and [`counter_id`]. The same text
/// always gives the same id. New names are kept for the life of the process,
/// so call this once per name, not once per record.
pub fn intern(name: &str) -> u32 {
    let mut reg = registry();
    if let Some(&id) = reg.by_name.get(name) {
        return id;
    }
    reg.intern(Box::leak(name.to_string().into_boxed_str()))
}

/// A name with its id, made once per call site by the macros.
pub struct Site {
    name: &'static str,
    id: AtomicU32,
}

impl Site {
    pub const fn new(name: &'static str) -> Site {
        Site { name, id: AtomicU32::new(0) }
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The id of the name (never 0).
    #[inline]
    pub fn id(&self) -> u32 {
        match self.id.load(Ordering::Relaxed) {
            0 => self.register(),
            id => id,
        }
    }

    #[cold]
    fn register(&self) -> u32 {
        let id = registry().intern(self.name);
        self.id.store(id, Ordering::Relaxed);
        id
    }
}

/// The calling thread's state.
struct Local {
    /// Where this thread's records go now: its own buffer or a lane's.
    buf: Cell<*const Buf>,
    /// Open zones.
    depth: Cell<u16>,
    own: RefCell<Option<Arc<Buf>>>,
    /// Open [`begin`] zones: (name, start).
    stack: RefCell<Vec<(u32, u64)>>,
}

impl Drop for Local {
    fn drop(&mut self) {
        if let Some(buf) = self.own.get_mut().take() {
            buf.retire();
        }
    }
}

thread_local! {
    static LOCAL: Local = const {
        Local { buf: Cell::new(std::ptr::null()), depth: Cell::new(0), own: RefCell::new(None), stack: RefCell::new(Vec::new()) }
    };
}

impl Local {
    #[inline]
    fn buf(&self) -> &Buf {
        let p = self.buf.get();
        if p.is_null() {
            return self.attach();
        }
        // SAFETY: the pointer is this thread's own buffer (kept alive by
        // `own`) or a lane's (kept alive by the `LaneScope` borrow).
        unsafe { &*p }
    }

    /// Make this thread's buffer.
    #[cold]
    fn attach(&self) -> &Buf {
        let name = std::thread::current().name().map(str::to_string);
        let buf = registry().add_buf(name, LaneKind::Thread, RING_RECORDS);
        let p = Arc::as_ptr(&buf);
        *self.own.borrow_mut() = Some(buf);
        self.buf.set(p);
        // SAFETY: `own` keeps the buffer alive as long as this thread.
        unsafe { &*p }
    }
}

/// Name the calling thread's lane. Without it the lane has the thread's own
/// name, or "thread N".
pub fn set_thread_name(name: &str) {
    let _ = LOCAL.try_with(|l| {
        l.buf();
        if let Some(own) = &*l.own.borrow() {
            *own.name.lock().unwrap_or_else(|e| e.into_inner()) = name.to_string();
        }
    });
}

/// A running zone: made by [`zone!`](crate::zone), recorded when dropped.
#[must_use = "a zone ends when it is dropped"]
pub struct Zone {
    start: u64,
    /// 0: tracing was off when the zone began.
    id: u32,
    /// The thread's allocations and bytes when the zone began (feature `alloc`).
    #[cfg(feature = "alloc")]
    allocs: (u64, u64),
}

impl Zone {
    /// A zone that records nothing.
    pub const OFF: Zone = Zone {
        start: 0,
        id: 0,
        #[cfg(feature = "alloc")]
        allocs: (0, 0),
    };

    #[inline(always)]
    pub fn enter(site: &'static Site) -> Zone {
        if !crate::enabled() {
            return Zone::OFF;
        }
        Zone::start(site.id())
    }

    #[inline]
    fn start(id: u32) -> Zone {
        let _ = LOCAL.try_with(|l| l.depth.set(l.depth.get().wrapping_add(1)));
        Zone {
            start: clock::ticks(),
            id,
            #[cfg(feature = "alloc")]
            allocs: crate::alloc::thread_counts(),
        }
    }

    #[inline]
    fn finish(&self) {
        let end = clock::ticks();
        let _ = LOCAL.try_with(|l| {
            let depth = l.depth.get().wrapping_sub(1);
            l.depth.set(depth);
            l.buf().push(self.start, end, meta(self.id, depth, KIND_ZONE));
            #[cfg(feature = "alloc")]
            {
                let now = crate::alloc::thread_counts();
                let (count, bytes) = (now.0.wrapping_sub(self.allocs.0), now.1.wrapping_sub(self.allocs.1));
                if count > 0 {
                    l.buf().push(count, bytes, meta(self.id, depth, KIND_ALLOC));
                }
            }
        });
    }
}

impl Drop for Zone {
    #[inline(always)]
    fn drop(&mut self) {
        if self.id != 0 {
            self.finish();
        }
    }
}

/// Start a zone by name id (from [`intern`]). For bindings and code that
/// cannot use a scope; Rust code uses [`zone!`](crate::zone). Each `begin`
/// needs one [`end`] on the same thread.
pub fn begin(name: u32) {
    if !crate::enabled() || name == 0 {
        return;
    }
    let _ = LOCAL.try_with(|l| {
        l.depth.set(l.depth.get().wrapping_add(1));
        l.stack.borrow_mut().push((name, clock::ticks()));
    });
}

/// End the zone of the last [`begin`] on this thread.
pub fn end() {
    let end = clock::ticks();
    let _ = LOCAL.try_with(|l| {
        if let Some((name, start)) = l.stack.borrow_mut().pop() {
            let depth = l.depth.get().wrapping_sub(1);
            l.depth.set(depth);
            l.buf().push(start, end, meta(name, depth, KIND_ZONE));
        }
    });
}

fn record(kind: u64, name: u32, value: u64) {
    let now = clock::ticks();
    let _ = LOCAL.try_with(|l| l.buf().push(now, value, meta(name, l.depth.get(), kind)));
}

/// Record a counter value. Use [`counter!`](crate::counter).
pub fn counter_at(site: &'static Site, value: f64) {
    record(KIND_COUNTER, site.id(), value.to_bits());
}

/// Record a counter value by name id (from [`intern`]).
pub fn counter_id(name: u32, value: f64) {
    if crate::enabled() && name != 0 {
        record(KIND_COUNTER, name, value.to_bits());
    }
}

/// Record an instant event. Use [`event!`](crate::event).
pub fn event_at(site: &'static Site, value: f64) {
    record(KIND_EVENT, site.id(), value.to_bits());
}

/// Mark the end of a frame on the calling thread. The collector cuts the
/// trace into frames at these marks: a frame is the time from one mark to
/// the next. Call it once per shown frame, after presenting.
pub fn frame_mark() {
    let number = FRAMES.fetch_add(1, Ordering::Relaxed);
    if crate::enabled() {
        record(KIND_FRAME, 0, number);
        #[cfg(feature = "alloc")]
        if let Some(heap) = crate::alloc::stats() {
            static LAST: AtomicU64 = AtomicU64::new(0);
            let now = crate::alloc::total_allocs();
            let last = LAST.swap(now, Ordering::Relaxed);
            crate::counter!("heap bytes", heap.live);
            if last != 0 {
                crate::counter!("allocs per frame", now - last);
            }
        }
    }
}

/// The number of the frame being made now: how many frame marks were made
/// before (by any thread). Work done for this frame on another lane (the
/// GPU) is tied to it with [`Lane::frame_zone`], so it shows under this
/// frame even when it runs during a later one.
pub fn frame_number() -> u64 {
    FRAMES.load(Ordering::Relaxed)
}

/// A lane that is not a thread: GPU work, or a tool's own work.
///
/// - [`Lane::zone`] adds a finished zone with times from [`now_ns`](crate::now_ns)
///   (GPU timestamps mapped to the CPU clock).
/// - [`Lane::enter`] sends the calling thread's zones to this lane for a
///   while (the profiler's own work).
///
/// A lane has one writer at a time, so it is `Send` but not `Sync`.
pub struct Lane {
    buf: Arc<Buf>,
    _one_writer: PhantomData<Cell<()>>,
}

impl Lane {
    pub fn new(name: &str, kind: LaneKind) -> Lane {
        // (the clock is picked when tracing is turned on, `set_enabled`:
        // picking it takes 5 ms, too long for the start of every app)
        Lane { buf: registry().add_buf(Some(name.to_string()), kind, RING_RECORDS), _one_writer: PhantomData }
    }

    /// Add a zone that ran from `start_ns` to `end_ns` (see [`now_ns`](crate::now_ns)).
    /// Zones of one depth must not overlap and must come in time order.
    pub fn zone(&mut self, site: &'static Site, start_ns: u64, end_ns: u64, depth: u16) {
        if crate::enabled() {
            self.buf.push(clock::ns_to_ticks(start_ns), clock::ns_to_ticks(end_ns.max(start_ns)), meta(site.id(), depth, KIND_ZONE));
        }
    }

    /// A zone of depth 0 that is the work of frame `frame` (a
    /// [`frame_number`] taken when the work was made). The viewer counts it
    /// in that frame, whenever it ran.
    pub fn frame_zone(&mut self, site: &'static Site, start_ns: u64, end_ns: u64, frame: u64) {
        if crate::enabled() {
            let start = clock::ns_to_ticks(start_ns);
            self.buf.push(start, clock::ns_to_ticks(end_ns.max(start_ns)), meta(site.id(), 0, KIND_ZONE));
            self.buf.push(start, frame, meta(0, 0, KIND_WORK));
        }
    }

    /// Until the guard is dropped, the calling thread's zones, counters and
    /// events go to this lane.
    pub fn enter(&mut self) -> LaneScope<'_> {
        let prev = LOCAL.try_with(|l| (l.buf.replace(Arc::as_ptr(&self.buf)), l.depth.replace(0))).ok();
        LaneScope { prev, _lane: PhantomData }
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.buf.retire();
    }
}

/// See [`Lane::enter`].
pub struct LaneScope<'a> {
    prev: Option<(*const Buf, u16)>,
    _lane: PhantomData<&'a mut Lane>,
}

impl Drop for LaneScope<'_> {
    fn drop(&mut self) {
        if let Some((buf, depth)) = self.prev {
            let _ = LOCAL.try_with(|l| {
                l.buf.set(buf);
                l.depth.set(depth);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    /// Without the feature `alloc` a zone is as small as before: the start
    /// and the name id.
    #[test]
    #[cfg(not(feature = "alloc"))]
    fn a_zone_is_two_words_without_the_allocator() {
        assert_eq!(size_of::<super::Zone>(), 16);
    }
}
