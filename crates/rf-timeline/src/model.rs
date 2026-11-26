//! The timeline data. It knows nothing about the UI.
//!
//! A [`Timeline`] has [`Track`]s (layers, audio clips, video clips), each
//! with animated [`Property`]s made of [`Keyframe`]s. Times are frames
//! (`f64`); `fps` turns them into seconds for time codes and audio.
//!
//! ```
//! use rf_timeline::{Interp, Keyframe, Property};
//! let mut opacity = Property::new("Opacity", 1).unit("%").range(0.0, 100.0);
//! opacity.add_key(Keyframe::new(0.0, &[0.0]).interp(Interp::EasyEase));
//! opacity.add_key(Keyframe::new(20.0, &[100.0]).interp(Interp::EasyEase));
//! assert_eq!(opacity.evaluate(10.0)[0], 50.0);
//! assert!(opacity.evaluate(5.0)[0] < 25.0); // slow start
//! ```

/// The most values a property has (x, y, z, w).
pub const MAX_DIMS: usize = 4;

/// The values of a property at one time. Only the first `dims` are used.
pub type Vector = [f64; MAX_DIMS];

/// How the value moves into or out of a keyframe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Interp {
    /// A straight line to the next key.
    #[default]
    Linear,
    /// A curve with the key's own handle.
    Bezier,
    /// Speed zero at the key: a soft start or stop.
    EasyEase,
    /// (out side) The value stays until the next key, then jumps.
    Hold,
    /// A smooth curve through the key; the handles follow the neighbours.
    AutoBezier,
}

impl Interp {
    /// Every kind, in menu order.
    pub const ALL: [Interp; 5] = [Interp::Linear, Interp::Bezier, Interp::EasyEase, Interp::Hold, Interp::AutoBezier];

    pub fn name(self) -> &'static str {
        match self {
            Interp::Linear => "Linear",
            Interp::Bezier => "Bezier",
            Interp::EasyEase => "Easy Ease",
            Interp::Hold => "Hold",
            Interp::AutoBezier => "Auto Bezier",
        }
    }
}

/// A bezier handle: the offset of the control point from its key.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Handle {
    /// Frames. Negative for an in handle, positive for an out handle.
    pub dt: f64,
    /// Value offset, per value of the property.
    pub dv: Vector,
}

/// A value at a time, and how the curve arrives and leaves.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    /// Frame.
    pub time: f64,
    pub value: Vector,
    pub interp_in: Interp,
    pub interp_out: Interp,
    /// Used when `interp_in` is [`Interp::Bezier`].
    pub handle_in: Handle,
    /// Used when `interp_out` is [`Interp::Bezier`].
    pub handle_out: Handle,
    pub selected: bool,
    /// Stays the same when keys move and are sorted again.
    id: u32,
}

impl Keyframe {
    /// A linear key. `value` gives the first values; the rest are 0.
    pub fn new(time: f64, value: &[f64]) -> Keyframe {
        Keyframe {
            time,
            value: vector(value),
            interp_in: Interp::Linear,
            interp_out: Interp::Linear,
            handle_in: Handle::default(),
            handle_out: Handle::default(),
            selected: false,
            id: 0,
        }
    }

    /// The same interpolation in and out.
    pub fn interp(mut self, interp: Interp) -> Keyframe {
        self.interp_in = interp;
        self.interp_out = interp;
        self
    }

    /// Other interpolations in and out.
    pub fn interp_in_out(mut self, interp_in: Interp, interp_out: Interp) -> Keyframe {
        self.interp_in = interp_in;
        self.interp_out = interp_out;
        self
    }

    /// Bezier in and out, with these handles for the first value:
    /// `(dt, dv)` each, `dt` in frames.
    pub fn bezier(mut self, handle_in: (f64, f64), handle_out: (f64, f64)) -> Keyframe {
        self.interp_in = Interp::Bezier;
        self.interp_out = Interp::Bezier;
        self.handle_in = Handle { dt: handle_in.0, dv: vector(&[handle_in.1]) };
        self.handle_out = Handle { dt: handle_out.0, dv: vector(&[handle_out.1]) };
        self
    }

    /// A number that names this key inside its property, also after the
    /// keys were sorted again.
    pub fn id(&self) -> u32 {
        self.id
    }
}

/// `values` as a [`Vector`] (missing values are 0).
pub fn vector(values: &[f64]) -> Vector {
    let mut v = [0.0; MAX_DIMS];
    for (to, from) in v.iter_mut().zip(values) {
        *to = *from;
    }
    v
}

/// The curve between two keys, as a cubic bezier in (frame, value).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub t0: f64,
    pub t1: f64,
    pub v0: Vector,
    pub v1: Vector,
    /// The out handle of the first key.
    pub out: Handle,
    /// The in handle of the second key.
    pub inn: Handle,
    /// The value stays `v0` and jumps at `t1`.
    pub hold: bool,
}

impl Segment {
    /// The values at `time` (inside the segment).
    pub fn at(&self, time: f64, dims: usize) -> Vector {
        if self.hold {
            return self.v0;
        }
        let span = self.t1 - self.t0;
        if span <= 0.0 {
            return self.v1;
        }
        // the curve's parameter where its time is `time`
        let (x1, x2) = (self.t0 + self.out.dt, self.t1 + self.inn.dt);
        let s = solve(self.t0, x1, x2, self.t1, time);
        let mut v = self.v0;
        for (d, out) in v.iter_mut().enumerate().take(dims) {
            *out = cubic(self.v0[d], self.v0[d] + self.out.dv[d], self.v1[d] + self.inn.dv[d], self.v1[d], s);
        }
        v
    }
}

/// A cubic bezier with the four points `p`, at `s` in 0..1.
pub fn cubic(p0: f64, p1: f64, p2: f64, p3: f64, s: f64) -> f64 {
    let r = 1.0 - s;
    r * r * r * p0 + 3.0 * r * r * s * p1 + 3.0 * r * s * s * p2 + s * s * s * p3
}

/// The `s` where the bezier through `x0..x3` (never going back) is `x`.
fn solve(x0: f64, x1: f64, x2: f64, x3: f64, x: f64) -> f64 {
    let mut s = ((x - x0) / (x3 - x0)).clamp(0.0, 1.0);
    // Newton steps; bisection when the slope is flat
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let err = cubic(x0, x1, x2, x3, s) - x;
        if err.abs() < 1e-9 * (x3 - x0).abs().max(1.0) {
            break;
        }
        if err > 0.0 { hi = s } else { lo = s }
        let r = 1.0 - s;
        let slope = 3.0 * r * r * (x1 - x0) + 6.0 * r * s * (x2 - x1) + 3.0 * s * s * (x3 - x2);
        let next = if slope.abs() > 1e-12 { s - err / slope } else { -1.0 };
        s = if next > lo && next < hi { next } else { (lo + hi) / 2.0 };
    }
    s
}

/// A value that can change over time: Position, Opacity, Rotation...
#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub name: String,
    /// How many values it has: 1 (Opacity) to [`MAX_DIMS`] (Position: 2).
    pub dims: usize,
    /// Text after the number, like "%" or "°".
    pub unit: String,
    /// Digits after the point.
    pub precision: usize,
    /// Change per arrow step in a value field (dragging is a quarter of it per pixel).
    pub step: f64,
    pub min: f64,
    pub max: f64,
    /// The value while there are no keys.
    pub value: Vector,
    /// Selected in the layer list (its curves show in the graph editor).
    pub selected: bool,
    /// Sorted by time; no two keys at the same time.
    keys: Vec<Keyframe>,
    next_id: u32,
}

impl Property {
    pub fn new(name: &str, dims: usize) -> Property {
        Property {
            name: name.into(),
            dims: dims.clamp(1, MAX_DIMS),
            unit: String::new(),
            precision: 1,
            step: 1.0,
            min: -f64::MAX,
            max: f64::MAX,
            value: [0.0; MAX_DIMS],
            selected: false,
            keys: Vec::new(),
            next_id: 1,
        }
    }

    pub fn unit(mut self, unit: &str) -> Property {
        self.unit = unit.into();
        self
    }

    pub fn range(mut self, min: f64, max: f64) -> Property {
        (self.min, self.max) = (min, max);
        self
    }

    pub fn precision(mut self, digits: usize) -> Property {
        self.precision = digits;
        self
    }

    pub fn step(mut self, step: f64) -> Property {
        self.step = step;
        self
    }

    /// The value while there are no keys.
    pub fn value(mut self, value: &[f64]) -> Property {
        self.value = vector(value);
        self
    }

    /// Add keys (builder style).
    pub fn keys_from(mut self, keys: impl IntoIterator<Item = Keyframe>) -> Property {
        for k in keys {
            self.add_key(k);
        }
        self
    }

    /// The keys, sorted by time.
    pub fn keys(&self) -> &[Keyframe] {
        &self.keys
    }

    /// The keys, to change them. After changing a `time`, call [`Property::sort_keys`].
    pub fn keys_mut(&mut self) -> &mut [Keyframe] {
        &mut self.keys
    }

    /// True if it has keys (the stopwatch is on).
    pub fn animated(&self) -> bool {
        !self.keys.is_empty()
    }

    /// Add a key at its time; a key already at that time is replaced.
    /// Returns its index.
    pub fn add_key(&mut self, mut key: Keyframe) -> usize {
        key.id = self.next_id;
        self.next_id += 1;
        let at = self.keys.partition_point(|k| k.time < key.time);
        if self.keys.get(at).is_some_and(|k| k.time == key.time) {
            self.keys[at] = key;
        } else {
            self.keys.insert(at, key);
        }
        at
    }

    /// Set the value at `time`: changes the key there, or adds one that
    /// takes the interpolation of the key before it. Returns its index.
    pub fn set_key(&mut self, time: f64, value: Vector) -> usize {
        match self.key_at(time) {
            Some(i) => {
                self.keys[i].value = value;
                i
            }
            None => {
                let before = self.keys.partition_point(|k| k.time < time).checked_sub(1).map(|i| &self.keys[i]);
                let interp = before.map_or(Interp::Linear, |k| k.interp_out);
                let interp = if interp == Interp::Bezier { Interp::AutoBezier } else { interp };
                let mut key = Keyframe::new(time, &value).interp(interp);
                key.value = value;
                self.add_key(key)
            }
        }
    }

    pub fn remove_key(&mut self, index: usize) -> Keyframe {
        self.keys.remove(index)
    }

    /// Remove the selected keys. Returns how many.
    pub fn remove_selected(&mut self) -> usize {
        let before = self.keys.len();
        if self.keys.iter().any(|k| k.selected) {
            // without keys the property keeps the value it shows now
            let last = self.keys.iter().rfind(|k| k.selected).map(|k| k.value);
            self.keys.retain(|k| !k.selected);
            if let (true, Some(v)) = (self.keys.is_empty(), last) {
                self.value = v;
            }
        }
        before - self.keys.len()
    }

    /// Put back keys taken from [`Property::keys`] (undo). They keep their
    /// ids, and new keys get ids none of them has.
    pub fn set_keys(&mut self, keys: Vec<Keyframe>) {
        self.next_id = self.next_id.max(keys.iter().map(|k| k.id + 1).max().unwrap_or(1));
        self.keys = keys;
        self.sort_keys();
    }

    /// Remove every key; the property keeps `value`.
    pub fn clear_keys(&mut self, value: Vector) {
        self.keys.clear();
        self.value = value;
    }

    /// Sort the keys by time after times changed (while keys are dragged).
    pub fn sort_keys(&mut self) {
        self.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    /// Like [`Property::sort_keys`], and of keys at the same time only one
    /// stays: a selected one (a moved key replaces the key it lands on).
    pub fn sort_and_merge_keys(&mut self) {
        self.keys.sort_by(|a, b| a.time.total_cmp(&b.time).then(b.selected.cmp(&a.selected)));
        self.keys.dedup_by(|b, a| a.time == b.time);
    }

    /// The index of the key at `time` (within a thousandth of a frame).
    pub fn key_at(&self, time: f64) -> Option<usize> {
        let i = self.keys.partition_point(|k| k.time < time - 1e-3);
        self.keys.get(i).is_some_and(|k| (k.time - time).abs() <= 1e-3).then_some(i)
    }

    /// The index of the key with this [`Keyframe::id`].
    pub fn key_by_id(&self, id: u32) -> Option<usize> {
        self.keys.iter().position(|k| k.id == id)
    }

    /// The time of the last key before `time`.
    pub fn prev_key_time(&self, time: f64) -> Option<f64> {
        self.keys.iter().rev().map(|k| k.time).find(|&t| t < time - 1e-3)
    }

    /// The time of the first key after `time`.
    pub fn next_key_time(&self, time: f64) -> Option<f64> {
        self.keys.iter().map(|k| k.time).find(|&t| t > time + 1e-3)
    }

    /// The slope an auto bezier key has: from the key before to the key after.
    fn auto_slope(&self, i: usize) -> Vector {
        let (a, b) = (&self.keys[i.saturating_sub(1)], &self.keys[(i + 1).min(self.keys.len() - 1)]);
        let dt = b.time - a.time;
        let mut s = [0.0; MAX_DIMS];
        if dt > 0.0 {
            for (d, out) in s.iter_mut().enumerate() {
                *out = (b.value[d] - a.value[d]) / dt;
            }
        }
        s
    }

    /// The handle key `i` has towards the next key (`out`) or the key
    /// before (`!out`), whatever its interpolation. None at the ends.
    pub fn handle(&self, i: usize, out: bool) -> Option<Handle> {
        let k = self.keys.get(i)?;
        let other = if out { self.keys.get(i + 1)? } else { self.keys.get(i.checked_sub(1)?)? };
        // frames towards the other key (negative for the in handle)
        let span = other.time - k.time;
        let scaled = |f: &dyn Fn(usize) -> f64| {
            let mut dv = [0.0; MAX_DIMS];
            for (d, out) in dv.iter_mut().enumerate() {
                *out = f(d);
            }
            Handle { dt: span / 3.0, dv }
        };
        Some(match if out { k.interp_out } else { k.interp_in } {
            Interp::Linear | Interp::Hold => scaled(&|d| (other.value[d] - k.value[d]) / 3.0),
            Interp::EasyEase => scaled(&|_| 0.0),
            Interp::AutoBezier => {
                let slope = self.auto_slope(i);
                scaled(&|d| slope[d] * span / 3.0)
            }
            Interp::Bezier => {
                let h = if out { k.handle_out } else { k.handle_in };
                // a handle never reaches past the other key, so time never goes back
                Handle { dt: if out { h.dt.clamp(0.0, span) } else { h.dt.clamp(span, 0.0) }, dv: h.dv }
            }
        })
    }

    /// The curve from key `i` to key `i + 1`.
    pub fn segment(&self, i: usize) -> Option<Segment> {
        let (a, b) = (self.keys.get(i)?, self.keys.get(i + 1)?);
        Some(Segment {
            t0: a.time,
            t1: b.time,
            v0: a.value,
            v1: b.value,
            out: self.handle(i, true)?,
            inn: self.handle(i + 1, false)?,
            hold: a.interp_out == Interp::Hold,
        })
    }

    /// The values at `time`. Before the first key it is the first key's
    /// value, after the last key the last one's; without keys it is `value`.
    pub fn evaluate(&self, time: f64) -> Vector {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else { return self.value };
        if time <= first.time {
            return first.value;
        }
        if time >= last.time {
            return last.value;
        }
        // keys[i].time <= time < keys[i + 1].time
        let i = self.keys.partition_point(|k| k.time <= time) - 1;
        let (a, b) = (&self.keys[i], &self.keys[i + 1]);
        if a.interp_out == Interp::Hold {
            return a.value;
        }
        if a.interp_out == Interp::Linear && b.interp_in == Interp::Linear {
            let u = (time - a.time) / (b.time - a.time);
            let mut v = a.value;
            for (d, out) in v.iter_mut().enumerate().take(self.dims) {
                *out += (b.value[d] - a.value[d]) * u;
            }
            return v;
        }
        self.segment(i).map_or(a.value, |s| s.at(time, self.dims))
    }

    /// Set the interpolation of the selected keys (`None` keeps a side).
    /// Returns how many keys changed.
    pub fn set_interp_selected(&mut self, interp_in: Option<Interp>, interp_out: Option<Interp>) -> usize {
        let mut n = 0;
        for i in 0..self.keys.len() {
            if self.keys[i].selected {
                self.set_interp(i, interp_in, interp_out);
                n += 1;
            }
        }
        n
    }

    /// Set the interpolation of key `i`. A side that becomes
    /// [`Interp::Bezier`] keeps the handle it had before.
    pub fn set_interp(&mut self, i: usize, interp_in: Option<Interp>, interp_out: Option<Interp>) {
        let handles = (self.handle(i, false), self.handle(i, true));
        let Some(k) = self.keys.get_mut(i) else { return };
        if let Some(interp) = interp_in {
            if interp == Interp::Bezier && k.interp_in != Interp::Bezier {
                k.handle_in = handles.0.unwrap_or_default();
            }
            k.interp_in = interp;
        }
        if let Some(interp) = interp_out {
            if interp == Interp::Bezier && k.interp_out != Interp::Bezier {
                k.handle_out = handles.1.unwrap_or_default();
            }
            k.interp_out = interp;
        }
    }

    /// The smallest and largest value of value `dim` over the whole
    /// curve (curves can go past their keys). None without keys.
    pub fn value_range(&self, dim: usize) -> Option<(f64, f64)> {
        let first = self.keys.first()?.value[dim];
        let mut r = (first, first);
        let mut add = |v: f64| r = (r.0.min(v), r.1.max(v));
        for (i, k) in self.keys.iter().enumerate() {
            add(k.value[dim]);
            if let Some(s) = self.segment(i).filter(|s| !s.hold) {
                for step in 1..16 {
                    let u = step as f64 / 16.0;
                    add(cubic(s.v0[dim], s.v0[dim] + s.out.dv[dim], s.v1[dim] + s.inn.dv[dim], s.v1[dim], u));
                }
            }
        }
        Some(r)
    }
}

/// How a layer is mixed with the layers below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Darken,
    Multiply,
    Add,
    Lighten,
    Screen,
    Overlay,
    SoftLight,
    Difference,
}

impl BlendMode {
    pub const ALL: [BlendMode; 9] = [
        BlendMode::Normal,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::Add,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::Difference,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BlendMode::Normal => "Normal",
            BlendMode::Darken => "Darken",
            BlendMode::Multiply => "Multiply",
            BlendMode::Add => "Add",
            BlendMode::Lighten => "Lighten",
            BlendMode::Screen => "Screen",
            BlendMode::Overlay => "Overlay",
            BlendMode::SoftLight => "Soft Light",
            BlendMode::Difference => "Difference",
        }
    }

    pub fn from_name(name: &str) -> Option<BlendMode> {
        BlendMode::ALL.into_iter().find(|m| m.name() == name)
    }
}

/// What a layer is (its icon in the list).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LayerKind {
    Text,
    Shape,
    #[default]
    Solid,
    Null,
    Camera,
    Footage,
}

/// Sound: samples and their peaks, so a waveform of any zoom is cheap.
#[derive(Clone, Debug, PartialEq)]
pub struct Audio {
    /// Samples per second.
    pub sample_rate: f64,
    samples: Vec<f32>,
    /// `peaks[l]` holds the (min, max) of every `PEAK_BASE << l` samples.
    peaks: Vec<Vec<(f32, f32)>>,
}

/// Samples per peak at the finest level.
const PEAK_BASE: usize = 32;

impl Audio {
    /// Mono samples in -1..1.
    pub fn new(sample_rate: f64, samples: Vec<f32>) -> Audio {
        let mut peaks: Vec<Vec<(f32, f32)>> = Vec::new();
        let mut level: Vec<(f32, f32)> = samples.chunks(PEAK_BASE).map(|c| c.iter().fold((f32::MAX, f32::MIN), |r, &s| (r.0.min(s), r.1.max(s)))).collect();
        while level.len() > 1 {
            let next = level.chunks(2).map(|c| c.iter().fold((f32::MAX, f32::MIN), |r, p| (r.0.min(p.0), r.1.max(p.1)))).collect();
            peaks.push(std::mem::replace(&mut level, next));
        }
        peaks.push(level);
        Audio { sample_rate, samples, peaks }
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// Length in seconds.
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / self.sample_rate
    }

    /// The smallest and largest sample in `from..to` (sample indices).
    /// `(0, 0)` for an empty range. The cost grows with the logarithm of
    /// the length only.
    pub fn min_max(&self, from: usize, to: usize) -> (f32, f32) {
        let to = to.min(self.samples.len());
        if from >= to {
            return (0.0, 0.0);
        }
        // the coarsest level whose peaks are not longer than the range
        let top = (((to - from) / PEAK_BASE).max(1).ilog2() as usize).min(self.peaks.len() - 1);
        let mut r = (f32::MAX, f32::MIN);
        self.min_max_level(Some(top), from, to, &mut r);
        r
    }

    fn min_max_level(&self, level: Option<usize>, from: usize, to: usize, r: &mut (f32, f32)) {
        if from >= to {
            return;
        }
        let Some(l) = level else {
            for &s in &self.samples[from..to] {
                *r = (r.0.min(s), r.1.max(s));
            }
            return;
        };
        // whole peaks inside the range; the ends go to the finer level
        let size = PEAK_BASE << l;
        let (first, last) = (from.div_ceil(size), to / size);
        if first >= last {
            return self.min_max_level(l.checked_sub(1), from, to, r);
        }
        for p in &self.peaks[l][first..last] {
            *r = (r.0.min(p.0), r.1.max(p.1));
        }
        self.min_max_level(l.checked_sub(1), from, first * size, r);
        self.min_max_level(l.checked_sub(1), last * size, to, r);
    }
}

/// A small picture of a video frame: premultiplied `0xAARRGGBB`, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

/// A video clip: thumbnails spread evenly over its length, and its sound.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Video {
    pub thumbnails: Vec<Thumbnail>,
    pub audio: Option<Audio>,
}

/// What a track holds.
#[derive(Clone, Debug, PartialEq)]
pub enum TrackKind {
    /// An After Effects style layer: a bar, with animated properties.
    Layer(LayerKind),
    /// An audio clip, shown with its waveform.
    Audio(Audio),
    /// A video clip, shown as a film strip.
    Video(Video),
}

/// A named point in time.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub time: f64,
    pub name: String,
    /// Straight alpha `0xAARRGGBB`.
    pub color: u32,
}

/// One row of the timeline: a layer or a clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub name: String,
    pub kind: TrackKind,
    /// The label color (straight alpha `0xAARRGGBB`): the color of its bar or clip.
    pub label: u32,
    /// First and last frame of the layer or clip.
    pub start: f64,
    pub end: f64,
    pub visible: bool,
    pub audible: bool,
    pub solo: bool,
    pub locked: bool,
    /// The property rows show (the twirl arrow is open).
    pub expanded: bool,
    pub selected: bool,
    pub mode: BlendMode,
    /// The "T" switch: keep the transparency of the layers below.
    pub preserve_transparency: bool,
    /// Index of the track used as a matte.
    pub matte: Option<usize>,
    /// Index of the parent track.
    pub parent: Option<usize>,
    /// A clip joined to the main clip (the first video track): shown with a thin line up to it.
    pub connected: bool,
    pub properties: Vec<Property>,
    /// Markers on the clip. Their times are frames of the timeline.
    pub markers: Vec<Marker>,
}

impl Track {
    pub fn new(name: &str, kind: TrackKind, label: u32, start: f64, end: f64) -> Track {
        Track {
            name: name.into(),
            kind,
            label,
            start,
            end,
            visible: true,
            audible: true,
            solo: false,
            locked: false,
            expanded: false,
            selected: false,
            mode: BlendMode::Normal,
            preserve_transparency: false,
            matte: None,
            parent: None,
            connected: false,
            properties: Vec::new(),
            markers: Vec::new(),
        }
    }

    pub fn layer(name: &str, kind: LayerKind, label: u32, start: f64, end: f64) -> Track {
        Track::new(name, TrackKind::Layer(kind), label, start, end)
    }

    pub fn with(mut self, property: Property) -> Track {
        self.properties.push(property);
        self
    }

    pub fn expanded(mut self, on: bool) -> Track {
        self.expanded = on;
        self
    }

    /// The sound of an audio or video clip.
    pub fn audio(&self) -> Option<&Audio> {
        match &self.kind {
            TrackKind::Audio(a) => Some(a),
            TrackKind::Video(v) => v.audio.as_ref(),
            TrackKind::Layer(_) => None,
        }
    }

    /// Move the track and everything on it (keys, markers) by `frames`.
    pub fn shift(&mut self, frames: f64) {
        self.start += frames;
        self.end += frames;
        for p in &mut self.properties {
            for k in &mut p.keys {
                k.time += frames;
            }
        }
        for m in &mut self.markers {
            m.time += frames;
        }
    }
}

/// The whole composition.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    /// Frames per second.
    pub fps: f64,
    /// First and last frame.
    pub start: f64,
    pub end: f64,
    /// The current frame.
    pub playhead: f64,
    /// The part that is played and rendered: first and last frame.
    pub work_area: (f64, f64),
    pub markers: Vec<Marker>,
    pub tracks: Vec<Track>,
}

impl Timeline {
    pub fn new(fps: f64, start: f64, end: f64) -> Timeline {
        Timeline { fps, start, end, playhead: start, work_area: (start, end), markers: Vec::new(), tracks: Vec::new() }
    }

    /// Frames from start to end.
    pub fn duration(&self) -> f64 {
        (self.end - self.start).max(1.0)
    }

    /// `frame` as a whole frame inside the timeline.
    pub fn clamp(&self, frame: f64) -> f64 {
        frame.round().clamp(self.start, self.end)
    }

    /// Move the playhead to a whole frame inside the timeline. True if it moved.
    pub fn set_playhead(&mut self, frame: f64) -> bool {
        let f = self.clamp(frame);
        let moved = f != self.playhead;
        self.playhead = f;
        moved
    }

    /// A frame as `H:MM:SS:FF`.
    pub fn timecode(&self, frame: f64) -> String {
        let fps = self.fps.round().max(1.0) as i64;
        let f = frame.round() as i64;
        let (sign, f) = if f < 0 { ("-", -f) } else { ("", f) };
        let s = f / fps;
        format!("{sign}{}:{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60, f % fps)
    }

    /// Every property with its track and property index.
    pub fn properties(&self) -> impl Iterator<Item = (usize, usize, &Property)> {
        self.tracks.iter().enumerate().flat_map(|(t, track)| track.properties.iter().enumerate().map(move |(p, prop)| (t, p, prop)))
    }

    /// How many keys are selected.
    pub fn selected_keys(&self) -> usize {
        self.properties().map(|(_, _, p)| p.keys.iter().filter(|k| k.selected).count()).sum()
    }

    /// Select or deselect every key. Returns true if any changed.
    pub fn select_all_keys(&mut self, on: bool) -> bool {
        let mut changed = false;
        for k in self.tracks.iter_mut().flat_map(|t| &mut t.properties).flat_map(|p| &mut p.keys) {
            changed |= k.selected != on;
            k.selected = on;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prop(keys: Vec<Keyframe>) -> Property {
        Property::new("p", 1).keys_from(keys)
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn no_keys_gives_the_static_value() {
        let p = Property::new("p", 2).value(&[3.0, 4.0]);
        assert_eq!(p.evaluate(10.0)[..2], [3.0, 4.0]);
        assert!(!p.animated());
    }

    #[test]
    fn linear_and_outside_the_keys() {
        let p = prop(vec![Keyframe::new(10.0, &[0.0]), Keyframe::new(20.0, &[100.0])]);
        assert_eq!(p.evaluate(0.0)[0], 0.0);
        assert_eq!(p.evaluate(10.0)[0], 0.0);
        assert_eq!(p.evaluate(12.5)[0], 25.0);
        assert_eq!(p.evaluate(20.0)[0], 100.0);
        assert_eq!(p.evaluate(99.0)[0], 100.0);
    }

    #[test]
    fn vectors_interpolate_each_value() {
        let p = Property::new("pos", 2).keys_from([Keyframe::new(0.0, &[0.0, 100.0]), Keyframe::new(10.0, &[50.0, 0.0])]);
        assert_eq!(p.evaluate(5.0)[..2], [25.0, 50.0]);
    }

    #[test]
    fn hold_keeps_the_value_then_jumps() {
        let p = prop(vec![Keyframe::new(0.0, &[1.0]).interp(Interp::Hold), Keyframe::new(10.0, &[5.0])]);
        assert_eq!(p.evaluate(9.99)[0], 1.0);
        assert_eq!(p.evaluate(10.0)[0], 5.0);
    }

    #[test]
    fn easy_ease_is_slow_at_both_ends_and_symmetric() {
        let p = prop(vec![Keyframe::new(0.0, &[0.0]).interp(Interp::EasyEase), Keyframe::new(30.0, &[90.0]).interp(Interp::EasyEase)]);
        assert!(near(p.evaluate(15.0)[0], 45.0));
        let (a, b) = (p.evaluate(5.0)[0], p.evaluate(25.0)[0]);
        assert!(a < 15.0 * 0.6, "slow start: {a}");
        assert!(near(a, 90.0 - b), "symmetric: {a} {b}");
        // never goes back
        let mut last = -1.0;
        for f in 0..=30 {
            let v = p.evaluate(f as f64)[0];
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn mixed_ease_out_then_linear_in() {
        // leaves slowly, arrives at full speed
        let p = prop(vec![Keyframe::new(0.0, &[0.0]).interp(Interp::EasyEase), Keyframe::new(10.0, &[10.0])]);
        assert!(p.evaluate(2.0)[0] < 2.0);
        assert!(p.evaluate(5.0)[0] < 5.0);
        assert!(near(p.evaluate(10.0)[0], 10.0));
    }

    #[test]
    fn bezier_handles_shape_the_curve() {
        // an overshoot: the out handle pulls the value above the end value
        let p = prop(vec![Keyframe::new(0.0, &[0.0]).bezier((0.0, 0.0), (5.0, 30.0)), Keyframe::new(10.0, &[10.0]).bezier((-5.0, 30.0), (0.0, 0.0))]);
        assert!(p.evaluate(5.0)[0] > 10.0);
        assert!(near(p.evaluate(0.0)[0], 0.0) && near(p.evaluate(10.0)[0], 10.0));
        // the middle of this symmetric curve in time is the middle of the bezier
        assert!(near(p.evaluate(5.0)[0], cubic(0.0, 30.0, 40.0, 10.0, 0.5)));
        let (lo, hi) = p.value_range(0).unwrap();
        assert!(lo == 0.0 && hi > 20.0);
    }

    #[test]
    fn bezier_handles_never_reach_past_the_next_key() {
        let p = prop(vec![Keyframe::new(0.0, &[0.0]).bezier((0.0, 0.0), (500.0, 0.0)), Keyframe::new(10.0, &[10.0])]);
        assert_eq!(p.handle(0, true).unwrap().dt, 10.0);
        // still one value per time
        let mut last = -1.0;
        for f in 0..=100 {
            let v = p.evaluate(f as f64 / 10.0)[0];
            assert!(v >= last - 1e-9);
            last = v;
        }
    }

    #[test]
    fn auto_bezier_is_smooth_through_the_middle_key() {
        let auto = Interp::AutoBezier;
        let p = prop(vec![Keyframe::new(0.0, &[0.0]).interp(auto), Keyframe::new(10.0, &[10.0]).interp(auto), Keyframe::new(20.0, &[0.0]).interp(auto)]);
        // the middle key is a peak between equal neighbours: its slope is 0
        assert_eq!(p.handle(1, true).unwrap().dv[0], 0.0);
        assert!(near(p.evaluate(10.0)[0], 10.0));
        // the same slope just before and just after the key
        let (before, after) = (p.evaluate(10.0)[0] - p.evaluate(9.9)[0], p.evaluate(10.1)[0] - p.evaluate(10.0)[0]);
        assert!((before + after).abs() < 0.01, "{before} {after}");
        // linear at the ends
        assert!(near(p.handle(0, true).unwrap().dv[0], 10.0 / 3.0));
    }

    #[test]
    fn keys_stay_sorted_and_a_key_at_the_same_time_is_replaced() {
        let mut p = prop(vec![Keyframe::new(10.0, &[1.0]), Keyframe::new(0.0, &[0.0])]);
        assert_eq!(p.add_key(Keyframe::new(5.0, &[7.0])), 1);
        assert_eq!(p.add_key(Keyframe::new(5.0, &[8.0])), 1);
        let times: Vec<f64> = p.keys().iter().map(|k| k.time).collect();
        assert_eq!(times, [0.0, 5.0, 10.0]);
        assert_eq!(p.keys()[1].value[0], 8.0);
        assert_eq!(p.key_at(5.0), Some(1));
        assert_eq!(p.key_at(6.0), None);
        assert_eq!((p.prev_key_time(5.0), p.next_key_time(5.0)), (Some(0.0), Some(10.0)));
        assert_eq!(p.next_key_time(10.0), None);
        // set_key changes the key at the time, or adds one
        assert_eq!(p.set_key(5.0, vector(&[9.0])), 1);
        assert_eq!(p.set_key(7.0, vector(&[2.0])), 2);
        assert_eq!(p.keys().len(), 4);
    }

    #[test]
    fn a_moved_key_replaces_the_key_it_lands_on() {
        let mut p = prop(vec![Keyframe::new(0.0, &[0.0]), Keyframe::new(5.0, &[5.0]), Keyframe::new(10.0, &[10.0])]);
        let id = p.keys()[0].id();
        p.keys_mut()[0].selected = true;
        p.keys_mut()[0].time = 10.0;
        p.sort_and_merge_keys();
        assert_eq!(p.keys().len(), 2);
        assert_eq!(p.key_by_id(id), Some(1));
        assert_eq!(p.keys()[1].value[0], 0.0);
    }

    #[test]
    fn removing_all_keys_keeps_the_value() {
        let mut p = prop(vec![Keyframe::new(0.0, &[4.0])]);
        p.keys_mut()[0].selected = true;
        assert_eq!(p.remove_selected(), 1);
        assert_eq!(p.evaluate(3.0)[0], 4.0);
    }

    #[test]
    fn changing_to_bezier_keeps_the_shape() {
        let mut p = prop(vec![Keyframe::new(0.0, &[0.0]).interp(Interp::EasyEase), Keyframe::new(30.0, &[90.0]).interp(Interp::EasyEase)]);
        let before = p.evaluate(7.0)[0];
        p.set_interp(0, None, Some(Interp::Bezier));
        p.set_interp(1, Some(Interp::Bezier), None);
        assert!(near(p.evaluate(7.0)[0], before));
        assert_eq!(p.keys()[0].handle_out.dt, 10.0);
    }

    #[test]
    fn timecode_and_playhead() {
        let mut t = Timeline::new(25.0, 0.0, 250.0);
        assert_eq!(t.timecode(0.0), "0:00:00:00");
        assert_eq!(t.timecode(25.0 * 61.0 + 7.0), "0:01:01:07");
        assert!(t.set_playhead(12.4));
        assert_eq!(t.playhead, 12.0);
        assert!(t.set_playhead(900.0));
        assert_eq!(t.playhead, 250.0);
        assert!(!t.set_playhead(250.2));
    }

    #[test]
    fn audio_peaks_match_a_plain_scan() {
        let samples: Vec<f32> = (0..10_000).map(|i| ((i * 7919) % 2001) as f32 / 1000.0 - 1.0).collect();
        let a = Audio::new(48_000.0, samples.clone());
        for (from, to) in [(0, 10_000), (3, 40), (31, 33), (100, 5000), (4095, 4097), (9000, 20_000), (17, 9999), (64, 128)] {
            let end = to.min(samples.len());
            let want = samples[from..end].iter().fold((f32::MAX, f32::MIN), |r, &s| (r.0.min(s), r.1.max(s)));
            assert_eq!(a.min_max(from, to), want, "{from}..{to}");
        }
        assert_eq!(a.min_max(5, 5), (0.0, 0.0));
    }

    #[test]
    fn shifting_a_track_moves_its_keys() {
        let mut t = Track::layer("a", LayerKind::Solid, 0, 0.0, 10.0).with(prop(vec![Keyframe::new(2.0, &[1.0])]));
        t.shift(5.0);
        assert_eq!((t.start, t.end, t.properties[0].keys()[0].time), (5.0, 15.0, 7.0));
    }
}
