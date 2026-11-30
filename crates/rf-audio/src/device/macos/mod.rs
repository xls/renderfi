//! CoreAudio host (macOS): devices through the AudioObject property API,
//! streams through the HAL output audio unit (AUHAL). Public Apple APIs
//! only, so it works in the App Store sandbox. An app that records needs
//! the audio-input entitlement and `NSMicrophoneUsageDescription` in its
//! Info.plist.
//!
//! Threads:
//!
//! - Property listeners (device list, default device, device gone,
//!   overload) run on a CoreAudio notification thread. They may lock.
//! - Render and input callbacks run on CoreAudio's real-time IO thread.
//!   They do not allocate, lock or print.
//!
//! An output stream with no device asked for uses the default output unit
//! (`kAudioUnitSubType_DefaultOutput`): it moves to the new default device
//! by itself, and converts to that device's rate. A stream on a named
//! device, and every input stream, uses AUHAL on that one device and ends
//! with [`DeviceEvent::StreamLost`] when the device goes away.
//!
//! Workgroup: the IO thread already runs at real-time priority, in the
//! device's IO workgroup, so streams need no priority call. Helper threads
//! that render for it (a parallel mixer) should join that workgroup: read
//! `kAudioDevicePropertyIOThreadOSWorkgroup` ('oswg') from the device and
//! call `os_workgroup_join` on each helper thread (macOS 11+). Not done yet.

// The SDK's constant names are kept, also where they are match patterns.
#![allow(non_upper_case_globals)]

mod ffi;

use super::*;
use ffi::*;
use std::ffi::c_void;
use std::mem::{MaybeUninit, size_of};
use std::ptr;
use std::slice;
use std::sync::Weak;
use std::time::Duration;
use rf_util::time::Instant;

const GLOBAL: u32 = kAudioObjectPropertyScopeGlobal;

/// Frames per callback when the config does not say.
const DEFAULT_BUFFER: u32 = 256;

/// The rates listed for a device whose rate ranges cover them.
const COMMON_RATES: [u32; 15] = [8_000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000, 705_600, 768_000];

// ---------------------------------------------------------------------------
// Pure logic (no OS calls), tested below.
// ---------------------------------------------------------------------------

/// The sample rates a device takes, from its rate ranges: each common rate
/// inside a range, and each single-rate range as it is. Sorted, no repeats.
fn rates_in_ranges(ranges: &[AudioValueRange]) -> Vec<u32> {
    let inside = |r: f64| ranges.iter().any(|x| r >= x.mMinimum - 0.5 && r <= x.mMaximum + 0.5);
    let mut v: Vec<u32> = COMMON_RATES.iter().copied().filter(|&r| inside(r as f64)).collect();
    for x in ranges {
        if (x.mMaximum - x.mMinimum).abs() < 0.5 && x.mMinimum >= 1.0 {
            v.push(x.mMinimum.round() as u32);
        }
    }
    v.sort_unstable();
    v.dedup();
    v
}

/// The delays of one direction of a device, in device frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Latency {
    /// `kAudioDevicePropertyLatency`.
    device: u32,
    /// `kAudioDevicePropertySafetyOffset`.
    safety: u32,
    /// `kAudioStreamPropertyLatency` of the first stream.
    stream: u32,
}

impl Latency {
    /// Frames from the callback to the speaker (or from the microphone to
    /// the callback): one buffer plus every delay of the device.
    fn total(&self, buffer: u32) -> u32 {
        buffer.saturating_add(self.device).saturating_add(self.safety).saturating_add(self.stream)
    }

    /// The delay between the IO time stamp and the speaker or microphone.
    fn after_io(&self) -> u32 {
        self.device.saturating_add(self.stream)
    }
}

/// Frames at one rate as frames at another (rounded).
fn scale_frames(frames: u32, from_rate: f64, to_rate: f64) -> u32 {
    if from_rate <= 0.0 || to_rate <= 0.0 {
        return frames;
    }
    (frames as f64 * to_rate / from_rate).round().min(u32::MAX as f64) as u32
}

/// Interleaved, packed, native-endian `f32` PCM.
fn float_format(rate: f64, channels: u32) -> AudioStreamBasicDescription {
    let bytes = 4 * channels;
    AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: bytes,
        mFramesPerPacket: 1,
        mBytesPerFrame: bytes,
        mChannelsPerFrame: channels,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

/// The channel count of a device's stream configuration: the sum of
/// `mNumberChannels` over the buffers of the `AudioBufferList` in `bytes`.
fn sum_channels(bytes: &[u8]) -> u32 {
    let word = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]));
    let Some(n) = word(0) else { return 0 };
    let first = std::mem::offset_of!(AudioBufferList, mBuffers);
    let step = size_of::<AudioBuffer>();
    (0..n as usize).map_while(|i| word(first + i * step)).fold(0u32, |a, c| a.saturating_add(c))
}

/// Mach host time ticks to nanoseconds.
fn ticks_to_ns(ticks: u64, tb: MachTimebaseInfo) -> u64 {
    (ticks as u128 * tb.numer as u128 / tb.denom.max(1) as u128).min(u64::MAX as u128) as u64
}

/// Frames to nanoseconds at a rate.
fn frames_to_ns(frames: u64, rate: u32) -> u64 {
    (frames as u128 * 1_000_000_000 / rate.max(1) as u128).min(u64::MAX as u128) as u64
}

/// Copies channels `first_ch..first_ch + dst_ch` of interleaved `src`
/// (`src_ch` channels) into interleaved `dst` (`dst_ch` channels), starting
/// at frame `frame_offset` of `dst`. Channels `src` does not have become 0.
fn scatter(src: &[f32], src_ch: usize, dst: &mut [f32], dst_ch: usize, first_ch: usize, frame_offset: usize) {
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
fn status_text(r: OSStatus) -> String {
    let b = (r as u32).to_be_bytes();
    if b.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
        format!("'{}'", b.iter().map(|&c| c as char).collect::<String>())
    } else {
        r.to_string()
    }
}

/// The error kind of an `OSStatus`.
fn error_kind(r: OSStatus) -> ErrorKind {
    match r {
        kAudioHardwareBadDeviceError => ErrorKind::NoDevice,
        kAudioDevicePermissionsError => ErrorKind::Busy,
        kAudioDeviceUnsupportedFormatError | kAudioUnitErr_FormatNotSupported | kAudioUnitErr_InvalidPropertyValue | kAudioHardwareUnsupportedOperationError => ErrorKind::Unsupported,
        _ => ErrorKind::System,
    }
}

fn fail(what: &str, r: OSStatus) -> Error {
    Error::new(error_kind(r), format!("CoreAudio: {what}: {}", status_text(r)))
}

fn check(r: OSStatus, what: &str) -> Result<(), Error> {
    if r == 0 { Ok(()) } else { Err(fail(what, r)) }
}

// ---------------------------------------------------------------------------
// AudioObject properties.
// ---------------------------------------------------------------------------

fn addr(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
}

fn scope_of(direction: Direction) -> u32 {
    match direction {
        Direction::Output => kAudioObjectPropertyScopeOutput,
        Direction::Input => kAudioObjectPropertyScopeInput,
    }
}

/// Reads a property of a fixed size. `T` must be plain data (numbers,
/// pointers, structs of them): any bytes are a valid `T`.
fn get<T: Copy>(obj: AudioObjectID, selector: u32, scope: u32) -> Result<T, OSStatus> {
    let a = addr(selector, scope);
    let mut v = MaybeUninit::<T>::zeroed();
    let mut size = size_of::<T>() as u32;
    // SAFETY: `v` has room for `size` bytes; CoreAudio writes at most that.
    let r = unsafe { AudioObjectGetPropertyData(obj, &a, 0, ptr::null(), &mut size, v.as_mut_ptr().cast()) };
    if r != 0 {
        return Err(r);
    }
    if size as usize != size_of::<T>() {
        return Err(kAudioHardwareBadPropertySizeError);
    }
    // SAFETY: zeroed, then filled by CoreAudio; `T` is plain data.
    Ok(unsafe { v.assume_init() })
}

/// Reads a property that is an array of `T` (plain data, as for [`get`]).
fn get_vec<T: Copy>(obj: AudioObjectID, selector: u32, scope: u32) -> Result<Vec<T>, OSStatus> {
    let a = addr(selector, scope);
    let mut size = 0u32;
    // SAFETY: valid address and out pointer.
    let r = unsafe { AudioObjectGetPropertyDataSize(obj, &a, 0, ptr::null(), &mut size) };
    if r != 0 {
        return Err(r);
    }
    let n = size as usize / size_of::<T>();
    let mut v: Vec<T> = Vec::with_capacity(n);
    let mut size = (n * size_of::<T>()) as u32;
    // SAFETY: `v` has room for `size` bytes.
    let r = unsafe { AudioObjectGetPropertyData(obj, &a, 0, ptr::null(), &mut size, v.as_mut_ptr().cast()) };
    if r != 0 {
        return Err(r);
    }
    // SAFETY: CoreAudio wrote `size` bytes (at most the capacity); `T` is
    // plain data.
    unsafe { v.set_len((size as usize / size_of::<T>()).min(n)) };
    Ok(v)
}

fn set<T>(obj: AudioObjectID, selector: u32, scope: u32, value: &T) -> Result<(), OSStatus> {
    let a = addr(selector, scope);
    // SAFETY: `value` is `size_of::<T>()` readable bytes.
    let r = unsafe { AudioObjectSetPropertyData(obj, &a, 0, ptr::null(), size_of::<T>() as u32, (value as *const T).cast()) };
    if r == 0 { Ok(()) } else { Err(r) }
}

/// A `CFString` to a Rust string. Does not release it.
fn cfstring(s: CFStringRef) -> Option<String> {
    if s.is_null() {
        return None;
    }
    // SAFETY: `s` is a valid CFString.
    let len = unsafe { CFStringGetLength(s) };
    // SAFETY: plain arithmetic in CoreFoundation.
    let cap = unsafe { CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) }.max(0) as usize + 1;
    let mut buf = vec![0u8; cap];
    // SAFETY: `buf` has `cap` bytes.
    let ok = unsafe { CFStringGetCString(s, buf.as_mut_ptr().cast(), cap as isize, kCFStringEncodingUTF8) };
    if ok == 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    Some(String::from_utf8_lossy(&buf[..end]).into_owned())
}

/// Reads a property that is a `CFString` the caller must release.
fn get_string(obj: AudioObjectID, selector: u32) -> Option<String> {
    let s: CFStringRef = get(obj, selector, GLOBAL).ok()?;
    let out = cfstring(s);
    if !s.is_null() {
        // SAFETY: we own this reference (a "copy" property).
        unsafe { CFRelease(s) };
    }
    out
}

/// The channel count of one scope of a device (0: none).
fn channels(dev: AudioObjectID, scope: u32) -> u32 {
    let a = addr(kAudioDevicePropertyStreamConfiguration, scope);
    let mut size = 0u32;
    // SAFETY: valid address and out pointer.
    if unsafe { AudioObjectGetPropertyDataSize(dev, &a, 0, ptr::null(), &mut size) } != 0 || size == 0 {
        return 0;
    }
    // u64 words keep the list 8-byte aligned, as the struct needs.
    let mut words = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: `words` has room for `size` bytes.
    if unsafe { AudioObjectGetPropertyData(dev, &a, 0, ptr::null(), &mut size, words.as_mut_ptr().cast()) } != 0 {
        return 0;
    }
    // SAFETY: the u64 buffer seen as bytes; `size` is at most its length.
    let bytes = unsafe { slice::from_raw_parts(words.as_ptr().cast::<u8>(), (size as usize).min(words.len() * 8)) };
    sum_channels(bytes)
}

fn default_device(direction: Direction) -> Option<AudioObjectID> {
    let selector = match direction {
        Direction::Output => kAudioHardwarePropertyDefaultOutputDevice,
        Direction::Input => kAudioHardwarePropertyDefaultInputDevice,
    };
    get::<AudioObjectID>(kAudioObjectSystemObject, selector, GLOBAL).ok().filter(|&d| d != kAudioObjectUnknown)
}

/// The device with this UID.
fn device_for_uid(uid: &str) -> Result<AudioObjectID, Error> {
    // SAFETY: `uid` is `len` bytes of UTF-8.
    let s = unsafe { CFStringCreateWithBytes(ptr::null(), uid.as_ptr(), uid.len() as isize, kCFStringEncodingUTF8, 0) };
    if s.is_null() {
        return Err(Error::system("CoreAudio: CFStringCreateWithBytes failed"));
    }
    let a = addr(kAudioHardwarePropertyTranslateUIDToDevice, GLOBAL);
    let mut dev: AudioObjectID = kAudioObjectUnknown;
    let mut size = size_of::<AudioObjectID>() as u32;
    // SAFETY: the qualifier is one CFStringRef; `dev` takes `size` bytes.
    let r = unsafe { AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, size_of::<CFStringRef>() as u32, (&s as *const CFStringRef).cast(), &mut size, (&mut dev as *mut AudioObjectID).cast()) };
    // SAFETY: we created `s`.
    unsafe { CFRelease(s) };
    if r != 0 || dev == kAudioObjectUnknown {
        return Err(Error::new(ErrorKind::NoDevice, format!("CoreAudio: no device {uid}")));
    }
    Ok(dev)
}

/// The asked device, or the default one, if it has channels this way.
fn resolve_device(id: Option<&DeviceId>, direction: Direction) -> Result<AudioObjectID, Error> {
    let dev = match id {
        Some(id) => device_for_uid(&id.0)?,
        None => default_device(direction).ok_or_else(|| Error::new(ErrorKind::NoDevice, format!("CoreAudio: no default {direction:?} device")))?,
    };
    if channels(dev, scope_of(direction)) == 0 {
        return Err(Error::new(ErrorKind::NoDevice, format!("CoreAudio: the device has no {direction:?} channels")));
    }
    Ok(dev)
}

fn available_rates(dev: AudioObjectID) -> Vec<u32> {
    rates_in_ranges(&get_vec::<AudioValueRange>(dev, kAudioDevicePropertyAvailableNominalSampleRates, GLOBAL).unwrap_or_default())
}

fn nominal_rate(dev: AudioObjectID) -> f64 {
    get::<f64>(dev, kAudioDevicePropertyNominalSampleRate, GLOBAL).unwrap_or(0.0)
}

/// Sets the device's rate to `want` when it takes that rate, and waits (up
/// to a second) until it runs at it. Returns the rate it runs at.
fn set_rate(dev: AudioObjectID, want: Option<u32>) -> f64 {
    let now = nominal_rate(dev);
    let Some(want) = want else { return now };
    if (now - want as f64).abs() < 0.5 || !available_rates(dev).contains(&want) {
        return now;
    }
    if set(dev, kAudioDevicePropertyNominalSampleRate, GLOBAL, &(want as f64)).is_err() {
        return now;
    }
    // The change is not at once: the HAL tells listeners when it is done.
    // Polling is simpler here and runs on the opening thread only.
    let start = Instant::now();
    loop {
        let rate = nominal_rate(dev);
        if (rate - want as f64).abs() < 0.5 || start.elapsed() > Duration::from_secs(1) {
            return rate;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Sets the device's IO buffer size (clamped to its range) and returns the
/// size it uses.
fn set_buffer(dev: AudioObjectID, want: Option<u32>) -> u32 {
    let mut b = want.unwrap_or(DEFAULT_BUFFER).max(1);
    if let Ok(r) = get::<AudioValueRange>(dev, kAudioDevicePropertyBufferFrameSizeRange, GLOBAL) {
        // (min, then max: a driver that gives a crossed range must not panic)
        let lo = r.mMinimum.max(1.0) as u32;
        b = b.min((r.mMaximum.max(1.0) as u32).max(lo)).max(lo);
    }
    let _ = set(dev, kAudioDevicePropertyBufferFrameSize, GLOBAL, &b);
    get::<u32>(dev, kAudioDevicePropertyBufferFrameSize, GLOBAL).unwrap_or(b).max(1)
}

fn latency(dev: AudioObjectID, direction: Direction) -> Latency {
    let scope = scope_of(direction);
    let stream = get_vec::<AudioObjectID>(dev, kAudioDevicePropertyStreams, scope).ok().and_then(|s| s.first().copied()).and_then(|id| get::<u32>(id, kAudioStreamPropertyLatency, GLOBAL).ok());
    Latency {
        device: get::<u32>(dev, kAudioDevicePropertyLatency, scope).unwrap_or(0),
        safety: get::<u32>(dev, kAudioDevicePropertySafetyOffset, scope).unwrap_or(0),
        stream: stream.unwrap_or(0),
    }
}

fn timebase() -> MachTimebaseInfo {
    let mut tb = MachTimebaseInfo::default();
    // SAFETY: a valid out pointer.
    unsafe { mach_timebase_info(&mut tb) };
    tb
}

/// The DeviceInfo of each direction of a device that has channels.
fn device_infos(dev: AudioObjectID, default_out: Option<AudioObjectID>, default_in: Option<AudioObjectID>, out: &mut Vec<DeviceInfo>) {
    let Some(uid) = get_string(dev, kAudioDevicePropertyDeviceUID) else { return };
    let name = get_string(dev, kAudioObjectPropertyName).unwrap_or_else(|| uid.clone());
    let sample_rates = available_rates(dev);
    let default_rate = nominal_rate(dev).round() as u32;
    let buffer_range = get::<AudioValueRange>(dev, kAudioDevicePropertyBufferFrameSizeRange, GLOBAL).ok().map(|r| (r.mMinimum as u32, r.mMaximum as u32));
    for (direction, default) in [(Direction::Output, default_out), (Direction::Input, default_in)] {
        let ch = channels(dev, scope_of(direction));
        if ch == 0 {
            continue;
        }
        out.push(DeviceInfo {
            id: DeviceId(uid.clone()),
            name: name.clone(),
            direction,
            is_default: default == Some(dev),
            channels: ch.min(u16::MAX as u32) as u16,
            sample_rates: sample_rates.clone(),
            default_rate,
            buffer_range,
            exclusive: false,
        });
    }
}

// ---------------------------------------------------------------------------
// The host.
// ---------------------------------------------------------------------------

/// What the system listener reads. Leaked on purpose: CoreAudio does not
/// promise that a notification still running ends before
/// `AudioObjectRemovePropertyListener` returns, so the pointer must stay
/// valid for ever. It holds only a `Weak`, so the queue itself is freed.
struct HostCtx {
    events: Weak<EventQueue>,
}

const HOST_PROPS: [u32; 3] = [kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDefaultInputDevice];

unsafe extern "C" fn host_listener(_obj: AudioObjectID, n: u32, addrs: *const AudioObjectPropertyAddress, data: *mut c_void) -> OSStatus {
    // SAFETY: `data` is the host's leaked HostCtx, never freed.
    let ctx = unsafe { &*data.cast::<HostCtx>() };
    let Some(events) = ctx.events.upgrade() else { return 0 };
    if addrs.is_null() {
        return 0;
    }
    // SAFETY: CoreAudio passes `n` addresses.
    let list = unsafe { slice::from_raw_parts(addrs, n as usize) };
    for a in list {
        match a.mSelector {
            kAudioHardwarePropertyDevices => events.push(DeviceEvent::DevicesChanged),
            kAudioHardwarePropertyDefaultOutputDevice => events.push(DeviceEvent::DefaultChanged(Direction::Output)),
            kAudioHardwarePropertyDefaultInputDevice => events.push(DeviceEvent::DefaultChanged(Direction::Input)),
            _ => {}
        }
    }
    0
}

struct CoreAudioHost {
    events: Arc<EventQueue>,
    ctx: *mut HostCtx,
}

// SAFETY: `ctx` is never written after creation; CoreAudio's thread only
// reads its `Weak` (thread safe), and this struct uses only the pointer
// value (to remove the listeners).
unsafe impl Send for CoreAudioHost {}
// SAFETY: as above; no method mutates through `ctx`.
unsafe impl Sync for CoreAudioHost {}

pub(crate) fn host(events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
    // The HAL answers: read the device list once.
    get_vec::<AudioObjectID>(kAudioObjectSystemObject, kAudioHardwarePropertyDevices, GLOBAL).map_err(|r| Error::unavailable(format!("CoreAudio: device list: {}", status_text(r))))?;
    let ctx = Box::into_raw(Box::new(HostCtx { events: Arc::downgrade(&events) }));
    for selector in HOST_PROPS {
        let a = addr(selector, GLOBAL);
        // SAFETY: `ctx` stays valid for ever (leaked). Without a listener
        // the host still works, only without events, so errors are left.
        unsafe { AudioObjectAddPropertyListener(kAudioObjectSystemObject, &a, host_listener, ctx.cast()) };
    }
    Ok(Box::new(CoreAudioHost { events, ctx }))
}

impl Drop for CoreAudioHost {
    fn drop(&mut self) {
        for selector in HOST_PROPS {
            let a = addr(selector, GLOBAL);
            // SAFETY: the same listener and data as added.
            unsafe { AudioObjectRemovePropertyListener(kAudioObjectSystemObject, &a, host_listener, self.ctx.cast()) };
        }
    }
}

impl HostImpl for CoreAudioHost {
    fn kind(&self) -> HostKind {
        HostKind::CoreAudio
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
        let ids = get_vec::<AudioObjectID>(kAudioObjectSystemObject, kAudioHardwarePropertyDevices, GLOBAL).map_err(|r| fail("device list", r))?;
        let (default_out, default_in) = (default_device(Direction::Output), default_device(Direction::Input));
        let mut out = Vec::new();
        for dev in ids {
            device_infos(dev, default_out, default_in, &mut out);
        }
        Ok(out)
    }

    fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        let follow = config.device.is_none();
        let dev = resolve_device(config.device.as_ref(), Direction::Output)?;
        let id = get_string(dev, kAudioDevicePropertyDeviceUID).map(DeviceId).unwrap_or_default();
        let mut unit = Unit::new(if follow { kAudioUnitSubType_DefaultOutput } else { kAudioUnitSubType_HALOutput })?;
        if !follow {
            unit.set(kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &dev).map_err(|r| fail("set the output device", r))?;
        }
        let device_rate = set_rate(dev, config.sample_rate);
        let buffer = set_buffer(dev, config.buffer_frames);
        // The unit converts from our rate to the device's when they differ.
        let rate = config.sample_rate.unwrap_or(device_rate.round() as u32).max(1);
        let channels = config.channel_count();
        let format = float_format(rate as f64, channels as u32);
        unit.set(kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, 0, &format).map_err(|r| fail("set the stream format", r))?;
        let max_frames = unit.ensure_max_frames(scale_frames(buffer, device_rate, rate as f64))?;
        let lat = latency(dev, Direction::Output);
        let info = StreamInfo {
            host: HostKind::CoreAudio,
            direction: Direction::Output,
            device: id.clone(),
            sample_rate: rate,
            channels,
            buffer_frames: scale_frames(buffer, device_rate, rate as f64).max(1),
            max_frames,
            latency_frames: scale_frames(lat.total(buffer), device_rate, rate as f64),
            format: SampleFormat::F32,
            exclusive: false,
        };
        let status = StreamStatus::new();
        let state = Box::into_raw(Box::new(OutState {
            cb: None,
            channels: channels as usize,
            max_frames: max_frames as usize,
            rate,
            scratch: vec![0.0; max_frames as usize * channels as usize],
            position: 0,
            timebase: timebase(),
            latency_ns: frames_to_ns(lat.after_io() as u64, device_rate.round().max(1.0) as u32),
            status: status.clone(),
        }));
        unit.state = State::Out(state);
        let cbs = AURenderCallbackStruct { inputProc: render, inputProcRefCon: state.cast() };
        unit.set(kAudioUnitProperty_SetRenderCallback, kAudioUnitScope_Input, 0, &cbs).map_err(|r| fail("set the render callback", r))?;
        unit.initialize()?;
        let cb = make(&info);
        // SAFETY: the unit is not started, so the IO thread does not use the
        // state yet; this thread is its only user.
        unsafe { (*state).cb = Some(cb) };
        unit.listen(dev, id, &status, &self.events, !follow);
        unit.start()?;
        Ok(Box::new(CoreAudioStream { _unit: unit, info, status }))
    }

    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        let dev = resolve_device(config.device.as_ref(), Direction::Input)?;
        let id = get_string(dev, kAudioDevicePropertyDeviceUID).map(DeviceId).unwrap_or_default();
        let mut unit = Unit::new(kAudioUnitSubType_HALOutput)?;
        // Element 1 is the input side of AUHAL, element 0 the output side.
        unit.set(kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Input, 1, &1u32).map_err(|r| fail("enable input", r))?;
        unit.set(kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Output, 0, &0u32).map_err(|r| fail("disable output", r))?;
        unit.set(kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &dev).map_err(|r| fail("set the input device", r))?;
        let device_rate = set_rate(dev, config.sample_rate);
        // AUHAL does not convert rates on the input side: the stream runs at
        // the device's rate.
        let rate = device_rate.round() as u32;
        if rate == 0 {
            return Err(Error::system("CoreAudio: the input device has no sample rate"));
        }
        let buffer = set_buffer(dev, config.buffer_frames);
        let dev_channels = channels(dev, kAudioObjectPropertyScopeInput).min(u16::MAX as u32) as u16;
        let channels = config.channel_count().min(dev_channels.max(1));
        let format = float_format(rate as f64, channels as u32);
        unit.set(kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output, 1, &format).map_err(|r| fail("set the stream format", r))?;
        let max_frames = unit.ensure_max_frames(buffer)?;
        let lat = latency(dev, Direction::Input);
        let info = StreamInfo {
            host: HostKind::CoreAudio,
            direction: Direction::Input,
            device: id.clone(),
            sample_rate: rate,
            channels,
            buffer_frames: buffer,
            max_frames,
            latency_frames: lat.total(buffer),
            format: SampleFormat::F32,
            exclusive: false,
        };
        let status = StreamStatus::new();
        let empty = AudioBuffer { mNumberChannels: 0, mDataByteSize: 0, mData: ptr::null_mut() };
        let state = Box::into_raw(Box::new(InState {
            cb: None,
            unit: unit.raw,
            channels: channels as usize,
            max_frames: max_frames as usize,
            buf: vec![0.0; max_frames as usize * channels as usize],
            list: AudioBufferList { mNumberBuffers: 1, mBuffers: [empty] },
            position: 0,
            timebase: timebase(),
            latency_ns: frames_to_ns(lat.after_io() as u64, rate),
            status: status.clone(),
        }));
        unit.state = State::In(state);
        let cbs = AURenderCallbackStruct { inputProc: capture, inputProcRefCon: state.cast() };
        unit.set(kAudioOutputUnitProperty_SetInputCallback, kAudioUnitScope_Global, 0, &cbs).map_err(|r| fail("set the input callback", r))?;
        unit.initialize()?;
        let cb = make(&info);
        // SAFETY: the unit is not started, so the IO thread does not use the
        // state yet; this thread is its only user.
        unsafe { (*state).cb = Some(cb) };
        unit.listen(dev, id, &status, &self.events, true);
        unit.start()?;
        Ok(Box::new(CoreAudioStream { _unit: unit, info, status }))
    }
}

// ---------------------------------------------------------------------------
// Streams.
// ---------------------------------------------------------------------------

/// The host time of a callback's time stamp, in nanoseconds, if valid.
///
/// # Safety
/// `ts` is null or points to a valid `AudioTimeStamp`.
unsafe fn host_ns(ts: *const AudioTimeStamp, tb: MachTimebaseInfo) -> Option<u64> {
    if ts.is_null() {
        return None;
    }
    // SAFETY: non-null, valid by the caller's promise.
    let ts = unsafe { &*ts };
    (ts.mFlags & kAudioTimeStampHostTimeValid != 0 && tb.numer != 0).then(|| ticks_to_ns(ts.mHostTime, tb))
}

/// What the render callback uses. Only the IO thread touches it while the
/// unit runs.
struct OutState {
    /// `None` until `make` ran (the unit is not started before that).
    cb: Option<Box<dyn OutputCallback>>,
    channels: usize,
    max_frames: usize,
    rate: u32,
    /// For buffer lists that are not one interleaved buffer of our format.
    scratch: Vec<f32>,
    position: u64,
    timebase: MachTimebaseInfo,
    /// From the IO time stamp to the speaker.
    latency_ns: u64,
    status: Arc<StreamStatus>,
}

impl OutState {
    /// Runs the callback over `out` (interleaved), at most `max_frames` at
    /// a time. `base_ns` is the host time of the first frame (0: unknown).
    fn run(&mut self, out: &mut [f32], base_ns: u64) {
        let ch = self.channels.max(1);
        let mut done = 0u64;
        for chunk in out.chunks_mut(self.max_frames.max(1) * ch) {
            let host_time_ns = if base_ns == 0 { 0 } else { base_ns + frames_to_ns(done, self.rate) };
            let info = CallbackInfo { position: self.position, host_time_ns };
            match &mut self.cb {
                Some(cb) => cb.process(chunk, ch, &info),
                None => chunk.fill(0.0),
            }
            let frames = (chunk.len() / ch) as u64;
            self.position += frames;
            done += frames;
        }
    }
}

/// The render callback of output streams (CoreAudio's IO thread).
unsafe extern "C" fn render(refcon: *mut c_void, _flags: *mut u32, ts: *const AudioTimeStamp, _bus: u32, frames: u32, io: *mut AudioBufferList) -> OSStatus {
    // SAFETY: `refcon` is the stream's boxed OutState. CoreAudio calls this
    // on one thread, one call at a time, and the stream frees the state
    // only after the unit is stopped and disposed.
    let st = unsafe { &mut *refcon.cast::<OutState>() };
    // SAFETY: CoreAudio passes a valid time stamp or null.
    let base_ns = unsafe { host_ns(ts, st.timebase) }.map_or(0, |t| t.saturating_add(st.latency_ns));
    if io.is_null() {
        st.status.record(frames as usize, &[]);
        return 0;
    }
    // SAFETY: `io` is a valid list of `mNumberBuffers` buffers; the slice
    // is made from the raw pointer so it may cover more than the one
    // buffer the Rust struct declares.
    let bufs = unsafe { slice::from_raw_parts_mut(ptr::addr_of_mut!((*io).mBuffers).cast::<AudioBuffer>(), (*io).mNumberBuffers as usize) };
    let frames = frames as usize;
    let ch = st.channels;
    let samples = frames * ch;
    if bufs.len() == 1 && bufs[0].mNumberChannels as usize == ch && !bufs[0].mData.is_null() && bufs[0].mDataByteSize as usize >= samples * 4 {
        // SAFETY: one buffer of at least `samples` f32 (the client format we
        // set), checked above.
        let out = unsafe { slice::from_raw_parts_mut(bufs[0].mData.cast::<f32>(), samples) };
        st.run(out, base_ns);
        st.status.record(frames, out);
    } else {
        // Not our layout: render into the scratch, then copy each buffer's
        // channels. `take` leaves an empty Vec (no allocation).
        let mut scratch = std::mem::take(&mut st.scratch);
        let step = st.max_frames.max(1);
        let mut done = 0;
        while done < frames {
            let k = (frames - done).min(step);
            let t = if base_ns == 0 { 0 } else { base_ns + frames_to_ns(done as u64, st.rate) };
            let src = &mut scratch[..k * ch];
            st.run(src, t);
            let mut first = 0;
            for b in bufs.iter() {
                let bch = b.mNumberChannels as usize;
                if !b.mData.is_null() && bch > 0 {
                    let len = b.mDataByteSize as usize / 4;
                    // SAFETY: the buffer holds `mDataByteSize` bytes of f32.
                    let dst = unsafe { slice::from_raw_parts_mut(b.mData.cast::<f32>(), len) };
                    scatter(src, ch, dst, bch, first, done);
                }
                first += bch;
            }
            done += k;
        }
        st.scratch = scratch;
        st.status.record(frames, &[]);
    }
    0
}

/// What the input callback uses. Only the IO thread touches it while the
/// unit runs.
struct InState {
    cb: Option<Box<dyn InputCallback>>,
    unit: AudioUnit,
    channels: usize,
    max_frames: usize,
    /// Room for `max_frames` interleaved frames.
    buf: Vec<f32>,
    list: AudioBufferList,
    position: u64,
    timebase: MachTimebaseInfo,
    /// From the microphone to the IO time stamp.
    latency_ns: u64,
    status: Arc<StreamStatus>,
}

/// The input callback of input streams (CoreAudio's IO thread): pulls the
/// frames with `AudioUnitRender`, then gives them to the app.
unsafe extern "C" fn capture(refcon: *mut c_void, flags: *mut u32, ts: *const AudioTimeStamp, bus: u32, frames: u32, _io: *mut AudioBufferList) -> OSStatus {
    // SAFETY: `refcon` is the stream's boxed InState (see `render`).
    let st = unsafe { &mut *refcon.cast::<InState>() };
    let n = frames as usize;
    let ch = st.channels;
    st.status.record(n, &[]);
    if n > st.max_frames {
        st.status.xrun();
        return 0;
    }
    st.list.mNumberBuffers = 1;
    st.list.mBuffers[0] = AudioBuffer { mNumberChannels: ch as u32, mDataByteSize: (n * ch * 4) as u32, mData: st.buf.as_mut_ptr().cast() };
    // SAFETY: the unit lives until after it stops; the list points to
    // `buf`, which has room for `n` frames.
    let r = unsafe { AudioUnitRender(st.unit, flags, ts, bus, frames, &mut st.list) };
    if r != 0 {
        st.status.xrun();
        return r;
    }
    let got = st.list.mBuffers[0];
    if got.mData.is_null() {
        return 0;
    }
    let len = (got.mDataByteSize as usize / 4).min(n * ch);
    // SAFETY: the unit wrote `len` f32 to `mData` (our buffer, or one of
    // its own that stays valid during this call).
    let input = unsafe { slice::from_raw_parts(got.mData.cast::<f32>().cast_const(), len) };
    // SAFETY: CoreAudio passes a valid time stamp or null.
    let host_time_ns = unsafe { host_ns(ts, st.timebase) }.map_or(0, |t| t.saturating_sub(st.latency_ns));
    let info = CallbackInfo { position: st.position, host_time_ns };
    if let Some(cb) = &mut st.cb {
        cb.capture(input, ch, &info);
    }
    st.position += (len / ch.max(1)) as u64;
    0
}

/// What a device listener reads. Leaked on purpose, as [`HostCtx`]; it
/// holds only `Weak`s and the device id (a few dozen bytes per stream).
struct DevCtx {
    id: DeviceId,
    status: Weak<StreamStatus>,
    events: Weak<EventQueue>,
}

unsafe extern "C" fn device_listener(obj: AudioObjectID, n: u32, addrs: *const AudioObjectPropertyAddress, data: *mut c_void) -> OSStatus {
    // SAFETY: `data` is a leaked DevCtx, never freed.
    let ctx = unsafe { &*data.cast::<DevCtx>() };
    if addrs.is_null() {
        return 0;
    }
    // SAFETY: CoreAudio passes `n` addresses.
    let list = unsafe { slice::from_raw_parts(addrs, n as usize) };
    let Some(status) = ctx.status.upgrade() else { return 0 };
    for a in list {
        match a.mSelector {
            kAudioDeviceProcessorOverload => status.xrun(),
            kAudioDevicePropertyDeviceIsAlive => {
                let alive = get::<u32>(obj, kAudioDevicePropertyDeviceIsAlive, GLOBAL).unwrap_or(0);
                if alive == 0 && status.is_alive() {
                    let reason = "the device went away";
                    status.fail(reason);
                    if let Some(events) = ctx.events.upgrade() {
                        events.push(DeviceEvent::StreamLost { device: ctx.id.clone(), reason: reason.into() });
                    }
                }
            }
            _ => {}
        }
    }
    0
}

enum State {
    None,
    Out(*mut OutState),
    In(*mut InState),
}

/// An audio unit and what CoreAudio holds pointers to. Drop tears it all
/// down in order, also for a stream that failed half way through opening.
struct Unit {
    raw: AudioUnit,
    initialized: bool,
    state: State,
    /// The device listened to, the listener data and its properties.
    listen: Option<(AudioObjectID, *mut DevCtx, &'static [u32])>,
}

// SAFETY: the unit and the state are used by one thread at a time: the
// owner of the stream, and CoreAudio's IO thread only between start and
// stop. CoreAudio's API may be called from any thread. The callbacks in the
// state are `Send`.
unsafe impl Send for Unit {}

const LISTEN_ALL: &[u32] = &[kAudioDeviceProcessorOverload, kAudioDevicePropertyDeviceIsAlive];
const LISTEN_OVERLOAD: &[u32] = &[kAudioDeviceProcessorOverload];

impl Unit {
    fn new(subtype: u32) -> Result<Unit, Error> {
        let desc = AudioComponentDescription { componentType: kAudioUnitType_Output, componentSubType: subtype, componentManufacturer: kAudioUnitManufacturer_Apple, componentFlags: 0, componentFlagsMask: 0 };
        // SAFETY: a valid description; null asks for the first match.
        let comp = unsafe { AudioComponentFindNext(ptr::null_mut(), &desc) };
        if comp.is_null() {
            return Err(Error::unavailable("CoreAudio: no output audio unit"));
        }
        let mut raw: AudioUnit = ptr::null_mut();
        // SAFETY: a found component and a valid out pointer.
        check(unsafe { AudioComponentInstanceNew(comp, &mut raw) }, "AudioComponentInstanceNew")?;
        Ok(Unit { raw, initialized: false, state: State::None, listen: None })
    }

    fn set<T>(&self, prop: u32, scope: u32, element: u32, value: &T) -> Result<(), OSStatus> {
        // SAFETY: our unit; `value` is `size_of::<T>()` readable bytes.
        let r = unsafe { AudioUnitSetProperty(self.raw, prop, scope, element, (value as *const T).cast(), size_of::<T>() as u32) };
        if r == 0 { Ok(()) } else { Err(r) }
    }

    fn get_u32(&self, prop: u32, scope: u32, element: u32) -> Result<u32, OSStatus> {
        let mut v = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: our unit; `v` takes `size` bytes.
        let r = unsafe { AudioUnitGetProperty(self.raw, prop, scope, element, (&mut v as *mut u32).cast(), &mut size) };
        if r == 0 { Ok(v) } else { Err(r) }
    }

    /// Makes the unit take at least `frames` (plus room for rate
    /// conversion) per callback and returns its maximum. Before
    /// `initialize`.
    fn ensure_max_frames(&self, frames: u32) -> Result<u32, Error> {
        let want = frames.saturating_add(frames / 8).saturating_add(16);
        let now = self.get_u32(kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitScope_Global, 0).unwrap_or(0);
        if now < want {
            self.set(kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitScope_Global, 0, &want).map_err(|r| fail("set the maximum frames", r))?;
        }
        Ok(self.get_u32(kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitScope_Global, 0).unwrap_or(want).max(1))
    }

    fn initialize(&mut self) -> Result<(), Error> {
        // SAFETY: our unit, set up.
        check(unsafe { AudioUnitInitialize(self.raw) }, "AudioUnitInitialize")?;
        self.initialized = true;
        Ok(())
    }

    fn start(&self) -> Result<(), Error> {
        // SAFETY: our unit, initialized, with its state in place.
        check(unsafe { AudioOutputUnitStart(self.raw) }, "AudioOutputUnitStart")
    }

    /// Listens for overloads (xruns) and, when `alive`, for the device
    /// going away. Errors are left: the stream works without them.
    fn listen(&mut self, dev: AudioObjectID, id: DeviceId, status: &Arc<StreamStatus>, events: &Arc<EventQueue>, alive: bool) {
        let ctx = Box::into_raw(Box::new(DevCtx { id, status: Arc::downgrade(status), events: Arc::downgrade(events) }));
        let props = if alive { LISTEN_ALL } else { LISTEN_OVERLOAD };
        for &selector in props {
            let a = addr(selector, GLOBAL);
            // SAFETY: `ctx` stays valid for ever (leaked).
            unsafe { AudioObjectAddPropertyListener(dev, &a, device_listener, ctx.cast()) };
        }
        self.listen = Some((dev, ctx, props));
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: our unit. Stop returns after the callback returned for
        // the last time; both calls are fine on a unit that never started.
        unsafe {
            AudioOutputUnitStop(self.raw);
            if self.initialized {
                AudioUnitUninitialize(self.raw);
            }
            AudioComponentInstanceDispose(self.raw);
        }
        if let Some((dev, ctx, props)) = self.listen.take() {
            for &selector in props {
                let a = addr(selector, GLOBAL);
                // SAFETY: the same listener and data as added.
                unsafe { AudioObjectRemovePropertyListener(dev, &a, device_listener, ctx.cast()) };
            }
        }
        // SAFETY: the unit is gone, so nothing else holds these pointers;
        // they came from `Box::into_raw`.
        match std::mem::replace(&mut self.state, State::None) {
            State::None => {}
            State::Out(p) => drop(unsafe { Box::from_raw(p) }),
            State::In(p) => drop(unsafe { Box::from_raw(p) }),
        }
    }
}

struct CoreAudioStream {
    /// Dropped first: stops the unit before the rest goes.
    _unit: Unit,
    info: StreamInfo,
    status: Arc<StreamStatus>,
}

impl StreamImpl for CoreAudioStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }

    fn status(&self) -> Arc<StreamStatus> {
        self.status.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourcc_codes() {
        assert_eq!(fourcc(b"dev#"), 0x6465_7623);
        assert_eq!(kAudioObjectPropertyScopeGlobal, 0x676C_6F62);
        assert_eq!(kAudioUnitSubType_HALOutput, 0x6168_616C);
        assert_eq!(status_text(kAudioHardwareBadDeviceError), "'!dev'");
        assert_eq!(status_text(-10868), "-10868");
        assert_eq!(error_kind(kAudioHardwareBadDeviceError), ErrorKind::NoDevice);
    }

    #[test]
    fn struct_sizes() {
        assert_eq!(size_of::<AudioTimeStamp>(), 64);
        assert_eq!(size_of::<SMPTETime>(), 24);
        assert_eq!(size_of::<AudioStreamBasicDescription>(), 40);
        assert_eq!(size_of::<AudioBufferList>(), 24);
        assert_eq!(std::mem::offset_of!(AudioTimeStamp, mSMPTETime), 32);
        assert_eq!(std::mem::offset_of!(AudioTimeStamp, mFlags), 56);
    }

    #[test]
    fn rates_from_ranges() {
        let r = |a: f64, b: f64| AudioValueRange { mMinimum: a, mMaximum: b };
        assert_eq!(rates_in_ranges(&[r(44_100.0, 96_000.0)]), vec![44_100, 48_000, 88_200, 96_000]);
        assert_eq!(rates_in_ranges(&[r(48_000.0, 48_000.0), r(44_100.0, 44_100.0)]), vec![44_100, 48_000]);
        assert_eq!(rates_in_ranges(&[r(12_345.0, 12_345.0)]), vec![12_345]);
        assert!(rates_in_ranges(&[]).is_empty());
    }

    #[test]
    fn latency_sum() {
        let l = Latency { device: 10, safety: 20, stream: 30 };
        assert_eq!(l.total(256), 316);
        assert_eq!(l.after_io(), 40);
        assert_eq!(Latency { device: u32::MAX, ..l }.total(1), u32::MAX);
        assert_eq!(scale_frames(512, 48_000.0, 96_000.0), 1024);
        assert_eq!(scale_frames(512, 0.0, 96_000.0), 512);
    }

    #[test]
    fn float_asbd() {
        let f = float_format(48_000.0, 2);
        assert_eq!(f.mFormatID, kAudioFormatLinearPCM);
        assert_eq!(f.mFormatFlags, 9);
        assert_eq!((f.mBytesPerFrame, f.mBytesPerPacket, f.mFramesPerPacket, f.mBitsPerChannel, f.mChannelsPerFrame), (8, 8, 1, 32, 2));
    }

    #[test]
    fn channel_sum() {
        let mut words = [0u64; 6];
        let null = ptr::null_mut();
        // SAFETY: 48 bytes, 8-aligned, room for a list of two buffers.
        unsafe {
            let p = words.as_mut_ptr().cast::<AudioBufferList>();
            (*p).mNumberBuffers = 2;
            let b = ptr::addr_of_mut!((*p).mBuffers).cast::<AudioBuffer>();
            b.write(AudioBuffer { mNumberChannels: 2, mDataByteSize: 0, mData: null });
            b.add(1).write(AudioBuffer { mNumberChannels: 6, mDataByteSize: 0, mData: null });
        }
        // SAFETY: the words as bytes.
        let bytes = unsafe { slice::from_raw_parts(words.as_ptr().cast::<u8>(), 40) };
        assert_eq!(sum_channels(bytes), 8);
        assert_eq!(sum_channels(&bytes[..24]), 2);
        assert_eq!(sum_channels(&[]), 0);
    }

    #[test]
    fn times() {
        assert_eq!(ticks_to_ns(1000, MachTimebaseInfo { numer: 125, denom: 3 }), 41_666);
        assert_eq!(ticks_to_ns(7, MachTimebaseInfo { numer: 1, denom: 1 }), 7);
        assert_eq!(frames_to_ns(48_000, 48_000), 1_000_000_000);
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
}
