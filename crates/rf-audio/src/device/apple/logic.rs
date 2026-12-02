//! The parts of the CoreAudio host that need no OS call: frame and time
//! arithmetic, channel copies, status texts, and the AVAudioSession rules
//! of iOS (which category, which buffer duration, what a route change
//! means). No framework types, so the tests run on every OS.

#[cfg(any(target_os = "ios", test))]
use crate::device::{DeviceEvent, DeviceId, Direction, Error, ErrorKind};

/// Frames at one rate as frames at another (rounded).
pub fn scale_frames(frames: u32, from_rate: f64, to_rate: f64) -> u32 {
    if from_rate <= 0.0 || to_rate <= 0.0 {
        return frames;
    }
    (frames as f64 * to_rate / from_rate).round().min(u32::MAX as f64) as u32
}

/// Frames to nanoseconds at a rate.
pub fn frames_to_ns(frames: u64, rate: u32) -> u64 {
    (frames as u128 * 1_000_000_000 / rate.max(1) as u128).min(u64::MAX as u128) as u64
}

/// Copies channels `first_ch..first_ch + dst_ch` of interleaved `src`
/// (`src_ch` channels) into interleaved `dst` (`dst_ch` channels), starting
/// at frame `frame_offset` of `dst`. Channels `src` does not have become 0.
pub fn scatter(src: &[f32], src_ch: usize, dst: &mut [f32], dst_ch: usize, first_ch: usize, frame_offset: usize) {
    if src_ch == 0 || dst_ch == 0 {
        return;
    }
    let dst = dst.get_mut(frame_offset * dst_ch..).unwrap_or(&mut []);
    for (s, d) in src.chunks_exact(src_ch).zip(dst.chunks_exact_mut(dst_ch)) {
        for (c, out) in d.iter_mut().enumerate() {
            *out = s.get(first_ch + c).copied().unwrap_or(0.0);
        }
    }
}

/// An `OSStatus` for people: `'!dev'` when it is a four-character code,
/// else the number.
pub fn status_text(r: i32) -> String {
    let b = (r as u32).to_be_bytes();
    if b.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
        format!("'{}'", b.iter().map(|&c| c as char).collect::<String>())
    } else {
        r.to_string()
    }
}

// ---------------------------------------------------------------------------
// AVAudioSession (iOS).
// ---------------------------------------------------------------------------

/// The session category the open streams need.
#[cfg(any(target_os = "ios", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    /// Output only. Mixes with the audio of other apps; the silent switch
    /// and the screen lock mute it (`AudioCategory::Ambient`).
    Ambient,
    /// As Ambient, but the audio of other apps stops.
    SoloAmbient,
    /// Output only. Plays with the silent switch on and in the background
    /// (with the audio background mode); stops the audio of other apps.
    Playback,
    /// Output and input.
    PlayAndRecord,
}

#[cfg(any(target_os = "ios", test))]
impl Category {
    /// The category an output stream of `c` asks for.
    pub fn of(c: crate::device::AudioCategory) -> Category {
        match c {
            crate::device::AudioCategory::Playback => Category::Playback,
            crate::device::AudioCategory::Ambient => Category::Ambient,
            crate::device::AudioCategory::SoloAmbient => Category::SoloAmbient,
        }
    }

    /// The `AVAudioSessionCategoryOptions` to set with it. With
    /// PlayAndRecord, `DefaultToSpeaker` (0x8) plays on the loudspeaker,
    /// not on the earpiece, and `AllowBluetoothA2DP` (0x20) keeps
    /// Bluetooth headphones as the output.
    pub fn options(self) -> usize {
        match self {
            Category::Ambient | Category::SoloAmbient | Category::Playback => 0,
            Category::PlayAndRecord => 0x8 | 0x20,
        }
    }

    /// The order in which categories win: a stronger one replaces a
    /// weaker one.
    fn rank(self) -> u8 {
        self as u8
    }

    /// The category to set when a stream opens, or `None` to keep the one
    /// that is set. `inputs` counts the open input streams with the new
    /// one; `output` is what an output stream asks for. The category only
    /// grows while streams are open (Ambient, SoloAmbient, Playback,
    /// PlayAndRecord): when the last input closes, PlayAndRecord stays,
    /// as a change would move the route under the running output. When
    /// every stream is closed, the session is made inactive and `set`
    /// starts again from `None`.
    pub fn to_set(inputs: usize, set: Option<Category>, output: Category) -> Option<Category> {
        let want = if inputs > 0 { Category::PlayAndRecord } else { output };
        match set {
            Some(c) if c.rank() >= want.rank() => None,
            _ => Some(want),
        }
    }
}

/// The IO buffer duration in seconds to ask the session for, for a buffer
/// of `frames` at `rate`. The session rounds it to a size the hardware
/// has (a power of two of frames on most devices).
#[cfg(any(target_os = "ios", test))]
pub fn buffer_seconds(frames: u32, rate: f64) -> f64 {
    if rate <= 0.0 { 0.0 } else { frames.max(1) as f64 / rate }
}

/// A duration in seconds as frames at `rate` (rounded, at least 0).
#[cfg(any(target_os = "ios", test))]
pub fn seconds_to_frames(seconds: f64, rate: f64) -> u32 {
    let f = (seconds * rate).round();
    if f.is_finite() && f > 0.0 { f.min(u32::MAX as f64) as u32 } else { 0 }
}

/// The id of the one output device of iOS (the route the system picks).
#[cfg(any(target_os = "ios", test))]
pub const OUTPUT_ID: &str = "ios-output";
/// The id of the one input device of iOS.
#[cfg(any(target_os = "ios", test))]
pub const INPUT_ID: &str = "ios-input";

/// The id of the one device of a direction, or `NoDevice` when another
/// id is asked for.
#[cfg(any(target_os = "ios", test))]
pub fn device_id(asked: Option<&DeviceId>, direction: Direction) -> Result<DeviceId, Error> {
    let id = match direction {
        Direction::Output => OUTPUT_ID,
        Direction::Input => INPUT_ID,
    };
    match asked {
        Some(a) if a.0 != id => Err(Error::new(ErrorKind::NoDevice, format!("CoreAudio: no device {a}: iOS has one {direction:?} device, {id}"))),
        _ => Ok(DeviceId(id.into())),
    }
}

/// Seconds (a latency of the session) as nanoseconds; 0 for a negative
/// or odd value.
#[cfg(any(target_os = "ios", test))]
pub fn seconds_to_ns(s: f64) -> u64 {
    if s.is_finite() && s > 0.0 { (s * 1e9).min(u64::MAX as f64) as u64 } else { 0 }
}

/// What the app hears about a route change with this
/// `AVAudioSessionRouteChangeReason`. RemoteIO follows the route by itself,
/// so streams keep running; the device names and channels may have
/// changed. A category change (3) is our own doing (an input stream
/// opened): nothing to tell.
#[cfg(any(target_os = "ios", test))]
pub fn route_change_events(reason: usize) -> Vec<DeviceEvent> {
    const CATEGORY_CHANGE: usize = 3;
    if reason == CATEGORY_CHANGE {
        return Vec::new();
    }
    vec![DeviceEvent::DevicesChanged, DeviceEvent::DefaultChanged(Direction::Output), DeviceEvent::DefaultChanged(Direction::Input)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_times() {
        assert_eq!(scale_frames(512, 48_000.0, 96_000.0), 1024);
        assert_eq!(scale_frames(512, 0.0, 96_000.0), 512);
        assert_eq!(frames_to_ns(48_000, 48_000), 1_000_000_000);
        assert_eq!(frames_to_ns(1, 0), 1_000_000_000);
    }

    #[test]
    fn status_texts() {
        assert_eq!(status_text(i32::from_be_bytes(*b"!dev")), "'!dev'");
        assert_eq!(status_text(-10868), "-10868");
    }

    #[test]
    fn scatter_channels() {
        let src = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]; // 2 frames of 3 channels
        let mut dst = [9.0; 6]; // 3 frames of 2 channels
        scatter(&src, 3, &mut dst, 2, 1, 1);
        assert_eq!(dst, [9.0, 9.0, 2.0, 3.0, 5.0, 6.0]);
        let mut mono = [9.0; 2];
        scatter(&src, 3, &mut mono, 1, 5, 0);
        assert_eq!(mono, [0.0, 0.0]);
    }

    #[test]
    fn session_category_grows_with_the_streams() {
        use Category::*;
        // The first output stream: what it asks for (Playback by default).
        assert_eq!(Category::of(crate::device::AudioCategory::default()), Playback);
        assert_eq!(Category::to_set(0, None, Playback), Some(Playback));
        // Another output: keep it.
        assert_eq!(Category::to_set(0, Some(Playback), Playback), None);
        // An input opens next to it: PlayAndRecord.
        assert_eq!(Category::to_set(1, Some(Playback), Playback), Some(PlayAndRecord));
        assert_eq!(Category::to_set(1, None, Ambient), Some(PlayAndRecord));
        // The input closed, an output opens: PlayAndRecord stays.
        assert_eq!(Category::to_set(0, Some(PlayAndRecord), Playback), None);
        assert_eq!(Playback.options(), 0);
        assert_eq!(PlayAndRecord.options(), 0x28);
    }

    #[test]
    fn ui_sounds_ask_for_the_ambient_category() {
        use Category::*;
        assert_eq!(Category::of(crate::device::AudioCategory::Ambient), Ambient);
        assert_eq!(Category::of(crate::device::AudioCategory::SoloAmbient), SoloAmbient);
        // The first stream plays UI sounds: Ambient (mixes, obeys the switch).
        assert_eq!(Category::to_set(0, None, Ambient), Some(Ambient));
        assert_eq!(Ambient.options(), 0);
        // A stronger one replaces it; a weaker one keeps the stronger.
        assert_eq!(Category::to_set(0, Some(Ambient), SoloAmbient), Some(SoloAmbient));
        assert_eq!(Category::to_set(0, Some(Ambient), Playback), Some(Playback));
        assert_eq!(Category::to_set(0, Some(Playback), Ambient), None);
        assert_eq!(Category::to_set(0, Some(SoloAmbient), Ambient), None);
    }

    #[test]
    fn buffer_durations() {
        assert_eq!(buffer_seconds(256, 48_000.0), 256.0 / 48_000.0);
        assert_eq!(buffer_seconds(0, 48_000.0), 1.0 / 48_000.0);
        assert_eq!(buffer_seconds(256, 0.0), 0.0);
        // The session gives 0.005333 s for 256 frames at 48 kHz.
        assert_eq!(seconds_to_frames(0.005_333, 48_000.0), 256);
        assert_eq!(seconds_to_frames(buffer_seconds(441, 44_100.0), 44_100.0), 441);
        assert_eq!(seconds_to_frames(-1.0, 48_000.0), 0);
        assert_eq!(seconds_to_frames(f64::NAN, 48_000.0), 0);
    }

    #[test]
    fn device_ids() {
        assert_eq!(device_id(None, Direction::Output).unwrap().0, OUTPUT_ID);
        assert_eq!(device_id(None, Direction::Input).unwrap().0, INPUT_ID);
        assert_eq!(device_id(Some(&DeviceId(INPUT_ID.into())), Direction::Input).unwrap().0, INPUT_ID);
        let e = device_id(Some(&DeviceId(OUTPUT_ID.into())), Direction::Input).unwrap_err();
        assert_eq!(e.kind, ErrorKind::NoDevice);
        assert!(e.message.contains(INPUT_ID), "{}", e.message);
    }

    #[test]
    fn latencies_in_ns() {
        assert_eq!(seconds_to_ns(0.005), 5_000_000);
        assert_eq!(seconds_to_ns(0.0), 0);
        assert_eq!(seconds_to_ns(-0.5), 0);
        assert_eq!(seconds_to_ns(f64::NAN), 0);
        assert_eq!(seconds_to_ns(f64::INFINITY), 0);
    }

    #[test]
    fn route_changes() {
        assert!(route_change_events(3).is_empty());
        // 2: the old device went away (headphones unplugged).
        let e = route_change_events(2);
        assert_eq!(e[0], DeviceEvent::DevicesChanged);
        assert!(e.contains(&DeviceEvent::DefaultChanged(Direction::Output)));
        assert!(e.contains(&DeviceEvent::DefaultChanged(Direction::Input)));
    }
}
