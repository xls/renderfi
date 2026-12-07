//! Tables that the whole program shares for style values that do not fit
//! in a small `Copy` style: lists of font axes and features, the rare text
//! values, text shadows past the second, `linear()` easing points. A style
//! holds a number (a handle) for its value.
//!
//! **Handles.** The low [`SLOT_BITS`] bits are the slot + 1, the high bits
//! a generation. A slot that is used again gets a new generation, so a
//! handle names one value for ever: equal handles are equal values. 0 is
//! no value.
//!
//! **Reclaiming.** A value stays while something pins it (the frame pins
//! the styles of its boxes), while work that may still pin it runs (a
//! style that is being computed is not pinned yet: an update holds a
//! [`Work`] guard), and for [`GRACE`] sweeps after its last use. A sweep
//! drops the other values. It runs when enough new values came since the
//! last one ([`SWEEP_AFTER`], or half of the values the table holds). So
//! an animation that makes a new value in every frame keeps the table
//! small: the values of past frames go. No clock decides: the same work
//! keeps the same values on a fast machine, a slow one and in a test.
//!
//! **Limits.** A table holds at most [`MOST`] values at once. When it is
//! full of values in use, a new value gets 0 and a warning is printed
//! once: it is never mistaken for another value.

use rf_util::FastMap;
use rf_util::mem::Counter;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};

/// Bits of a handle for the slot.
pub const SLOT_BITS: u32 = 18;
const SLOT_MASK: u32 = (1 << SLOT_BITS) - 1;
/// Most values a table holds at once.
pub const MOST: usize = SLOT_MASK as usize;
/// Sweeps a value that nothing pins stays after its last use.
pub const GRACE: u64 = 2;
/// New values before a sweep, at least.
pub const SWEEP_AFTER: usize = 64;

/// The sweep count of all tables: the clock of their values (a value
/// notes it at each use).
static EPOCH: AtomicU64 = AtomicU64::new(1);

/// The epochs at which the running [`Work`] guards began.
static WORK: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Work that makes values and pins the ones it keeps when it is done (a
/// `Ui` update: styles are computed, then the frame pins those of its
/// boxes). While it runs, no sweep drops a value used since it began,
/// however many sweeps other threads make meanwhile.
pub struct Work(u64);

impl Work {
    pub fn begin() -> Work {
        let mut work = WORK.lock().unwrap_or_else(|p| p.into_inner());
        let epoch = EPOCH.load(Ordering::Acquire);
        work.push(epoch);
        Work(epoch)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let mut work = WORK.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(i) = work.iter().position(|&e| e == self.0) {
            work.swap_remove(i);
        }
    }
}

/// A value a [`Table`] can keep.
pub trait Interned: Clone + PartialEq + Send + Sync + 'static {
    /// A hash of the value (equal values, equal hashes).
    fn hash_key(&self) -> u64;
    /// Bytes on the heap, for the memory counter.
    fn heap_bytes(&self) -> usize {
        0
    }
}

struct Slot<T> {
    value: Option<T>,
    /// Goes up when the slot is freed (see the handles above).
    generation: u32,
    pins: AtomicU32,
    /// The epoch at the last use.
    used: AtomicU64,
}

struct Inner<T> {
    slots: Vec<Slot<T>>,
    /// Hash of the value -> slots with that hash.
    index: FastMap<u64, Vec<u32>>,
    free: Vec<u32>,
    live: usize,
    /// New values since the last sweep.
    added: usize,
}

/// What a table calls with each new value, and with each value a sweep drops.
pub type Hooks<T> = (fn(&T), fn(&T));

/// A table of shared style values (see the module).
pub struct Table<T: Interned> {
    name: &'static str,
    inner: RwLock<Inner<T>>,
    counter: &'static Counter,
    /// Called with each new value and with each value a sweep drops (a
    /// value that holds handles of another table pins them, and lets go
    /// of them).
    hooks: Option<Hooks<T>>,
    /// False: values are never dropped (the table only grows, up to [`MOST`]).
    sweeps: bool,
    warned: std::sync::atomic::AtomicBool,
}

impl<T: Interned> Table<T> {
    /// A table whose values go when nothing pins or uses them. `hooks`:
    /// called with each new value and with each dropped value.
    pub fn new(name: &'static str, counter: &'static Counter, hooks: Option<Hooks<T>>) -> Table<T> {
        let inner = Inner { slots: Vec::new(), index: FastMap::default(), free: Vec::new(), live: 0, added: 0 };
        Table { name, inner: RwLock::new(inner), counter, hooks, sweeps: true, warned: Default::default() }
    }

    /// A table that keeps every value (for values from style sheets that
    /// copies of a style hold where no pin reaches).
    pub fn keeping(name: &'static str, counter: &'static Counter) -> Table<T> {
        Table { sweeps: false, ..Table::new(name, counter, None) }
    }

    fn now(&self) -> u64 {
        EPOCH.load(Ordering::Relaxed)
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Inner<T>> {
        self.inner.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Inner<T>> {
        self.inner.write().unwrap_or_else(|p| p.into_inner())
    }

    fn warn(&self, what: &str) {
        if !self.warned.swap(true, Ordering::Relaxed) {
            eprintln!("renderfi: style table {}: {what}", self.name);
        }
    }

    /// The slot of a handle, when the handle is current.
    fn slot(inner: &Inner<T>, handle: u32) -> Option<&Slot<T>> {
        let i = (handle & SLOT_MASK).checked_sub(1)? as usize;
        let s = inner.slots.get(i)?;
        (s.value.is_some() && s.generation == handle >> SLOT_BITS).then_some(s)
    }

    fn handle(i: u32, generation: u32) -> u32 {
        (generation << SLOT_BITS) | (i + 1)
    }

    /// The handle of `value`: the one it has, or a new one. 0 when the
    /// table is full of values in use (with a warning).
    pub fn intern(&self, value: T) -> u32 {
        let hash = value.hash_key();
        let now = self.now();
        {
            let inner = self.read();
            if let Some(h) = Self::find(&inner, hash, &value, now) {
                return h;
            }
        }
        let mut inner = self.write();
        // (another thread may have added it)
        if let Some(h) = Self::find(&inner, hash, &value, now) {
            return h;
        }
        // (at least half of the values are new: the sweeps cost O(1) for each new value)
        if self.sweeps && inner.added >= SWEEP_AFTER.max(inner.live / 2) {
            self.sweep_locked(&mut inner);
        }
        let now = self.now();
        let i = match inner.free.pop() {
            Some(i) => i,
            None if inner.slots.len() < MOST => {
                inner.slots.push(Slot { value: None, generation: 0, pins: AtomicU32::new(0), used: AtomicU64::new(0) });
                inner.slots.len() as u32 - 1
            }
            None => {
                // full: drop what can go now, else give no handle
                self.sweep_locked(&mut inner);
                match inner.free.pop() {
                    Some(i) => i,
                    None => {
                        self.warn("full: more different values are in use than it holds; a new value is left out");
                        return 0;
                    }
                }
            }
        };
        self.counter.change((size_of::<Slot<T>>() + value.heap_bytes()) as i64, 1);
        if let Some((on_new, _)) = self.hooks {
            on_new(&value);
        }
        let s = &mut inner.slots[i as usize];
        s.value = Some(value);
        *s.pins.get_mut() = 0;
        *s.used.get_mut() = now;
        let generation = s.generation;
        inner.index.entry(hash).or_default().push(i);
        inner.live += 1;
        inner.added += 1;
        Self::handle(i, generation)
    }

    fn find(inner: &Inner<T>, hash: u64, value: &T, now: u64) -> Option<u32> {
        for &i in inner.index.get(&hash)? {
            let s = &inner.slots[i as usize];
            if s.value.as_ref() == Some(value) {
                s.used.store(now, Ordering::Relaxed);
                return Some(Self::handle(i, s.generation));
            }
        }
        None
    }

    /// Drop the values that nothing pins, that no running [`Work`] used,
    /// and that nobody used in the last [`GRACE`] sweeps.
    fn sweep_locked(&self, inner: &mut Inner<T>) {
        if !self.sweeps {
            return;
        }
        inner.added = 0;
        let now = EPOCH.fetch_add(1, Ordering::AcqRel) + 1;
        let oldest = WORK.lock().unwrap_or_else(|p| p.into_inner()).iter().copied().min().unwrap_or(now);
        let mut freed = Vec::new();
        for (i, s) in inner.slots.iter_mut().enumerate() {
            let used = *s.used.get_mut();
            if s.value.is_some() && *s.pins.get_mut() == 0 && used < oldest && used + GRACE <= now {
                let v = s.value.take().expect("checked");
                s.generation = (s.generation + 1) & (u32::MAX >> SLOT_BITS);
                freed.push((i as u32, v));
            }
        }
        for (i, v) in freed {
            let hash = v.hash_key();
            if let Some(list) = inner.index.get_mut(&hash) {
                list.retain(|&x| x != i);
                if list.is_empty() {
                    inner.index.remove(&hash);
                }
            }
            inner.free.push(i);
            inner.live -= 1;
            self.counter.change(-((size_of::<Slot<T>>() + v.heap_bytes()) as i64), -1);
            if let Some((_, on_free)) = self.hooks {
                on_free(&v);
            }
        }
    }

    /// Run a sweep now (for tests and the memory tools).
    pub fn sweep(&self) {
        let mut inner = self.write();
        self.sweep_locked(&mut inner);
    }

    /// The value of a handle. `None` for 0 (and, with a warning, for a
    /// handle whose value was dropped: that would be a missing pin).
    pub fn get(&self, handle: u32) -> Option<T> {
        self.with(handle, T::clone)
    }

    /// `f` on the value of a handle (see [`Table::get`]).
    pub fn with<R>(&self, handle: u32, f: impl FnOnce(&T) -> R) -> Option<R> {
        if handle == 0 {
            return None;
        }
        let inner = self.read();
        match Self::slot(&inner, handle) {
            Some(s) => Some(f(s.value.as_ref().expect("live"))),
            None => {
                self.warn("a value was read after it was dropped");
                None
            }
        }
    }

    /// Keep the value of `handle` until [`Table::unpin`].
    pub fn pin(&self, handle: u32) {
        if handle == 0 {
            return;
        }
        let inner = self.read();
        match Self::slot(&inner, handle) {
            Some(s) => {
                s.pins.fetch_add(1, Ordering::Relaxed);
            }
            None => self.warn("a value was pinned after it was dropped"),
        }
    }

    /// Let go of a pin of [`Table::pin`].
    pub fn unpin(&self, handle: u32) {
        if handle == 0 {
            return;
        }
        let inner = self.read();
        if let Some(s) = Self::slot(&inner, handle) {
            let _ = s.pins.try_update(Ordering::Relaxed, Ordering::Relaxed, |p| p.checked_sub(1));
            s.used.store(self.now(), Ordering::Relaxed);
        }
    }

    /// Values held now.
    pub fn len(&self) -> usize {
        self.read().live
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A hash of some bytes (for [`Interned::hash_key`]).
pub fn hash_bytes(parts: impl IntoIterator<Item = u64>) -> u64 {
    use std::hash::Hasher as _;
    let mut h = rf_util::FastHasher::default();
    for p in parts {
        h.write_u64(p);
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, PartialEq, Debug)]
    struct V(u32);
    impl Interned for V {
        fn hash_key(&self) -> u64 {
            // (few hashes: values share buckets)
            (self.0 % 7) as u64
        }
    }

    static C: Counter = Counter::new("test/intern");

    #[test]
    fn values_that_nothing_uses_go_and_handles_stay_unique() {
        let t: Table<V> = Table::new("test", &C, None);
        let kept = t.intern(V(1));
        t.pin(kept);
        assert_eq!(t.intern(V(1)), kept, "the same value, the same handle");
        let mut seen = std::collections::HashSet::new();
        for frame in 0..100_000u32 {
            let h = t.intern(V(1000 + frame));
            assert!(h != 0 && seen.insert(h), "a handle is never given twice");
            assert_eq!(t.get(h), Some(V(1000 + frame)));
            assert!(t.len() < 400, "{} values at frame {frame}", t.len());
        }
        assert_eq!(t.get(kept), Some(V(1)), "a pinned value stays");
        t.unpin(kept);
        for i in 0..(GRACE as u32 + 1) * 2 * SWEEP_AFTER as u32 {
            t.intern(V(i + 5_000_000));
        }
        assert_eq!(t.with(kept, |_| ()), None, "an unpinned value goes");
        // (in the same test: the work guards are the process's, and one
        // keeps the values of every table)
        a_value_stays_while_the_work_that_made_it_runs();
    }

    /// A value made while work runs stays until the work is done, however
    /// many sweeps come meanwhile (other threads make values too); then it
    /// goes after GRACE sweeps. No clock: the same on any machine.
    fn a_value_stays_while_the_work_that_made_it_runs() {
        let t: Table<V> = Table::new("test work", &C, None);
        let work = Work::begin();
        let made = t.intern(V(7));
        for i in 0..20 * SWEEP_AFTER as u32 {
            t.intern(V(i + 10_000_000));
        }
        t.sweep();
        assert_eq!(t.get(made), Some(V(7)), "the work that made it still runs");
        drop(work);
        for _ in 0..GRACE + 1 {
            t.sweep();
        }
        assert_eq!(t.with(made, |_| ()), None, "nothing pinned it: it goes");
    }

    #[test]
    fn a_full_table_gives_no_handle_and_never_another_value() {
        let t: Table<V> = Table::new("test", &C, None);
        for i in 0..MOST as u32 {
            let h = t.intern(V(i));
            t.pin(h);
        }
        assert_eq!(t.intern(V(u32::MAX)), 0);
        assert_eq!(t.get(0), None);
    }
}
