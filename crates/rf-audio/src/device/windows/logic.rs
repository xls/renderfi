//! The parts of the WASAPI host that need no OS call: time and frame
//! arithmetic, wave formats, the order of exclusive formats to try, and
//! error codes. The tests run on Windows only (the module is Windows only).

use super::ffi::*;
use crate::device::{ErrorKind, SampleFormat};

/// 100 ns units in one second.
pub const HNS_PER_SEC: i64 = 10_000_000;

/// The longest buffer we ask for in exclusive mode: half a second (event
/// mode refuses longer ones).
pub const MAX_EXCLUSIVE_HNS: i64 = HNS_PER_SEC / 2;

/// A time in 100 ns units as frames at `rate`, rounded to the nearest.
pub fn frames_from_hns(hns: i64, rate: u32) -> u32 {
    let n = (hns.max(0) as u128 * rate as u128 + (HNS_PER_SEC as u128 / 2)) / HNS_PER_SEC as u128;
    n.min(u32::MAX as u128) as u32
}

/// Frames at `rate` as a time in 100 ns units, rounded to the nearest.
pub fn hns_from_frames(frames: u32, rate: u32) -> i64 {
    let rate = rate.max(1) as u128;
    ((frames as u128 * HNS_PER_SEC as u128 + rate / 2) / rate) as i64
}

/// The period to ask for in exclusive mode: the asked frames (or the
/// device's smallest period), never under the smallest period and never
/// over [`MAX_EXCLUSIVE_HNS`].
pub fn exclusive_period(asked_frames: Option<u32>, min_hns: i64, rate: u32) -> i64 {
    let want = asked_frames.map(|f| hns_from_frames(f, rate)).unwrap_or(min_hns);
    want.max(min_hns).min(MAX_EXCLUSIVE_HNS.max(min_hns))
}

/// The small shared-mode period to ask from `IAudioClient3`, in frames:
/// `asked` rounded up to a step of `fundamental` and kept in
/// `min..=max`. `None` when it would not be smaller than the engine's
/// `default` period (then the plain `Initialize` is as good).
pub fn shared_period_frames(asked: u32, default: u32, fundamental: u32, min: u32, max: u32) -> Option<u32> {
    if fundamental == 0 || min == 0 || max < min {
        return None;
    }
    let up = asked.max(1).div_ceil(fundamental) * fundamental;
    let p = up.clamp(min, max);
    (p < default).then_some(p)
}

/// The speaker positions for a channel count (`KSAUDIO_SPEAKER_*`); 0 (no
/// positions) for counts without a common layout.
pub fn channel_mask(channels: u16) -> u32 {
    match channels {
        1 => 0x4,   // front center
        2 => 0x3,   // front left, front right
        3 => 0x7,   // + front center
        4 => 0x33,  // quad: front and back pairs
        6 => 0x3F,  // 5.1
        8 => 0x63F, // 7.1 (side and back pairs)
        _ => 0,
    }
}

/// A `WAVEFORMATEXTENSIBLE` for `channels` at `rate` in `format`.
pub fn wave_format(channels: u16, rate: u32, format: SampleFormat) -> WAVEFORMATEXTENSIBLE {
    let container = (format.bytes() * 8) as u16;
    let valid = match format {
        SampleFormat::I24 | SampleFormat::I24In32 => 24,
        _ => container,
    };
    let block = channels * format.bytes() as u16;
    let sub = if format == SampleFormat::F32 { KSDATAFORMAT_SUBTYPE_IEEE_FLOAT } else { KSDATAFORMAT_SUBTYPE_PCM };
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * block as u32,
            nBlockAlign: block,
            wBitsPerSample: container,
            cbSize: 22,
        },
        wValidBitsPerSample: valid,
        dwChannelMask: channel_mask(channels),
        SubFormat: sub,
    }
}

/// The sample format a wave format describes, if callbacks can use it.
/// `ext` is the extensible part (valid bits, sub format) when the tag is
/// `WAVE_FORMAT_EXTENSIBLE`.
pub fn sample_format_of(tag: u16, bits: u16, ext: Option<(u16, GUID)>) -> Option<SampleFormat> {
    let (float, valid) = match (tag, ext) {
        (WAVE_FORMAT_IEEE_FLOAT, _) => (true, bits),
        (WAVE_FORMAT_PCM, _) => (false, bits),
        (WAVE_FORMAT_EXTENSIBLE, Some((valid, sub))) if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT => (true, if valid == 0 { bits } else { valid }),
        (WAVE_FORMAT_EXTENSIBLE, Some((valid, sub))) if sub == KSDATAFORMAT_SUBTYPE_PCM => (false, if valid == 0 { bits } else { valid }),
        _ => return None,
    };
    match (float, bits, valid) {
        (true, 32, 32) => Some(SampleFormat::F32),
        (false, 16, 16) => Some(SampleFormat::I16),
        (false, 24, 24) => Some(SampleFormat::I24),
        (false, 32, 24) => Some(SampleFormat::I24In32),
        (false, 32, 32) => Some(SampleFormat::I32),
        _ => None,
    }
}

/// The exclusive formats to try, best first: the asked channel count,
/// then the mix format's, each in float32, int32, int24 in 32, int24,
/// int16.
pub fn exclusive_candidates(asked_channels: u16, mix_channels: u16) -> Vec<(u16, SampleFormat)> {
    const ORDER: [SampleFormat; 5] = [SampleFormat::F32, SampleFormat::I32, SampleFormat::I24In32, SampleFormat::I24, SampleFormat::I16];
    let mut chans = vec![asked_channels];
    if mix_channels != asked_channels && mix_channels > 0 {
        chans.push(mix_channels);
    }
    chans.iter().flat_map(|&c| ORDER.iter().map(move |&f| (c, f))).collect()
}

/// What kind of error an `HRESULT` is.
pub fn error_kind(hr: HRESULT) -> ErrorKind {
    match hr {
        AUDCLNT_E_DEVICE_IN_USE => ErrorKind::Busy,
        AUDCLNT_E_UNSUPPORTED_FORMAT
        | AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED
        | AUDCLNT_E_EXCLUSIVE_MODE_ONLY
        | AUDCLNT_E_BUFFER_SIZE_ERROR
        | AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED
        | AUDCLNT_E_BUFDURATION_PERIOD_NOT_EQUAL
        | AUDCLNT_E_INCORRECT_BUFFER_SIZE
        | AUDCLNT_E_INVALID_DEVICE_PERIOD
        | AUDCLNT_E_INVALID_SIZE
        | E_INVALIDARG => ErrorKind::Unsupported,
        AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_WRONG_ENDPOINT_TYPE | E_NOTFOUND => ErrorKind::NoDevice,
        AUDCLNT_E_SERVICE_NOT_RUNNING | REGDB_E_CLASSNOTREG => ErrorKind::Unavailable,
        _ => ErrorKind::System,
    }
}

/// A short name for the HRESULTs a person may see.
pub fn hr_name(hr: HRESULT) -> &'static str {
    match hr {
        AUDCLNT_E_DEVICE_IN_USE => "the device is used by another program",
        AUDCLNT_E_DEVICE_INVALIDATED => "the device was removed or changed",
        AUDCLNT_E_RESOURCES_INVALIDATED => "the audio resources were lost",
        AUDCLNT_E_UNSUPPORTED_FORMAT => "the format is not supported",
        AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => "exclusive mode is turned off for this device",
        AUDCLNT_E_SERVICE_NOT_RUNNING => "the Windows audio service is not running",
        AUDCLNT_E_BUFFER_SIZE_ERROR | AUDCLNT_E_INVALID_DEVICE_PERIOD => "the buffer size is out of range",
        E_NOTFOUND => "no such device",
        _ => "",
    }
}

/// `"what: 0x88890004 (the device was removed or changed)"`.
pub fn hr_message(what: &str, hr: HRESULT) -> String {
    let name = hr_name(hr);
    if name.is_empty() { format!("{what}: HRESULT 0x{:08X}", hr as u32) } else { format!("{what}: HRESULT 0x{:08X} ({name})", hr as u32) }
}

/// The streams to stop when a call fails like this: the device is gone or
/// changed, so the stream will never run again.
pub fn is_lost(hr: HRESULT) -> bool {
    matches!(hr, AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_RESOURCES_INVALIDATED | AUDCLNT_E_SERVICE_NOT_RUNNING)
}

/// When the first frame not yet played reaches the speaker, in ns: the
/// clock said the device was at `pos` (in units of `freq` per second) at
/// `qpc_hns` (100 ns units), and `written` frames went to the device so
/// far.
pub fn render_time_ns(written: u64, pos: u64, freq: u64, qpc_hns: u64, rate: u32) -> u64 {
    if freq == 0 || rate == 0 {
        return 0;
    }
    let played = (pos as u128 * rate as u128 / freq as u128) as u64;
    let ahead = written.saturating_sub(played);
    qpc_hns * 100 + ahead * 1_000_000_000 / rate as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_sizes_match_the_headers() {
        assert_eq!(std::mem::size_of::<WAVEFORMATEX>(), 18);
        assert_eq!(std::mem::size_of::<WAVEFORMATEXTENSIBLE>(), 40);
        assert_eq!(std::mem::size_of::<PROPERTYKEY>(), 20);
        assert_eq!(std::mem::size_of::<PROPVARIANT>(), if cfg!(target_pointer_width = "64") { 24 } else { 16 });
    }

    #[test]
    fn time_and_frames() {
        assert_eq!(frames_from_hns(100_000, 48_000), 480);
        assert_eq!(frames_from_hns(30_000, 44_100), 132); // 132.3
        assert_eq!(frames_from_hns(-5, 48_000), 0);
        assert_eq!(hns_from_frames(480, 48_000), 100_000);
        assert_eq!(hns_from_frames(441, 44_100), 100_000);
        // a round trip keeps the frames
        for f in [1, 64, 127, 128, 441, 1024, 4096] {
            for r in [44_100, 48_000, 96_000, 192_000] {
                assert_eq!(frames_from_hns(hns_from_frames(f, r), r), f, "{f} frames at {r}");
            }
        }
    }

    #[test]
    fn exclusive_periods() {
        // 128 frames at 48 kHz is 26_667 hns, over a 3 ms minimum
        assert_eq!(exclusive_period(Some(128), 30_000, 48_000), 30_000);
        assert_eq!(exclusive_period(Some(256), 30_000, 48_000), 53_333);
        assert_eq!(exclusive_period(None, 30_000, 48_000), 30_000);
        assert_eq!(exclusive_period(Some(48_000), 30_000, 48_000), MAX_EXCLUSIVE_HNS);
    }

    #[test]
    fn shared_periods() {
        // engine: default 480, step 48, 144..=480
        assert_eq!(shared_period_frames(128, 480, 48, 144, 480), Some(144));
        assert_eq!(shared_period_frames(200, 480, 48, 144, 480), Some(240));
        assert_eq!(shared_period_frames(480, 480, 48, 144, 480), None);
        assert_eq!(shared_period_frames(1000, 480, 48, 144, 480), None);
        assert_eq!(shared_period_frames(128, 480, 0, 144, 480), None);
    }

    #[test]
    fn wave_formats() {
        let w = wave_format(2, 48_000, SampleFormat::I24In32);
        let (tag, block, bits, avg, valid, mask, sub) =
            (w.Format.wFormatTag, w.Format.nBlockAlign, w.Format.wBitsPerSample, w.Format.nAvgBytesPerSec, w.wValidBitsPerSample, w.dwChannelMask, w.SubFormat);
        assert_eq!((tag, block, bits, avg, valid, mask), (WAVE_FORMAT_EXTENSIBLE, 8, 32, 384_000, 24, 3));
        assert_eq!(sub, KSDATAFORMAT_SUBTYPE_PCM);
        for f in [SampleFormat::F32, SampleFormat::I32, SampleFormat::I24In32, SampleFormat::I24, SampleFormat::I16] {
            let w = wave_format(6, 96_000, f);
            let (tag, bits, valid, sub) = (w.Format.wFormatTag, w.Format.wBitsPerSample, w.wValidBitsPerSample, w.SubFormat);
            assert_eq!(sample_format_of(tag, bits, Some((valid, sub))), Some(f));
        }
        assert_eq!(sample_format_of(WAVE_FORMAT_IEEE_FLOAT, 32, None), Some(SampleFormat::F32));
        assert_eq!(sample_format_of(WAVE_FORMAT_PCM, 16, None), Some(SampleFormat::I16));
        assert_eq!(sample_format_of(WAVE_FORMAT_PCM, 8, None), None);
        assert_eq!(sample_format_of(WAVE_FORMAT_IEEE_FLOAT, 64, None), None);
        assert_eq!(sample_format_of(WAVE_FORMAT_EXTENSIBLE, 32, None), None);
    }

    #[test]
    fn exclusive_order() {
        let c = exclusive_candidates(2, 2);
        assert_eq!(c.len(), 5);
        assert_eq!(c[0], (2, SampleFormat::F32));
        assert_eq!(c[4], (2, SampleFormat::I16));
        let c = exclusive_candidates(2, 8);
        assert_eq!(c.len(), 10);
        assert_eq!(c[5], (8, SampleFormat::F32));
    }

    #[test]
    fn error_kinds() {
        assert_eq!(error_kind(AUDCLNT_E_DEVICE_IN_USE), ErrorKind::Busy);
        assert_eq!(error_kind(AUDCLNT_E_UNSUPPORTED_FORMAT), ErrorKind::Unsupported);
        assert_eq!(error_kind(E_NOTFOUND), ErrorKind::NoDevice);
        assert_eq!(error_kind(E_OUTOFMEMORY), ErrorKind::System);
        assert!(hr_message("Initialize", AUDCLNT_E_DEVICE_IN_USE).contains("0x8889000A"));
        assert!(is_lost(AUDCLNT_E_DEVICE_INVALIDATED));
        assert!(!is_lost(AUDCLNT_E_UNSUPPORTED_FORMAT));
    }

    #[test]
    fn render_times() {
        // device at 1 s (freq 48000, rate 48000), 480 frames written ahead
        assert_eq!(render_time_ns(48_480, 48_000, 48_000, 10_000_000, 48_000), 1_000_000_000 + 10_000_000);
        assert_eq!(render_time_ns(0, 10, 0, 5, 48_000), 0);
    }
}
