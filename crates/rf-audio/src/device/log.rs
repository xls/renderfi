//! Diagnostics: set `RF_AUDIO_LOG=1` to see what the hosts do.
//!
//! With it set, rf-audio prints to stderr: the host it picked (and why the
//! others failed), the device list with the default and how the host found
//! it, each stream's asked and agreed format, stream state changes, the
//! device the stream is linked to, and once a second the callbacks, the
//! frames per callback, the peak level given to the device and the xruns.
//!
//! Lines start with `rf-audio:`. Nothing is printed from the audio thread:
//! it only updates counters in [`StreamStatus`], and a small thread prints
//! them. When the variable is not set, nothing of this runs.

use super::*;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// True when `RF_AUDIO_LOG` is set to something other than empty, `0`,
/// `false` or `off`. Read once.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("RF_AUDIO_LOG").map(|v| is_on(&v)).unwrap_or(false))
}

fn is_on(v: &str) -> bool {
    !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false" | "off" | "no")
}

/// Prints one diagnostic line when `RF_AUDIO_LOG` is on. Not for the audio
/// thread.
macro_rules! audio_log {
    ($($t:tt)*) => {
        if $crate::device::log::enabled() {
            eprintln!("rf-audio: {}", format_args!($($t)*));
        }
    };
}
pub(crate) use audio_log;

/// A peak as dBFS text ("-12.0 dBFS", "silence").
pub fn peak_text(peak: f32) -> String {
    if peak <= 0.0 { "silence (all samples 0)".into() } else { format!("{:.1} dBFS", 20.0 * peak.log10()) }
}

/// Prints the host, its devices and the defaults.
pub(crate) fn host_opened(host: &Host) {
    if !enabled() {
        return;
    }
    audio_log!("host: {:?}", host.kind());
    match host.devices() {
        Ok(list) => {
            audio_log!("{} devices:", list.len());
            for d in &list {
                audio_log!("  {:?}{} id={:?} name={:?} ({} ch, {} Hz)", d.direction, if d.is_default { " [default]" } else { "" }, d.id.0, d.name, d.channels, d.default_rate);
            }
        }
        Err(e) => audio_log!("cannot list the devices: {e}"),
    }
    for dir in [Direction::Output, Direction::Input] {
        audio_log!("default {:?}: {}", dir, host.default_reason(dir));
    }
}

/// Prints a stream's agreed format and starts the thread that prints its
/// counters once a second, until the stream is dropped.
pub(crate) fn stream_opened(info: &StreamInfo, status: &Arc<StreamStatus>) {
    if !enabled() {
        return;
    }
    audio_log!(
        "stream open: {:?} {:?} device={:?} rate={} channels={} device format={:?} buffer={} frames (max {}) latency={} frames ({:.1} ms)",
        info.host,
        info.direction,
        info.device.0,
        info.sample_rate,
        info.channels,
        info.format,
        info.buffer_frames,
        info.max_frames,
        info.latency_frames,
        info.latency_seconds() * 1000.0
    );
    let weak = Arc::downgrade(status);
    let dir = info.direction;
    let rate = info.sample_rate.max(1) as f64;
    let _ = std::thread::Builder::new().name("rf-audio log".into()).spawn(move || report(weak, dir, rate));
}

fn report(status: std::sync::Weak<StreamStatus>, dir: Direction, rate: f64) {
    let (mut calls, mut frames, mut xruns) = (0u64, 0u64, 0u32);
    let mut last = Instant::now();
    let mut quiet = 0;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let Some(s) = status.upgrade() else { return };
        let now = Instant::now();
        let secs = now.duration_since(last).as_secs_f64().max(1e-3);
        last = now;
        let (c, f, x) = (s.callbacks(), s.frames(), s.xruns());
        let (dc, df) = (c - calls, f - frames);
        (calls, frames) = (c, f);
        let peak = s.take_peak();
        if !s.is_alive() {
            audio_log!("stream stopped: {}", s.error().unwrap_or_default());
            return;
        }
        if dc == 0 {
            quiet += 1;
            // say it every second for 5 seconds, then every 10
            if quiet <= 5 || quiet % 10 == 0 {
                audio_log!("stream: no callbacks in the last second: the device does not ask for data (the stream is not linked, paused, or the sound server is stuck)");
            }
            continue;
        }
        quiet = 0;
        let fpc = df as f64 / dc as f64;
        let level = if dir == Direction::Output { format!(", peak sent to the device {}", peak_text(peak)) } else { format!(", peak from the device {}", peak_text(peak)) };
        let xr = if x != xruns { format!(", {} new xruns ({} in all)", x - xruns, x) } else { format!(", xruns {x}") };
        xruns = x;
        audio_log!("stream: {:.0} callbacks/s, {:.0} frames/callback ({:.0} frames/s, the stream runs at {:.0}){}{}", dc as f64 / secs, fpc, df as f64 / secs, rate, level, xr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_that_turn_it_on() {
        assert!(is_on("1"));
        assert!(is_on("yes"));
        assert!(!is_on("0"));
        assert!(!is_on(""));
        assert!(!is_on("OFF"));
    }

    #[test]
    fn peaks_as_text() {
        assert_eq!(peak_text(0.0), "silence (all samples 0)");
        assert_eq!(peak_text(1.0), "0.0 dBFS");
        assert_eq!(peak_text(0.5), "-6.0 dBFS");
    }

    #[test]
    fn the_status_keeps_frames_and_peaks() {
        let s = StreamStatus::new_measured(true);
        s.record(2, &[0.25, -0.5, 0.1, 0.0]);
        s.record(1, &[0.2, 0.2]);
        assert_eq!(s.callbacks(), 2);
        assert_eq!(s.frames(), 3);
        assert_eq!(s.take_peak(), 0.5);
        assert_eq!(s.take_peak(), 0.0);
        // not measured: no peak work on the audio thread
        let s = StreamStatus::new_measured(false);
        s.record(1, &[1.0, 1.0]);
        assert_eq!(s.take_peak(), 0.0);
        assert_eq!(s.frames(), 1);
    }
}
