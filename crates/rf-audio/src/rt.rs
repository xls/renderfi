//! Lock-free queues between the app's thread and the audio thread.
//!
//! [`ring`] makes a single-producer, single-consumer queue of fixed size:
//! one thread pushes, one other thread pops. Neither side ever waits,
//! locks or allocates after the queue is made, so both sides are safe on
//! the audio thread. A full queue refuses a push (the caller keeps the
//! item and tries later); an empty queue gives `None`.
//!
//! Each side keeps a copy of the other side's index and reads the shared
//! one only when its copy says the queue looks full (or empty), so in the
//! usual case a push or pop touches one shared cache line.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Keeps a value on its own cache line, so the two sides do not slow each
/// other down by writing next to each other ("false sharing").
#[repr(align(128))]
struct Padded<T>(T);

struct Shared<T> {
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
    mask: usize,
    /// The next index to write. Only the producer stores it.
    head: Padded<AtomicUsize>,
    /// The next index to read. Only the consumer stores it.
    tail: Padded<AtomicUsize>,
}

// SAFETY: a slot is written only by the producer before it publishes the
// new head (Release), and read only by the consumer after it saw that head
// (Acquire); then the consumer publishes the new tail (Release) before the
// producer may write the slot again. So no slot is used by two threads at
// once, and items move between threads (hence `T: Send`).
unsafe impl<T: Send> Sync for Shared<T> {}
unsafe impl<T: Send> Send for Shared<T> {}

impl<T> Drop for Shared<T> {
    fn drop(&mut self) {
        let head = *self.head.0.get_mut();
        let mut tail = *self.tail.0.get_mut();
        while tail != head {
            // SAFETY: slots between tail and head hold items that were
            // pushed and never popped; we own them now.
            unsafe { (*self.slots[tail & self.mask].get()).assume_init_drop() };
            tail = tail.wrapping_add(1);
        }
    }
}

/// The pushing side of a [`ring`].
pub struct Producer<T> {
    shared: Arc<Shared<T>>,
    head: usize,
    /// The consumer's tail as last seen.
    tail_seen: usize,
}

/// The popping side of a [`ring`].
pub struct Consumer<T> {
    shared: Arc<Shared<T>>,
    tail: usize,
    /// The producer's head as last seen.
    head_seen: usize,
}

/// A queue that holds at least `capacity` items (rounded up to a power of
/// two). The memory is allocated here, once.
pub fn ring<T: Send>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    let n = capacity.max(2).next_power_of_two();
    let slots = (0..n).map(|_| UnsafeCell::new(MaybeUninit::uninit())).collect();
    let shared = Arc::new(Shared { slots, mask: n - 1, head: Padded(AtomicUsize::new(0)), tail: Padded(AtomicUsize::new(0)) });
    (Producer { shared: shared.clone(), head: 0, tail_seen: 0 }, Consumer { shared, tail: 0, head_seen: 0 })
}

impl<T: Send> Producer<T> {
    /// How many items the queue holds when full.
    pub fn capacity(&self) -> usize {
        self.shared.mask + 1
    }

    /// Room for how many more items (may be more by the time it is used).
    pub fn free(&mut self) -> usize {
        self.tail_seen = self.shared.tail.0.load(Ordering::Acquire);
        self.capacity() - self.head.wrapping_sub(self.tail_seen)
    }

    /// Adds an item; gives it back when the queue is full.
    #[inline]
    pub fn push(&mut self, item: T) -> Result<(), T> {
        if self.head.wrapping_sub(self.tail_seen) == self.capacity() {
            self.tail_seen = self.shared.tail.0.load(Ordering::Acquire);
            if self.head.wrapping_sub(self.tail_seen) == self.capacity() {
                return Err(item);
            }
        }
        // SAFETY: the slot at head is free (the queue is not full) and only
        // this producer writes slots.
        unsafe { (*self.shared.slots[self.head & self.shared.mask].get()).write(item) };
        self.head = self.head.wrapping_add(1);
        self.shared.head.0.store(self.head, Ordering::Release);
        Ok(())
    }
}

impl<T: Send + Copy> Producer<T> {
    /// Adds as many items of `items` as fit; returns how many.
    pub fn push_slice(&mut self, items: &[T]) -> usize {
        let n = items.len().min(self.free());
        for (k, item) in items[..n].iter().enumerate() {
            let i = self.head.wrapping_add(k);
            // SAFETY: the n slots after head are free (checked by `free`).
            unsafe { (*self.shared.slots[i & self.shared.mask].get()).write(*item) };
        }
        self.head = self.head.wrapping_add(n);
        self.shared.head.0.store(self.head, Ordering::Release);
        n
    }
}

impl<T: Send> Consumer<T> {
    /// How many items wait (may be more by the time it is used).
    pub fn len(&mut self) -> usize {
        self.head_seen = self.shared.head.0.load(Ordering::Acquire);
        self.head_seen.wrapping_sub(self.tail)
    }

    /// True when no item waits.
    pub fn is_empty(&mut self) -> bool {
        self.len() == 0
    }

    /// Takes the oldest item.
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.tail == self.head_seen {
            self.head_seen = self.shared.head.0.load(Ordering::Acquire);
            if self.tail == self.head_seen {
                return None;
            }
        }
        // SAFETY: the slot at tail holds an item the producer published.
        let item = unsafe { (*self.shared.slots[self.tail & self.shared.mask].get()).assume_init_read() };
        self.tail = self.tail.wrapping_add(1);
        self.shared.tail.0.store(self.tail, Ordering::Release);
        Some(item)
    }
}

impl<T: Send + Copy> Consumer<T> {
    /// Takes up to `out.len()` items into `out`; returns how many.
    pub fn pop_slice(&mut self, out: &mut [T]) -> usize {
        let n = out.len().min(self.len());
        for (k, o) in out[..n].iter_mut().enumerate() {
            let i = self.tail.wrapping_add(k);
            // SAFETY: the n slots after tail hold published items.
            *o = unsafe { (*self.shared.slots[i & self.shared.mask].get()).assume_init_read() };
        }
        self.tail = self.tail.wrapping_add(n);
        self.shared.tail.0.store(self.tail, Ordering::Release);
        n
    }

    /// Drops up to `n` items without reading them; returns how many.
    pub fn skip(&mut self, n: usize) -> usize {
        let n = n.min(self.len());
        self.tail = self.tail.wrapping_add(n);
        self.shared.tail.0.store(self.tail, Ordering::Release);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_order_and_full() {
        let (mut p, mut c) = ring::<u32>(4);
        assert_eq!(p.capacity(), 4);
        for i in 0..4 {
            p.push(i).unwrap();
        }
        assert_eq!(p.push(9), Err(9));
        assert_eq!(c.pop(), Some(0));
        p.push(4).unwrap();
        let got: Vec<u32> = std::iter::from_fn(|| c.pop()).collect();
        assert_eq!(got, [1, 2, 3, 4]);
        assert_eq!(c.pop(), None);
    }

    #[test]
    fn slices() {
        let (mut p, mut c) = ring::<f32>(8);
        assert_eq!(p.push_slice(&[1.0; 10]), 8);
        let mut out = [0.0; 5];
        assert_eq!(c.pop_slice(&mut out), 5);
        assert_eq!(c.skip(10), 3);
        assert!(c.is_empty());
    }

    #[test]
    fn items_left_are_dropped() {
        let item = Arc::new(());
        let (mut p, c) = ring::<Arc<()>>(4);
        p.push(item.clone()).unwrap();
        p.push(item.clone()).unwrap();
        drop((p, c));
        assert_eq!(Arc::strong_count(&item), 1);
    }

    #[test]
    fn two_threads() {
        let (mut p, mut c) = ring::<u64>(64);
        let t = std::thread::spawn(move || {
            let mut i = 0u64;
            while i < 200_000 {
                if p.push(i).is_ok() {
                    i += 1;
                }
            }
        });
        let mut want = 0u64;
        while want < 200_000 {
            if let Some(v) = c.pop() {
                assert_eq!(v, want);
                want += 1;
            }
        }
        t.join().unwrap();
    }
}
