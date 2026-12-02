//! The iOS half of the CoreAudio host: the `AVAudioSession` and the
//! RemoteIO unit. The stream half (callbacks, format, unit) is shared with
//! macOS (see [`super::stream`]).
//!
//! - **Devices.** iOS has no device list: the system picks the route
//!   (speaker, headphones, Bluetooth, the built-in microphone). The host
//!   lists one output, `ios-output`, and one input, `ios-input` (when the
//!   session has an input), named after the ports of the current route.
//!   A stream follows the route by itself.
//! - **The session.** It is one per process. The first stream that opens
//!   sets the category (the one of `StreamConfig::category`: `Playback`
//!   by default, `Ambient` or `SoloAmbient`; a stronger one of a later
//!   stream replaces it; `PlayAndRecord` with `DefaultToSpeaker` and
//!   `AllowBluetoothA2DP` once an input opens), its
//!   preferred rate and IO buffer duration, and makes the session active.
//!   Later streams take the rate and buffer that are set. When the last
//!   stream closes, the session is made inactive, so other apps may play
//!   again. Nothing is set at launch.
//! - **Rates.** An output stream runs at the rate asked for (RemoteIO
//!   converts); an input stream runs at the session's rate, as on macOS.
//! - **Events.** A route change gives `DevicesChanged` and
//!   `DefaultChanged` for both directions. An interruption (a call, an
//!   alarm, another app's audio, the app being suspended) stops the IO
//!   units: every open stream ends with `StreamLost`. On `StreamLost`, open
//!   the stream again at once; when that fails with `Busy` (a call goes
//!   on), try again at the next `DevicesChanged`, which the host sends
//!   when an interruption ends. iOS does not always send that end (not
//!   after a suspension: the begin comes late, when the app runs again).
//!   A reset of the media services ends every stream the same way.
//!
//! What the app's Info.plist needs: `NSMicrophoneUsageDescription` to
//! record (iOS ends an app without it when it opens the microphone; the
//! user is asked the first time), and `UIBackgroundModes` with `audio` to
//! play in the background.
//!
//! Threads: session notifications come on a thread of the system. They
//! only lock the host's own state and push events; they make no session
//! call.
//!
//! Open work: streams are not restarted by themselves after an
//! interruption, and the end of an interruption is not always sent; an
//! output and an input stream are two RemoteIO units (a
//! single duplex unit may be needed on some devices); with an input open,
//! `PlayAndRecord` stops the audio of other apps also for `Ambient`
//! streams; not run on a device yet.

use super::ffi::*;
use super::logic::{Category, INPUT_ID, OUTPUT_ID, buffer_seconds, device_id, route_change_events, scale_frames, seconds_to_frames, seconds_to_ns};
use super::stream::{CoreAudioStream, DEFAULT_BUFFER, Unit};
use crate::device::*;
use rf_objc::{Bool, ClassBuilder, Id, NO, NSInteger, NSUInteger, Pool, Sel, YES, array_items, class, encoding, error_text, imp, msg, sel, string_from};
use std::sync::{Mutex, MutexGuard, Once, Weak};

/// The most frames RemoteIO brings in one callback while the screen is
/// locked (Apple's Technical Q&A QA1606), in hardware frames.
const LOCKED_SLICE: u32 = 4096;

// ---------------------------------------------------------------------------
// The session state of the process.
// ---------------------------------------------------------------------------

/// An open stream, for the notification handlers.
struct Open {
    key: u64,
    device: DeviceId,
    status: Weak<StreamStatus>,
    events: Weak<EventQueue>,
}

/// What the host knows of the session. The session is one per process, so
/// this is too. No session call is made while it is locked.
struct Session {
    outputs: usize,
    inputs: usize,
    /// The category we set, `None` when no stream is open.
    category: Option<Category>,
    streams: Vec<Open>,
    next_key: u64,
    /// The event queues of the hosts, for route changes.
    hosts: Vec<Weak<EventQueue>>,
}

static SESSION: Mutex<Session> = Mutex::new(Session { outputs: 0, inputs: 0, category: None, streams: Vec::new(), next_key: 0, hosts: Vec::new() });

/// Held by an opening or closing stream while it talks to the session, so
/// two streams do not change it at the same time. The notification
/// handlers never take it.
static CHANGE: Mutex<()> = Mutex::new(());

/// Locks, also after a panic in another holder (the state stays usable).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// AVAudioSession calls.
// ---------------------------------------------------------------------------

/// `[AVAudioSession sharedInstance]`.
fn shared() -> Result<Id, Error> {
    let cls = class!("AVAudioSession");
    if cls.is_null() {
        return Err(Error::unavailable("CoreAudio: no AVAudioSession"));
    }
    // SAFETY: a class method without arguments; the instance lives for ever.
    let s = unsafe { msg![Id; cls, "sharedInstance"] };
    if s.is_null() { Err(Error::unavailable("CoreAudio: no AVAudioSession")) } else { Ok(s) }
}

/// The error of a call that returned NO with an `NSError`.
fn session_error(kind: ErrorKind, what: &str, err: Id) -> Error {
    // SAFETY: nil or the NSError the call gave.
    Error::new(kind, format!("CoreAudio: {what}: {}", unsafe { error_text(err) }))
}

fn set_category(session: Id, c: Category) -> Result<(), Error> {
    // SAFETY: the values of `NSString *const` globals of AVFAudio.
    let name = unsafe {
        match c {
            Category::Ambient => AVAudioSessionCategoryAmbient,
            Category::SoloAmbient => AVAudioSessionCategorySoloAmbient,
            Category::Playback => AVAudioSessionCategoryPlayback,
            Category::PlayAndRecord => AVAudioSessionCategoryPlayAndRecord,
        }
    };
    let mut err: Id = rf_objc::NIL;
    // SAFETY: `setCategory:withOptions:error:` takes an NSString, an
    // NSUInteger and an `NSError **`.
    let ok = unsafe { msg![Bool; session, "setCategory:withOptions:error:", name, c.options() as NSUInteger, &mut err as *mut Id] };
    if ok.get() { Ok(()) } else { Err(session_error(ErrorKind::System, &format!("set the category {c:?}"), err)) }
}

/// Asks for the rate and the buffer of `config`. The session may give
/// others; errors are left (the defaults work).
fn prefer(session: Id, config: &StreamConfig) {
    let mut err: Id = rf_objc::NIL;
    if let Some(rate) = config.sample_rate {
        // SAFETY: `setPreferredSampleRate:error:` takes a double and an
        // `NSError **`.
        unsafe { msg![Bool; session, "setPreferredSampleRate:error:", rate as f64, &mut err as *mut Id] };
    }
    // SAFETY: a property getter returning a double.
    let now = unsafe { msg![f64; session, "sampleRate"] };
    let rate = config.sample_rate.map(f64::from).filter(|r| *r > 0.0).unwrap_or(if now > 0.0 { now } else { 48_000.0 });
    let seconds = buffer_seconds(config.buffer_frames.unwrap_or(DEFAULT_BUFFER), rate);
    // SAFETY: `setPreferredIOBufferDuration:error:` takes an
    // NSTimeInterval (double) and an `NSError **`.
    unsafe { msg![Bool; session, "setPreferredIOBufferDuration:error:", seconds, &mut err as *mut Id] };
}

fn activate(session: Id) -> Result<(), Error> {
    let mut err: Id = rf_objc::NIL;
    // SAFETY: `setActive:error:` takes a BOOL and an `NSError **`.
    let ok = unsafe { msg![Bool; session, "setActive:error:", YES, &mut err as *mut Id] };
    // Another app holds the audio (a call): the device is busy.
    if ok.get() { Ok(()) } else { Err(session_error(ErrorKind::Busy, "activate the audio session", err)) }
}

fn deactivate(session: Id) {
    let mut err: Id = rf_objc::NIL;
    // SAFETY: `setActive:withOptions:error:` takes a BOOL, an NSUInteger
    // and an `NSError **`. A failure leaves the session active: nothing
    // to do about it.
    unsafe { msg![Bool; session, "setActive:withOptions:error:", NO, AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation, &mut err as *mut Id] };
}

/// What the active session runs with.
struct Now {
    /// The hardware rate.
    rate: f64,
    /// The IO buffer in hardware frames.
    buffer: u32,
    /// Seconds from the IO time stamp to the speaker.
    output_latency: f64,
    /// Seconds from the microphone to the IO time stamp.
    input_latency: f64,
    output_channels: u16,
    input_channels: u16,
}

fn now(session: Id) -> Now {
    let channels = |n: NSInteger| n.clamp(0, u16::MAX as NSInteger) as u16;
    // SAFETY: property getters of AVAudioSession: doubles and NSIntegers.
    unsafe {
        let rate = msg![f64; session, "sampleRate"];
        Now {
            rate,
            buffer: seconds_to_frames(msg![f64; session, "IOBufferDuration"], rate).max(1),
            output_latency: msg![f64; session, "outputLatency"],
            input_latency: msg![f64; session, "inputLatency"],
            output_channels: channels(msg![NSInteger; session, "outputNumberOfChannels"]),
            input_channels: channels(msg![NSInteger; session, "inputNumberOfChannels"]),
        }
    }
}

/// The name of the first port of the current route on one side
/// ("Speaker", "AirPods", "iPhone Microphone").
fn port_name(session: Id, direction: Direction) -> Option<String> {
    // SAFETY: `currentRoute` is an AVAudioSessionRouteDescription; its
    // `outputs` and `inputs` are NSArrays of port descriptions, whose
    // `portName` is an NSString.
    unsafe {
        let route = msg![Id; session, "currentRoute"];
        let ports = match direction {
            Direction::Output => msg![Id; route, "outputs"],
            Direction::Input => msg![Id; route, "inputs"],
        };
        let first = *array_items(ports).first()?;
        Some(string_from(msg![Id; first, "portName"])).filter(|s| !s.is_empty())
    }
}

// ---------------------------------------------------------------------------
// A stream's hold on the session.
// ---------------------------------------------------------------------------

/// Counts a stream in the session while it lives. Made before the unit
/// and dropped after it: the last one makes the session inactive.
struct Hold {
    direction: Direction,
    key: Option<u64>,
}

impl Hold {
    /// Sets the category the open streams need, the preferred rate and
    /// buffer (first stream only), and makes the session active.
    fn acquire(direction: Direction, config: &StreamConfig) -> Result<Hold, Error> {
        let _change = lock(&CHANGE);
        let _pool = Pool::new();
        let session = shared()?;
        let (to_set, first) = {
            let s = lock(&SESSION);
            (Category::to_set(s.inputs + (direction == Direction::Input) as usize, s.category, Category::of(config.category)), s.outputs + s.inputs == 0)
        };
        if let Some(c) = to_set {
            set_category(session, c)?;
            lock(&SESSION).category = Some(c);
        }
        if first {
            prefer(session, config);
        }
        // Also when other streams are open: after an interruption the
        // session is inactive.
        activate(session)?;
        let mut s = lock(&SESSION);
        match direction {
            Direction::Output => s.outputs += 1,
            Direction::Input => s.inputs += 1,
        }
        Ok(Hold { direction, key: None })
    }

    /// Lets the notification handlers end this stream.
    fn register(&mut self, device: DeviceId, status: &Arc<StreamStatus>, events: &Arc<EventQueue>) {
        let mut s = lock(&SESSION);
        let key = s.next_key;
        s.next_key += 1;
        s.streams.push(Open { key, device, status: Arc::downgrade(status), events: Arc::downgrade(events) });
        self.key = Some(key);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let _change = lock(&CHANGE);
        let last = {
            let mut s = lock(&SESSION);
            if let Some(key) = self.key {
                s.streams.retain(|o| o.key != key);
            }
            match self.direction {
                Direction::Output => s.outputs = s.outputs.saturating_sub(1),
                Direction::Input => s.inputs = s.inputs.saturating_sub(1),
            }
            let last = s.outputs + s.inputs == 0;
            if last {
                s.category = None;
            }
            last
        };
        if last {
            let _pool = Pool::new();
            if let Ok(session) = shared() {
                deactivate(session);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Notifications.
// ---------------------------------------------------------------------------

/// A number in a notification's `userInfo`.
///
/// # Safety
/// `note` is a live NSNotification, `key` a live NSString.
unsafe fn info_number(note: Id, key: Id) -> Option<NSUInteger> {
    // SAFETY: as promised; `objectForKey:` gives an NSNumber or nil.
    unsafe {
        let info = msg![Id; note, "userInfo"];
        let n = msg![Id; info, "objectForKey:", key];
        (!n.is_null()).then(|| msg![NSUInteger; n, "unsignedIntegerValue"])
    }
}

/// Pushes events to every live host.
fn tell_hosts(events: &[DeviceEvent]) {
    let queues: Vec<Arc<EventQueue>> = {
        let mut s = lock(&SESSION);
        s.hosts.retain(|h| h.strong_count() > 0);
        s.hosts.iter().filter_map(Weak::upgrade).collect()
    };
    for q in queues {
        for e in events {
            q.push(e.clone());
        }
    }
}

/// Ends every open stream with `StreamLost`.
fn lose_streams(reason: &str) {
    let lost: Vec<(DeviceId, Arc<EventQueue>)> = {
        let s = lock(&SESSION);
        s.streams
            .iter()
            .filter_map(|o| {
                let status = o.status.upgrade()?;
                if !status.is_alive() {
                    return None;
                }
                status.fail(reason);
                Some((o.device.clone(), o.events.upgrade()?))
            })
            .collect()
    };
    // Pushed after the lock: the waker is the app's code.
    for (device, events) in lost {
        events.push(DeviceEvent::StreamLost { device, reason: reason.into() });
    }
}

extern "C" fn on_interruption(_this: Id, _cmd: Sel, note: Id) {
    let _pool = Pool::new();
    // SAFETY: a live notification; the key is an NSString global.
    let kind = unsafe { info_number(note, AVAudioSessionInterruptionTypeKey) };
    if kind == Some(AVAudioSessionInterruptionTypeBegan) {
        lose_streams("an interruption (a call, an alarm or another app) stopped the audio");
    } else {
        // Ended: streams may be opened again.
        tell_hosts(&[DeviceEvent::DevicesChanged]);
    }
}

extern "C" fn on_route_change(_this: Id, _cmd: Sel, note: Id) {
    let _pool = Pool::new();
    // SAFETY: a live notification; the key is an NSString global.
    let reason = unsafe { info_number(note, AVAudioSessionRouteChangeReasonKey) }.unwrap_or(0);
    tell_hosts(&route_change_events(reason));
}

extern "C" fn on_media_reset(_this: Id, _cmd: Sel, _note: Id) {
    lose_streams("the media services of the system were reset");
    // The category must be set again by the next stream.
    lock(&SESSION).category = None;
    tell_hosts(&[DeviceEvent::DevicesChanged]);
}

/// Adds our observer of the session's notifications, once per process. It
/// is never removed (it holds no state of its own).
fn observe(session: Id) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: NSObject is a class; the methods have the C signature
        // `void (id, SEL, NSNotification *)` that NSNotificationCenter
        // calls them with; the names and the session are live objects.
        unsafe {
            let Some(mut b) = ClassBuilder::new(c"RfAudioSessionObserver", class!("NSObject")) else { return };
            type Handler = extern "C" fn(Id, Sel, Id);
            b.add_method(sel!("interruption:"), imp!(on_interruption: Handler), &[encoding::VOID, encoding::ID]);
            b.add_method(sel!("routeChange:"), imp!(on_route_change: Handler), &[encoding::VOID, encoding::ID]);
            b.add_method(sel!("mediaReset:"), imp!(on_media_reset: Handler), &[encoding::VOID, encoding::ID]);
            let observer = rf_objc::new(b.register());
            let center = msg![Id; class!("NSNotificationCenter"), "defaultCenter"];
            msg![(); center, "addObserver:selector:name:object:", observer, sel!("interruption:"), AVAudioSessionInterruptionNotification, session];
            msg![(); center, "addObserver:selector:name:object:", observer, sel!("routeChange:"), AVAudioSessionRouteChangeNotification, session];
            msg![(); center, "addObserver:selector:name:object:", observer, sel!("mediaReset:"), AVAudioSessionMediaServicesWereResetNotification, session];
        }
    });
}

// ---------------------------------------------------------------------------
// The host.
// ---------------------------------------------------------------------------

struct IosHost {
    events: Arc<EventQueue>,
}

pub(crate) fn host(events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
    let _pool = Pool::new();
    let session = shared()?;
    observe(session);
    lock(&SESSION).hosts.push(Arc::downgrade(&events));
    Ok(Box::new(IosHost { events }))
}

impl HostImpl for IosHost {
    fn kind(&self) -> HostKind {
        HostKind::CoreAudio
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
        let _pool = Pool::new();
        let session = shared()?;
        let n = now(session);
        let rate = n.rate.round().max(0.0) as u32;
        let info = |direction: Direction, channels: u16, sample_rates: Vec<u32>| DeviceInfo {
            id: DeviceId(match direction {
                Direction::Output => OUTPUT_ID.into(),
                Direction::Input => INPUT_ID.into(),
            }),
            name: port_name(session, direction).unwrap_or_else(|| format!("Default {}", if direction == Direction::Output { "output" } else { "input" })),
            direction,
            is_default: true,
            channels,
            sample_rates,
            default_rate: rate,
            buffer_range: None,
            exclusive: false,
        };
        // The output converts any rate; the input runs at the session's.
        let mut out = vec![info(Direction::Output, n.output_channels, Vec::new())];
        // SAFETY: a BOOL property getter.
        if unsafe { msg![Bool; session, "isInputAvailable"] }.get() {
            out.push(info(Direction::Input, n.input_channels, if rate > 0 { vec![rate] } else { Vec::new() }));
        }
        Ok(out)
    }

    fn default_reason(&self, direction: Direction) -> String {
        let _ = direction;
        "the route the system picks (AVAudioSession currentRoute)".into()
    }

    fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        let id = device_id(config.device.as_ref(), Direction::Output)?;
        // Made first, dropped last: after the unit has stopped.
        let mut hold = Hold::acquire(Direction::Output, config)?;
        let _pool = Pool::new();
        let n = now(shared()?);
        if n.rate <= 0.0 {
            return Err(Error::system("CoreAudio: the audio session has no sample rate"));
        }
        // RemoteIO converts from our rate to the hardware's.
        let rate = config.sample_rate.unwrap_or(n.rate.round() as u32).max(1);
        let channels = config.channel_count();
        let mut unit = Unit::new(kAudioUnitSubType_RemoteIO)?;
        unit.set_format(Direction::Output, rate, channels)?;
        let to_ours = |frames: u32| scale_frames(frames, n.rate, rate as f64);
        let max_frames = unit.ensure_max_frames(to_ours(n.buffer.max(LOCKED_SLICE)))?;
        let buffer = to_ours(n.buffer).max(1);
        let info = StreamInfo {
            host: HostKind::CoreAudio,
            direction: Direction::Output,
            device: id.clone(),
            sample_rate: rate,
            channels,
            buffer_frames: buffer,
            max_frames,
            latency_frames: buffer.saturating_add(seconds_to_frames(n.output_latency, rate as f64)),
            format: SampleFormat::F32,
            exclusive: false,
        };
        let status = unit.attach_output(&info, seconds_to_ns(n.output_latency), make)?;
        hold.register(id, &status, &self.events);
        unit.start()?;
        Ok(Box::new(CoreAudioStream { _unit: unit, _keep: Box::new(hold), info, status }))
    }

    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        let id = device_id(config.device.as_ref(), Direction::Input)?;
        let mut hold = Hold::acquire(Direction::Input, config)?;
        let _pool = Pool::new();
        let session = shared()?;
        // SAFETY: a BOOL property getter.
        if !unsafe { msg![Bool; session, "isInputAvailable"] }.get() {
            return Err(Error::new(ErrorKind::NoDevice, "CoreAudio: this device has no audio input now"));
        }
        let n = now(session);
        // As on macOS, the input runs at the hardware's rate.
        let rate = n.rate.round().max(0.0) as u32;
        if rate == 0 {
            return Err(Error::system("CoreAudio: the audio session has no sample rate"));
        }
        let channels = config.channel_count().min(n.input_channels.max(1));
        let mut unit = Unit::new(kAudioUnitSubType_RemoteIO)?;
        unit.enable_input()?;
        unit.set_format(Direction::Input, rate, channels)?;
        let max_frames = unit.ensure_max_frames(n.buffer.max(LOCKED_SLICE))?;
        let info = StreamInfo {
            host: HostKind::CoreAudio,
            direction: Direction::Input,
            device: id.clone(),
            sample_rate: rate,
            channels,
            buffer_frames: n.buffer,
            max_frames,
            latency_frames: n.buffer.saturating_add(seconds_to_frames(n.input_latency, rate as f64)),
            format: SampleFormat::F32,
            exclusive: false,
        };
        let status = unit.attach_input(&info, seconds_to_ns(n.input_latency), make)?;
        hold.register(id, &status, &self.events);
        unit.start()?;
        Ok(Box::new(CoreAudioStream { _unit: unit, _keep: Box::new(hold), info, status }))
    }
}
