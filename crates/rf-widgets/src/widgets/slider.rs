//! `slider`: a horizontal slider.
//!
//! ```text
//! <slider min="0" max="1" step="0.05" value="0.35" on-change="roughness"/>
//! ```
//!
//! Press on the track to jump there, drag to follow the pointer. Keys on a
//! focused slider: Left/Down and Right/Up step, Home/End go to min/max.
//! The step of a key press is `step`, or 1/100 of the range when `step` is 0.
//!
//! Parts: `slider-track` with a `slider-fill`, and a `slider-rail` (the
//! room the thumb moves in: the slider less the thumb's width) with the
//! `slider-thumb`. The fill and the thumb are placed in percent, so a new
//! value needs no layout of its own. When you make the thumb wider in CSS,
//! set the same width as `right` of `slider-rail`.

use super::{Names, Widgets, parts, snap};
use crate::tree::{local_point, number};
use renderfi::{Action, Error, Key, Length, NodeId, Ui, atoms};

/// The value.
pub fn value(ui: &Ui, slider: NodeId) -> f64 {
    number(ui, slider, ui.context().intern("value"))
}

/// Set the value (snapped to the step, kept in range) and show it. Sends no action.
pub fn set_value(ui: &mut Ui, slider: NodeId, v: f64) -> Result<(), Error> {
    let n = Names::new(ui)?;
    let (min, max, step) = range(ui, &n, slider);
    ui.set(slider, n.value, snap(v, min, max, step))?;
    sync(ui, &n, slider)
}

fn range(ui: &Ui, n: &Names, slider: NodeId) -> (f64, f64, f64) {
    (number(ui, slider, n.min), number(ui, slider, n.max), number(ui, slider, n.step))
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, slider: NodeId) -> Result<(), Error> {
    if !parts::built(ui, slider, n.slider_track) {
        let track = parts::add(ui, slider, 0, "slider-track", "")?;
        parts::add(ui, track, 0, "slider-fill", "")?;
        let rail = parts::add(ui, slider, 1, "slider-rail", "")?;
        parts::add(ui, rail, 0, "slider-thumb", "")?;
    }
    let (min, max, _) = range(ui, n, slider);
    let v = number(ui, slider, n.value);
    let frac = if max > min { ((v - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 };
    let pct = Length::percent((frac * 100.0) as f32);
    let track = parts::part(ui, slider, 0)?;
    let fill = parts::part(ui, track, 0)?;
    let thumb = parts::part(ui, parts::part(ui, slider, 1)?, 0)?;
    ui.set(fill, atoms::WIDTH, pct)?;
    ui.set(thumb, atoms::LEFT, pct)?;
    ui.set(slider, atoms::VALUE_TEXT, v.to_string())
}

impl Widgets {
    /// Change the value from the user: snap, show, and send `on-change` if it changed.
    pub(crate) fn set_slider(&mut self, ui: &mut Ui, slider: NodeId, v: f64) -> Result<(), Error> {
        let (min, max, step) = range(ui, &self.n, slider);
        let v = snap(v, min, max, step);
        if v == value(ui, slider) {
            return Ok(());
        }
        ui.set(slider, self.n.value, v)?;
        sync(ui, &self.n, slider)?;
        self.emit_change(ui, slider);
        Ok(())
    }

    /// Press or drag: the value under the pointer.
    pub(crate) fn slide(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let slider = a.node;
        let thumb = parts::part(ui, parts::part(ui, slider, 1)?, 0)?;
        // the pointer in the track's own pixels: the slider may be scaled or turned
        let (Some(((x, _), (width, _))), Some(tw)) = (local_point(ui, parts::part(ui, slider, 0)?, a.x, a.y), ui.layout(thumb).map(|l| l.rect.width)) else {
            return Ok(());
        };
        // the thumb's middle follows the pointer
        let room = (width - tw).max(1.0);
        let frac = ((x - tw / 2.0) / room).clamp(0.0, 1.0) as f64;
        let (min, max, _) = range(ui, &self.n, slider);
        self.set_slider(ui, slider, min + frac * (max - min))
    }

    pub(crate) fn slider_key(&mut self, ui: &mut Ui, slider: NodeId, key: &Key) -> Result<bool, Error> {
        let (min, max, step) = range(ui, &self.n, slider);
        let step = if step > 0.0 { step } else { (max - min) / 100.0 };
        let v = value(ui, slider);
        let to = match key {
            Key::Left | Key::Down => v - step,
            Key::Right | Key::Up => v + step,
            Key::Home => min,
            Key::End => max,
            _ => return Ok(false),
        };
        self.set_slider(ui, slider, to).map(|_| true)
    }
}
