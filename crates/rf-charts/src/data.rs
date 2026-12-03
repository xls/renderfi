//! The data of a chart: series of points, and the index that finds the
//! smallest and largest value of any range of points fast.
//!
//! A series keeps its points sorted by x. Next to the points it keeps a
//! min/max pyramid: for blocks of 8, 16, 32 ... points, where the smallest
//! and the largest y of the block are. A range of a million points then
//! needs about 40 lookups, not a million, so drawing one pixel column
//! costs the same at any zoom.

use std::ops::Range;

/// The points of the finest pyramid level: 2^BASE.
const BASE: u32 = 3;

/// The largest size of an x or y value a series keeps. Sums and
/// differences of such values stay finite.
pub const VALUE_LIMIT: f64 = 1e300;

/// A y value as a series keeps it: NaN (a gap) for a value that is not
/// finite, and not beyond [`VALUE_LIMIT`].
fn clean_y(y: f64) -> f64 {
    if y.is_finite() { y.clamp(-VALUE_LIMIT, VALUE_LIMIT) } else { f64::NAN }
}

/// Can a series keep a point at `x`? Not when `x` is NaN or infinite.
fn x_ok(x: f64) -> bool {
    x.is_finite()
}

/// One line, one set of bars, one set of dots or the slices of a pie.
#[derive(Clone, Debug, Default)]
pub struct Series {
    pub name: String,
    /// The color, straight alpha `0xAARRGGBB`. `None`: the theme's palette
    /// (`--rf-chart-1` ... `--rf-chart-8`) by the series' place.
    pub color: Option<u32>,
    /// Left out of drawing and the y range (a click on its legend entry).
    pub hidden: bool,
    x: Vec<f64>,
    y: Vec<f64>,
    /// `levels[k][j]`: the indices of the smallest and the largest y of
    /// the points `j * 2^(k + BASE) .. (j + 1) * 2^(k + BASE)`. Only full
    /// blocks are kept.
    levels: Vec<Vec<Block>>,
    /// Counts changes, for caches.
    version: u64,
}

impl Series {
    /// A series of `(x, y)` points. They are sorted by x. A point whose
    /// x is NaN or infinite is left out. A y that is NaN or infinite is a
    /// gap. Values beyond [`VALUE_LIMIT`] are moved to the limit.
    pub fn new(name: impl Into<String>, points: impl IntoIterator<Item = (f64, f64)>) -> Series {
        let mut s = Series { name: name.into(), ..Default::default() };
        s.set_points(points);
        s
    }

    /// A series of values at x = 0, 1, 2 ... (bars, pies, evenly spaced samples).
    pub fn values(name: impl Into<String>, values: impl IntoIterator<Item = f64>) -> Series {
        let y: Vec<f64> = values.into_iter().map(clean_y).collect();
        let x = (0..y.len()).map(|i| i as f64).collect();
        let mut s = Series { name: name.into(), x, y, ..Default::default() };
        s.rebuild();
        s
    }

    pub fn with_color(mut self, color: u32) -> Series {
        self.color = Some(color);
        self
    }

    /// Replace all points (sorted by x here).
    pub fn set_points(&mut self, points: impl IntoIterator<Item = (f64, f64)>) {
        let mut pts: Vec<(f64, f64)> = points.into_iter().filter(|p| x_ok(p.0)).map(|(x, y)| (x.clamp(-VALUE_LIMIT, VALUE_LIMIT), clean_y(y))).collect();
        if !pts.is_sorted_by(|a, b| a.0 <= b.0) {
            pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        (self.x, self.y) = pts.into_iter().unzip();
        self.rebuild();
    }

    /// Add points. Points in x order after the last one cost O(1) each
    /// (live data); others make the series sort and index itself again.
    pub fn append(&mut self, points: &[(f64, f64)]) {
        let in_order = points.first().is_none_or(|p| self.x.last().is_none_or(|&l| p.0 >= l)) && points.is_sorted_by(|a, b| a.0 <= b.0);
        // NaN compares false with everything, so a point that cannot stay is "out of order" too
        let clean = points.iter().all(|p| x_ok(p.0) && p.0.abs() <= VALUE_LIMIT);
        if !in_order || !clean {
            let all: Vec<(f64, f64)> = self.points().chain(points.iter().copied()).collect();
            self.set_points(all);
            return;
        }
        for &(x, y) in points {
            self.x.push(x);
            self.y.push(clean_y(y));
            self.grow();
        }
        self.version += 1;
    }

    /// Change the y of point `i` (x stays). Costs O(log n): only the
    /// blocks of the pyramid that hold the point are found again.
    pub fn set_y(&mut self, i: usize, y: f64) {
        if i >= self.len() {
            return;
        }
        self.y[i] = y;
        let mut j = i >> BASE;
        for k in 0..self.levels.len() {
            if j >= self.levels[k].len() {
                break;
            }
            let size = 1usize << (k as u32 + BASE);
            self.levels[k][j] = if k == 0 {
                self.scan(j * size..(j + 1) * size)
            } else {
                let below = &self.levels[k - 1];
                below[2 * j].join(&below[2 * j + 1])
            };
            j >>= 1;
        }
        self.version += 1;
    }

    /// Drop the oldest `count` points (a scrolling live chart).
    pub fn drop_front(&mut self, count: usize) {
        let count = count.min(self.len());
        self.x.drain(..count);
        self.y.drain(..count);
        self.rebuild();
    }

    pub fn len(&self) -> usize {
        self.x.len()
    }

    pub fn is_empty(&self) -> bool {
        self.x.is_empty()
    }

    pub fn x(&self) -> &[f64] {
        &self.x
    }

    pub fn y(&self) -> &[f64] {
        &self.y
    }

    pub fn point(&self, i: usize) -> (f64, f64) {
        (self.x[i], self.y[i])
    }

    pub fn points(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.x.iter().copied().zip(self.y.iter().copied())
    }

    /// Changes with every edit of the points.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The points with `from <= x < to`, as an index range.
    pub fn index_range(&self, from: f64, to: f64) -> Range<usize> {
        self.x.partition_point(|&x| x < from)..self.x.partition_point(|&x| x < to)
    }

    /// The index of the point with x nearest to `x`.
    pub fn nearest_x(&self, x: f64) -> Option<usize> {
        if self.is_empty() {
            return None;
        }
        let i = self.x.partition_point(|&v| v < x);
        if i == 0 {
            return Some(0);
        }
        if i == self.len() {
            return Some(i - 1);
        }
        Some(if x - self.x[i - 1] <= self.x[i] - x { i - 1 } else { i })
    }

    /// The indices of the smallest and the largest y in `range` (not
    /// empty), from the pyramid: O(log n), and the pyramid holds the
    /// values too, so a lookup does not touch the points.
    pub fn extremes(&self, range: Range<usize>) -> Option<(usize, usize)> {
        let (mut i, end) = (range.start, range.end.min(self.len()));
        if i >= end {
            return None;
        }
        let mut acc = Block::point(i, self.y[i]);
        while i < end {
            // the biggest stored block that starts at i and ends by `end`
            let align = if i == 0 { u32::MAX } else { i.trailing_zeros() };
            let fit = (end - i).ilog2();
            let k = align.min(fit);
            if k >= BASE && ((k - BASE) as usize) < self.levels.len() {
                let level = &self.levels[(k - BASE) as usize];
                if let Some(b) = level.get(i >> k) {
                    acc = acc.join(b);
                    i += 1 << k;
                    continue;
                }
            }
            acc = acc.join(&Block::point(i, self.y[i]));
            i += 1;
        }
        Some((acc.ilo as usize, acc.ihi as usize))
    }

    /// The smallest and the largest y of `range`.
    pub fn y_bounds(&self, range: Range<usize>) -> Option<(f64, f64)> {
        self.extremes(range).map(|(lo, hi)| (self.y[lo], self.y[hi]))
    }

    /// Build the pyramid from the points.
    fn rebuild(&mut self) {
        self.levels.clear();
        let n = self.len();
        let mut k = 0;
        loop {
            let size = 1usize << (k + BASE);
            if n < size {
                break;
            }
            let level: Vec<Block> = if k == 0 {
                (0..n / size).map(|j| self.scan(j * size..(j + 1) * size)).collect()
            } else {
                let below = &self.levels[k as usize - 1];
                (0..n / size).map(|j| below[2 * j].join(&below[2 * j + 1])).collect()
            };
            self.levels.push(level);
            k += 1;
        }
        self.version += 1;
    }

    /// The pyramid after one point was pushed: new full blocks only.
    fn grow(&mut self) {
        let n = self.len();
        let mut k = 0usize;
        loop {
            let size = 1usize << (k as u32 + BASE);
            if !n.is_multiple_of(size) {
                return;
            }
            let entry = if k == 0 {
                self.scan(n - size..n)
            } else {
                let below = &self.levels[k - 1];
                let j = below.len() - 2;
                below[j].join(&below[j + 1])
            };
            if self.levels.len() == k {
                self.levels.push(Vec::new());
            }
            self.levels[k].push(entry);
            k += 1;
        }
    }

    fn scan(&self, r: Range<usize>) -> Block {
        let mut b = Block::point(r.start, self.y[r.start]);
        for i in r {
            b = b.join(&Block::point(i, self.y[i]));
        }
        b
    }
}

/// The smallest and the largest y of a block of points, and where they are.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Block {
    lo: f64,
    hi: f64,
    ilo: u32,
    ihi: u32,
}

impl Block {
    fn point(i: usize, y: f64) -> Block {
        Block { lo: y, hi: y, ilo: i as u32, ihi: i as u32 }
    }

    /// Both blocks together. NaN values never win.
    #[inline]
    fn join(&self, o: &Block) -> Block {
        let mut b = *self;
        if o.lo < b.lo || b.lo.is_nan() {
            (b.lo, b.ilo) = (o.lo, o.ilo);
        }
        if o.hi > b.hi || b.hi.is_nan() {
            (b.hi, b.ihi) = (o.hi, o.ihi);
        }
        b
    }
}

/// The first index at or after `from` (and before `end`) whose x is not
/// below `target`. It guesses the place from the x values (exact for
/// evenly spaced points) and gallops from there, so it reads only a few
/// points near the answer, not the whole range like a binary search.
fn seek(x: &[f64], from: usize, end: usize, target: f64) -> usize {
    if from >= end || x[from] >= target {
        return from;
    }
    if x[end - 1] < target {
        return end;
    }
    let (x0, x1) = (x[from], x[end - 1]);
    let guess = from + (((target - x0) / (x1 - x0)) * (end - 1 - from) as f64) as usize;
    let guess = guess.clamp(from, end - 1);
    // gallop to a bracket [lo, hi) with x[lo] < target <= x[hi]
    let (mut lo, mut hi);
    if x[guess] < target {
        lo = guess;
        let mut step = 1;
        hi = guess + 1;
        while hi < end && x[hi] < target {
            lo = hi;
            hi = (hi + step).min(end);
            step *= 2;
        }
    } else {
        hi = guess;
        let mut step = 1;
        lo = guess.saturating_sub(1).max(from);
        while lo > from && x[lo] >= target {
            hi = lo;
            lo = lo.saturating_sub(step).max(from);
            step *= 2;
        }
    }
    lo + 1 + x[lo + 1..hi].partition_point(|&v| v < target)
}

/// Reduce the points of `s` with `from <= x < to` to at most four per
/// pixel column of a plot `width` pixels wide: the first, the smallest,
/// the largest and the last point of the column, in x order (the M4
/// method). The line through them looks the same as the line through all
/// points, and the extremes are always kept. The point just before and
/// just after the range are added, so the line runs to the edges.
/// The result is point indices in order.
pub fn downsample(s: &Series, from: f64, to: f64, width: usize, out: &mut Vec<u32>) {
    out.clear();
    // (a range to infinity is the range to the value limit: the column
    // edges stay finite. A NaN bound is no range.)
    let (from, to) = (from.max(-VALUE_LIMIT), to.min(VALUE_LIMIT));
    if s.is_empty() || width == 0 || to.is_nan() || from.is_nan() || to <= from {
        return;
    }
    let all = s.index_range(from, to);
    if all.start > 0 {
        out.push(all.start as u32 - 1);
    }
    if all.len() <= width * 4 {
        // few points: all of them
        out.extend(all.clone().map(|i| i as u32));
    } else {
        let step = (to - from) / width as f64;
        let mut start = all.start;
        for c in 0..width {
            let edge = if c + 1 == width { all.end } else { seek(&s.x, start, all.end, from + (c + 1) as f64 * step) };
            if edge > start {
                let (lo, hi) = s.extremes(start..edge).expect("not empty");
                let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
                for i in [start, a, b, edge - 1] {
                    if out.last() != Some(&(i as u32)) {
                        out.push(i as u32);
                    }
                }
            }
            start = edge;
        }
    }
    if all.end < s.len() {
        out.push(all.end as u32);
    }
}

/// What a chart shows: its series and the names of the categories (the
/// x labels of bars, the slices of a pie).
#[derive(Clone, Debug, Default)]
pub struct ChartData {
    pub series: Vec<Series>,
    pub categories: Vec<String>,
}

impl ChartData {
    pub fn new(series: Vec<Series>) -> ChartData {
        ChartData { series, categories: Vec::new() }
    }

    pub fn with_categories<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> ChartData {
        self.categories = names.into_iter().map(Into::into).collect();
        self
    }

    /// Read the text form of the `data` property:
    /// `"Sales: 3 5 2 8; Costs: 2 2 3 4"` (series separated by `;`, an
    /// optional name before `:`, values separated by spaces or commas).
    /// A value `x/y` is a point; plain values sit at x = 0, 1, 2 ...
    /// Bad numbers are skipped.
    pub fn parse(data: &str, categories: &str) -> ChartData {
        let series = data
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .enumerate()
            .map(|(i, part)| {
                let (name, values) = match part.split_once(':') {
                    Some((n, v)) => (n.trim().to_string(), v),
                    None => (format!("Series {}", i + 1), part),
                };
                let items = values.split([' ', ',', '\t', '\n']).filter(|v| !v.is_empty());
                let points: Vec<(f64, f64)> = items
                    .enumerate()
                    .filter_map(|(k, v)| match v.split_once('/') {
                        Some((x, y)) => Some((x.parse().ok()?, y.parse().ok()?)),
                        None => Some((k as f64, v.parse().ok()?)),
                    })
                    .collect();
                Series::new(name, points)
            })
            .collect();
        let categories = categories.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
        ChartData { series, categories }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brute(s: &Series, r: Range<usize>) -> (f64, f64) {
        s.y[r].iter().fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)))
    }

    #[test]
    fn pyramid_matches_a_scan_for_any_range_and_after_appends() {
        let mut s = Series::values("a", (0..1000).map(|i| ((i * 7919) % 1013) as f64 - 500.0));
        for (a, b) in [(0, 1000), (3, 997), (8, 16), (5, 6), (100, 611), (999, 1000)] {
            assert_eq!(s.y_bounds(a..b), Some(brute(&s, a..b)), "{a}..{b}");
        }
        let more: Vec<(f64, f64)> = (1000..1300).map(|i| (i as f64, ((i * 31) % 97) as f64 * 20.0)).collect();
        s.append(&more);
        let fresh = Series::new("b", s.points().collect::<Vec<_>>());
        assert_eq!(s.levels, fresh.levels, "appending builds the same pyramid");
        assert_eq!(s.y_bounds(17..1291), Some(brute(&s, 17..1291)));
    }

    #[test]
    fn set_y_keeps_the_pyramid() {
        let mut s = Series::values("a", (0..777).map(|i| ((i * 37) % 101) as f64));
        for (i, y) in [(0, 900.0), (13, -5.0), (512, 1e6), (776, 3.0), (400, 50.0)] {
            s.set_y(i, y);
            let fresh = Series::new("b", s.points().collect::<Vec<_>>());
            assert_eq!(s.levels, fresh.levels, "after set_y({i})");
        }
    }

    #[test]
    fn out_of_order_points_are_sorted() {
        let mut s = Series::new("a", [(2.0, 1.0), (0.0, 5.0), (1.0, 3.0)]);
        assert_eq!(s.x(), &[0.0, 1.0, 2.0]);
        s.append(&[(0.5, 9.0)]);
        assert_eq!(s.y(), &[5.0, 9.0, 3.0, 1.0]);
    }

    #[test]
    fn parse_the_text_form() {
        let d = ChartData::parse("Sales: 3 5, 2; 1/4 2/8 bad", "Q1, Q2 ,Q3");
        assert_eq!(d.series.len(), 2);
        assert_eq!(d.series[0].name, "Sales");
        assert_eq!(d.series[0].y(), &[3.0, 5.0, 2.0]);
        assert_eq!(d.series[1].name, "Series 2");
        assert_eq!(d.series[1].x(), &[1.0, 2.0]);
        assert_eq!(d.categories, ["Q1", "Q2", "Q3"]);
    }
}
