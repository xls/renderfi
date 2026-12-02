//! The parts of the AAudio host that need no OS call: the device ids, the
//! result codes, buffer and frame arithmetic, time stamps, and what to do
//! after an error. No NDK types, so the tests run on every OS.

use crate::device::{AudioCategory, DeviceId, Direction, Error, ErrorKind};
use std::time::Duration;

/// The id of the one output device (the route the system picks).
pub const OUTPUT_ID: &str = "android-output";
/// The id of the one input device.
pub const INPUT_ID: &str = "android-input";

// aaudio_result_t values of AAudio.h.
pub const AAUDIO_ERROR_DISCONNECTED: i32 = -899;
pub const AAUDIO_ERROR_ILLEGAL_ARGUMENT: i32 = -898;
pub const AAUDIO_ERROR_UNIMPLEMENTED: i32 = -890;
pub const AAUDIO_ERROR_UNAVAILABLE: i32 = -889;
pub const AAUDIO_ERROR_NO_FREE_HANDLES: i32 = -888;
pub const AAUDIO_ERROR_INVALID_FORMAT: i32 = -883;
pub const AAUDIO_ERROR_OUT_OF_RANGE: i32 = -882;
pub const AAUDIO_ERROR_NO_SERVICE: i32 = -881;
pub const AAUDIO_ERROR_INVALID_RATE: i32 = -880;

// aaudio_stream_state_t values of AAudio.h.
pub const AAUDIO_STREAM_STATE_STARTING: i32 = 3;
pub const AAUDIO_STREAM_STATE_STARTED: i32 = 4;
pub const AAUDIO_STREAM_STATE_PAUSING: i32 = 5;
pub const AAUDIO_STREAM_STATE_STOPPING: i32 = 9;

/// The id of the one device of a direction, or `NoDevice` when another
/// id is asked for.
pub fn device_id(asked: Option<&DeviceId>, direction: Direction) -> Result<DeviceId, Error> {
    let id = match direction {
        Direction::Output => OUTPUT_ID,
        Direction::Input => INPUT_ID,
    };
    match asked {
        Some(a) if a.0 != id => Err(Error::new(ErrorKind::NoDevice, format!("AAudio: no device {a}: Android has one {direction:?} device, {id}"))),
        _ => Ok(DeviceId(id.into())),
    }
}

/// The error kind of an AAudio result code.
pub fn error_kind(code: i32) -> ErrorKind {
    match code {
        AAUDIO_ERROR_NO_SERVICE => ErrorKind::Unavailable,
        AAUDIO_ERROR_DISCONNECTED => ErrorKind::NoDevice,
        AAUDIO_ERROR_ILLEGAL_ARGUMENT | AAUDIO_ERROR_UNIMPLEMENTED | AAUDIO_ERROR_INVALID_FORMAT | AAUDIO_ERROR_INVALID_RATE | AAUDIO_ERROR_OUT_OF_RANGE => ErrorKind::Unsupported,
        AAUDIO_ERROR_UNAVAILABLE | AAUDIO_ERROR_NO_FREE_HANDLES => ErrorKind::Busy,
        _ => ErrorKind::System,
    }
}

/// `frames` rounded up to a whole number of `step` (unchanged when `step`
/// is 0).
pub fn round_up(frames: u32, step: u32) -> u32 {
    if step == 0 { frames } else { frames.div_ceil(step).saturating_mul(step) }
}

/// The buffer size in frames to set on an output stream: what the app
/// asked for (`None`: two bursts), at least two bursts (with one, a
/// callback that is a little late is heard as a gap), in whole bursts, at
/// most the capacity.
/// `burst` and `capacity` are 0 when AAudio does not tell.
pub fn buffer_size(asked: Option<u32>, burst: u32, capacity: u32) -> u32 {
    let want = asked.unwrap_or(2 * burst).max(2 * burst).max(1);
    let frames = round_up(want, burst);
    if capacity > 0 { frames.min(capacity) } else { frames }
}

/// The most frames one app callback gets ([`StreamInfo::max_frames`]). An
/// AAudio callback never brings more than the buffer capacity; the host
/// cuts bigger ones (after a reopen) into parts of this size. Between 1
/// and 8192.
///
/// [`StreamInfo::max_frames`]: crate::device::StreamInfo::max_frames
pub fn max_frames(burst: u32, capacity: u32, buffer: u32) -> u32 {
    capacity.max(burst).max(buffer).clamp(1, 8192)
}

/// The usual frames per callback: the fixed callback size when there is
/// one, else the burst.
pub fn callback_frames(per_callback: i32, burst: i32) -> u32 {
    if per_callback > 0 { per_callback as u32 } else { burst.max(1) as u32 }
}

/// The latency in frames: output, the frames in the buffer before the
/// speaker; input, one burst.
pub fn latency_frames(direction: Direction, buffer: u32, burst: u32) -> u32 {
    match direction {
        Direction::Output => buffer.max(burst),
        Direction::Input => burst,
    }
}

/// When frame `frame` of a stream reaches the speaker (output) or reached
/// the microphone (input), in nanoseconds of `CLOCK_MONOTONIC`, from a
/// time stamp of the stream (frame `ts_frame` at `ts_ns`). 0 when it
/// cannot be known.
pub fn frame_time_ns(ts_frame: i64, ts_ns: i64, frame: i64, rate: u32) -> u64 {
    if rate == 0 {
        return 0;
    }
    let ns = ts_ns as i128 + (frame as i128 - ts_frame as i128) * 1_000_000_000 / rate as i128;
    if ns <= 0 { 0 } else { ns.min(u64::MAX as i128) as u64 }
}

/// The xruns that are new since the count `seen`.
pub fn new_xruns(seen: i32, now: i32) -> u32 {
    if now > seen { (now - seen) as u32 } else { 0 }
}

/// A stream in this state may still run its data callback: wait for it to
/// stop before it is closed.
pub fn still_running(state: i32) -> bool {
    matches!(state, AAUDIO_STREAM_STATE_STARTING | AAUDIO_STREAM_STATE_STARTED | AAUDIO_STREAM_STATE_PAUSING | AAUDIO_STREAM_STATE_STOPPING)
}

/// What the host does after the error callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// The device went away (headphones out, a Bluetooth or USB device
    /// came or went): close the stream and open it again on the new
    /// route, with the same format and the same app callback.
    Reopen,
    /// Any other error: end the stream with `StreamLost`.
    Lose,
}

/// What to do after the error callback brought `error`.
pub fn recovery(error: i32) -> Recovery {
    if error == AAUDIO_ERROR_DISCONNECTED { Recovery::Reopen } else { Recovery::Lose }
}

/// How long to wait before reopen attempt `attempt` (0 is the first), or
/// `None` when the host gives up (about 1.4 seconds in all; then the
/// stream ends with `StreamLost`).
pub fn reopen_delay(attempt: u32) -> Option<Duration> {
    const DELAYS_MS: [u64; 4] = [0, 100, 300, 1000];
    DELAYS_MS.get(attempt as usize).map(|&ms| Duration::from_millis(ms))
}

/// Checks a reopened stream against the format the app's callback was
/// made for. The callback cannot change its rate or channels, so another
/// format ends the stream.
pub fn check_reopened(rate: u32, channels: u16, got_rate: u32, got_channels: u16, got_float: bool) -> Result<(), String> {
    if !got_float {
        return Err("the new device does not take float samples".into());
    }
    if got_rate != rate || got_channels != channels {
        return Err(format!("the new device runs at {got_rate} Hz with {got_channels} channels, not {rate} Hz with {channels}"));
    }
    Ok(())
}

// aaudio_usage_t and aaudio_content_type_t values of AAudio.h (API 28).
pub const AAUDIO_USAGE_MEDIA: i32 = 1;
pub const AAUDIO_USAGE_ASSISTANCE_SONIFICATION: i32 = 13;
pub const AAUDIO_CONTENT_TYPE_MUSIC: i32 = 2;
pub const AAUDIO_CONTENT_TYPE_SONIFICATION: i32 = 4;

/// The usage and the content type of an output stream of `category`.
/// The usage picks the volume the stream follows and how Android mixes
/// it with the sound of other apps.
pub fn usage(category: AudioCategory) -> (i32, i32) {
    match category {
        AudioCategory::Playback => (AAUDIO_USAGE_MEDIA, AAUDIO_CONTENT_TYPE_MUSIC),
        AudioCategory::Ambient | AudioCategory::SoloAmbient => (AAUDIO_USAGE_ASSISTANCE_SONIFICATION, AAUDIO_CONTENT_TYPE_SONIFICATION),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_sounds_are_sonification() {
        assert_eq!(usage(AudioCategory::default()), (AAUDIO_USAGE_MEDIA, AAUDIO_CONTENT_TYPE_MUSIC));
        assert_eq!(usage(AudioCategory::Ambient), (13, 4));
        assert_eq!(usage(AudioCategory::SoloAmbient), (13, 4));
    }

    // Codes of AAudio.h the host does not name.
    const AAUDIO_ERROR_INTERNAL: i32 = -896;
    const AAUDIO_ERROR_TIMEOUT: i32 = -885;
    const AAUDIO_STREAM_STATE_STOPPED: i32 = 10;

    #[test]
    fn device_ids() {
        assert_eq!(device_id(None, Direction::Output).unwrap().0, OUTPUT_ID);
        assert_eq!(device_id(Some(&DeviceId(INPUT_ID.into())), Direction::Input).unwrap().0, INPUT_ID);
        let e = device_id(Some(&DeviceId(OUTPUT_ID.into())), Direction::Input).unwrap_err();
        assert_eq!(e.kind, ErrorKind::NoDevice);
        assert!(e.message.contains(INPUT_ID), "{}", e.message);
    }

    #[test]
    fn error_kinds() {
        assert_eq!(error_kind(AAUDIO_ERROR_NO_SERVICE), ErrorKind::Unavailable);
        assert_eq!(error_kind(AAUDIO_ERROR_INVALID_RATE), ErrorKind::Unsupported);
        assert_eq!(error_kind(AAUDIO_ERROR_NO_FREE_HANDLES), ErrorKind::Busy);
        assert_eq!(error_kind(AAUDIO_ERROR_INTERNAL), ErrorKind::System);
        assert_eq!(error_kind(AAUDIO_ERROR_DISCONNECTED), ErrorKind::NoDevice);
    }

    #[test]
    fn buffer_sizes_are_whole_bursts() {
        // 256 asked, bursts of 96: 288 (3 bursts).
        assert_eq!(buffer_size(Some(256), 96, 2048), 288);
        // Less than two bursts asked: two bursts.
        assert_eq!(buffer_size(Some(64), 192, 2048), 384);
        // Nothing asked: two bursts.
        assert_eq!(buffer_size(None, 240, 0), 480);
        // Never more than the capacity.
        assert_eq!(buffer_size(Some(4096), 256, 1536), 1536);
        // AAudio did not tell the burst.
        assert_eq!(buffer_size(Some(256), 0, 0), 256);
        assert_eq!(buffer_size(None, 0, 0), 1);
        assert_eq!(round_up(0, 96), 0);
        assert_eq!(round_up(97, 96), 192);
    }

    #[test]
    fn frames_per_callback() {
        assert_eq!(max_frames(96, 1536, 288), 1536);
        assert_eq!(max_frames(0, 0, 0), 1);
        assert_eq!(max_frames(192, 100_000, 384), 8192);
        assert_eq!(callback_frames(0, 192), 192);
        assert_eq!(callback_frames(256, 192), 256);
        assert_eq!(callback_frames(0, 0), 1);
        assert_eq!(latency_frames(Direction::Output, 384, 192), 384);
        assert_eq!(latency_frames(Direction::Output, 0, 192), 192);
        assert_eq!(latency_frames(Direction::Input, 384, 192), 192);
    }

    #[test]
    fn times_of_frames() {
        // Frame 480 was at 1 s; frame 960 at 48 kHz is 10 ms later.
        assert_eq!(frame_time_ns(480, 1_000_000_000, 960, 48_000), 1_010_000_000);
        // Frames before the time stamp (input) are earlier.
        assert_eq!(frame_time_ns(960, 1_000_000_000, 480, 48_000), 990_000_000);
        assert_eq!(frame_time_ns(0, 5, 48_000, 0), 0);
        assert_eq!(frame_time_ns(48_000, 0, 0, 48_000), 0);
    }

    #[test]
    fn xrun_counts() {
        assert_eq!(new_xruns(0, 3), 3);
        assert_eq!(new_xruns(3, 3), 0);
        // A new stream starts again from 0, or AAudio returns an error.
        assert_eq!(new_xruns(3, -889), 0);
    }

    #[test]
    fn states_to_wait_for() {
        assert!(still_running(AAUDIO_STREAM_STATE_STARTED));
        assert!(still_running(AAUDIO_STREAM_STATE_STOPPING));
        assert!(!still_running(AAUDIO_STREAM_STATE_STOPPED));
        // OPEN (2) and DISCONNECTED (13): no callback runs.
        assert!(!still_running(2));
        assert!(!still_running(13));
    }

    #[test]
    fn a_lost_device_is_reopened_a_few_times() {
        assert_eq!(recovery(AAUDIO_ERROR_DISCONNECTED), Recovery::Reopen);
        assert_eq!(recovery(AAUDIO_ERROR_TIMEOUT), Recovery::Lose);
        assert_eq!(recovery(AAUDIO_ERROR_INTERNAL), Recovery::Lose);
        assert_eq!(reopen_delay(0), Some(Duration::ZERO));
        let all: Duration = (0..).map_while(reopen_delay).sum();
        assert_eq!(all, Duration::from_millis(1400));
        assert_eq!(reopen_delay(4), None);
    }

    #[test]
    fn a_reopened_stream_keeps_its_format() {
        assert!(check_reopened(48_000, 2, 48_000, 2, true).is_ok());
        assert!(check_reopened(48_000, 2, 44_100, 2, true).unwrap_err().contains("44100 Hz"));
        assert!(check_reopened(48_000, 2, 48_000, 1, true).is_err());
        assert!(check_reopened(48_000, 2, 48_000, 2, false).is_err());
    }
}
