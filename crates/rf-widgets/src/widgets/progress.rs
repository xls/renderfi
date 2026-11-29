//! `progress` (a bar) and `spinner` (a turning arc).
//!
//! ```text
//! <progress value="0.4"/>
//! <progress indeterminate/>
//! <spinner/>
//! ```
//!
//! A progress bar's fill is `value / max` of its width, set in percent, so
//! a new value needs no layout of its own (a `transition` on `width`
//! makes it glide). With `indeterminate` the bar has that class and its
//! fill runs along it (a CSS animation in the default look). Both have the
//! role `progressbar`; a determinate bar's accessible value is like "40%".
//!
//! A spinner is an `svg` with an arc; the default look turns it with
//! `@keyframes` and `transform: rotate`. Size and color it with CSS.
//!
//! Parts: `progress-fill`.

use super::shared::class_if;
use super::{Names, parts};
use crate::tree::{add_type, flag, number, prop};
use renderfi::{Context, Error, Kind, Length, NodeId, Ui, Value, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    add_type(ctx, "progress", "box", "A progress bar: value / max of it is filled, or a running fill when indeterminate.",
        &[("role", "progressbar"), ("overflow", "hidden"), ("flex-shrink", "0")],
        vec![
            prop("value", Kind::Float, 0.0, "How far, from 0 to max."),
            prop("max", Kind::Float, 1.0, "The value when done."),
            prop("indeterminate", Kind::Bool, false, "Unknown progress: the fill runs along the bar."),
        ])?;
    add_type(ctx, "progress-fill", "box", "The filled part of a progress bar. Made by the widget.",
        &[("position", "absolute"), ("left", "0"), ("top", "0"), ("bottom", "0"), ("pointer-events", "none"), ("role", "none")], vec![])?;
    add_type(ctx, "spinner", "svg", "A turning arc that shows that something is busy.", &[("role", "progressbar"), ("label", "Busy"), ("label-key", "rf.busy"), ("flex-shrink", "0")], vec![])?;
    Ok(())
}

/// The value of a progress bar.
pub fn value(ui: &Ui, bar: NodeId) -> f64 {
    number(ui, bar, ui.context().intern("value"))
}

/// Set the value of a progress bar and show it.
pub fn set_value(ui: &mut Ui, bar: NodeId, v: f64) -> Result<(), Error> {
    ui.set(bar, "value", v)?;
    sync(ui, &Names::new(ui)?, bar)
}

/// How much of the bar is filled, from 0 to 1.
pub fn fraction(ui: &Ui, bar: NodeId) -> f64 {
    let max = number(ui, bar, ui.context().intern("max"));
    if max > 0.0 { (value(ui, bar) / max).clamp(0.0, 1.0) } else { 0.0 }
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, bar: NodeId) -> Result<(), Error> {
    if !parts::built(ui, bar, n.pack.progress_fill) {
        parts::add(ui, bar, 0, "progress-fill", "")?;
    }
    let fill = parts::part(ui, bar, 0)?;
    let busy = flag(ui, bar, n.pack.indeterminate);
    class_if(ui, bar, "indeterminate", busy)?;
    let frac = fraction(ui, bar);
    // indeterminate: the stylesheet sizes and moves the fill
    let width = if busy { Value::Null } else { Length::percent((frac * 100.0) as f32).into() };
    if ui.context().get_set(fill, atoms::WIDTH).cloned().unwrap_or(Value::Null) != width {
        ui.set(fill, atoms::WIDTH, width)?;
    }
    let text = if busy { String::new() } else { format!("{}%", (frac * 100.0).round()) };
    ui.set(bar, atoms::VALUE_TEXT, text)
}

/// A spinner shows its arc (an svg reads only the `src` set on it).
pub(crate) fn sync_spinner(ui: &mut Ui, spinner: NodeId) -> Result<(), Error> {
    if ui.context().get_set(spinner, atoms::SRC).is_none() {
        ui.set(spinner, atoms::SRC, "rf-spinner")?;
    }
    Ok(())
}
