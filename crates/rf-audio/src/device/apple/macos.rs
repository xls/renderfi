//! The macOS half of the CoreAudio host: devices through the AudioObject
//! property API, streams through the HAL output audio unit (AUHAL); the
//! stream half is shared with iOS (see [`super::stream`]). Public Apple APIs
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

use super::ffi::*;
use super::logic::{frames_to_ns, scale_frames, status_text};
use super::stream::{CoreAudioStream, DEFAULT_BUFFER, Unit, fail};
use crate::device::*;
use std::ffi::c_void;
use std::mem::{MaybeUninit, size_of};
use std::ptr;
use std::slice;
use std::sync::Weak;
use std::time::Duration;
use rf_util::time::Instant;

const GLOBAL: u32 = kAudioObjectPropertyScopeGlobal;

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


/// The channel count of a device's stream configuration: the sum of
/// `mNumberChannels` over the buffers of the `AudioBufferList` in `bytes`.
fn sum_channels(bytes: &[u8]) -> u32 {
    let word = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]));
    let Some(n) = word(0) else { return 0 };
    let first = std::mem::offset_of!(AudioBufferList, mBuffers);
    let step = size_of::<AudioBuffer>();
    (0..n as usize).map_while(|i| word(first + i * step)).fold(0u32, |a, c| a.saturating_add(c))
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
        unit.set_format(Direction::Output, rate, channels)?;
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
        let status = unit.attach_output(&info, frames_to_ns(lat.after_io() as u64, device_rate.round().max(1.0) as u32), make)?;
        let listen = Listen::new(dev, id, &status, &self.events, !follow);
        unit.start()?;
        Ok(Box::new(CoreAudioStream { _unit: unit, _keep: Box::new(listen), info, status }))
    }

    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        let dev = resolve_device(config.device.as_ref(), Direction::Input)?;
        let id = get_string(dev, kAudioDevicePropertyDeviceUID).map(DeviceId).unwrap_or_default();
        let mut unit = Unit::new(kAudioUnitSubType_HALOutput)?;
        unit.enable_input()?;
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
        unit.set_format(Direction::Input, rate, channels)?;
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
        let status = unit.attach_input(&info, frames_to_ns(lat.after_io() as u64, rate), make)?;
        let listen = Listen::new(dev, id, &status, &self.events, true);
        unit.start()?;
        Ok(Box::new(CoreAudioStream { _unit: unit, _keep: Box::new(listen), info, status }))
    }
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

const LISTEN_ALL: &[u32] = &[kAudioDeviceProcessorOverload, kAudioDevicePropertyDeviceIsAlive];
const LISTEN_OVERLOAD: &[u32] = &[kAudioDeviceProcessorOverload];

/// The listeners of one stream on its device: overloads (xruns) and, when
/// `alive`, the device going away. A stream drops it after its unit has
/// stopped.
struct Listen {
    dev: AudioObjectID,
    ctx: *mut DevCtx,
    props: &'static [u32],
}

// SAFETY: `ctx` is never written after creation; CoreAudio's thread only
// reads its `Weak`s, and this struct uses only the pointer value (to
// remove the listeners). CoreAudio's API may be called from any thread.
unsafe impl Send for Listen {}

impl Listen {
    /// Adds the listeners. Errors are left: the stream works without them.
    fn new(dev: AudioObjectID, id: DeviceId, status: &Arc<StreamStatus>, events: &Arc<EventQueue>, alive: bool) -> Listen {
        let ctx = Box::into_raw(Box::new(DevCtx { id, status: Arc::downgrade(status), events: Arc::downgrade(events) }));
        let props = if alive { LISTEN_ALL } else { LISTEN_OVERLOAD };
        for &selector in props {
            let a = addr(selector, GLOBAL);
            // SAFETY: `ctx` stays valid for ever (leaked).
            unsafe { AudioObjectAddPropertyListener(dev, &a, device_listener, ctx.cast()) };
        }
        Listen { dev, ctx, props }
    }
}

impl Drop for Listen {
    fn drop(&mut self) {
        for &selector in self.props {
            let a = addr(selector, GLOBAL);
            // SAFETY: the same listener and data as added.
            unsafe { AudioObjectRemovePropertyListener(self.dev, &a, device_listener, self.ctx.cast()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourcc_codes() {
        assert_eq!(kAudioObjectPropertyScopeGlobal, 0x676C_6F62);
        assert_eq!(kAudioUnitSubType_HALOutput, 0x6168_616C);
        assert_eq!(status_text(kAudioHardwareBadDeviceError), "'!dev'");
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
}
