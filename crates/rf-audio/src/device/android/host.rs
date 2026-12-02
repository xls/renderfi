//! The AAudio host and its streams (see [`super`] for the design).

use super::ffi::*;
use super::logic::*;
use crate::device::log::audio_log;
use crate::device::*;
use std::cell::UnsafeCell;
use std::ffi::{CStr, c_void};
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize};
use std::sync::{MutexGuard, OnceLock, Weak};
use std::thread::{JoinHandle, Thread};

/// The data callback asks for a new time stamp once in this many calls,
/// and counts frames from the last one in between.
const TIMESTAMP_EVERY: u32 = 16;

/// The text added to an error when an input stream does not open.
const INPUT_HINT: &str = "an input needs the RECORD_AUDIO permission in the manifest, granted by the user at run time";

/// Locks, also after a panic in another holder.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// An AAudio result code for people ("AAUDIO_ERROR_DISCONNECTED").
fn result_text(code: i32) -> String {
    // SAFETY: AAudio returns a static C string for every code.
    let p = unsafe { AAudio_convertResultToText(code) };
    if p.is_null() {
        return code.to_string();
    }
    // SAFETY: non-null, a static C string.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn fail(what: &str, code: i32) -> Error {
    Error::new(error_kind(code), format!("AAudio: {what}: {}", result_text(code)))
}

// ---------------------------------------------------------------------------
// Opening and closing AAudio streams.
// ---------------------------------------------------------------------------

/// Everything needed to open (and open again) one stream.
#[derive(Clone)]
struct Params {
    direction: Direction,
    /// `None`: the device's rate.
    rate: Option<u32>,
    /// 0: the device's channels (only for the device list).
    channels: u16,
    exclusive: bool,
    /// Output buffer frames asked for.
    buffer: Option<u32>,
    /// The usage and content type of an output stream.
    category: AudioCategory,
}

/// A stream AAudio opened, and what it agreed to.
struct Opened {
    raw: *mut AAudioStream,
    rate: u32,
    channels: u16,
    float: bool,
    exclusive: bool,
    burst: u32,
    capacity: u32,
    per_callback: i32,
    /// The output buffer in frames (input: AAudio's).
    buffer: u32,
}

/// The callbacks of a stream: the data callback's gate and the error
/// callback's key.
#[derive(Clone, Copy)]
struct Callbacks {
    gate: *const Gate,
    key: u64,
}

/// Opens an AAudio stream (not started). Without `callbacks` it is only
/// for asking the device (the device list).
fn open_raw(p: &Params, callbacks: Option<Callbacks>) -> Result<Opened, Error> {
    let mut b: *mut AAudioStreamBuilder = ptr::null_mut();
    // SAFETY: a valid out pointer.
    let r = unsafe { AAudio_createStreamBuilder(&mut b) };
    if r != AAUDIO_OK || b.is_null() {
        return Err(fail("create a stream builder", r));
    }
    let mut raw: *mut AAudioStream = ptr::null_mut();
    // SAFETY: a live builder; the callback pointers stay valid while the
    // stream lives (the stream's owner frees them after closing it); the
    // builder is deleted once, after the stream is opened.
    let r = unsafe {
        AAudioStreamBuilder_setDirection(b, if p.direction == Direction::Output { AAUDIO_DIRECTION_OUTPUT } else { AAUDIO_DIRECTION_INPUT });
        AAudioStreamBuilder_setPerformanceMode(b, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY);
        AAudioStreamBuilder_setSharingMode(b, if p.exclusive { AAUDIO_SHARING_MODE_EXCLUSIVE } else { AAUDIO_SHARING_MODE_SHARED });
        AAudioStreamBuilder_setFormat(b, AAUDIO_FORMAT_PCM_FLOAT);
        AAudioStreamBuilder_setChannelCount(b, p.channels as i32);
        AAudioStreamBuilder_setSampleRate(b, p.rate.map_or(AAUDIO_UNSPECIFIED, |r| r.min(i32::MAX as u32) as i32));
        if p.direction == Direction::Output {
            let (usage, content) = usage(p.category);
            AAudioStreamBuilder_setUsage(b, usage);
            AAudioStreamBuilder_setContentType(b, content);
        }
        if let Some(c) = callbacks {
            AAudioStreamBuilder_setDataCallback(b, Some(on_data), c.gate.cast_mut().cast());
            // The key, not a pointer: the error callback may come late.
            AAudioStreamBuilder_setErrorCallback(b, Some(on_error), c.key as usize as *mut c_void);
        }
        let r = AAudioStreamBuilder_openStream(b, &mut raw);
        AAudioStreamBuilder_delete(b);
        r
    };
    if r != AAUDIO_OK || raw.is_null() {
        let mut e = fail(&format!("open the {:?} stream", p.direction), r);
        if p.direction == Direction::Input {
            e.message = format!("{} ({INPUT_HINT})", e.message);
        }
        return Err(e);
    }
    // SAFETY: an open stream; getters only.
    let mut o = unsafe {
        Opened {
            raw,
            rate: AAudioStream_getSampleRate(raw).max(0) as u32,
            channels: AAudioStream_getChannelCount(raw).clamp(0, u16::MAX as i32) as u16,
            float: AAudioStream_getFormat(raw) == AAUDIO_FORMAT_PCM_FLOAT,
            exclusive: AAudioStream_getSharingMode(raw) == AAUDIO_SHARING_MODE_EXCLUSIVE,
            burst: AAudioStream_getFramesPerBurst(raw).max(0) as u32,
            capacity: AAudioStream_getBufferCapacityInFrames(raw).max(0) as u32,
            per_callback: AAudioStream_getFramesPerDataCallback(raw),
            buffer: AAudioStream_getBufferSizeInFrames(raw).max(0) as u32,
        }
    };
    if callbacks.is_some() && p.direction == Direction::Output {
        let want = buffer_size(p.buffer, o.burst, o.capacity);
        // SAFETY: an open stream. It returns the size set, or an error.
        let got = unsafe { AAudioStream_setBufferSizeInFrames(raw, want.min(i32::MAX as u32) as i32) };
        if got > 0 {
            o.buffer = got as u32;
        }
    }
    Ok(o)
}

/// Stops and closes a stream. Not from an AAudio callback. The caller
/// shuts the stream's [`Gate`] first: AAudio.h does not promise that no
/// data callback runs after the stop, or after `AAudioStream_close`
/// returns (it says that some may still run after
/// `AAudioStream_release` on a legacy stream).
fn close_raw(raw: *mut AAudioStream) {
    // SAFETY: an open stream that no other thread closes; requestStop is
    // fine in any state (a disconnected stream returns an error).
    unsafe {
        AAudioStream_requestStop(raw);
        let mut state = AAudioStream_getState(raw);
        let mut waits = 0;
        while still_running(state) && waits < 10 {
            let mut next = state;
            if AAudioStream_waitForStateChange(raw, state, &mut next, 100_000_000) != AAUDIO_OK {
                break;
            }
            state = next;
            waits += 1;
        }
        AAudioStream_close(raw);
    }
}

// ---------------------------------------------------------------------------
// The data callback.
// ---------------------------------------------------------------------------

enum Callback {
    /// Before `make` ran (the stream is not started before that).
    None,
    Output(Box<dyn OutputCallback>),
    Input(Box<dyn InputCallback>),
}

/// What the data callback uses. One for the stream's whole life, also
/// across reopens. The [`Gate`] decides who may touch it.
struct Inner {
    cb: Callback,
    channels: usize,
    max_frames: usize,
    rate: u32,
    /// Frames given to the app, across reopens.
    position: u64,
    /// Frames of the current AAudio stream (0 after a reopen).
    stream_frames: i64,
    /// AAudio's xrun count of the current stream, as last read.
    xruns_seen: i32,
    /// The last time stamp of the current stream: (frame, ns).
    timestamp: Option<(i64, i64)>,
    /// Callbacks until the time stamp is asked for again.
    timestamp_in: u32,
    status: Arc<StreamStatus>,
}

impl Inner {
    /// Forgets what belonged to the last AAudio stream.
    fn new_stream(&mut self) {
        self.stream_frames = 0;
        self.xruns_seen = 0;
        self.timestamp = None;
        self.timestamp_in = 0;
    }
}

/// Guards [`Inner`] across reopens. A data callback uses `inner` only
/// while its AAudio stream is the `current` one, and marks that time with
/// `busy`. Before a stream is closed, [`Gate::shut`] clears `current` and
/// waits until no callback is busy: after that, a late callback of the
/// old stream gives silence and does not touch `inner`, so the watcher and
/// the opening thread may use it. Sequentially consistent on both sides
/// (each stores, then loads the other's flag), so one of them always sees
/// the other.
struct Gate {
    /// The AAudio stream whose callbacks may use `inner` (0: none).
    current: AtomicUsize,
    /// A data callback uses `inner` now.
    busy: AtomicBool,
    output: bool,
    inner: UnsafeCell<Inner>,
}

// SAFETY: `inner` is used by one thread at a time, by the rules of the
// gate; the rest is atomics.
unsafe impl Sync for Gate {}

impl Gate {
    /// A data callback of `stream` may use `inner` (call `leave` after).
    fn enter(&self, stream: *mut AAudioStream) -> bool {
        self.busy.store(true, Ordering::SeqCst);
        if self.current.load(Ordering::SeqCst) == stream as usize {
            return true;
        }
        self.busy.store(false, Ordering::SeqCst);
        false
    }

    fn leave(&self) {
        self.busy.store(false, Ordering::SeqCst);
    }

    /// Lets the callbacks of `stream` use `inner` (before it starts).
    fn open(&self, stream: *mut AAudioStream) {
        self.current.store(stream as usize, Ordering::SeqCst);
    }

    /// No callback uses `inner` after this, until `open`. Waits for a
    /// callback that runs now (at most one buffer).
    fn shut(&self) {
        self.current.store(0, Ordering::SeqCst);
        while self.busy.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
    }

    /// The state, for the thread that holds the gate shut.
    ///
    /// # Safety
    /// The gate is shut (or was never opened), and no other thread uses the
    /// state now.
    #[allow(clippy::mut_from_ref)]
    unsafe fn inner_mut(&self) -> &mut Inner {
        // SAFETY: as promised by the caller.
        unsafe { &mut *self.inner.get() }
    }
}

/// The data callback (AAudio's real-time thread).
unsafe extern "C" fn on_data(stream: *mut AAudioStream, user: *mut c_void, data: *mut c_void, frames: i32) -> i32 {
    // SAFETY: `user` is the stream's Gate. It lives until after the last
    // AAudio stream of it is closed.
    let gate = unsafe { &*user.cast::<Gate>() };
    if !gate.enter(stream) {
        // A late callback of a stream that is being closed.
        if gate.output {
            // SAFETY: a getter; the buffer holds `frames` frames of the
            // stream's channels.
            let ch = unsafe { AAudioStream_getChannelCount(stream) }.max(1) as usize;
            unsafe { slice::from_raw_parts_mut(data.cast::<f32>(), frames.max(0) as usize * ch) }.fill(0.0);
        }
        return AAUDIO_CALLBACK_RESULT_CONTINUE;
    }
    // SAFETY: the gate lets this callback use the state: AAudio calls it on
    // one thread, one call at a time, and other threads wait for `leave`.
    let st = unsafe { &mut *gate.inner.get() };
    let n = frames.max(0) as usize;
    let ch = st.channels.max(1);
    // SAFETY: getters are allowed in the data callback; they read counters
    // and need no lock (AAudio.h).
    let xruns = unsafe { AAudioStream_getXRunCount(stream) };
    st.status.add_xruns(new_xruns(st.xruns_seen, xruns));
    st.xruns_seen = st.xruns_seen.max(xruns);
    if st.timestamp_in == 0 {
        let (mut frame, mut ns) = (0i64, 0i64);
        // SAFETY: as above; an error (not started yet) leaves the values.
        if unsafe { AAudioStream_getTimestamp(stream, CLOCK_MONOTONIC, &mut frame, &mut ns) } == AAUDIO_OK {
            st.timestamp = Some((frame, ns));
        }
        st.timestamp_in = TIMESTAMP_EVERY;
    }
    st.timestamp_in -= 1;
    let (timestamp, first, rate) = (st.timestamp, st.stream_frames, st.rate);
    let time = |done: usize| timestamp.map_or(0, |(f, t)| frame_time_ns(f, t, first + done as i64, rate));
    let step = st.max_frames.max(1) * ch;
    let mut done = 0;
    if gate.output {
        // SAFETY: AAudio gives room for `frames` frames of `channels` f32
        // (the format and channel count read back when the stream opened).
        let out = unsafe { slice::from_raw_parts_mut(data.cast::<f32>(), n * ch) };
        match &mut st.cb {
            Callback::Output(cb) => {
                for chunk in out.chunks_mut(step) {
                    cb.process(chunk, ch, &CallbackInfo { position: st.position, host_time_ns: time(done) });
                    let k = chunk.len() / ch;
                    st.position += k as u64;
                    done += k;
                }
            }
            _ => out.fill(0.0),
        }
        st.status.record(n, out);
    } else {
        // SAFETY: as above, `frames` frames of input. The buffer is read
        // only (AAudio.h): no `&mut` to it.
        let input = unsafe { slice::from_raw_parts(data.cast::<f32>().cast_const(), n * ch) };
        if let Callback::Input(cb) = &mut st.cb {
            for chunk in input.chunks(step) {
                cb.capture(chunk, ch, &CallbackInfo { position: st.position, host_time_ns: time(done) });
                let k = chunk.len() / ch;
                st.position += k as u64;
                done += k;
            }
        }
        st.status.record(n, input);
    }
    st.stream_frames += n as i64;
    gate.leave();
    AAUDIO_CALLBACK_RESULT_CONTINUE
}

// ---------------------------------------------------------------------------
// The error callback and the watcher.
// ---------------------------------------------------------------------------

/// A pointer that is moved between threads by the rules written where it
/// is used.
struct Ptr<T>(*mut T);
// SAFETY: an `AAudioStream` is only started, stopped and closed under the
// `stream` lock; AAudio's API may be called from any thread.
unsafe impl<T> Send for Ptr<T> {}
// SAFETY: as above.
unsafe impl<T> Sync for Ptr<T> {}

/// What a stream shares with its watcher and the error callback.
struct Shared {
    params: Params,
    /// The data callback's state. Its address is the callback's user data:
    /// it lives as long as `Shared` (after the last AAudio stream closed).
    gate: Gate,
    key: u64,
    /// The AAudio stream that runs now (null when none).
    stream: Mutex<Ptr<AAudioStream>>,
    /// The AAudio stream that reported an error (0: none), and the error.
    failed: AtomicUsize,
    error: AtomicI32,
    quit: AtomicBool,
    watcher: OnceLock<Thread>,
    device: DeviceId,
    status: Arc<StreamStatus>,
    events: Arc<EventQueue>,
}

/// The open streams by key, for the error callback. A key that is not here
/// (a stream that closed) is ignored.
static STREAMS: Mutex<Vec<(u64, Weak<Shared>)>> = Mutex::new(Vec::new());
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// The error callback (an AAudio thread). It must not stop or close the
/// stream: it only wakes the stream's watcher.
unsafe extern "C" fn on_error(stream: *mut AAudioStream, user: *mut c_void, error: i32) {
    let key = user as usize as u64;
    let shared = lock(&STREAMS).iter().find(|(k, _)| *k == key).and_then(|(_, w)| w.upgrade());
    if let Some(sh) = shared {
        sh.error.store(error, Ordering::Release);
        sh.failed.store(stream as usize, Ordering::Release);
        if let Some(t) = sh.watcher.get() {
            t.unpark();
        }
    }
}

impl Shared {
    /// Ends the stream: the app hears `StreamLost`.
    fn lose(&self, reason: String) {
        audio_log!("AAudio: the {:?} stream is lost: {reason}", self.params.direction);
        self.status.fail(reason.clone());
        self.events.push(DeviceEvent::StreamLost { device: self.device.clone(), reason });
    }

    /// Opens and starts a new AAudio stream with the agreed format, for the
    /// same app callback. The old one is closed.
    fn reopen(&self) -> Result<*mut AAudioStream, String> {
        // SAFETY: the gate is shut (the old stream is closed, the new one
        // not open), and only the watcher calls this.
        let inner = unsafe { self.gate.inner_mut() };
        inner.new_stream();
        let (rate, channels) = (inner.rate, inner.channels as u16);
        // The format the app's callback was made for.
        let params = Params { rate: Some(rate), channels, ..self.params.clone() };
        let o = open_raw(&params, Some(Callbacks { gate: &self.gate, key: self.key })).map_err(|e| e.message)?;
        if let Err(e) = check_reopened(rate, channels, o.rate, o.channels, o.float) {
            close_raw(o.raw);
            return Err(e);
        }
        self.gate.open(o.raw);
        // SAFETY: an open stream with its callbacks set.
        let r = unsafe { AAudioStream_requestStart(o.raw) };
        if r != AAUDIO_OK {
            self.gate.shut();
            close_raw(o.raw);
            return Err(fail("start the new stream", r).message);
        }
        audio_log!("AAudio: the {:?} stream is open again: {} Hz, {} channels, burst {}, buffer {}, exclusive {}", self.params.direction, o.rate, o.channels, o.burst, o.buffer, o.exclusive);
        Ok(o.raw)
    }
}

/// The watcher thread of one stream: sleeps until the error callback wakes
/// it, then closes the failed stream and opens a new one (or ends the
/// stream). Returns when the stream is dropped.
fn watch(sh: Arc<Shared>) {
    loop {
        if sh.quit.load(Ordering::Acquire) {
            return;
        }
        let failed = sh.failed.swap(0, Ordering::AcqRel);
        if failed == 0 {
            std::thread::park();
            continue;
        }
        let code = sh.error.load(Ordering::Acquire);
        let mut cur = lock(&sh.stream);
        if cur.0 as usize != failed {
            // An error of a stream that is already closed.
            continue;
        }
        audio_log!("AAudio: the {:?} stream reported {}", sh.params.direction, result_text(code));
        sh.gate.shut();
        close_raw(cur.0);
        cur.0 = ptr::null_mut();
        if recovery(code) == Recovery::Lose {
            drop(cur);
            sh.lose(format!("AAudio: the stream stopped: {}", result_text(code)));
            return;
        }
        let mut last = String::new();
        let mut attempt = 0;
        while let Some(delay) = reopen_delay(attempt) {
            if !delay.is_zero() {
                std::thread::park_timeout(delay);
            }
            if sh.quit.load(Ordering::Acquire) {
                return;
            }
            match sh.reopen() {
                Ok(raw) => {
                    cur.0 = raw;
                    break;
                }
                Err(e) => {
                    audio_log!("AAudio: reopen attempt {} failed: {e}", attempt + 1);
                    last = e;
                    attempt += 1;
                }
            }
        }
        drop(cur);
        if reopen_delay(attempt).is_none() {
            sh.lose(format!("AAudio: the device went away and no new stream opened: {last}"));
            return;
        }
        // The stream follows the new route, as on iOS.
        sh.events.push(DeviceEvent::DevicesChanged);
        sh.events.push(DeviceEvent::DefaultChanged(sh.params.direction));
    }
}

// ---------------------------------------------------------------------------
// The stream.
// ---------------------------------------------------------------------------

struct AAudioStreamHandle {
    info: StreamInfo,
    shared: Arc<Shared>,
    watcher: Option<JoinHandle<()>>,
}

impl StreamImpl for AAudioStreamHandle {
    fn info(&self) -> &StreamInfo {
        &self.info
    }
    fn status(&self) -> Arc<StreamStatus> {
        self.shared.status.clone()
    }
}

impl Drop for AAudioStreamHandle {
    fn drop(&mut self) {
        let sh = &self.shared;
        sh.quit.store(true, Ordering::Release);
        if let Some(t) = self.watcher.take() {
            t.thread().unpark();
            let _ = t.join();
        }
        sh.gate.shut();
        let raw = std::mem::replace(&mut lock(&sh.stream).0, ptr::null_mut());
        if !raw.is_null() {
            close_raw(raw);
        }
        lock(&STREAMS).retain(|(k, _)| *k != sh.key);
        // The gate, and the app's callback in it, go with the last `Shared`.
    }
}

// ---------------------------------------------------------------------------
// The host.
// ---------------------------------------------------------------------------

struct AAudioHost {
    events: Arc<EventQueue>,
}

pub(crate) fn host(events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
    Ok(Box::new(AAudioHost { events }))
}

impl AAudioHost {
    fn open(&self, config: &StreamConfig, direction: Direction, make: impl FnOnce(&StreamInfo) -> Callback) -> Result<Box<dyn StreamImpl>, Error> {
        let device = device_id(config.device.as_ref(), direction)?;
        let status = StreamStatus::new();
        let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
        let params = Params { direction, rate: config.sample_rate, channels: config.channel_count(), exclusive: config.exclusive, buffer: config.buffer_frames, category: config.category };
        audio_log!("AAudio: open {direction:?}: rate {:?}, {} channels, buffer {:?}, exclusive {}, {:?}", params.rate, params.channels, params.buffer, params.exclusive, params.category);
        let inner = Inner { cb: Callback::None, channels: 0, max_frames: 0, rate: 0, position: 0, stream_frames: 0, xruns_seen: 0, timestamp: None, timestamp_in: 0, status: status.clone() };
        let shared = Arc::new(Shared {
            params: params.clone(),
            gate: Gate { current: AtomicUsize::new(0), busy: AtomicBool::new(false), output: direction == Direction::Output, inner: UnsafeCell::new(inner) },
            key,
            stream: Mutex::new(Ptr(ptr::null_mut())),
            failed: AtomicUsize::new(0),
            error: AtomicI32::new(0),
            quit: AtomicBool::new(false),
            watcher: OnceLock::new(),
            device: device.clone(),
            status,
            events: self.events.clone(),
        });
        let o = open_raw(&params, Some(Callbacks { gate: &shared.gate, key }))?;
        lock(&shared.stream).0 = o.raw;
        let info = StreamInfo {
            host: HostKind::AAudio,
            direction,
            device,
            sample_rate: o.rate,
            channels: o.channels,
            buffer_frames: callback_frames(o.per_callback, o.burst as i32),
            max_frames: max_frames(o.burst, o.capacity, o.buffer),
            latency_frames: latency_frames(direction, o.buffer, o.burst),
            format: SampleFormat::F32,
            exclusive: o.exclusive,
        };
        // From here on the handle closes the stream on an error.
        let mut handle = AAudioStreamHandle { info, shared: shared.clone(), watcher: None };
        if !o.float {
            return Err(Error::new(ErrorKind::Unsupported, "AAudio: the device does not take float samples"));
        }
        if o.rate == 0 || o.channels == 0 {
            return Err(Error::system("AAudio: the stream has no rate or no channels"));
        }
        {
            // SAFETY: the gate was never opened: this thread is the only
            // user of the state.
            let st = unsafe { shared.gate.inner_mut() };
            st.channels = o.channels as usize;
            st.max_frames = handle.info.max_frames as usize;
            st.rate = o.rate;
            st.cb = make(&handle.info);
        }
        lock(&STREAMS).push((key, Arc::downgrade(&shared)));
        let watcher = std::thread::Builder::new()
            .name("rf-audio aaudio".into())
            .spawn({
                let sh = shared.clone();
                move || watch(sh)
            })
            .map_err(|e| Error::system(format!("AAudio: cannot start the watcher thread: {e}")))?;
        let _ = shared.watcher.set(watcher.thread().clone());
        handle.watcher = Some(watcher);
        shared.gate.open(o.raw);
        // SAFETY: an open stream with its callbacks and state in place.
        let r = unsafe { AAudioStream_requestStart(o.raw) };
        if r != AAUDIO_OK {
            return Err(fail("start the stream", r));
        }
        Ok(Box::new(handle))
    }
}

impl HostImpl for AAudioHost {
    fn kind(&self) -> HostKind {
        HostKind::AAudio
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
        // Ask the output by opening a stream (not started) with the
        // device's own rate and channels.
        let probe = Params { direction: Direction::Output, rate: None, channels: 0, exclusive: false, buffer: None, category: AudioCategory::Playback };
        let out = open_raw(&probe, None).ok().inspect(|o| close_raw(o.raw));
        let info = |direction: Direction, name: &str| DeviceInfo {
            id: device_id(None, direction).unwrap_or_default(),
            name: name.into(),
            direction,
            is_default: true,
            channels: 0,
            // AAudio converts any rate.
            sample_rates: Vec::new(),
            default_rate: 0,
            buffer_range: None,
            exclusive: false,
        };
        let mut output = info(Direction::Output, "Default output");
        if let Some(o) = out {
            output.channels = o.channels;
            output.default_rate = o.rate;
            output.buffer_range = (o.burst > 0).then_some((o.burst, o.capacity.max(o.burst)));
        }
        Ok(vec![output, info(Direction::Input, "Default input")])
    }

    fn default_reason(&self, direction: Direction) -> String {
        let _ = direction;
        "the route the system picks (AAudio opens the default device; the NDK has no device list)".into()
    }

    fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        self.open(config, Direction::Output, |info| Callback::Output(make(info)))
    }

    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        self.open(config, Direction::Input, |info| Callback::Input(make(info)))
    }
}
