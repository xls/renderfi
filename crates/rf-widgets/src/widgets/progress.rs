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
    add_type(ctx, "progress", "box", "A progress bar: value / max of it is filled, or a running fill when indeterminate (the core property, which matches :indeterminate).",
        &[("role", "progressbar"), ("overflow", "hidden"), ("flex-shrink", "0")],
        vec![
            prop("value", Kind::Float, 0.0, "How far, from 0 to max."),
            prop("max", Kind::Float, 1.0, "The value when done."),
            prop("low", Kind::Float, 0.0, "A meter (HTML's <meter>): values below it are low. Used when `optimum` is set."),
            prop("high", Kind::Float, 0.0, "A meter: values above it are high. Used when `optimum` is set; not set: max."),
            prop("optimum", Kind::Float, 0.0, "A meter: the best value. When it is set, the fill has the class of the region the value is in: `optimum` (the region of the best value), `suboptimum` (next to it) or `even-less-good` (the other end), as a browser colours a meter."),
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
    let region = meter_region(ui, bar);
    for class in REGIONS {
        class_if(ui, fill, class, region == Some(class))?;
    }
    let frac = fraction(ui, bar);
    // indeterminate: the stylesheet sizes and moves the fill
    let width = if busy { Value::Null } else { Length::percent((frac * 100.0) as f32).into() };
    if ui.context().get_set(fill, atoms::WIDTH).cloned().unwrap_or(Value::Null) != width {
        ui.set(fill, atoms::WIDTH, width)?;
    }
    let text = if busy { String::new() } else { format!("{}%", (frac * 100.0).round()) };
    ui.set(bar, atoms::VALUE_TEXT, text)
}

/// The regions of a meter, best first (the classes of its fill).
const REGIONS: [&str; 3] = ["optimum", "suboptimum", "even-less-good"];

/// The region of a meter's value (HTML's rules): None when `optimum` is
/// not set. The range is split at `low` and `high`; the part with
/// `optimum` is the best, the middle part is next to the ends, and the
/// end away from the optimum is the worst.
pub fn meter_region(ui: &Ui, bar: NodeId) -> Option<&'static str> {
    let ctx = ui.context();
    let set = |name: &str| match ctx.lookup_atom(name).and_then(|a| ctx.get_set(bar, a)) {
        Some(Value::Float(v)) => Some(*v),
        Some(Value::Int(v)) => Some(*v as f64),
        _ => None,
    };
    let optimum = set("optimum")?;
    let max = number(ui, bar, ctx.intern("max")).max(0.0);
    let low = set("low").unwrap_or(0.0).clamp(0.0, max);
    let high = set("high").unwrap_or(max).clamp(low, max);
    let v = value(ui, bar).clamp(0.0, max);
    let k = if optimum < low {
        if v < low { 0 } else if v <= high { 1 } else { 2 }
    } else if optimum > high {
        if v > high { 0 } else if v >= low { 1 } else { 2 }
    } else if (low..=high).contains(&v) {
        0
    } else {
        1
    };
    Some(REGIONS[k])
}

/// A spinner shows its arc (an svg reads only the `src` set on it).
pub(crate) fn sync_spinner(ui: &mut Ui, spinner: NodeId) -> Result<(), Error> {
    if ui.context().get_set(spinner, atoms::SRC).is_none() {
        ui.set(spinner, atoms::SRC, "rf-spinner")?;
    }
    Ok(())
}
