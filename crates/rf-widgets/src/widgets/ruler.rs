//! `time-ruler`: the header of a timeline, with time codes. Press or drag
//! on it to scrub.
//!
//! ```text
//! <time-ruler start="1" end="250" fps="24" value="48" format="timecode" on-change="frame"/>
//! ```
//!
//! - `start`, `end`: the frames at the left and right edge.
//! - `value`: the current frame, shown in a badge (`ruler-badge`).
//! - `format`: `frames` (frame numbers) or `timecode` (`MM:SS:FF` at `fps`).
//! - A press or drag sets `value` to the whole frame under the pointer and
//!   sends `on-change` (event "change"). Keys: Left/Right one frame,
//!   Home/End the first/last frame.
//!
//! Labels are spaced so they never crowd: the widget picks a step of
//! frames (or of seconds) from the ruler's width, with minor ticks between
//! them. Ticks are placed in percent and only made again when the width
//! needs another step, so resizing and scrubbing stay cheap.
//!
//! Parts (style them in CSS): `ruler-tick` (`.major` for labelled ones),
//! `ruler-label`, `ruler-badge`.

use super::{Names, Widgets, parts};
use crate::tree::{children, number, screen_rect, string};
use renderfi::{Action, Error, Key, Length, NodeId, Ui, atoms};

/// Room a label needs, in pixels (the next label starts after this).
const LABEL_ROOM: f64 = 64.0;
/// Smallest room between minor ticks.
const MINOR_ROOM: f64 = 7.0;

struct Range {
    start: f64,
    end: f64,
    fps: f64,
    timecode: bool,
}

fn range(ui: &Ui, n: &Names, ruler: NodeId) -> Range {
    let (start, end) = (number(ui, ruler, n.start), number(ui, ruler, n.end));
    Range {
        start,
        end: if end > start { end } else { start + 1.0 },
        fps: number(ui, ruler, n.fps).max(1.0),
        timecode: string(ui, ruler, n.format) == "timecode",
    }
}

impl Range {
    fn frac(&self, frame: f64) -> f64 {
        ((frame - self.start) / (self.end - self.start)).clamp(0.0, 1.0)
    }

    /// The label of a frame.
    fn label(&self, frame: f64) -> String {
        if !self.timecode {
            return format!("{}", frame.round() as i64);
        }
        let fps = self.fps.round().max(1.0) as i64;
        let f = frame.round() as i64;
        let (sign, f) = if f < 0 { ("-", -f) } else { ("", f) };
        format!("{sign}{:02}:{:02}:{:02}", f / fps / 60, f / fps % 60, f % fps)
    }

    /// Frames between labels, and minor ticks per label, for `width` px.
    fn steps(&self, width: f64) -> (f64, u32) {
        let per_frame = width / (self.end - self.start);
        let fps = self.fps.round().max(1.0);
        // frames: 1 2 5 10 20 50 ...; timecode: frames below a second, then
        // whole seconds and minutes
        let mut candidates: Vec<f64> = Vec::with_capacity(24);
        if self.timecode {
            candidates.extend([1.0, 2.0, 5.0, 10.0].iter().filter(|&&f| f < fps));
            // half a second, when that is whole frames
            if fps % 2.0 == 0.0 && fps / 2.0 > 10.0 {
                candidates.push(fps / 2.0);
            }
            candidates.extend([1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0].iter().map(|s| s * fps));
        } else {
            let mut m = 1.0;
            while candidates.len() < 24 {
                candidates.extend([m, 2.0 * m, 5.0 * m]);
                m *= 10.0;
            }
        }
        let major = candidates.iter().copied().find(|s| s * per_frame >= LABEL_ROOM).unwrap_or(*candidates.last().unwrap());
        // minor ticks: the most that fit (whole frames only)
        let minor = [10u32, 5, 4, 2].into_iter().find(|&k| major / k as f64 >= 1.0 && major / k as f64 == (major / k as f64).round() && major / k as f64 * per_frame >= MINOR_ROOM).unwrap_or(1);
        (major, minor)
    }
}

/// Make the ticks if their key changed; place the badge.
pub(crate) fn sync(ui: &mut Ui, n: &Names, ruler: NodeId) -> Result<(), Error> {
    if !parts::built(ui, ruler, n.ruler_ticks) {
        parts::add(ui, ruler, 0, "ruler-ticks", "")?;
        parts::add(ui, ruler, 1, "ruler-badge", "")?;
    }
    let r = range(ui, n, ruler);
    let width = ui.layout(ruler).map_or(0.0, |l| l.rect.width as f64);
    let (major, minor) = r.steps(width.max(1.0));
    let key = format!("{}|{}|{}|{}|{}|{}", r.start, r.end, r.fps, r.timecode, major, minor);
    let ticks = parts::part(ui, ruler, 0)?;
    if width > 0.0 && string(ui, ruler, n.ticks_key) != key {
        ui.set(ruler, n.ticks_key, key.as_str())?;
        for c in children(ui, ticks).to_vec() {
            ui.destroy(c)?;
        }
        // every tick from the first step at or after `start`
        let minor_step = major / minor as f64;
        let mut f = (r.start / minor_step).ceil() * minor_step;
        let mut i = (r.start / minor_step).ceil() as i64;
        while f <= r.end + 1e-9 {
            let is_major = i.rem_euclid(minor as i64) == 0;
            let left = Length::percent((r.frac(f) * 100.0) as f32);
            let tick = parts::add(ui, ticks, usize::MAX, "ruler-tick", if is_major { "major" } else { "" })?;
            ui.set(tick, atoms::LEFT, left)?;
            if is_major {
                let label = parts::add(ui, ticks, usize::MAX, "ruler-label", "")?;
                ui.set(label, atoms::LEFT, left)?;
                ui.set(label, atoms::TEXT, r.label(f))?;
            }
            i += 1;
            f = i as f64 * minor_step;
        }
    }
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
    /// Set the frame from the user: whole frames, in range; sends `on-change` if it changed.
    fn set_frame(&mut self, ui: &mut Ui, ruler: NodeId, frame: f64) -> Result<(), Error> {
        let r = range(ui, &self.n, ruler);
        let frame = frame.round().clamp(r.start, r.end);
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
        let Some(rect) = screen_rect(ui, a.node) else { return Ok(()) };
        let r = range(ui, &self.n, a.node);
        let frac = ((a.x - rect.x) / rect.width.max(1.0)).clamp(0.0, 1.0) as f64;
        self.set_frame(ui, a.node, r.start + frac * (r.end - r.start))
    }

    pub(crate) fn ruler_key(&mut self, ui: &mut Ui, ruler: NodeId, key: &Key) -> Result<bool, Error> {
        let r = range(ui, &self.n, ruler);
        let v = number(ui, ruler, self.n.value);
        let to = match key {
            Key::Left => v - 1.0,
            Key::Right => v + 1.0,
            Key::Home => r.start,
            Key::End => r.end,
            _ => return Ok(false),
        };
        self.set_frame(ui, ruler, to).map(|_| true)
    }

    /// Rulers whose width changed get new ticks. True if any changed.
    pub(crate) fn rulers_frame(&mut self, ui: &mut Ui) -> bool {
        let before = ui.context().paint_version();
        for i in 0..self.rulers.len() {
            let ruler = self.rulers[i];
            if ui.context().node(ruler).is_some() {
                let r = sync(ui, &self.n, ruler);
                debug_assert!(r.is_ok(), "ruler: {r:?}");
            }
        }
        ui.context().paint_version() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(timecode: bool) -> Range {
        Range { start: 0.0, end: 250.0, fps: 24.0, timecode }
    }

    #[test]
    fn labels_and_steps() {
        assert_eq!(r(true).label(48.0), "00:02:00");
        assert_eq!(r(true).label(24.0 * 61.0 + 5.0), "01:01:05");
        assert_eq!(r(false).label(48.0), "48");
        // 1000 px for 250 frames: 4 px per frame -> labels every 20 frames (80 px)
        assert_eq!(r(false).steps(1000.0), (20.0, 10));
        // timecode: 4 px per frame -> 24 frames (one second) between labels
        assert_eq!(r(true).steps(1000.0).0, 24.0);
        // narrow: 0.4 px per frame -> 10 s
        assert_eq!(r(true).steps(100.0).0, 240.0);
    }
}
