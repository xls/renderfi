//! Axis ticks at round numbers, and their labels.

use rf_timeline::nice_step;

/// The ticks of an axis: round values `step` apart, from `first` up to `max`.
#[derive(Clone, Debug, PartialEq)]
pub struct Ticks {
    pub step: f64,
    pub values: Vec<f64>,
}

/// Ticks for the values `min..=max` on an axis `pixels` long, at least
/// `room` pixels apart. The step is 1, 2 or 5 times a power of ten
/// (the same rule as the timeline's graph grid).
pub fn ticks(min: f64, max: f64, pixels: f64, room: f64) -> Ticks {
    let span = (max - min).abs().max(f64::MIN_POSITIVE);
    let count = (pixels / room.max(1.0)).max(1.0);
    let step = nice_step(span / count);
    // whole multiples of the step: k * step, or k / (1 / step) for steps
    // below 1 (exact for 0.2, 0.05 ...: 3 * 0.2 is 0.6000000000000001)
    let inverse = (1.0 / step).round();
    let at = |k: f64| if step < 1.0 { k / inverse } else { k * step };
    let first = (min / step - 1e-9).ceil();
    let mut values = Vec::new();
    let mut k = first;
    while at(k) <= max + step * 1e-9 && values.len() < 1000 {
        values.push(if k == 0.0 { 0.0 } else { at(k) });
        k += 1.0;
    }
    Ticks { step, values }
}

/// Widen `min..max` to whole ticks, so the axis starts and ends on a
/// label. `zero`: the range always holds 0 (bars grow from 0).
pub fn nice_range(min: f64, max: f64, pixels: f64, room: f64, zero: bool) -> (f64, f64) {
    let (mut lo, mut hi) = if zero { (min.min(0.0), max.max(0.0)) } else { (min, max) };
    if hi <= lo {
        // one value: a range around it
        let pad = if lo == 0.0 { 1.0 } else { lo.abs() * 0.1 };
        (lo, hi) = if zero && lo >= 0.0 { (0.0, hi + pad) } else { (lo - pad, hi + pad) };
    }
    let step = ticks(lo, hi, pixels, room).step;
    ((lo / step + 1e-9).floor() * step, (hi / step - 1e-9).ceil() * step)
}

/// A tick label: as many digits as the step needs, large numbers as
/// `12k`, `3.5M` or `2G`. `label(0.25, 0.05)` is `0.25`; `label(12000.0, 2000.0)` is `12k`.
pub fn label(value: f64, step: f64) -> String {
    if value.abs() < step.abs() * 1e-9 {
        return "0".into();
    }
    // one unit for the whole axis, from the step
    let (unit, suffix) = match step.abs() * 10.0 {
        s if s >= 1e9 => (1e9, "G"),
        s if s >= 1e6 => (1e6, "M"),
        s if s >= 1e4 => (1e3, "k"),
        _ => (1.0, ""),
    };
    let (v, step) = (value / unit, step / unit);
    let digits = if step >= 1.0 { 0 } else { (-step.log10() - 1e-9).ceil().clamp(0.0, 12.0) as usize };
    let text = format!("{v:.digits$}");
    format!("{text}{suffix}")
}

/// A value in a tooltip: four significant digits or more, no trailing zeros.
pub fn value_text(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{v:.0}");
    }
    let digits = match v.abs() {
        a if a >= 100.0 => 1,
        a if a >= 10.0 => 2,
        a if a >= 1.0 => 3,
        _ => 4,
    };
    let s = format!("{v:.digits$}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
