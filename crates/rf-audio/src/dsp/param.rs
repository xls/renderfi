//! Parameters that change over time, exact to the sample.
//!
//! A [`ParamState`] holds a value and what it does next: an active ramp and
//! a short queue of timed events ([`ParamEvent`]). Times are frames of the
//! engine's clock. A [`Lane`] is a long automation line (any number of
//! points); while a parameter has one, the lane gives its values.
//!
//! [`ParamState::render`] gives the values for one block: one number when
//! the value does not move in the block (the usual case, and cheap), or one
//! value per sample in a buffer. Nothing here allocates.

/// The shape of a ramp between two values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Curve {
    /// A straight line.
    #[default]
    Linear,
    /// Equal ratios in equal times: even steps in dB for a gain. Needs two
    /// values of the same sign; zero counts as [`EXP_FLOOR`] (-100 dB).
    Exponential,
    /// Slow, fast, slow (smoothstep).
    SCurve,
    /// `t^k`: bends up for k > 1, down for k < 1.
    Power(f32),
    /// Keeps the old value until the end, then jumps.
    Hold,
}

/// The smallest size an exponential ramp uses for zero (-100 dB).
pub const EXP_FLOOR: f32 = 1e-5;

impl Curve {
    /// The shape at `u` (0 to 1) between `from` and `to`.
    #[inline]
    fn eval(self, from: f32, to: f32, u: f32) -> f32 {
        match self {
            Curve::Linear => from + (to - from) * u,
            Curve::SCurve => from + (to - from) * (u * u * (3.0 - 2.0 * u)),
            Curve::Power(k) => from + (to - from) * u.powf(k),
            Curve::Hold => {
                if u >= 1.0 {
                    to
                } else {
                    from
                }
            }
            Curve::Exponential => match exp_ends(from, to) {
                Some((a, b)) => a * (b / a).powf(u),
                None => from + (to - from) * u,
            },
        }
    }
}

/// The ends of an exponential ramp, or `None` when it must be linear (the
/// values have different signs).
#[inline]
fn exp_ends(from: f32, to: f32) -> Option<(f32, f32)> {
    let fix = |v: f32, sign: f32| if v.abs() < EXP_FLOOR { EXP_FLOOR * sign } else { v };
    let sign = if from + to < 0.0 { -1.0 } else { 1.0 };
    let (a, b) = (fix(from, sign), fix(to, sign));
    (a * b > 0.0).then_some((a, b))
}

/// One change of a parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamEvent {
    /// Jump to `value` at frame `time`.
    Set { time: u64, value: f32 },
    /// Move from the value at frame `start` to `value` at frame `end`.
    Ramp { start: u64, end: u64, value: f32, curve: Curve },
    /// Move from the value now to `value` in `frames` (smoothing for a
    /// fader the user moves: no time to know, it starts at once).
    Glide { value: f32, frames: u32, curve: Curve },
    /// Drop the queued events and stop where the value is now.
    Cancel,
}

impl ParamEvent {
    fn start(&self) -> u64 {
        match *self {
            ParamEvent::Set { time, .. } => time,
            ParamEvent::Ramp { start, .. } => start,
            ParamEvent::Glide { .. } | ParamEvent::Cancel => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ramp {
    start: u64,
    end: u64,
    from: f32,
    to: f32,
    curve: Curve,
}

impl Ramp {
    #[inline]
    fn u(&self, t: u64) -> f32 {
        let len = (self.end - self.start) as f64;
        ((t.saturating_sub(self.start)) as f64 / len).min(1.0) as f32
    }

    #[inline]
    fn at(&self, t: u64) -> f32 {
        if t >= self.end { self.to } else { self.curve.eval(self.from, self.to, self.u(t)) }
    }

    /// `out[k] = self.at(t0 + k)` for k in `a..b` (all before `end`).
    fn fill(&self, t0: u64, a: usize, b: usize, out: &mut [f32]) {
        let inv = 1.0 / (self.end - self.start) as f64;
        let u0 = (t0 + a as u64 - self.start) as f64 * inv;
        match self.curve {
            Curve::Linear => {
                let d = self.to - self.from;
                for (k, o) in out[a..b].iter_mut().enumerate() {
                    *o = self.from + d * (u0 + k as f64 * inv) as f32;
                }
            }
            Curve::Exponential => match exp_ends(self.from, self.to) {
                Some((x, y)) => {
                    // a running product: one multiply per sample
                    let ln = ((y / x) as f64).ln();
                    let step = (ln * inv).exp();
                    let mut v = x as f64 * (ln * u0).exp();
                    for o in out[a..b].iter_mut() {
                        *o = v as f32;
                        v *= step;
                    }
                }
                None => Ramp { curve: Curve::Linear, ..*self }.fill(t0, a, b, out),
            },
            _ => {
                for (k, o) in out[a..b].iter_mut().enumerate() {
                    *o = self.curve.eval(self.from, self.to, (u0 + k as f64 * inv) as f32);
                }
            }
        }
    }
}

/// How many timed events a parameter keeps waiting. Longer automation
/// goes in a [`Lane`].
pub const QUEUE: usize = 8;

/// A parameter on the audio thread: plain data, copied as it is when a
/// graph is swapped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamState {
    /// The value at the next sample to render.
    value: f32,
    ramp: Option<Ramp>,
    queue: [ParamEvent; QUEUE],
    len: u8,
    /// Where the lane was last read (an index in its points).
    lane_cursor: u32,
}

impl ParamState {
    pub fn new(value: f32) -> ParamState {
        ParamState { value, ramp: None, queue: [ParamEvent::Cancel; QUEUE], len: 0, lane_cursor: 0 }
    }

    /// The value at the next sample.
    pub fn value(&self) -> f32 {
        self.value
    }

    /// True when the value moves or will move (a ramp, or events wait).
    pub fn is_moving(&self) -> bool {
        self.ramp.is_some() || self.len > 0
    }

    /// Adds an event. `now` is the frame the next block starts at. False
    /// when the queue was full and the event was dropped.
    pub fn push(&mut self, event: ParamEvent, now: u64) -> bool {
        match event {
            ParamEvent::Glide { value, frames, curve } => {
                if frames == 0 {
                    self.value = value;
                    self.ramp = None;
                } else {
                    self.ramp = Some(Ramp { start: now, end: now + frames as u64, from: self.value, to: value, curve });
                }
                true
            }
            ParamEvent::Cancel => {
                self.len = 0;
                self.ramp = None;
                true
            }
            _ => {
                if self.len as usize == QUEUE {
                    return false;
                }
                // keep the queue in start order; equal starts keep the order they came in
                let at = self.queue[..self.len as usize].partition_point(|e| e.start() <= event.start());
                self.queue.copy_within(at..self.len as usize, at + 1);
                self.queue[at] = event;
                self.len += 1;
                true
            }
        }
    }

    fn pop(&mut self) -> ParamEvent {
        let e = self.queue[0];
        self.queue.copy_within(1..self.len as usize, 0);
        self.len -= 1;
        e
    }

    /// Starts an event at frame `t`.
    fn begin(&mut self, e: ParamEvent, t: u64) {
        match e {
            ParamEvent::Set { value, .. } => {
                self.value = value;
                self.ramp = None;
            }
            ParamEvent::Ramp { end, value, curve, .. } => {
                if end <= t {
                    self.value = value;
                    self.ramp = None;
                } else {
                    self.ramp = Some(Ramp { start: t, end, from: self.value, to: value, curve });
                }
            }
            ParamEvent::Glide { .. } | ParamEvent::Cancel => {}
        }
    }

    /// The values for frames `t0 .. t0 + out.len()`. Returns `Some(v)` when
    /// the value is `v` for the whole block (then `out` is not written),
    /// else fills `out` with one value per frame and returns `None`.
    pub fn render(&mut self, lane: Option<&Lane>, t0: u64, out: &mut [f32]) -> Option<f32> {
        if let Some(lane) = lane {
            let r = lane.render(&mut self.lane_cursor, t0, out);
            self.value = lane.value_at(t0 + out.len() as u64);
            return r;
        }
        let n = out.len();
        let t_end = t0 + n as u64;
        if self.ramp.is_none() && (self.len == 0 || self.queue[0].start() >= t_end) {
            return Some(self.value);
        }
        let mut i = 0usize;
        while i < n {
            let t = t0 + i as u64;
            while self.len > 0 && self.queue[0].start() <= t {
                let e = self.pop();
                self.begin(e, t);
            }
            if let Some(r) = self.ramp
                && r.end <= t
            {
                self.value = r.to;
                self.ramp = None;
            }
            let next_event = if self.len > 0 { ((self.queue[0].start() - t0) as usize).min(n) } else { n };
            match self.ramp {
                Some(r) => {
                    let ramp_end = (r.end - t0).min(n as u64) as usize;
                    let stop = ramp_end.min(next_event);
                    r.fill(t0, i, stop, out);
                    i = stop;
                    self.value = r.at(t0 + i as u64);
                    if t0 + i as u64 >= r.end {
                        self.ramp = None;
                    }
                }
                None => {
                    out[i..next_event].fill(self.value);
                    i = next_event;
                }
            }
        }
        None
    }

    /// Moves the clock on by `n` frames without reading values (for a
    /// node that is not heard, so its ramps still end on time).
    pub fn skip(&mut self, lane: Option<&Lane>, t0: u64, n: usize) {
        let t = t0 + n as u64;
        if let Some(lane) = lane {
            self.value = lane.value_at(t);
            return;
        }
        while self.len > 0 && self.queue[0].start() <= t {
            let e = self.pop();
            let start = e.start().max(t0);
            if let Some(r) = self.ramp {
                self.value = r.at(start);
            }
            self.begin(e, start);
        }
        if let Some(r) = self.ramp {
            self.value = r.at(t);
            if t >= r.end {
                self.ramp = None;
            }
        }
    }
}

/// One point of a [`Lane`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LanePoint {
    /// The engine frame of the point.
    pub time: u64,
    pub value: f32,
    /// How the line moves from the point before to this one.
    pub curve: Curve,
}

/// A long automation line: points in time order. Made on the app's thread
/// and shared with the audio thread (read only there).
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    points: Box<[LanePoint]>,
}

impl Lane {
    /// A lane from points in any order (sorted here by time). An empty
    /// list is a lane at 0.
    pub fn new(mut points: Vec<LanePoint>) -> Lane {
        points.sort_by_key(|p| p.time);
        if points.is_empty() {
            points.push(LanePoint { time: 0, value: 0.0, curve: Curve::Hold });
        }
        Lane { points: points.into_boxed_slice() }
    }

    pub fn points(&self) -> &[LanePoint] {
        &self.points
    }

    /// The value at frame `t`: the first value before the first point, the
    /// last after the last.
    pub fn value_at(&self, t: u64) -> f32 {
        let j = self.points.partition_point(|p| p.time <= t);
        self.segment_value(j, t)
    }

    #[inline]
    fn segment_value(&self, j: usize, t: u64) -> f32 {
        let p = &self.points;
        if j == 0 {
            return p[0].value;
        }
        if j == p.len() {
            return p[j - 1].value;
        }
        let (a, b) = (p[j - 1], p[j]);
        let u = ((t - a.time) as f64 / (b.time - a.time) as f64) as f32;
        b.curve.eval(a.value, b.value, u)
    }

    /// See [`ParamState::render`]. `cursor` remembers the segment between
    /// calls, so a lane that plays forward costs no search.
    fn render(&self, cursor: &mut u32, t0: u64, out: &mut [f32]) -> Option<f32> {
        let p = &self.points;
        let n = out.len();
        let mut j = *cursor as usize;
        let valid = j <= p.len() && (j == 0 || p[j - 1].time <= t0) && (j == p.len() || p[j].time > t0);
        if !valid {
            j = p.partition_point(|q| q.time <= t0);
        }
        // a flat block: before the first point, after the last, or inside
        // one segment that does not move
        let t_last = t0 + n as u64 - 1;
        let flat = n == 0 || ((j == p.len() || p[j].time > t_last) && (j == 0 || j == p.len() || p[j].curve == Curve::Hold || p[j - 1].value == p[j].value));
        if flat {
            *cursor = j as u32;
            return Some(self.segment_value(j, t0));
        }
        let mut i = 0;
        while i < n {
            let t = t0 + i as u64;
            while j < p.len() && p[j].time <= t {
                j += 1;
            }
            let stop = if j < p.len() { ((p[j].time - t0) as usize).min(n) } else { n };
            if j == 0 || j == p.len() {
                out[i..stop].fill(self.segment_value(j, t));
            } else {
                let r = Ramp { start: p[j - 1].time, end: p[j].time, from: p[j - 1].value, to: p[j].value, curve: p[j].curve };
                r.fill(t0, i, stop, out);
            }
            i = stop;
        }
        *cursor = j as u32;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(p: &mut ParamState, t0: u64, n: usize) -> Vec<f32> {
        let mut out = vec![f32::NAN; n];
        match p.render(None, t0, &mut out) {
            Some(v) => vec![v; n],
            None => out,
        }
    }

    #[test]
    fn steady_values_cost_nothing() {
        let mut p = ParamState::new(0.5);
        let mut out = [f32::NAN; 16];
        assert_eq!(p.render(None, 0, &mut out), Some(0.5));
        assert!(out[0].is_nan());
    }

    #[test]
    fn a_set_lands_on_its_sample() {
        let mut p = ParamState::new(0.0);
        assert!(p.push(ParamEvent::Set { time: 13, value: 1.0 }, 0));
        let v = render(&mut p, 8, 8);
        assert_eq!(v, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert_eq!(render(&mut p, 16, 4), [1.0; 4]);
        assert!(!p.is_moving());
    }

    #[test]
    fn a_linear_ramp_is_exact_and_ends_on_target() {
        let mut p = ParamState::new(0.0);
        p.push(ParamEvent::Ramp { start: 4, end: 12, value: 1.0, curve: Curve::Linear }, 0);
        let v = render(&mut p, 0, 16);
        let want = [0.0, 0.0, 0.0, 0.0, 0.0, 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.0, 1.0, 1.0, 1.0];
        assert_eq!(v, want);
        assert_eq!(p.value(), 1.0);
        // the same ramp cut into blocks of other sizes gives the same values
        for block in [1, 3, 5, 7] {
            let mut p = ParamState::new(0.0);
            p.push(ParamEvent::Ramp { start: 4, end: 12, value: 1.0, curve: Curve::Linear }, 0);
            let mut all = Vec::new();
            let mut t = 0;
            while all.len() < 16 {
                let n = block.min(16 - all.len());
                all.extend(render(&mut p, t, n));
                t += n as u64;
            }
            assert_eq!(all, want, "blocks of {block}");
        }
    }

    #[test]
    fn exponential_and_other_curves() {
        let mut p = ParamState::new(1.0);
        p.push(ParamEvent::Ramp { start: 0, end: 4, value: 0.0625, curve: Curve::Exponential }, 0);
        let v = render(&mut p, 0, 6);
        for (a, b) in v.iter().zip([1.0, 0.5, 0.25, 0.125, 0.0625, 0.0625]) {
            assert!((a - b).abs() < 1e-6, "{v:?}");
        }
        let mut p = ParamState::new(0.0);
        p.push(ParamEvent::Ramp { start: 0, end: 2, value: 1.0, curve: Curve::SCurve }, 0);
        assert_eq!(render(&mut p, 0, 3), [0.0, 0.5, 1.0]);
        let mut p = ParamState::new(0.0);
        p.push(ParamEvent::Ramp { start: 0, end: 2, value: 1.0, curve: Curve::Hold }, 0);
        assert_eq!(render(&mut p, 0, 3), [0.0, 0.0, 1.0]);
        let mut p = ParamState::new(0.0);
        p.push(ParamEvent::Ramp { start: 0, end: 2, value: 1.0, curve: Curve::Power(2.0) }, 0);
        assert_eq!(render(&mut p, 0, 3), [0.0, 0.25, 1.0]);
    }

    #[test]
    fn glides_start_now_and_cancel_stops() {
        let mut p = ParamState::new(0.0);
        p.push(ParamEvent::Glide { value: 1.0, frames: 4, curve: Curve::Linear }, 100);
        assert_eq!(render(&mut p, 100, 6), [0.0, 0.25, 0.5, 0.75, 1.0, 1.0]);
        p.push(ParamEvent::Glide { value: 0.0, frames: 4, curve: Curve::Linear }, 106);
        render(&mut p, 106, 2);
        p.push(ParamEvent::Cancel, 108);
        assert_eq!(render(&mut p, 108, 2), [0.5, 0.5]);
    }

    #[test]
    fn a_full_queue_drops_events() {
        let mut p = ParamState::new(0.0);
        for i in 0..QUEUE as u64 {
            assert!(p.push(ParamEvent::Set { time: 100 - i, value: i as f32 }, 0));
        }
        assert!(!p.push(ParamEvent::Set { time: 1, value: 9.0 }, 0));
        // they run in time order, whatever order they came in
        let v = render(&mut p, 93, 8);
        assert_eq!(v, [7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0, 0.0]);
    }

    #[test]
    fn skip_keeps_time() {
        let mut p = ParamState::new(0.0);
        p.push(ParamEvent::Ramp { start: 0, end: 10, value: 1.0, curve: Curve::Linear }, 0);
        p.skip(None, 0, 5);
        assert_eq!(p.value(), 0.5);
        p.skip(None, 5, 20);
        assert_eq!(p.value(), 1.0);
        assert!(!p.is_moving());
    }

    #[test]
    fn lanes() {
        let lane = Lane::new(vec![
            LanePoint { time: 10, value: 0.0, curve: Curve::Linear },
            LanePoint { time: 14, value: 1.0, curve: Curve::Linear },
            LanePoint { time: 16, value: 0.0, curve: Curve::Hold },
        ]);
        let mut p = ParamState::new(0.3);
        let mut out = [f32::NAN; 4];
        assert_eq!(p.render(Some(&lane), 0, &mut out), Some(0.0));
        let mut out = [0.0f32; 12];
        assert_eq!(p.render(Some(&lane), 8, &mut out), None);
        assert_eq!(out, [0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(p.value(), 0.0);
        // going back in time searches again
        let mut out = [0.0f32; 2];
        assert_eq!(p.render(Some(&lane), 11, &mut out), None);
        assert_eq!(out, [0.25, 0.5]);
        assert_eq!(lane.value_at(1000), 0.0);
    }
}
