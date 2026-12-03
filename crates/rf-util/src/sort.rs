//! Sorting with one copy of the code in the program.
//!
//! The sorts of the standard library are compiled again for every element
//! type and every closure: about 3.5 KB of code per call. A UI library
//! sorts in a hundred places, and most of them sort a few items, or sort
//! seldom. The functions here do the work in one function that is not
//! generic ([`sort_raw`]); a call adds only its compare function.
//!
//! All of them are stable (equal items keep their order), so they can take
//! the place of `sort`, `sort_by`, `sort_by_key` and of the unstable ones.
//! Up to [`SMALL`] items are sorted in place by insertion with no
//! allocation. More items are sorted as a list of indices (a merge sort,
//! two allocations) and then moved to their places.
//!
//! Each compare is a call through a pointer, so a sort of many items in
//! code that runs in every frame should stay with the standard library.

use std::cmp::Ordering;
use std::mem::MaybeUninit;

/// Slices up to this length are sorted by insertion.
const SMALL: usize = 20;

/// Sort `v` with the order of its type. Stable.
#[inline]
pub fn sort<T: Ord>(v: &mut [T]) {
    sort_by(v, T::cmp);
}

/// Sort `v` by a key. Stable. `key` is called twice per compare, as in the
/// standard library.
#[inline]
pub fn sort_by_key<T, K: Ord>(v: &mut [T], mut key: impl FnMut(&T) -> K) {
    sort_by(v, |a, b| key(a).cmp(&key(b)));
}

/// Sort `v` with a compare function. Stable.
#[inline]
pub fn sort_by<T>(v: &mut [T], mut compare: impl FnMut(&T, &T) -> Ordering) {
    if v.len() < 2 {
        return;
    }
    let mut less = |a: *const u8, b: *const u8| {
        // SAFETY: sort_raw passes pointers to two items of `v`.
        unsafe { compare(&*a.cast::<T>(), &*b.cast::<T>()) == Ordering::Less }
    };
    // SAFETY: the pointer, the length and the item size are those of `v`,
    // which is borrowed for the whole call.
    unsafe { sort_raw(v.as_mut_ptr().cast(), v.len(), size_of::<T>(), &mut less) }
}

/// Sort `len` items of `size` bytes at `base`. `less(a, b)` gets pointers
/// to two items that are in the slice at that time, and says whether `a`
/// comes before `b`.
///
/// Items are only moved between two calls of `less`, and each move step
/// ends with every item in the slice once. So when `less` panics, the slice
/// holds all its items, in some order.
///
/// # Safety
/// `base` must point to `len` valid items of `size` bytes that nothing else
/// reads or writes during the call.
unsafe fn sort_raw(base: *mut u8, len: usize, size: usize, less: &mut dyn FnMut(*const u8, *const u8) -> bool) {
    if size == 0 || len < 2 {
        return;
    }
    // Room for one item while others move. It holds bytes only: `less`
    // never gets a pointer into it, so it needs no alignment.
    let mut on_stack = [MaybeUninit::<u8>::uninit(); 64];
    let mut on_heap: Vec<u8> = Vec::new();
    let spare: *mut u8 = if size <= on_stack.len() {
        on_stack.as_mut_ptr().cast()
    } else {
        on_heap.reserve_exact(size);
        on_heap.as_mut_ptr()
    };
    // SAFETY (the whole body): every index is below `len`, so every pointer
    // is inside the slice; `spare` has room for one item.
    unsafe {
        let at = |i: usize| base.add(i * size);
        if len <= SMALL {
            for i in 1..len {
                let mut to = i;
                while to > 0 && less(at(i), at(to - 1)) {
                    to -= 1;
                }
                if to != i {
                    std::ptr::copy_nonoverlapping(at(i), spare, size);
                    std::ptr::copy(at(to), at(to + 1), (i - to) * size);
                    std::ptr::copy_nonoverlapping(spare, at(to), size);
                }
            }
            return;
        }
        // (a list that is in order already, as many are, costs one pass)
        if (1..len).all(|i| !less(at(i), at(i - 1))) {
            return;
        }
        // The order as indices: `order[k]` is the item that belongs at `k`.
        // A merge sort from the bottom up, between two lists.
        let mut order: Vec<usize> = (0..len).collect();
        let mut other: Vec<usize> = vec![0; len];
        let mut width = 1;
        while width < len {
            let mut low = 0;
            while low < len {
                let middle = (low + width).min(len);
                let high = (low + 2 * width).min(len);
                let (mut a, mut b) = (low, middle);
                for slot in &mut other[low..high] {
                    // the right item goes first only when it is less: stable
                    let right = b < high && (a >= middle || less(at(order[b]), at(order[a])));
                    if right {
                        *slot = order[b];
                        b += 1;
                    } else {
                        *slot = order[a];
                        a += 1;
                    }
                }
                low = high;
            }
            std::mem::swap(&mut order, &mut other);
            width *= 2;
        }
        // Move the items, one cycle of the permutation at a time. No call
        // of `less` from here on.
        for start in 0..len {
            if order[start] == start {
                continue;
            }
            std::ptr::copy_nonoverlapping(at(start), spare, size);
            let mut to = start;
            loop {
                let from = order[to];
                order[to] = to;
                if from == start {
                    std::ptr::copy_nonoverlapping(spare, at(to), size);
                    break;
                }
                std::ptr::copy_nonoverlapping(at(from), at(to), size);
                to = from;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small random number generator (xorshift), with a seed.
    struct Random(u64);
    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn sorts_like_the_standard_library_and_is_stable() {
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        for len in (0..70).chain([100, 257, 1000, 4097]) {
            for keys in [2, 7, 1 << 20] {
                // (key, place before the sort): equal keys must keep their order
                let items: Vec<(u32, u32)> = (0..len).map(|i| ((random.next() % keys) as u32, i)).collect();
                let mut want = items.clone();
                want.sort_by_key(|item| item.0);
                let mut got = items.clone();
                sort_by_key(&mut got, |item| item.0);
                assert_eq!(got, want, "len {len}, {keys} keys");
                let mut got = items.clone();
                sort_by(&mut got, |a, b| b.0.cmp(&a.0));
                let mut want = items;
                want.sort_by_key(|item| std::cmp::Reverse(item.0));
                assert_eq!(got, want, "len {len}, {keys} keys, the other way");
            }
        }
    }

    #[test]
    fn sorts_items_of_every_size() {
        let mut random = Random(88172645463325252);
        for len in [0, 1, 2, 5, 20, 21, 64, 300] {
            let bytes: Vec<u8> = (0..len).map(|_| random.next() as u8).collect();
            let mut want = bytes.clone();
            want.sort();
            let mut got = bytes.clone();
            sort(&mut got);
            assert_eq!(got, want);
            // items with a heap part: each must be there once after the sort
            let mut strings: Vec<String> = bytes.iter().map(|b| format!("{b:03}")).collect();
            let mut want = strings.clone();
            want.sort();
            sort(&mut strings);
            assert_eq!(strings, want);
            // items larger than the spare room on the stack
            let mut wide: Vec<[u64; 12]> = bytes.iter().map(|&b| [b as u64; 12]).collect();
            let mut want = wide.clone();
            want.sort();
            sort(&mut wide);
            assert_eq!(wide, want);
            // items of no size
            let mut nothing = vec![(); len];
            sort(&mut nothing);
            assert_eq!(nothing.len(), len);
        }
    }

    #[test]
    fn a_panic_in_the_compare_leaves_every_item_in_the_slice() {
        for len in [10, 200] {
            let mut items: Vec<String> = (0..len).rev().map(|i| format!("{i:04}")).collect();
            let mut calls = 0;
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                sort_by(&mut items, |a, b| {
                    calls += 1;
                    assert!(calls < len * 2, "enough");
                    a.cmp(b)
                })
            }));
            assert!(caught.is_err());
            items.sort();
            let want: Vec<String> = (0..len).map(|i| format!("{i:04}")).collect();
            assert_eq!(items, want);
        }
    }
}
