//! Audio devices: list them, open output and input streams, hear about
//! changes.
//!
//! One [`Host`] is one way to reach the sound system: PipeWire or ALSA on
//! Linux, WASAPI on Windows, CoreAudio on macOS and iOS, AAudio on Android,
//! Web Audio in a browser, or the null host (no device, for tests and
//! machines without sound). Every host gives the same
//! public types; the OS code lives in one module per OS behind one `cfg`,
//! like `rf-platform` (DESIGN.md §6.1).
//!
//! Streams run a callback on the audio thread. Opening a stream is in two
//! steps so the callback can be made for the real format with no
//! allocation later: the host agrees a format with the device, then calls
//! the `make` function (on the opening thread) with the [`StreamInfo`], and
//! only then starts the audio thread.
//!
//! Samples in callbacks are always interleaved `f32`. Hosts convert to and
//! from the device's format (see [`convert`]).

pub mod convert;
pub mod log;
pub mod null;
pub mod priority;

// AAudio (Android). Always declared: its pure logic is tested on every OS.
mod android;
// CoreAudio (macOS and iOS). Always declared: its pure logic is tested on
// every OS.
mod apple;
#[cfg(target_os = "linux")]
mod linux;
// Web Audio (wasm32). Always declared: its pure logic is tested on every
// OS.
pub mod web;
#[cfg(windows)]
mod windows;

use std::fmt;
use log::audio_log;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Which sound system a host talks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostKind {
    /// No device: a clock in the program (tests, machines without sound).
    Null,
    /// Linux: PipeWire (libpipewire-0.3, opened at run time).
    PipeWire,
    /// Linux: ALSA (libasound, opened at run time).
    Alsa,
    /// Windows: WASAPI, shared or exclusive mode.
    Wasapi,
    /// macOS and iOS: CoreAudio, through an output audio unit (macOS: the
    /// HAL output unit; iOS: RemoteIO, with the rate and buffer of the
    /// `AVAudioSession`).
    CoreAudio,
    /// Android: AAudio (`libaaudio.so` of the NDK), low-latency streams on
    /// the route the system picks.
    AAudio,
    /// The web (wasm32): Web Audio, an `AudioWorklet` that the page's main
    /// thread fills (see [`web`]).
    WebAudio,
}

impl HostKind {
    /// The hosts this OS has, best first. The null host is always last.
    pub fn available() -> Vec<HostKind> {
        let mut v = Vec::new();
        if cfg!(target_os = "linux") {
            v.extend([HostKind::PipeWire, HostKind::Alsa]);
        }
        if cfg!(windows) {
            v.push(HostKind::Wasapi);
        }
        if cfg!(any(target_os = "macos", target_os = "ios")) {
            v.push(HostKind::CoreAudio);
        }
        if cfg!(target_os = "android") {
            v.push(HostKind::AAudio);
        }
        if cfg!(target_arch = "wasm32") {
            v.push(HostKind::WebAudio);
        }
        v.push(HostKind::Null);
        v
    }

    /// The host for a name, any case: `pipewire` (or `pw`), `alsa`,
    /// `wasapi`, `coreaudio`, `aaudio`, `webaudio` (or `web`), `null`.
    pub fn from_name(name: &str) -> Option<HostKind> {
        Some(match name.to_ascii_lowercase().as_str() {
            "pipewire" | "pw" => HostKind::PipeWire,
            "alsa" => HostKind::Alsa,
            "wasapi" => HostKind::Wasapi,
            "coreaudio" => HostKind::CoreAudio,
            "aaudio" => HostKind::AAudio,
            "webaudio" | "web" => HostKind::WebAudio,
            "null" => HostKind::Null,
            _ => return None,
        })
    }
}

/// A device, as its host names it: a PipeWire node name, an ALSA PCM name,
/// a WASAPI endpoint id, a CoreAudio device UID (macOS), `ios-output` or
/// `ios-input` (iOS has one device each way), `android-output` or
/// `android-input` (the same on Android), `web-output` (the web), or a
/// null device name.
/// It stays the same when the device comes back (unplugged and plugged in).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct DeviceId(pub String);

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Playback or capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    Output,
    Input,
}

/// One device of a host.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    pub id: DeviceId,
    /// A name for people ("Built-in Audio Analog Stereo").
    pub name: String,
    pub direction: Direction,
    /// The system's default device for this direction.
    pub is_default: bool,
    /// The most channels the device has (0 when the host cannot tell).
    pub channels: u16,
    /// The sample rates the device takes. Empty: the host converts any
    /// rate, or cannot tell.
    pub sample_rates: Vec<u32>,
    /// The rate the device runs at now (0 when the host cannot tell).
    pub default_rate: u32,
    /// The smallest and largest buffer in frames, when the host knows.
    pub buffer_range: Option<(u32, u32)>,
    /// The device can be opened for this program alone (WASAPI exclusive
    /// mode, ALSA `hw:` devices).
    pub exclusive: bool,
}

/// What to open. Every field may be left out (`Default`): the default
/// device, its rate, a small buffer, two channels, shared mode.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamConfig {
    /// `None`: the system's default device (and follow it where the host
    /// can: PipeWire and CoreAudio move the stream when the default
    /// changes; AAudio opens it again on the new route).
    pub device: Option<DeviceId>,
    /// `None`: the device's own rate.
    pub sample_rate: Option<u32>,
    /// Frames per callback wanted. `None`: a low-latency size the host
    /// picks (about 128 to 512 frames). The host may round it.
    pub buffer_frames: Option<u32>,
    /// `None`: 2.
    pub channels: Option<u16>,
    /// Ask for the device alone (WASAPI exclusive mode, an ALSA `hw:`
    /// device). Hosts without it open in shared mode and say so in
    /// [`StreamInfo::exclusive`].
    pub exclusive: bool,
    /// The stream's name in the system's mixer ("renderfi" when empty).
    pub name: String,
    /// What kind of sound an output stream plays: how it lives with the
    /// sound of other apps and with the silent switch (iOS, Android).
    /// Desktop systems ignore it. Input streams ignore it.
    pub category: AudioCategory,
}

/// What kind of sound an output stream plays, for the phone systems
/// ([`StreamConfig::category`]). Desktop systems ignore it.
///
/// For the sounds of a UI (taps, clicks, a short tune when a task
/// worked) use [`AudioCategory::Ambient`]: the user's music goes on, and
/// the silent switch mutes them, as it mutes the sounds of a web page in
/// Safari. Use [`AudioCategory::Playback`] for what the user came to hear
/// (music, a podcast, the sound of a video).
///
/// On iOS the category belongs to the whole app (one `AVAudioSession`).
/// The strongest category of the open streams wins, in this order:
/// `Ambient`, `SoloAmbient`, `Playback`, then `PlayAndRecord` once an
/// input stream opens. While streams are open the category only grows;
/// when the last stream closes, it is set again by the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AudioCategory {
    /// The app's main sound. iOS: `AVAudioSessionCategoryPlayback`
    /// (plays with the silent switch on, stops the audio of other apps).
    /// Android: the usage `MEDIA` and the content type `MUSIC`.
    #[default]
    Playback,
    /// Sounds that go with the UI. iOS: `AVAudioSessionCategoryAmbient`
    /// (mixes with the audio of other apps; the silent switch and the
    /// screen lock mute it). Android: the usage `ASSISTANCE_SONIFICATION`
    /// and the content type `SONIFICATION`.
    Ambient,
    /// As [`AudioCategory::Ambient`], but the audio of other apps stops.
    /// iOS: `AVAudioSessionCategorySoloAmbient`. Android: as `Ambient`.
    SoloAmbient,
}

impl StreamConfig {
    /// The channel count to ask for.
    pub fn channel_count(&self) -> u16 {
        self.channels.unwrap_or(2).max(1)
    }

    /// The name to show in the system's mixer.
    pub fn stream_name(&self) -> &str {
        if self.name.is_empty() { "renderfi" } else { &self.name }
    }
}

/// The sample format the device takes. Callbacks always see `f32`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SampleFormat {
    F32,
    I16,
    /// 24-bit samples in 3 bytes.
    I24,
    /// 24-bit samples in the high bits of 4 bytes.
    I24In32,
    I32,
}

impl SampleFormat {
    /// Bytes per sample.
    pub fn bytes(self) -> usize {
        match self {
            SampleFormat::I16 => 2,
            SampleFormat::I24 => 3,
            SampleFormat::F32 | SampleFormat::I24In32 | SampleFormat::I32 => 4,
        }
    }
}

/// What the host and the device agreed on.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamInfo {
    pub host: HostKind,
    pub direction: Direction,
    /// The device opened (the default device's id when none was asked for,
    /// if the host knows it).
    pub device: DeviceId,
    pub sample_rate: u32,
    pub channels: u16,
    /// The usual frames per callback.
    pub buffer_frames: u32,
    /// The most frames one callback can bring. Callbacks never get more.
    pub max_frames: u32,
    /// Output: frames from the callback to the speaker. Input: frames from
    /// the microphone to the callback. Includes the device's own delay
    /// when the host reports it.
    pub latency_frames: u32,
    /// The device's sample format.
    pub format: SampleFormat,
    /// The device is ours alone.
    pub exclusive: bool,
}

impl StreamInfo {
    /// The latency in seconds.
    pub fn latency_seconds(&self) -> f64 {
        self.latency_frames as f64 / self.sample_rate.max(1) as f64
    }
}

/// Timing of one callback.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CallbackInfo {
    /// Frames this stream has moved before this callback.
    pub position: u64,
    /// When the first frame of this callback reaches the speaker (output)
    /// or reached the microphone (input), in nanoseconds of the host's
    /// clock, when the host knows. Hosts that do not know give 0.
    pub host_time_ns: u64,
}

/// The code an output stream runs on the audio thread.
///
/// Rules for `process`: no allocation, no locks, no system calls, no
/// waiting. `out` is interleaved, `out.len()` is frames times `channels`,
/// and frames are never more than [`StreamInfo::max_frames`].
pub trait OutputCallback: Send + 'static {
    fn process(&mut self, out: &mut [f32], channels: usize, info: &CallbackInfo);
}

/// The code an input stream runs on the audio thread (same rules as
/// [`OutputCallback`]).
pub trait InputCallback: Send + 'static {
    fn capture(&mut self, input: &[f32], channels: usize, info: &CallbackInfo);
}

impl<F: FnMut(&mut [f32], usize, &CallbackInfo) + Send + 'static> OutputCallback for F {
    fn process(&mut self, out: &mut [f32], channels: usize, info: &CallbackInfo) {
        self(out, channels, info)
    }
}

/// Something the host tells the app. Read them with [`Host::events`].
#[derive(Clone, Debug, PartialEq)]
pub enum DeviceEvent {
    /// A device came or went, or changed; list them again.
    DevicesChanged,
    /// The system's default device for a direction changed.
    DefaultChanged(Direction),
    /// A stream stopped by itself (its device went away, or the format
    /// changed under it). Drop it and open a new one.
    StreamLost { device: DeviceId, reason: String },
}

/// An error from a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

/// What went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The host's library or service is not there (no PipeWire daemon, no
    /// libasound).
    Unavailable,
    /// No such device.
    NoDevice,
    /// The device does not take this format, rate, buffer or mode.
    Unsupported,
    /// The device is used by another program (exclusive mode).
    Busy,
    /// Any other failure of the system's API.
    System,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Error {
        Error { kind, message: message.into() }
    }
    pub(crate) fn unavailable(m: impl Into<String>) -> Error {
        Error::new(ErrorKind::Unavailable, m)
    }
    pub(crate) fn system(m: impl Into<String>) -> Error {
        Error::new(ErrorKind::System, m)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

impl std::error::Error for Error {}

/// Makes the output callback once the format is known (on the opening
/// thread, before the audio thread starts).
pub type MakeOutput<'a> = Box<dyn FnOnce(&StreamInfo) -> Box<dyn OutputCallback> + 'a>;
/// Makes the input callback once the format is known.
pub type MakeInput<'a> = Box<dyn FnOnce(&StreamInfo) -> Box<dyn InputCallback> + 'a>;

/// What every host does. One implementation per OS module.
pub(crate) trait HostImpl: Send + Sync {
    fn kind(&self) -> HostKind;
    fn devices(&self) -> Result<Vec<DeviceInfo>, Error>;
    fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error>;
    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error>;
    /// How the host found the default device of a direction, for people
    /// (`--list`, `RF_AUDIO_LOG`).
    fn default_reason(&self, direction: Direction) -> String {
        let _ = direction;
        "the device the host marks as the default".into()
    }
}

/// An open stream of a host. Dropping it stops the audio thread and closes
/// the device; drop waits until the callback has returned for the last time.
pub(crate) trait StreamImpl: Send {
    fn info(&self) -> &StreamInfo;
    fn status(&self) -> Arc<StreamStatus>;
    /// Only the null host's hand-run streams have one.
    fn null_clock(&mut self) -> Option<&mut null::NullClock> {
        None
    }
}

/// State a stream shares between its audio thread and the app: how many
/// times the device ran dry, whether it still runs, why it stopped.
#[derive(Debug, Default)]
pub struct StreamStatus {
    xruns: AtomicU32,
    alive: AtomicBool,
    callbacks: AtomicU64,
    frames: AtomicU64,
    /// The peak since the last [`StreamStatus::take_peak`], as f32 bits
    /// (for values >= 0 the bits grow with the value).
    peak: AtomicU32,
    /// Measure the peak (only when `RF_AUDIO_LOG` is on).
    measure: bool,
    error: Mutex<Option<String>>,
}

impl StreamStatus {
    pub(crate) fn new() -> Arc<StreamStatus> {
        StreamStatus::new_measured(log::enabled())
    }
    pub(crate) fn new_measured(measure: bool) -> Arc<StreamStatus> {
        let s = StreamStatus { measure, ..Default::default() };
        s.alive.store(true, Ordering::Relaxed);
        Arc::new(s)
    }
    /// One callback of `frames` frames ran with these samples (what went
    /// to the device, or came from it). Audio thread safe: atomics only,
    /// and the peak only when the log is on.
    pub(crate) fn record(&self, frames: usize, samples: &[f32]) {
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        self.frames.fetch_add(frames as u64, Ordering::Relaxed);
        if self.measure {
            let p = samples.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
            if p.is_finite() {
                self.peak.fetch_max(p.to_bits(), Ordering::Relaxed);
            }
        }
    }
    /// Frames moved so far (by hosts that report them).
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }
    /// The peak since the last call (0 when not measured), and reset.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Ordering::Relaxed))
    }
    /// The device ran dry (output) or overflowed (input). Audio thread safe.
    pub(crate) fn xrun(&self) {
        self.xruns.fetch_add(1, Ordering::Relaxed);
    }
    /// `n` xruns that the system counted (AAudio). Audio thread safe.
    #[cfg_attr(not(any(target_os = "android", target_arch = "wasm32")), allow(dead_code))]
    pub(crate) fn add_xruns(&self, n: u32) {
        if n > 0 {
            self.xruns.fetch_add(n, Ordering::Relaxed);
        }
    }
    /// The stream stopped by itself. Not for the audio thread's hot path
    /// (it locks); call it once, when the stream ends.
    pub(crate) fn fail(&self, reason: impl Into<String>) {
        self.alive.store(false, Ordering::Release);
        if let Ok(mut e) = self.error.lock() {
            *e = Some(reason.into());
        }
    }
    /// How many times the device ran dry or overflowed.
    pub fn xruns(&self) -> u32 {
        self.xruns.load(Ordering::Relaxed)
    }
    /// How many callbacks ran.
    pub fn callbacks(&self) -> u64 {
        self.callbacks.load(Ordering::Relaxed)
    }
    /// False once the stream stopped by itself.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
    /// Why the stream stopped.
    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }
}

/// Events from OS threads to the app, and a function that wakes the app.
#[derive(Default)]
pub(crate) struct EventQueue {
    events: Mutex<Vec<DeviceEvent>>,
    waker: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl EventQueue {
    /// Adds an event (not from the audio callback: it locks). Repeats of
    /// the last event are dropped.
    pub(crate) fn push(&self, e: DeviceEvent) {
        if let Ok(mut v) = self.events.lock()
            && v.last() != Some(&e)
        {
            v.push(e);
        }
        let waker = self.waker.lock().ok().and_then(|w| w.clone());
        if let Some(w) = waker {
            w();
        }
    }
    pub(crate) fn take(&self) -> Vec<DeviceEvent> {
        self.events.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
    }
}

/// A sound system: list devices, open streams, hear about changes.
pub struct Host {
    imp: Box<dyn HostImpl>,
    events: Arc<EventQueue>,
    null_devices: Option<null::DeviceList>,
}

impl Host {
    /// The best host of this OS that works here: PipeWire, then ALSA on
    /// Linux; WASAPI on Windows; CoreAudio on macOS and iOS; AAudio on
    /// Android; Web Audio in a browser. Never the null host: ask for it with [`Host::null`].
    pub fn new() -> Result<Host, Error> {
        let mut last = Error::unavailable("this OS has no audio host");
        for kind in HostKind::available() {
            if kind == HostKind::Null {
                continue;
            }
            match Host::with_kind(kind) {
                Ok(h) => return Ok(h),
                Err(e) => {
                    audio_log!("host {kind:?} cannot be used: {e}");
                    last = e
                }
            }
        }
        Err(last)
    }

    /// A host of one kind. `Unavailable` when this OS or machine has none.
    pub fn with_kind(kind: HostKind) -> Result<Host, Error> {
        let events = Arc::new(EventQueue::default());
        let null_devices = (kind == HostKind::Null).then(null::first_devices);
        let imp: Box<dyn HostImpl> = match kind {
            HostKind::Null => Box::new(null::NullHost::new(null_devices.clone().unwrap_or_default())),
            #[cfg(target_os = "linux")]
            HostKind::PipeWire => linux::pipewire::host(events.clone())?,
            #[cfg(target_os = "linux")]
            HostKind::Alsa => linux::alsa::host(events.clone())?,
            #[cfg(windows)]
            HostKind::Wasapi => windows::host(events.clone())?,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            HostKind::CoreAudio => apple::host(events.clone())?,
            #[cfg(target_os = "android")]
            HostKind::AAudio => android::host(events.clone())?,
            #[cfg(target_arch = "wasm32")]
            HostKind::WebAudio => web::host(events.clone())?,
            #[allow(unreachable_patterns)]
            other => return Err(Error::unavailable(format!("{other:?} is not on this OS"))),
        };
        let host = Host { imp, events, null_devices };
        log::host_opened(&host);
        Ok(host)
    }

    /// The null host: devices that run on a clock in the program, with no
    /// sound. See [`null`].
    pub fn null() -> Host {
        Host::with_kind(HostKind::Null).expect("the null host always opens")
    }

    pub fn kind(&self) -> HostKind {
        self.imp.kind()
    }

    /// Every device, outputs and inputs.
    pub fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
        self.imp.devices()
    }

    /// The system's default device for a direction.
    pub fn default_device(&self, direction: Direction) -> Result<Option<DeviceInfo>, Error> {
        let all = self.devices()?;
        let mut of_dir = all.into_iter().filter(|d| d.direction == direction);
        let first = of_dir.next();
        Ok(match first {
            Some(d) if d.is_default => Some(d),
            Some(d) => Some(of_dir.find(|d| d.is_default).unwrap_or(d)),
            None => None,
        })
    }

    /// How the host found the default device of a direction, for people:
    /// for PipeWire, the `default.audio.sink` metadata and its value.
    pub fn default_reason(&self, direction: Direction) -> String {
        self.imp.default_reason(direction)
    }

    /// Finds a device of a direction by what a person typed: its id, then
    /// its name (any case), then a part of the id or name that only one
    /// device has.
    pub fn find_device(&self, direction: Direction, query: &str) -> Result<DeviceInfo, Error> {
        let all: Vec<DeviceInfo> = self.devices()?.into_iter().filter(|d| d.direction == direction).collect();
        pick_device(&all, query)
    }

    /// Opens an output stream. `make` is called once with the agreed format,
    /// on this thread, before the audio thread starts; what it returns runs
    /// on the audio thread.
    pub fn open_output(&self, config: &StreamConfig, make: impl FnOnce(&StreamInfo) -> Box<dyn OutputCallback>) -> Result<Stream, Error> {
        let imp = self.imp.open_output(config, Box::new(make)).inspect_err(|e| audio_log!("cannot open the output: {e}"))?;
        log::stream_opened(imp.info(), &imp.status());
        Ok(Stream { imp })
    }

    /// Opens an input stream (see [`Host::open_output`]).
    pub fn open_input(&self, config: &StreamConfig, make: impl FnOnce(&StreamInfo) -> Box<dyn InputCallback>) -> Result<Stream, Error> {
        let imp = self.imp.open_input(config, Box::new(make)).inspect_err(|e| audio_log!("cannot open the input: {e}"))?;
        log::stream_opened(imp.info(), &imp.status());
        Ok(Stream { imp })
    }

    /// The events since the last call: devices came or went, the default
    /// changed, a stream was lost.
    pub fn events(&self) -> Vec<DeviceEvent> {
        self.events.take()
    }

    /// A function the host calls (on one of its threads) after it adds an
    /// event, to wake the app's loop.
    pub fn set_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut w) = self.events.waker.lock() {
            *w = Some(Arc::new(waker));
        }
    }

    /// The null host's controls, for tests: add and remove devices, change
    /// the default. `None` for other hosts.
    pub fn null_controls(&self) -> Option<null::NullControls> {
        let devices = self.null_devices.clone()?;
        Some(null::NullControls { events: self.events.clone(), devices })
    }
}

/// An open stream. Drop it to stop: drop returns after the last callback.
pub struct Stream {
    imp: Box<dyn StreamImpl>,
}

impl Stream {
    /// The format, buffer and latency the device runs with.
    pub fn info(&self) -> &StreamInfo {
        self.imp.info()
    }

    /// Xruns, callbacks and whether it still runs.
    pub fn status(&self) -> Arc<StreamStatus> {
        self.imp.status()
    }

    /// The null host's test clock of this stream: run callbacks by hand.
    /// `None` for other hosts and for null streams that run on a thread.
    pub fn null_clock(&mut self) -> Option<&mut null::NullClock> {
        self.imp.null_clock()
    }
}

/// See [`Host::find_device`]. `devices` are of one direction.
fn pick_device(devices: &[DeviceInfo], query: &str) -> Result<DeviceInfo, Error> {
    if let Some(d) = devices.iter().find(|d| d.id.0 == query) {
        return Ok(d.clone());
    }
    if let Some(d) = devices.iter().find(|d| d.name.eq_ignore_ascii_case(query)) {
        return Ok(d.clone());
    }
    let q = query.to_lowercase();
    let hits: Vec<&DeviceInfo> = devices.iter().filter(|d| d.id.0.to_lowercase().contains(&q) || d.name.to_lowercase().contains(&q)).collect();
    match hits.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(Error::new(ErrorKind::NoDevice, format!("no device matches {query:?}"))),
        many => Err(Error::new(ErrorKind::NoDevice, format!("{} devices match {query:?}: {}", many.len(), many.iter().map(|d| d.id.0.as_str()).collect::<Vec<_>>().join(", ")))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str) -> DeviceInfo {
        DeviceInfo { id: DeviceId(id.into()), name: name.into(), direction: Direction::Output, is_default: false, channels: 2, sample_rates: Vec::new(), default_rate: 48_000, buffer_range: None, exclusive: false }
    }

    #[test]
    fn devices_are_found_by_id_name_or_a_unique_part() {
        let list = [dev("alsa_output.pci.hdmi-stereo", "HDMI 2"), dev("alsa_output.usb-Razer.analog-stereo", "Razer Leviathan"), dev("alsa_output.pci.analog-stereo", "Analog Stereo")];
        assert_eq!(pick_device(&list, "alsa_output.pci.hdmi-stereo").unwrap().name, "HDMI 2");
        assert_eq!(pick_device(&list, "razer leviathan").unwrap().id.0, "alsa_output.usb-Razer.analog-stereo");
        assert_eq!(pick_device(&list, "usb").unwrap().name, "Razer Leviathan");
        let e = pick_device(&list, "analog").unwrap_err();
        assert_eq!(e.kind, ErrorKind::NoDevice);
        assert!(e.message.contains("2 devices"), "{}", e.message);
        assert!(pick_device(&list, "bluetooth").is_err());
    }

    #[test]
    fn host_names() {
        assert_eq!(HostKind::from_name("PipeWire"), Some(HostKind::PipeWire));
        assert_eq!(HostKind::from_name("alsa"), Some(HostKind::Alsa));
        assert_eq!(HostKind::from_name("AAudio"), Some(HostKind::AAudio));
        assert_eq!(HostKind::from_name("WebAudio"), Some(HostKind::WebAudio));
        assert_eq!(HostKind::from_name("jack"), None);
    }
}
