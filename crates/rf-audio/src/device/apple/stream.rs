//! The stream half of the CoreAudio host, the same on macOS (AUHAL, the
//! default output unit) and iOS (RemoteIO): the audio unit, the render
//! and input callbacks, the stream format, time stamps and errors.
//!
//! An OS half makes the [`Unit`] of its subtype, sets the device side
//! (macOS: the device, its rate and buffer; iOS: the session), fills a
//! [`StreamInfo`], then calls [`Unit::attach_output`] or
//! [`Unit::attach_input`] and [`Unit::start`].

// The SDK's constant names are kept, also where they are match patterns.
#![allow(non_upper_case_globals)]

use super::ffi::*;
use super::logic::{frames_to_ns, scatter, status_text};
use crate::device::*;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::slice;

/// Frames per callback when the config does not say.
pub const DEFAULT_BUFFER: u32 = 256;

/// Interleaved, packed, native-endian `f32` PCM.
pub fn float_format(rate: f64, channels: u32) -> AudioStreamBasicDescription {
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

/// Mach host time ticks to nanoseconds.
pub fn ticks_to_ns(ticks: u64, tb: MachTimebaseInfo) -> u64 {
    (ticks as u128 * tb.numer as u128 / tb.denom.max(1) as u128).min(u64::MAX as u128) as u64
}

/// The error kind of an `OSStatus`.
pub fn error_kind(r: OSStatus) -> ErrorKind {
    match r {
        kAudioHardwareBadDeviceError => ErrorKind::NoDevice,
        kAudioDevicePermissionsError => ErrorKind::Busy,
        kAudioDeviceUnsupportedFormatError | kAudioUnitErr_FormatNotSupported | kAudioUnitErr_InvalidPropertyValue | kAudioHardwareUnsupportedOperationError => ErrorKind::Unsupported,
        _ => ErrorKind::System,
    }
}

pub fn fail(what: &str, r: OSStatus) -> Error {
    Error::new(error_kind(r), format!("CoreAudio: {what}: {}", status_text(r)))
}

pub fn check(r: OSStatus, what: &str) -> Result<(), Error> {
    if r == 0 { Ok(()) } else { Err(fail(what, r)) }
}

pub fn timebase() -> MachTimebaseInfo {
    let mut tb = MachTimebaseInfo::default();
    // SAFETY: a valid out pointer.
    unsafe { mach_timebase_info(&mut tb) };
    tb
}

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

enum State {
    None,
    Out(*mut OutState),
    In(*mut InState),
}

/// An audio unit and what CoreAudio holds pointers to. Drop tears it all
/// down in order, also for a stream that failed half way through opening.
pub struct Unit {
    pub raw: AudioUnit,
    initialized: bool,
    state: State,
}

// SAFETY: the unit and the state are used by one thread at a time: the
// owner of the stream, and CoreAudio's IO thread only between start and
// stop. CoreAudio's API may be called from any thread. The callbacks in the
// state are `Send`.
unsafe impl Send for Unit {}

impl Unit {
    /// A new output unit of Apple's of this subtype (AUHAL, the default
    /// output unit, RemoteIO).
    pub fn new(subtype: u32) -> Result<Unit, Error> {
        let desc = AudioComponentDescription { componentType: kAudioUnitType_Output, componentSubType: subtype, componentManufacturer: kAudioUnitManufacturer_Apple, componentFlags: 0, componentFlagsMask: 0 };
        // SAFETY: a valid description; null asks for the first match.
        let comp = unsafe { AudioComponentFindNext(ptr::null_mut(), &desc) };
        if comp.is_null() {
            return Err(Error::unavailable("CoreAudio: no output audio unit"));
        }
        let mut raw: AudioUnit = ptr::null_mut();
        // SAFETY: a found component and a valid out pointer.
        check(unsafe { AudioComponentInstanceNew(comp, &mut raw) }, "AudioComponentInstanceNew")?;
        Ok(Unit { raw, initialized: false, state: State::None })
    }

    pub fn set<T>(&self, prop: u32, scope: u32, element: u32, value: &T) -> Result<(), OSStatus> {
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

    /// Turns the unit into an input unit: element 1 (the input side) on,
    /// element 0 (the output side) off. The same on AUHAL and RemoteIO.
    pub fn enable_input(&self) -> Result<(), Error> {
        self.set(kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Input, 1, &1u32).map_err(|r| fail("enable input", r))?;
        self.set(kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Output, 0, &0u32).map_err(|r| fail("disable output", r))
    }

    /// Sets our client format: what the render callback gives (output,
    /// element 0, input scope) or what the input callback gets (input,
    /// element 1, output scope).
    pub fn set_format(&self, direction: Direction, rate: u32, channels: u16) -> Result<(), Error> {
        let format = float_format(rate as f64, channels as u32);
        let (scope, element) = match direction {
            Direction::Output => (kAudioUnitScope_Input, 0),
            Direction::Input => (kAudioUnitScope_Output, 1),
        };
        self.set(kAudioUnitProperty_StreamFormat, scope, element, &format).map_err(|r| fail("set the stream format", r))
    }

    /// Makes the unit take at least `frames` (plus room for rate
    /// conversion) per callback and returns its maximum. Before
    /// `initialize`.
    pub fn ensure_max_frames(&self, frames: u32) -> Result<u32, Error> {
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

    /// Gives the unit our render callback, initializes it and makes the
    /// app's callback for `info`. The format is set; the unit is not
    /// started. `latency_ns` is the delay from the IO time stamp to the
    /// speaker.
    pub fn attach_output(&mut self, info: &StreamInfo, latency_ns: u64, make: MakeOutput<'_>) -> Result<Arc<StreamStatus>, Error> {
        let status = StreamStatus::new();
        let (channels, max_frames) = (info.channels as usize, info.max_frames as usize);
        let state = Box::into_raw(Box::new(OutState {
            cb: None,
            channels,
            max_frames,
            rate: info.sample_rate,
            scratch: vec![0.0; max_frames * channels],
            position: 0,
            timebase: timebase(),
            latency_ns,
            status: status.clone(),
        }));
        self.state = State::Out(state);
        let cbs = AURenderCallbackStruct { inputProc: render, inputProcRefCon: state.cast() };
        self.set(kAudioUnitProperty_SetRenderCallback, kAudioUnitScope_Input, 0, &cbs).map_err(|r| fail("set the render callback", r))?;
        self.initialize()?;
        let cb = make(info);
        // SAFETY: the unit is not started, so the IO thread does not use the
        // state yet; this thread is its only user.
        unsafe { (*state).cb = Some(cb) };
        Ok(status)
    }

    /// Like [`Unit::attach_output`], for an input unit. `latency_ns` is
    /// the delay from the microphone to the IO time stamp.
    pub fn attach_input(&mut self, info: &StreamInfo, latency_ns: u64, make: MakeInput<'_>) -> Result<Arc<StreamStatus>, Error> {
        let status = StreamStatus::new();
        let (channels, max_frames) = (info.channels as usize, info.max_frames as usize);
        let empty = AudioBuffer { mNumberChannels: 0, mDataByteSize: 0, mData: ptr::null_mut() };
        let state = Box::into_raw(Box::new(InState {
            cb: None,
            unit: self.raw,
            channels,
            max_frames,
            buf: vec![0.0; max_frames * channels],
            list: AudioBufferList { mNumberBuffers: 1, mBuffers: [empty] },
            position: 0,
            timebase: timebase(),
            latency_ns,
            status: status.clone(),
        }));
        self.state = State::In(state);
        let cbs = AURenderCallbackStruct { inputProc: capture, inputProcRefCon: state.cast() };
        self.set(kAudioOutputUnitProperty_SetInputCallback, kAudioUnitScope_Global, 0, &cbs).map_err(|r| fail("set the input callback", r))?;
        self.initialize()?;
        let cb = make(info);
        // SAFETY: as in `attach_output`.
        unsafe { (*state).cb = Some(cb) };
        Ok(status)
    }

    pub fn start(&self) -> Result<(), Error> {
        // SAFETY: our unit, initialized, with its state in place.
        check(unsafe { AudioOutputUnitStart(self.raw) }, "AudioOutputUnitStart")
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
        // SAFETY: the unit is gone, so nothing else holds these pointers;
        // they came from `Box::into_raw`.
        match std::mem::replace(&mut self.state, State::None) {
            State::None => {}
            State::Out(p) => drop(unsafe { Box::from_raw(p) }),
            State::In(p) => drop(unsafe { Box::from_raw(p) }),
        }
    }
}

/// An open stream of the CoreAudio host.
pub struct CoreAudioStream {
    /// Dropped first: stops the unit before the rest goes.
    pub _unit: Unit,
    /// What the OS half keeps until the unit has stopped (macOS: the
    /// device listener; iOS: the stream's hold on the audio session).
    pub _keep: Box<dyn Send>,
    pub info: StreamInfo,
    pub status: Arc<StreamStatus>,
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
        assert_eq!(status_text(kAudioHardwareBadDeviceError), "'!dev'");
        assert_eq!(error_kind(kAudioHardwareBadDeviceError), ErrorKind::NoDevice);
        assert_eq!(error_kind(kAudioUnitErr_FormatNotSupported), ErrorKind::Unsupported);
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
    fn float_asbd() {
        let f = float_format(48_000.0, 2);
        assert_eq!(f.mFormatID, kAudioFormatLinearPCM);
        assert_eq!(f.mFormatFlags, 9);
        assert_eq!((f.mBytesPerFrame, f.mBytesPerPacket, f.mFramesPerPacket, f.mBitsPerChannel, f.mChannelsPerFrame), (8, 8, 1, 32, 2));
    }

    #[test]
    fn times() {
        assert_eq!(ticks_to_ns(1000, MachTimebaseInfo { numer: 125, denom: 3 }), 41_666);
        assert_eq!(ticks_to_ns(7, MachTimebaseInfo { numer: 1, denom: 1 }), 7);
    }
}
