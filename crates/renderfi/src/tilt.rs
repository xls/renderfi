//! The tilt of the device for CSS: `env(device-tilt-x)` and
//! `env(device-tilt-y)`, angles in degrees.
//!
//! - The host gives each reading of the sensor in [`CssEnv::device_tilt`]
//!   (`Ui::set_css_env`; rf-app takes it from the platform). The value is
//!   the turn of the device around the screen's x axis and around its y
//!   axis since the pose it had when the sensor started.
//! - The styles see a smoothed value (a low-pass filter with the time
//!   constant [`TILT_SMOOTH`]), at most [`TILT_RATE`] new values a second,
//!   clamped to -90..90. A change of less than [`TILT_STEP`] degrees is
//!   no change: a device that lies still costs nothing.
//! - With reduced motion the value is 0.
//! - `env()` is put in when a declaration is made a value for one node
//!   (`FrameState::convert_decl`), after `var()`, as CSS says: so it goes
//!   in every property and every type (`rotate: env(device-tilt-y)`,
//!   `calc(env(device-tilt-x) / 1deg * 2px)`). Only the nodes whose styles
//!   read it are styled again when it changes, and their sheets are their
//!   own (not shared with alike nodes).
//! - The sensor runs only while a style reads the value
//!   ([`Ui::device_tilt_wanted`]): the host starts and stops it.

use crate::{CssEnv, Ui};

/// At most this many new values a second reach the styles.
pub const TILT_RATE: f64 = 30.0;
/// A change smaller than this many degrees is no change.
pub const TILT_STEP: f32 = 0.1;
/// The time constant of the low-pass filter, in seconds: after this long
/// the value has moved about 63% of the way to a new reading.
pub const TILT_SMOOTH: f64 = 0.08;
/// The value is clamped to -90..90 degrees.
pub const TILT_MAX: f32 = 90.0;

/// The tilt that the styles read, in a `Ui`.
#[derive(Default)]
pub(crate) struct Tilt {
    /// What `env(device-tilt-*)` reads now (`None`: the fallback).
    shown: Option<[f32; 2]>,
    /// When `shown` last changed (UI clock).
    at: f64,
}

/// A reading clamped to -90..90 (NaN is 0).
fn clamp(t: [f32; 2]) -> [f32; 2] {
    t.map(|v| if v.is_nan() { 0.0 } else { v.clamp(-TILT_MAX, TILT_MAX) })
}

/// True when `a` and `b` differ by less than [`TILT_STEP`] on both axes.
fn near(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < TILT_STEP && (a[1] - b[1]).abs() < TILT_STEP
}

impl Ui {
    /// What the styles should read in the end: the host's reading, 0 with
    /// reduced motion, `None` without a sensor.
    fn tilt_target(&self) -> Option<[f32; 2]> {
        if self.reduced_motion() {
            return Some([0.0; 2]);
        }
        self.keyboard.target.device_tilt.map(clamp)
    }

    /// Before the styles of an update: the next value of the tilt, when a
    /// style reads it and its time came.
    pub(crate) fn tilt_tick(&mut self) {
        if !self.frame.reads_tilt() {
            // (no reader: the next one starts from the fallback, as the
            // sensor starts again from its new pose)
            if self.tilt.shown.take().is_some() {
                self.frame.set_tilt(None);
            }
            return;
        }
        let target = self.tilt_target();
        let now = self.now();
        let next = match (self.tilt.shown, target) {
            (None, None) => return,
            (Some(_), None) => None,
            // the first reading: at once (the sensor starts near 0)
            (None, Some(t)) => Some(t),
            (Some(s), Some(t)) => {
                if near(s, t) {
                    return; // still: nothing to do
                }
                let dt = now - self.tilt.at;
                if dt < 1.0 / TILT_RATE - 1e-6 {
                    return; // the rate cap: `tilt_wait` wakes the loop
                }
                let k = (1.0 - (-dt.min(1.0) / TILT_SMOOTH).exp()) as f32;
                Some(std::array::from_fn(|i| {
                    let v = s[i] + (t[i] - s[i]) * k;
                    if (t[i] - v).abs() < TILT_STEP { t[i] } else { v }
                }))
            }
        };
        self.tilt.shown = next;
        self.tilt.at = now;
        self.frame.set_tilt(next);
    }

    /// Seconds until the tilt that the styles read moves on, while it is
    /// on its way to the last reading.
    pub(crate) fn tilt_wait(&self) -> Option<f64> {
        if !self.frame.reads_tilt() {
            return None;
        }
        let target = self.tilt_target();
        let moving = match (self.tilt.shown, target) {
            (Some(s), Some(t)) => !near(s, t),
            (s, t) => s.is_some() != t.is_some(),
        };
        moving.then(|| (self.tilt.at + 1.0 / TILT_RATE - self.now()).max(0.0))
    }

    /// True while a computed style reads `env(device-tilt-x)` or
    /// `env(device-tilt-y)` and the user did not ask for reduced motion:
    /// then the host runs the device's motion sensor and gives its
    /// readings ([`CssEnv::device_tilt`]). False: the host stops the
    /// sensor (it costs battery). rf-app does this after each update.
    /// (The C API calls it `rfGetDeviceTiltWanted`.)
    pub fn device_tilt_wanted(&self) -> bool {
        self.frame.reads_tilt() && !self.reduced_motion()
    }

    /// What `env(device-tilt-x)` and `env(device-tilt-y)` read now, in
    /// degrees: the smoothed reading. `None`: they give their fallback
    /// (no reading, or no style reads them).
    pub fn device_tilt(&self) -> Option<[f32; 2]> {
        self.tilt.shown
    }

    /// Give the UI a reading of the device's tilt (x, y in degrees), or
    /// `None` when there is no sensor: the same as
    /// [`Ui::set_css_env`] with [`CssEnv::device_tilt`] and the rest as
    /// it is. For a host and for tests.
    pub fn set_device_tilt(&mut self, tilt: Option<[f32; 2]>) {
        let env = CssEnv { device_tilt: tilt, ..self.css_env() };
        self.set_css_env(env);
    }
}

/// The value has `env(device-tilt-` (a quick test before the work).
pub(crate) fn reads_tilt(value: &str) -> bool {
    let b = value.as_bytes();
    b.contains(&b'(') && b.windows(12).any(|w| w.eq_ignore_ascii_case(b"device-tilt-"))
}

/// `value` with each `env(device-tilt-x)` and `env(device-tilt-y)` put
/// in: the angle in degrees, or the fallback (`env(device-tilt-x, 5deg)`)
/// when `tilt` is `None`, else `0deg`. Other `env()` names stay.
pub(crate) fn substitute(value: &str, tilt: Option<[f32; 2]>) -> String {
    let lower = value.to_ascii_lowercase();
    let mut out = String::with_capacity(value.len() + 8);
    let mut i = 0;
    while let Some(at) = lower[i..].find("env(").map(|k| i + k) {
        // (a name that ends in env(, like `myenv(`, is no env())
        let starts = at == 0 || !matches!(lower.as_bytes()[at - 1], b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_');
        let open = at + 4;
        let Some(close) = starts.then(|| close_of(&value[open..])).flatten().map(|c| open + c) else {
            out.push_str(&value[i..open]);
            i = open;
            continue;
        };
        let inner = &value[open..close];
        let (name, fallback) = match inner.find(',') {
            Some(c) => (inner[..c].trim(), Some(inner[c + 1..].trim())),
            None => (inner.trim(), None),
        };
        let axis = match name.to_ascii_lowercase().as_str() {
            "device-tilt-x" => 0,
            "device-tilt-y" => 1,
            _ => {
                out.push_str(&value[i..open]);
                i = open;
                continue;
            }
        };
        out.push_str(&value[i..at]);
        match (tilt, fallback) {
            (Some(t), _) => out.push_str(&format!("{}deg", (t[axis] * 100.0).round() / 100.0)),
            (None, Some(f)) => out.push_str(f),
            (None, None) => out.push_str("0deg"),
        }
        i = close + 1;
    }
    out.push_str(&value[i..]);
    out
}

/// The place of the `)` that closes a bracket opened just before `s`.
fn close_of(s: &str) -> Option<usize> {
    let mut depth = 0u32;
    for (i, c) in s.bytes().enumerate() {
        match c {
            b'(' => depth += 1,
            b')' if depth == 0 => return Some(i),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitute_puts_in_the_angle_or_the_fallback() {
        let t = Some([12.345, -3.0]);
        assert_eq!(substitute("env(device-tilt-x)", t), "12.35deg");
        assert_eq!(substitute("calc(env(DEVICE-TILT-Y) * 2)", t), "calc(-3deg * 2)");
        assert_eq!(substitute("rotateX(env(device-tilt-x, 4deg)) rotateY(env(device-tilt-y))", None), "rotateX(4deg) rotateY(0deg)");
        // other names stay for the length math
        assert_eq!(substitute("calc(env(safe-area-inset-top) + env(device-tilt-x) / 1deg * 1px)", t), "calc(env(safe-area-inset-top) + 12.35deg / 1deg * 1px)");
        assert_eq!(substitute("myenv(device-tilt-x)", t), "myenv(device-tilt-x)");
        assert!(reads_tilt("rotate: env(Device-Tilt-X)"));
        assert!(!reads_tilt("env(safe-area-inset-top)"));
    }
}
