//! A list of paragraphs that stays fast at a million items: the items sit
//! in chunks of at most [`MAX`], and Fenwick trees over the chunks sum their
//! counts, bytes and heights. Finding the item at a byte offset or a height
//! costs O(log n), and replacing a few items costs about the size of the
//! change. [`crate::TextBuffer`] (the text) and [`crate::TextBlock`] (its
//! layout) both use it.
//!
//! Chunks are shared (`Arc`): cloning the list copies one pointer per chunk,
//! and a change copies only the chunk it touches when it is shared.

use std::ops::{Add, Range, Sub};
use std::sync::Arc;

/// Most items in one chunk. A fuller chunk is split in two.
const MAX: usize = 128;

/// What the list sums per item.
pub(crate) trait Item: Clone {
    /// Bytes the item takes in the whole text (a paragraph and its `\n`).
    fn bytes(&self) -> usize;
    /// Height in pixels (0 for items that are not laid out).
    fn height(&self) -> f32 {
        0.0
    }
    /// Width in pixels; the list keeps the widest.
    fn width(&self) -> f32 {
        0.0
    }
}

/// A Fenwick tree: prefix sums with O(log n) updates and searches.
#[derive(Clone, Debug, Default)]
struct Fenwick<V> {
    t: Vec<V>,
}

impl<V: Copy + Default + PartialOrd + Add<Output = V> + Sub<Output = V>> Fenwick<V> {
    fn build(vals: impl Iterator<Item = V>) -> Fenwick<V> {
        let mut t: Vec<V> = vals.collect();
        for i in 0..t.len() {
            let j = i | (i + 1);
            if j < t.len() {
                t[j] = t[j] + t[i];
            }
        }
        Fenwick { t }
    }

    fn add(&mut self, mut i: usize, d: V) {
        while i < self.t.len() {
            self.t[i] = self.t[i] + d;
            i |= i + 1;
        }
    }

    /// Sum of the first `i` values.
    fn prefix(&self, mut i: usize) -> V {
        let mut s = V::default();
        while i > 0 {
            s = s + self.t[i - 1];
            i &= i - 1;
        }
        s
    }

    /// The most values from the start whose sum is at most `x`, and that
    /// sum. With values > 0 this is the index of the value that holds `x`.
    fn search(&self, x: V) -> (usize, V) {
        let n = self.t.len();
        let (mut pos, mut sum) = (0, V::default());
        let mut step = if n == 0 { 0 } else { 1 << (usize::BITS - 1 - n.leading_zeros()) };
        while step > 0 {
            let next = pos + step;
            if next <= n && sum + self.t[next - 1] <= x {
                pos = next;
                sum = sum + self.t[next - 1];
            }
            step >>= 1;
        }
        (pos, sum)
    }
}

#[derive(Clone, Debug, Default)]
struct Chunk<T> {
    items: Vec<T>,
    bytes: usize,
    height: f64,
    width: f32,
}

impl<T: Item> Chunk<T> {
    fn new(items: Vec<T>) -> Chunk<T> {
        let mut c = Chunk { items, bytes: 0, height: 0.0, width: 0.0 };
        c.measure();
        c
    }

    fn measure(&mut self) {
        (self.bytes, self.height, self.width) = (0, 0.0, 0.0);
        for it in &self.items {
            self.bytes += it.bytes();
            self.height += it.height() as f64;
            self.width = self.width.max(it.width());
        }
    }
}

/// An item with its place: its index, first byte and top edge.
#[derive(Debug)]
pub(crate) struct At<'a, T> {
    pub index: usize,
    pub start: usize,
    pub top: f64,
    pub item: &'a T,
}

#[derive(Clone, Debug)]
pub(crate) struct Seq<T> {
    chunks: Vec<Arc<Chunk<T>>>,
    counts: Fenwick<i64>,
    bytes: Fenwick<i64>,
    heights: Fenwick<f64>,
    len: usize,
    total_bytes: usize,
    total_height: f64,
    width: f32,
}

impl<T> Default for Seq<T> {
    fn default() -> Seq<T> {
        Seq {
            chunks: Vec::new(),
            counts: Fenwick { t: Vec::new() },
            bytes: Fenwick { t: Vec::new() },
            heights: Fenwick { t: Vec::new() },
            len: 0,
            total_bytes: 0,
            total_height: 0.0,
            width: 0.0,
        }
    }
}

/// Cut `items` into chunks of about MAX / 2 (one chunk when they fit).
fn chunked<T: Item>(mut items: Vec<T>) -> Vec<Arc<Chunk<T>>> {
    if items.len() <= MAX {
        return if items.is_empty() { Vec::new() } else { vec![Arc::new(Chunk::new(items))] };
    }
    let parts = items.len().div_ceil(MAX / 2);
    let size = items.len().div_ceil(parts);
    let mut out = Vec::with_capacity(parts);
    let mut it = items.drain(..);
    loop {
        let chunk: Vec<T> = it.by_ref().take(size).collect();
        if chunk.is_empty() {
            return out;
        }
        out.push(Arc::new(Chunk::new(chunk)));
    }
}

impl<T: Item> Seq<T> {
    pub fn new(items: Vec<T>) -> Seq<T> {
        let mut s = Seq { chunks: chunked(items), ..Seq::default() };
        s.rebuild();
        s
    }

    /// Sums and trees again from the chunks (after chunks came or went).
    fn rebuild(&mut self) {
        self.counts = Fenwick::build(self.chunks.iter().map(|c| c.items.len() as i64));
        self.bytes = Fenwick::build(self.chunks.iter().map(|c| c.bytes as i64));
        self.heights = Fenwick::build(self.chunks.iter().map(|c| c.height));
        self.len = self.chunks.iter().map(|c| c.items.len()).sum();
        self.total_bytes = self.chunks.iter().map(|c| c.bytes).sum();
        self.total_height = self.chunks.iter().map(|c| c.height).sum();
        self.width = self.chunks.iter().fold(0.0, |w, c| w.max(c.width));
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn height(&self) -> f64 {
        self.total_height
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    /// The item at chunk `c`, place `k`, with its start and top.
    fn at(&self, c: usize, k: usize) -> At<'_, T> {
        let chunk = &self.chunks[c];
        let (mut start, mut top) = (self.bytes.prefix(c) as usize, self.heights.prefix(c));
        for it in &chunk.items[..k] {
            start += it.bytes();
            top += it.height() as f64;
        }
        At { index: self.counts.prefix(c) as usize + k, start, top, item: &chunk.items[k] }
    }

    pub fn get(&self, i: usize) -> Option<At<'_, T>> {
        if i >= self.len {
            return None;
        }
        let (c, before) = self.counts.search(i as i64);
        Some(self.at(c, i - before as usize))
    }

    /// The item that holds byte `b` (the last one for `b` past the end).
    pub fn at_byte(&self, b: usize) -> Option<At<'_, T>> {
        let last = self.chunks.len().checked_sub(1)?;
        let (c, start) = self.bytes.search(b.min(i64::MAX as usize) as i64);
        let c = c.min(last);
        let mut start = if c == last && b >= self.total_bytes { self.bytes.prefix(c) } else { start } as usize;
        let items = &self.chunks[c].items;
        let mut k = 0;
        while k + 1 < items.len() && start + items[k].bytes() <= b {
            start += items[k].bytes();
            k += 1;
        }
        Some(self.at(c, k))
    }

    /// The item at height `y` (clamped to the first and last).
    pub fn at_height(&self, y: f64) -> Option<At<'_, T>> {
        let last = self.chunks.len().checked_sub(1)?;
        let (c, mut top) = if y <= 0.0 { (0, 0.0) } else { self.heights.search(y) };
        let c = c.min(last);
        if c == last && y >= self.total_height {
            top = self.heights.prefix(c);
        }
        let items = &self.chunks[c].items;
        let mut k = 0;
        while k + 1 < items.len() && top + items[k].height() as f64 <= y {
            top += items[k].height() as f64;
            k += 1;
        }
        Some(self.at(c, k))
    }

    /// The items from index `i` on, with their places.
    pub fn iter_from(&self, i: usize) -> impl Iterator<Item = At<'_, T>> {
        let first = self.get(i).map(|a| (a.start, a.top));
        let (mut c, before) = self.counts.search(i as i64);
        let mut k = i.saturating_sub(before as usize);
        let (mut start, mut top) = first.unwrap_or((self.total_bytes, self.total_height));
        let mut index = i;
        std::iter::from_fn(move || {
            while c < self.chunks.len() && k >= self.chunks[c].items.len() {
                c += 1;
                k = 0;
            }
            let item = self.chunks.get(c)?.items.get(k)?;
            let at = At { index, start, top, item };
            start += item.bytes();
            top += item.height() as f64;
            index += 1;
            k += 1;
            Some(at)
        })
    }

    /// Replace the items in `range` with `new`.
    pub fn splice(&mut self, range: Range<usize>, new: Vec<T>) {
        assert!(range.start <= range.end && range.end <= self.len, "splice range out of bounds");
        if self.chunks.is_empty() {
            *self = Seq::new(new);
            return;
        }
        // the chunk and place of the range's start, and of its end
        let locate = |s: &Seq<T>, i: usize| -> (usize, usize) {
            if i >= s.len {
                (s.chunks.len() - 1, s.chunks.last().unwrap().items.len())
            } else {
                let (c, before) = s.counts.search(i as i64);
                (c, i - before as usize)
            }
        };
        let (c0, k0) = locate(self, range.start);
        let (c1, k1) = if range.end > range.start {
            let (c, k) = locate(self, range.end - 1);
            (c, k + 1)
        } else {
            (c0, k0)
        };
        let old_width = self.chunks[c0..=c1].iter().fold(0.0f32, |w, c| w.max(c.width));
        let (old_bytes, old_height): (usize, f64) = self.chunks[c0..=c1].iter().fold((0, 0.0), |a, c| (a.0 + c.bytes, a.1 + c.height));
        let old_count: usize = self.chunks[c0..=c1].iter().map(|c| c.items.len()).sum();
        // everything from chunk c0 to c1 goes into chunk c0
        let tail: Vec<T> = if c1 > c0 { self.chunks[c1].items[k1..].to_vec() } else { Vec::new() };
        let first = Arc::make_mut(&mut self.chunks[c0]);
        if c1 > c0 {
            first.items.truncate(k0);
            first.items.extend(new);
            first.items.extend(tail);
        } else {
            first.items.splice(k0..k1, new);
        }
        let mut grow = c1 > c0;
        if c1 > c0 {
            self.chunks.drain(c0 + 1..=c1);
        }
        // a small chunk takes in the next one, so chunks do not crumble
        if self.chunks[c0].items.len() < MAX / 4 && c0 + 1 < self.chunks.len() {
            let next = self.chunks.remove(c0 + 1);
            Arc::make_mut(&mut self.chunks[c0]).items.extend(next.items.iter().cloned());
            grow = true;
        }
        let n = self.chunks[c0].items.len();
        if n == 0 || n > MAX {
            let items = std::mem::take(&mut Arc::make_mut(&mut self.chunks[c0]).items);
            self.chunks.splice(c0..=c0, chunked(items));
            grow = true;
        } else {
            Arc::make_mut(&mut self.chunks[c0]).measure();
        }
        if grow {
            self.rebuild();
            return;
        }
        // one chunk changed in place: update the trees by the difference
        let c = &self.chunks[c0];
        let (count, bytes, height, width) = (c.items.len(), c.bytes, c.height, c.width);
        self.counts.add(c0, count as i64 - old_count as i64);
        self.bytes.add(c0, bytes as i64 - old_bytes as i64);
        self.heights.add(c0, height - old_height);
        self.len = self.len + count - old_count;
        self.total_bytes = self.total_bytes + bytes - old_bytes;
        self.total_height += height - old_height;
        if width >= self.width {
            self.width = width;
        } else if old_width >= self.width {
            // the widest chunk got narrower
            self.width = self.chunks.iter().fold(0.0, |w, c| w.max(c.width));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct P(usize);
    impl Item for P {
        fn bytes(&self) -> usize {
            self.0
        }
        fn height(&self) -> f32 {
            10.0
        }
        fn width(&self) -> f32 {
            self.0 as f32
        }
    }

    fn check(s: &Seq<P>, model: &[usize]) {
        assert_eq!(s.len(), model.len());
        assert_eq!(s.bytes(), model.iter().sum::<usize>());
        assert_eq!(s.width(), model.iter().copied().max().unwrap_or(0) as f32);
        let mut start = 0;
        for (i, &b) in model.iter().enumerate() {
            let a = s.get(i).unwrap();
            assert_eq!((a.index, a.start, a.top, a.item.0), (i, start, i as f64 * 10.0, b));
            let at = s.at_byte(start).unwrap();
            assert_eq!(at.index, i);
            assert_eq!(s.at_byte(start + b - 1).unwrap().index, i);
            assert_eq!(s.at_height(i as f64 * 10.0 + 5.0).unwrap().index, i);
            start += b;
        }
        let all: Vec<usize> = s.iter_from(0).map(|a| a.item.0).collect();
        assert_eq!(all, model);
        if !model.is_empty() {
            assert_eq!(s.at_byte(usize::MAX).unwrap().index, model.len() - 1);
            assert_eq!(s.at_height(1e9).unwrap().index, model.len() - 1);
        }
    }

    #[test]
    fn splices_keep_places_and_sums() {
        let mut model: Vec<usize> = (0..1000).map(|i| i % 7 + 1).collect();
        let mut s = Seq::new(model.iter().map(|&b| P(b)).collect());
        check(&s, &model);
        // a pseudo random series of edits of every size
        let mut r = 12345u64;
        let mut rnd = |n: usize| {
            r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (r >> 33) as usize % n.max(1)
        };
        for round in 0..300 {
            let a = rnd(model.len() + 1);
            let b = (a + rnd(if round % 10 == 0 { 400 } else { 3 })).min(model.len());
            let new: Vec<usize> = (0..rnd(if round % 13 == 0 { 300 } else { 4 })).map(|_| rnd(20) + 1).collect();
            model.splice(a..b, new.iter().copied());
            s.splice(a..b, new.iter().map(|&b| P(b)).collect());
            check(&s, &model);
        }
        s.splice(0..model.len(), Vec::new());
        check(&s, &[]);
        s.splice(0..0, vec![P(3)]);
        check(&s, &[3]);
    }
}
