//! The null host: devices with no sound, for tests and machines without
//! audio.
//!
//! Two devices of each direction:
//!
//! - `null:clock` (the default): a **test clock**. Nothing runs by itself;
//!   the test calls [`NullClock::run`] (through [`Stream::null_clock`]) and
//!   the callback runs right there, on the test's thread, in buffer-sized
//!   steps. Results are the same on every run.
//! - `null:thread`: a thread that runs the callback at the speed a real
//!   device would (for running an app without a sound card). The output
//!   goes nowhere; the input is silence.
//!
//! [`NullControls`] adds and removes devices and changes the default, so
//! tests can check how an app follows device changes.
//!
//! [`Stream::null_clock`]: super::Stream::null_clock

use super::*;
use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;
use std::time::Duration;
use rf_util::time::Instant;

/// The id of the test-clock devices.
pub const CLOCK: &str = "null:clock";
/// The id of the devices that run on their own thread.
pub const THREAD: &str = "null:thread";

fn device(id: &str, name: &str, direction: Direction, is_default: bool) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(id.into()),
        name: name.into(),
        direction,
        is_default,
        channels: 2,
        sample_rates: vec![44_100, 48_000, 88_200, 96_000],
        default_rate: 48_000,
        buffer_range: Some((16, 8192)),
        exclusive: true,
    }
}

/// The devices of one null host (each host has its own list, so tests
/// that run at the same time do not see each other's changes).
pub(crate) type DeviceList = Arc<Mutex<Vec<DeviceInfo>>>;

pub(crate) fn first_devices() -> DeviceList {
    Arc::new(Mutex::new(vec![
        device(CLOCK, "Null output (test clock)", Direction::Output, true),
        device(THREAD, "Null output (own thread)", Direction::Output, false),
        device(CLOCK, "Null input (test clock)", Direction::Input, true),
        device(THREAD, "Null input (own thread)", Direction::Input, false),
    ]))
}

fn lock(d: &DeviceList) -> std::sync::MutexGuard<'_, Vec<DeviceInfo>> {
    d.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct NullHost {
    devices: DeviceList,
}

impl NullHost {
    pub(crate) fn new(devices: DeviceList) -> NullHost {
        NullHost { devices }
    }
}

/// Changes the null host's devices, for tests. Every change sends the
/// matching [`DeviceEvent`] to the host it came from.
pub struct NullControls {
    pub(crate) events: Arc<EventQueue>,
    pub(crate) devices: DeviceList,
}

impl NullControls {
    /// Adds a device (a test-clock device under another id).
    pub fn add_device(&self, id: &str, name: &str, direction: Direction) {
        lock(&self.devices).push(device(id, name, direction, false));
        self.events.push(DeviceEvent::DevicesChanged);
    }

    /// Removes a device.
    pub fn remove_device(&self, id: &str, direction: Direction) {
        lock(&self.devices).retain(|d| !(d.id.0 == id && d.direction == direction));
        self.events.push(DeviceEvent::DevicesChanged);
    }

    /// Makes a device the default of its direction.
    pub fn set_default(&self, id: &str, direction: Direction) {
        for d in lock(&self.devices).iter_mut().filter(|d| d.direction == direction) {
            d.is_default = d.id.0 == id;
        }
        self.events.push(DeviceEvent::DefaultChanged(direction));
    }

    /// Puts the four first devices back.
    pub fn reset(&self) {
        let fresh = first_devices();
        *lock(&self.devices) = std::mem::take(&mut *lock(&fresh));
        self.events.push(DeviceEvent::DevicesChanged);
    }
}

fn negotiate(list: &DeviceList, config: &StreamConfig, direction: Direction) -> Result<(StreamInfo, bool), Error> {
    let id = match &config.device {
        Some(id) => id.clone(),
        None => lock(list).iter().find(|d| d.direction == direction && d.is_default).map(|d| d.id.clone()).unwrap_or(DeviceId(CLOCK.into())),
    };
    let known = lock(list).iter().any(|d| d.direction == direction && d.id == id);
    if !known {
        return Err(Error::new(ErrorKind::NoDevice, format!("no null device {id}")));
    }
    let buffer = config.buffer_frames.unwrap_or(128).clamp(16, 8192);
    let threaded = id.0 == THREAD;
    let info = StreamInfo {
        host: HostKind::Null,
        direction,
        device: id,
        sample_rate: config.sample_rate.unwrap_or(48_000),
        channels: config.channel_count(),
        buffer_frames: buffer,
        max_frames: buffer,
        latency_frames: buffer,
        format: SampleFormat::F32,
        exclusive: config.exclusive,
    };
    Ok((info, threaded))
}

impl HostImpl for NullHost {
    fn kind(&self) -> HostKind {
        HostKind::Null
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
        Ok(lock(&self.devices).clone())
    }

    fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        let (info, threaded) = negotiate(&self.devices, config, Direction::Output)?;
        let cb = make(&info);
        let clock = NullClock::new(info.clone(), Callback::Output(cb));
        if threaded { Ok(Box::new(ThreadStream::start(clock))) } else { Ok(Box::new(clock)) }
    }

    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        let (info, threaded) = negotiate(&self.devices, config, Direction::Input)?;
        let cb = make(&info);
        let clock = NullClock::new(info.clone(), Callback::Input(cb));
        if threaded { Ok(Box::new(ThreadStream::start(clock))) } else { Ok(Box::new(clock)) }
    }
}

enum Callback {
    Output(Box<dyn OutputCallback>),
    Input(Box<dyn InputCallback>),
}

/// A stream that runs only when told to: the test clock.
///
/// Make one through the null host ([`Stream::null_clock`]), or directly
/// with [`NullClock::output`] for benchmarks and tests that need no host.
///
/// [`Stream::null_clock`]: super::Stream::null_clock
pub struct NullClock {
    info: StreamInfo,
    cb: Callback,
    buffer: Vec<f32>,
    position: u64,
    status: Arc<StreamStatus>,
    /// The input that the next input callbacks get (interleaved), used up
    /// as they run; silence after it.
    input: Vec<f32>,
}

impl NullClock {
    fn new(info: StreamInfo, cb: Callback) -> NullClock {
        let n = info.max_frames as usize * info.channels as usize;
        NullClock { info, cb, buffer: vec![0.0; n], position: 0, status: StreamStatus::new(), input: Vec::new() }
    }

    /// A test-clock output stream with no host: `sample_rate`,
    /// `buffer_frames` per callback, `channels`.
    pub fn output(sample_rate: u32, buffer_frames: u32, channels: u16, cb: Box<dyn OutputCallback>) -> NullClock {
        let info = StreamInfo {
            host: HostKind::Null,
            direction: Direction::Output,
            device: DeviceId(CLOCK.into()),
            sample_rate,
            channels,
            buffer_frames,
            max_frames: buffer_frames,
            latency_frames: buffer_frames,
            format: SampleFormat::F32,
            exclusive: false,
        };
        NullClock::new(info, Callback::Output(cb))
    }

    /// The stream's format.
    pub fn info(&self) -> &StreamInfo {
        &self.info
    }

    /// Frames run so far.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Runs callbacks for `frames` frames, in steps of the buffer size (the
    /// last step may be shorter). Output streams: `sink` gets each
    /// callback's interleaved output. Input streams: each callback gets the
    /// next part of what [`NullClock::feed`] gave, then silence; `sink`
    /// gets nothing.
    pub fn run(&mut self, frames: u64, mut sink: impl FnMut(&[f32])) {
        let ch = self.info.channels as usize;
        let mut left = frames;
        while left > 0 {
            let n = left.min(self.info.buffer_frames as u64) as usize;
            let info = CallbackInfo { position: self.position, host_time_ns: self.position * 1_000_000_000 / self.info.sample_rate.max(1) as u64 };
            let buf = &mut self.buffer[..n * ch];
            match &mut self.cb {
                Callback::Output(cb) => {
                    buf.fill(0.0);
                    cb.process(buf, ch, &info);
                    sink(buf);
                }
                Callback::Input(cb) => {
                    let take = (n * ch).min(self.input.len());
                    buf[..take].copy_from_slice(&self.input[..take]);
                    buf[take..].fill(0.0);
                    self.input.drain(..take);
                    cb.capture(buf, ch, &info);
                }
            }
            self.status.record(n, buf);
            self.position += n as u64;
            left -= n as u64;
        }
    }

    /// Runs `frames` frames of an output stream and returns the output
    /// (interleaved).
    pub fn render(&mut self, frames: u64) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames as usize * self.info.channels as usize);
        self.run(frames, |b| out.extend_from_slice(b));
        out
    }

    /// Queues interleaved samples for the next input callbacks.
    pub fn feed(&mut self, samples: &[f32]) {
        self.input.extend_from_slice(samples);
    }
}

impl StreamImpl for NullClock {
    fn info(&self) -> &StreamInfo {
        &self.info
    }
    fn status(&self) -> Arc<StreamStatus> {
        self.status.clone()
    }
    fn null_clock(&mut self) -> Option<&mut NullClock> {
        Some(self)
    }
}

/// A null stream on its own thread, at the speed of a real device.
struct ThreadStream {
    info: StreamInfo,
    status: Arc<StreamStatus>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ThreadStream {
    fn start(mut clock: NullClock) -> ThreadStream {
        let info = clock.info.clone();
        let status = clock.status.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("rf-audio null".into())
            .spawn(move || {
                // no real-time priority: this thread makes no sound, and tests
                // should not ask the system (rtkit) for anything
                let period = Duration::from_nanos(clock.info.buffer_frames as u64 * 1_000_000_000 / clock.info.sample_rate.max(1) as u64);
                let start = Instant::now();
                let mut n: u32 = 0;
                while !stop2.load(Ordering::Acquire) {
                    let frames = clock.info.buffer_frames as u64;
                    clock.run(frames, |_| {});
                    n = n.wrapping_add(1);
                    let next = start + period * n;
                    let now = Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    } else if now - next > period * 4 {
                        // far behind (the machine was busy): count it and catch up
                        clock.status.xrun();
                        n = ((now - start).as_nanos() / period.as_nanos().max(1)) as u32;
                    }
                }
            })
            .expect("spawn the null audio thread");
        ThreadStream { info, status, stop, thread: Some(thread) }
    }
}

impl StreamImpl for ThreadStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }
    fn status(&self) -> Arc<StreamStatus> {
        self.status.clone()
    }
}

impl Drop for ThreadStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
