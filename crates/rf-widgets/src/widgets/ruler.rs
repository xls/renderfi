//! `time-ruler`: the header of a timeline, with time codes. Press or drag
//! on it to scrub.
//!
//! ```text
//! <time-ruler start="1" end="250" fps="24" value="48" format="timecode" on-change="frame"/>
//! ```
//!
//! - `start`, `end`: the frames at the left and right edge. Change them to
//!   zoom and pan (they need not be whole frames).
//! - `min`, `max`: the first and last frame of the timeline. There are no
//!   ticks outside, and scrubbing stops there. Default: no limits.
//! - `value`: the current frame, shown in a badge (`ruler-badge`).
//! - `format`: `frames` (frame numbers), `timecode` (`MM:SS:FF` at `fps`),
//!   `short` (`05f`, `01:00f`: seconds and frames, like After Effects) or
//!   `time` (`250 µs`, `1.5 ms`, `2 s`: the unit follows the zoom). For
//!   `time` a "frame" is just the unit of `start` and `end`: with
//!   `fps="1000000000"` they are nanoseconds (a profiler's axis).
//! - A press or drag sets `value` to the whole frame under the pointer and
//!   sends `on-change` (event "change"). Keys: Left/Right one frame,
//!   Home/End the first/last frame.
//!
//! Labels are spaced so they never crowd: the widget picks a step of
//! frames (or of seconds) from the ruler's width, with minor ticks between
//! them. The ticks sit in one box (`ruler-ticks`) and are placed in percent
//! of it. The box covers the view and half a view on each side. Zooming and
//! panning only move and size that box; the ticks are made again when the
//! view leaves the box or the zoom needs another step. So resizing,
//! scrubbing, panning and most zoom steps stay cheap.
//!
//! Parts (style them in CSS): `ruler-tick` (`.major` for labelled ones),
//! `ruler-label`, `ruler-badge`.

use super::{Names, Widgets, parts};
use crate::tree::{children, local_point, metric, number, string};
use renderfi::{Action, Error, Key, Length, NodeId, Ui, atoms};

/// Room a label needs, in pixels (the next label starts after this): the
/// default of the `label-room` property.
pub(crate) const LABEL_ROOM: f64 = 64.0;
/// Smallest room between minor ticks: the default of `tick-room`.
pub(crate) const MINOR_ROOM: f64 = 7.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Frames,
    Timecode,
    Short,
    Time,
}

#[derive(Clone, Copy, PartialEq)]
struct Range {
    start: f64,
    end: f64,
    /// The first and last frame of the timeline.
    min: f64,
    max: f64,
    fps: f64,
    format: Format,
    /// Pixels a label needs, and the smallest room between minor ticks.
    rooms: (f64, f64),
}

fn range(ui: &Ui, n: &Names, ruler: NodeId) -> Range {
    let (start, end) = (number(ui, ruler, n.start), number(ui, ruler, n.end));
    Range {
        start,
        end: if end > start { end } else { start + 1.0 },
        min: number(ui, ruler, n.min),
        max: number(ui, ruler, n.max),
        fps: number(ui, ruler, n.fps).max(1.0),
        format: match string(ui, ruler, n.format).as_str() {
            "timecode" => Format::Timecode,
            "short" => Format::Short,
            "time" => Format::Time,
            _ => Format::Frames,
        },
        rooms: (metric(ui, ruler, n.label_room).max(1.0), metric(ui, ruler, n.tick_room).max(1.0)),
    }
}

/// The frames between two labels of a ruler, and how many minor ticks
/// each such step has, as it shows them now. For grids that line up with
/// the ruler. None before the first layout.
pub fn steps(ui: &Ui, ruler: NodeId) -> Option<(f64, u32)> {
    let n = Names::new(ui).ok()?;
    let width = ui.layout(ruler)?.rect.width as f64;
    Some(range(ui, &n, ruler).steps(width.max(1.0)))
}

/// A frame as seconds and frames, like After Effects: `05f`, `01:00f`, `1:01:00f`.
pub fn short_label(frame: f64, fps: f64) -> String {
    let fps = fps.round().max(1.0) as i64;
    let f = frame.round() as i64;
    let (sign, f) = if f < 0 { ("-", -f) } else { ("", f) };
    let (s, ff) = (f / fps, f % fps);
    match s {
        0 => format!("{sign}{ff:02}f"),
        1..60 => format!("{sign}{s:02}:{ff:02}f"),
        _ => format!("{sign}{}:{:02}:{ff:02}f", s / 60, s % 60),
    }
}

/// A time in seconds as text, with the unit and the digits that fit steps
/// of `step` seconds: `time_label(0.0125, 0.0005)` is `12.5 ms`.
pub fn time_label(seconds: f64, step: f64) -> String {
    let (unit, name) = match step.abs() {
        s if s >= 0.1 => (1.0, "s"),
        s if s >= 1e-4 => (1e-3, "ms"),
        s if s >= 1e-7 => (1e-6, "µs"),
        _ => (1e-9, "ns"),
    };
    if seconds == 0.0 {
        return "0".into();
    }
    // digits after the point that tell two steps apart
    let digits = (-(step.abs() / unit).log10() - 1e-9).ceil().clamp(0.0, 3.0) as usize;
    format!("{:.digits$} {name}", seconds / unit)
}

impl Range {
    fn frac(&self, frame: f64) -> f64 {
        ((frame - self.start) / (self.end - self.start)).clamp(0.0, 1.0)
    }

    /// The label of a frame.
    fn label(&self, frame: f64) -> String {
        match self.format {
            Format::Frames => format!("{}", frame.round() as i64),
            Format::Time => self.time(frame, (self.end - self.start) / 100.0),
            Format::Short => short_label(frame, self.fps),
            Format::Timecode => {
                let fps = self.fps.round().max(1.0) as i64;
                let f = frame.round() as i64;
                let (sign, f) = if f < 0 { ("-", -f) } else { ("", f) };
                format!("{sign}{:02}:{:02}:{:02}", f / fps / 60, f / fps % 60, f % fps)
            }
        }
    }

    /// The label of a frame in the `time` format, for ticks `step` frames apart.
    fn time(&self, frame: f64, step: f64) -> String {
        time_label(frame / self.fps, step / self.fps)
    }

    /// Frames between labels, and minor ticks per label, for `width` px.
    fn steps(&self, width: f64) -> (f64, u32) {
        let per_frame = width / (self.end - self.start);
        let fps = self.fps.round().max(1.0);
        // frames: 1 2 5 10 20 50 ...; time codes: frames below a second, then
        // whole seconds and minutes
        let mut candidates: Vec<f64> = Vec::with_capacity(24);
        if !matches!(self.format, Format::Frames | Format::Time) {
            candidates.extend([1.0, 2.0, 5.0, 10.0].iter().filter(|&&f| f < fps));
            // half a second, when that is whole frames
            if fps % 2.0 == 0.0 && fps / 2.0 > 10.0 {
                candidates.push(fps / 2.0);
            }
            candidates.extend([1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0].iter().map(|s| s * fps));
        } else {
            let mut m = 1.0;
            while candidates.len() < 42 {
                candidates.extend([m, 2.0 * m, 5.0 * m]);
                m *= 10.0;
            }
        }
        let major = candidates.iter().copied().find(|s| s * per_frame >= self.rooms.0).unwrap_or(*candidates.last().unwrap());
        // minor ticks: the most that fit (whole frames only)
        let minor = [10u32, 5, 4, 2].into_iter().find(|&k| major / k as f64 >= 1.0 && major / k as f64 == (major / k as f64).round() && major / k as f64 * per_frame >= self.rooms.1).unwrap_or(1);
        (major, minor)
    }
}

/// What a ruler's ticks and badge follow (see `rulers_frame`).
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct RulerKey {
    range: Range,
    width: f32,
    value: f64,
}

/// Make the ticks if the view left their box or needs another step; place
/// the box and the badge.
pub(crate) fn sync(ui: &mut Ui, n: &Names, ruler: NodeId) -> Result<(), Error> {
    if !parts::built(ui, ruler, n.ruler_ticks) {
        parts::add(ui, ruler, 0, "ruler-ticks", "")?;
        parts::add(ui, ruler, 1, "ruler-badge", "")?;
    }
    let r = range(ui, n, ruler);
    let span = r.end - r.start;
    let width = ui.layout(ruler).map_or(0.0, |l| l.rect.width as f64);
    let (major, minor) = r.steps(width.max(1.0));
    let key = format!("{}|{:?}|{}|{}|{}|{}", r.fps, r.format, major, minor, r.min, r.max);
    let ticks = parts::part(ui, ruler, 0)?;
    // the frames the ticks box covers
    let (mut from, mut to) = (number(ui, ruler, n.ticks_from), number(ui, ruler, n.ticks_to));
    let eps = span * 1e-6;
    let stale = string(ui, ruler, n.ticks_key) != key || r.start.max(r.min) < from - eps || r.end.min(r.max) > to + eps;
    if width > 0.0 && stale {
        (from, to) = ((r.start - span / 2.0).max(r.min), (r.end + span / 2.0).min(r.max));
        ui.set(ruler, n.ticks_key, key.as_str())?;
        ui.set(ruler, n.ticks_from, from)?;
        ui.set(ruler, n.ticks_to, to)?;
        for c in children(ui, ticks).to_vec() {
            ui.destroy(c)?;
        }
        // every tick from the first step at or after `from`
        let minor_step = major / minor as f64;
        let mut i = (from / minor_step - 1e-9).ceil() as i64;
        let mut f = i as f64 * minor_step;
        while f <= to + 1e-9 {
            let is_major = i.rem_euclid(minor as i64) == 0;
            let left = Length::percent(((f - from) / (to - from).max(1e-9) * 100.0) as f32);
            let tick = parts::add(ui, ticks, usize::MAX, "ruler-tick", if is_major { "major" } else { "" })?;
            ui.set(tick, atoms::LEFT, left)?;
            if is_major {
                let label = parts::add(ui, ticks, usize::MAX, "ruler-label", "")?;
                ui.set(label, atoms::LEFT, left)?;
                ui.set(label, atoms::TEXT, if r.format == Format::Time { r.time(f, major) } else { r.label(f) })?;
            }
            i += 1;
            f = i as f64 * minor_step;
        }
    }
    // zoom and pan: only the box moves
    ui.set(ticks, atoms::LEFT, Length::percent(((from - r.start) / span * 100.0) as f32))?;
    ui.set(ticks, atoms::WIDTH, Length::percent(((to - from).max(0.0) / span * 100.0) as f32))?;
    let v = number(ui, ruler, n.value);
    let badge = parts::part(ui, ruler, 1)?;
    let text = r.label(v);
    // the badge's middle is on the frame; wide enough for its text
    let width = 10.0 + 6.5 * text.len() as f32;
    ui.set(badge, atoms::LEFT, Length::calc((r.frac(v) * 100.0) as f32, -width / 2.0))?;
    ui.set(badge, atoms::WIDTH, width)?;
    ui.set(badge, atoms::TEXT, text.as_str())?;
    ui.set(ruler, atoms::VALUE_TEXT, text)
}

impl Widgets {
    /// Set the frame from the user: a whole frame, in view and in the
    /// timeline; sends `on-change` if it changed.
    fn set_frame(&mut self, ui: &mut Ui, ruler: NodeId, frame: f64) -> Result<(), Error> {
        let r = range(ui, &self.n, ruler);
        let (lo, hi) = (r.start.max(r.min).ceil(), r.end.min(r.max).floor());
        let frame = frame.round().clamp(lo.min(hi), hi);
        if frame == number(ui, ruler, self.n.value) {
            return Ok(());
        }
        ui.set(ruler, self.n.value, frame)?;
        sync(ui, &self.n, ruler)?;
        self.emit_change(ui, ruler);
        Ok(())
    }

    /// Press or drag on the ruler: the frame under the pointer.
    pub(crate) fn scrub(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(((x, _), (width, _))) = local_point(ui, a.node, a.x, a.y) else { return Ok(()) };
        let r = range(ui, &self.n, a.node);
        let frac = (x / width.max(1.0)).clamp(0.0, 1.0) as f64;
        self.set_frame(ui, a.node, r.start + frac * (r.end - r.start))
    }

    pub(crate) fn ruler_key(&mut self, ui: &mut Ui, ruler: NodeId, key: &Key) -> Result<bool, Error> {
        let r = range(ui, &self.n, ruler);
        let v = number(ui, ruler, self.n.value);
        let to = match key {
            Key::Left => v - 1.0,
            Key::Right => v + 1.0,
            Key::Home => r.start.max(r.min),
            Key::End => r.end.min(r.max),
            _ => return Ok(false),
        };
        self.set_frame(ui, ruler, to).map(|_| true)
    }

    /// Rulers whose width changed get new ticks. True if any changed.
    pub(crate) fn rulers_frame(&mut self, ui: &mut Ui) -> bool {
        let before = ui.context().paint_version();
        let mut seen = std::mem::take(&mut self.rulers_seen);
        seen.retain(|(n, _)| self.rulers.contains(n));
        for i in 0..self.rulers.len() {
            let ruler = self.rulers[i];
            if ui.context().node(ruler).is_none() {
                continue;
            }
            // what the ticks and the badge follow: nothing new, nothing to do
            let key = RulerKey { range: range(ui, &self.n, ruler), width: ui.layout(ruler).map_or(0.0, |l| l.rect.width), value: number(ui, ruler, self.n.value) };
            let at = seen.iter().position(|(n, _)| *n == ruler);
            if at.is_some_and(|j| seen[j].1 == key) && parts::built(ui, ruler, self.n.ruler_ticks) {
                continue;
            }
            // nothing of it can be seen: its ticks wait (the key stays old,
            // so the frame that shows it makes them)
            if !ui.can_be_seen(ruler) {
                continue;
            }
            let r = sync(ui, &self.n, ruler);
            debug_assert!(r.is_ok(), "ruler: {r:?}");
            match at {
                Some(j) => seen[j].1 = key,
                None => seen.push((ruler, key)),
            }
        }
        self.rulers_seen = seen;
        ui.context().paint_version() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(format: Format) -> Range {
        Range { start: 0.0, end: 250.0, min: -f64::MAX, max: f64::MAX, fps: 24.0, format, rooms: (LABEL_ROOM, MINOR_ROOM) }
    }

    #[test]
    fn labels_and_steps() {
        assert_eq!(r(Format::Timecode).label(48.0), "00:02:00");
        assert_eq!(r(Format::Timecode).label(24.0 * 61.0 + 5.0), "01:01:05");
        assert_eq!(r(Format::Frames).label(48.0), "48");
        assert_eq!(r(Format::Short).label(5.0), "05f");
        assert_eq!(r(Format::Short).label(24.0), "01:00f");
        assert_eq!(short_label(24.0 * 61.0 + 5.0, 24.0), "1:01:05f");
        // time: the unit and the digits follow the step
        assert_eq!(time_label(0.0125, 0.0005), "12.5 ms");
        assert_eq!(time_label(0.012, 0.002), "12 ms");
        assert_eq!(time_label(0.00035, 0.00005), "350 µs");
        assert_eq!(time_label(2.5, 0.5), "2.5 s");
        assert_eq!(time_label(0.000_000_04, 0.000_000_01), "40 ns");
        assert_eq!(time_label(0.0, 0.001), "0");
        // nanoseconds as frames: 16 ms in 1000 px -> a label every 2 ms, far past 24 steps
        let ns = Range { start: 0.0, end: 16e6, min: -f64::MAX, max: f64::MAX, fps: 1e9, format: Format::Time, rooms: (LABEL_ROOM, MINOR_ROOM) };
        assert_eq!(ns.steps(1000.0), (2e6, 10));
        assert_eq!(ns.time(4e6, 2e6), "4 ms");
        assert_eq!(Range { end: 5e9, ..ns }.steps(1000.0).0, 5e8);
        // 1000 px for 250 frames: 4 px per frame -> labels every 20 frames (80 px)
        assert_eq!(r(Format::Frames).steps(1000.0), (20.0, 10));
        // timecode: 4 px per frame -> 24 frames (one second) between labels
        assert_eq!(r(Format::Timecode).steps(1000.0).0, 24.0);
        // narrow: 0.4 px per frame -> 10 s
        assert_eq!(r(Format::Timecode).steps(100.0).0, 240.0);
    }
}
