//! ALSA host: libasound, opened at run time (or linked with the
//! `alsa-linked` feature), no crates. The fallback when PipeWire is not
//! running.
//!
//! - **Devices** come from the PCM name hints (`snd_device_name_hint`):
//!   `default`, the plugin devices and the `hw:`/`plughw:` devices. Opening
//!   a device is the only sure way to learn its channels and rates, and
//!   listing must not open devices, so `channels` is 0 and the rate list is
//!   empty. `hw:` devices are for this program alone (exclusive).
//! - **Streams** run on an audio thread of our own, promoted to real-time
//!   priority (`SCHED_FIFO`, else rtkit). Blocking `snd_pcm_writei` and
//!   `snd_pcm_readi` pace the thread; xruns are counted and recovered with
//!   `snd_pcm_recover`. Formats tried: float, S32, S24 in 3 bytes, S16.
//! - **No change events**: ALSA has no device monitor without udev. The
//!   app can list again when it wants; a stream whose device goes away
//!   ends with [`DeviceEvent::StreamLost`].

use super::super::*;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr;
use std::thread::JoinHandle;

rf_syslib::syslib! {
    struct Asound {
        dynamic: ["libasound.so.2", "libasound.so"],
        linked_if: feature = "alsa-linked",
        link: "asound",
        fn snd_pcm_open(pcm: *mut *mut c_void, name: *const c_char, stream: c_int, mode: c_int) -> c_int;
        fn snd_pcm_close(pcm: *mut c_void) -> c_int;
        fn snd_pcm_hw_params_malloc(p: *mut *mut c_void) -> c_int;
        fn snd_pcm_hw_params_free(p: *mut c_void);
        fn snd_pcm_hw_params_any(pcm: *mut c_void, p: *mut c_void) -> c_int;
        fn snd_pcm_hw_params_set_access(pcm: *mut c_void, p: *mut c_void, access: c_int) -> c_int;
        fn snd_pcm_hw_params_test_format(pcm: *mut c_void, p: *mut c_void, format: c_int) -> c_int;
        fn snd_pcm_hw_params_set_format(pcm: *mut c_void, p: *mut c_void, format: c_int) -> c_int;
        fn snd_pcm_hw_params_set_channels_near(pcm: *mut c_void, p: *mut c_void, ch: *mut c_uint) -> c_int;
        fn snd_pcm_hw_params_set_rate_near(pcm: *mut c_void, p: *mut c_void, rate: *mut c_uint, dir: *mut c_int) -> c_int;
        fn snd_pcm_hw_params_set_period_size_near(pcm: *mut c_void, p: *mut c_void, frames: *mut c_ulong, dir: *mut c_int) -> c_int;
        fn snd_pcm_hw_params_set_buffer_size_near(pcm: *mut c_void, p: *mut c_void, frames: *mut c_ulong) -> c_int;
        fn snd_pcm_hw_params(pcm: *mut c_void, p: *mut c_void) -> c_int;
        fn snd_pcm_hw_params_get_period_size(p: *const c_void, frames: *mut c_ulong, dir: *mut c_int) -> c_int;
        fn snd_pcm_hw_params_get_buffer_size(p: *const c_void, frames: *mut c_ulong) -> c_int;
        fn snd_pcm_sw_params_malloc(p: *mut *mut c_void) -> c_int;
        fn snd_pcm_sw_params_free(p: *mut c_void);
        fn snd_pcm_sw_params_current(pcm: *mut c_void, p: *mut c_void) -> c_int;
        fn snd_pcm_sw_params_set_start_threshold(pcm: *mut c_void, p: *mut c_void, frames: c_ulong) -> c_int;
        fn snd_pcm_sw_params_set_avail_min(pcm: *mut c_void, p: *mut c_void, frames: c_ulong) -> c_int;
        fn snd_pcm_sw_params(pcm: *mut c_void, p: *mut c_void) -> c_int;
        fn snd_pcm_prepare(pcm: *mut c_void) -> c_int;
        fn snd_pcm_start(pcm: *mut c_void) -> c_int;
        fn snd_pcm_drop(pcm: *mut c_void) -> c_int;
        fn snd_pcm_writei(pcm: *mut c_void, buf: *const c_void, frames: c_ulong) -> c_long;
        fn snd_pcm_readi(pcm: *mut c_void, buf: *mut c_void, frames: c_ulong) -> c_long;
        fn snd_pcm_recover(pcm: *mut c_void, err: c_int, silent: c_int) -> c_int;
        fn snd_strerror(err: c_int) -> *const c_char;
        fn snd_device_name_hint(card: c_int, iface: *const c_char, hints: *mut *mut *mut c_void) -> c_int;
        fn snd_device_name_get_hint(hint: *const c_void, id: *const c_char) -> *mut c_char;
        fn snd_device_name_free_hint(hints: *mut *mut c_void) -> c_int;
    }
}

const STREAM_PLAYBACK: c_int = 0;
const STREAM_CAPTURE: c_int = 1;
const ACCESS_RW_INTERLEAVED: c_int = 3;
const FORMAT_S16_LE: c_int = 2;
const FORMAT_S32_LE: c_int = 10;
const FORMAT_FLOAT_LE: c_int = 14;
const FORMAT_S24_3LE: c_int = 32;
const EPIPE: c_int = 32;
const ESTRPIPE: c_int = 86;
const EBUSY: c_int = 16;
const ENOENT: c_int = 2;

/// The formats tried, best first, as (ALSA code, our format).
const FORMATS: [(c_int, SampleFormat); 4] = [(FORMAT_FLOAT_LE, SampleFormat::F32), (FORMAT_S32_LE, SampleFormat::I32), (FORMAT_S24_3LE, SampleFormat::I24), (FORMAT_S16_LE, SampleFormat::I16)];

fn lib() -> Result<&'static Asound, Error> {
    Asound::get().map_err(Error::unavailable)
}

fn strerror(a: &Asound, e: c_int) -> String {
    // SAFETY: snd_strerror returns a static C string.
    let p = unsafe { (a.snd_strerror)(e) };
    if p.is_null() { format!("error {e}") } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

fn kind_of(e: c_int) -> ErrorKind {
    match -e {
        EBUSY => ErrorKind::Busy,
        ENOENT => ErrorKind::NoDevice,
        _ => ErrorKind::Unsupported,
    }
}

struct AlsaHost {
    events: Arc<EventQueue>,
}

pub(crate) fn host(events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
    lib()?;
    Ok(Box::new(AlsaHost { events }))
}

/// The devices of a hint list: (name, description, directions).
fn hints(a: &Asound) -> Vec<(String, String, Vec<Direction>)> {
    let mut out = Vec::new();
    let mut list: *mut *mut c_void = ptr::null_mut();
    // SAFETY: snd_device_name_hint fills a null-ended array we free below.
    if unsafe { (a.snd_device_name_hint)(-1, c"pcm".as_ptr(), &mut list) } < 0 || list.is_null() {
        return out;
    }
    let get = |h: *const c_void, id: &CStr| -> Option<String> {
        // SAFETY: the hint is from the list; the returned string is ours to free.
        let p = unsafe { (a.snd_device_name_get_hint)(h, id.as_ptr()) };
        if p.is_null() {
            return None;
        }
        let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        // SAFETY: allocated with malloc by libasound.
        unsafe { free(p.cast()) };
        Some(s)
    };
    let mut i = 0;
    loop {
        // SAFETY: the list ends with a null entry.
        let h = unsafe { *list.add(i) };
        if h.is_null() {
            break;
        }
        i += 1;
        let Some(name) = get(h, c"NAME") else { continue };
        if name == "null" {
            continue;
        }
        let desc = get(h, c"DESC").map(|d| d.replace('\n', ", ")).unwrap_or_else(|| name.clone());
        let dirs = match get(h, c"IOID").as_deref() {
            Some("Output") => vec![Direction::Output],
            Some("Input") => vec![Direction::Input],
            _ => vec![Direction::Output, Direction::Input],
        };
        out.push((name, desc, dirs));
    }
    // SAFETY: the list came from snd_device_name_hint.
    unsafe { (a.snd_device_name_free_hint)(list) };
    out
}

unsafe extern "C" {
    fn free(p: *mut c_void);
}

impl HostImpl for AlsaHost {
    fn kind(&self) -> HostKind {
        HostKind::Alsa
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
        let a = lib()?;
        let mut v = Vec::new();
        for (name, desc, dirs) in hints(a) {
            for d in dirs {
                v.push(DeviceInfo {
                    id: DeviceId(name.clone()),
                    name: desc.clone(),
                    direction: d,
                    is_default: name == "default",
                    channels: 0,
                    sample_rates: Vec::new(),
                    default_rate: 0,
                    buffer_range: None,
                    exclusive: name.starts_with("hw:"),
                });
            }
        }
        Ok(v)
    }

    fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        open(&self.events, config, Make::Output(make))
    }

    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        open(&self.events, config, Make::Input(make))
    }

    fn default_reason(&self, _direction: Direction) -> String {
        "the ALSA PCM named \"default\" (on a PipeWire system the pipewire-alsa plugin sends it to PipeWire's default device)".into()
    }
}

enum Make<'a> {
    Output(MakeOutput<'a>),
    Input(MakeInput<'a>),
}

enum Cbk {
    Output(Box<dyn OutputCallback>),
    Input(Box<dyn InputCallback>),
}

/// An open PCM handle; closed on drop.
struct Pcm(*mut c_void, &'static Asound);

// SAFETY: a PCM handle may be used from any one thread at a time; it moves
// to the audio thread and only that thread uses it until it is closed.
unsafe impl Send for Pcm {}

impl Drop for Pcm {
    fn drop(&mut self) {
        // SAFETY: the handle came from snd_pcm_open and is closed once.
        unsafe {
            (self.1.snd_pcm_drop)(self.0);
            (self.1.snd_pcm_close)(self.0);
        }
    }
}

/// Sets up the hardware and software parameters; returns the format,
/// rate, channels, period and buffer size.
fn configure(a: &Asound, pcm: &Pcm, config: &StreamConfig) -> Result<(SampleFormat, u32, u32, u32, u32), Error> {
    let check = |r: c_int, what: &str| if r < 0 { Err(Error::new(kind_of(r), format!("ALSA {what}: {}", strerror(a, r)))) } else { Ok(()) };
    let mut hw: *mut c_void = ptr::null_mut();
    // SAFETY: malloc'd params, freed at the end; every call checked.
    unsafe {
        check((a.snd_pcm_hw_params_malloc)(&mut hw), "hw params")?;
        let result = (|| {
            check((a.snd_pcm_hw_params_any)(pcm.0, hw), "hw params")?;
            check((a.snd_pcm_hw_params_set_access)(pcm.0, hw, ACCESS_RW_INTERLEAVED), "interleaved access")?;
            let (code, format) = FORMATS.iter().copied().find(|(c, _)| (a.snd_pcm_hw_params_test_format)(pcm.0, hw, *c) == 0).ok_or_else(|| Error::new(ErrorKind::Unsupported, "ALSA: no sample format we know"))?;
            check((a.snd_pcm_hw_params_set_format)(pcm.0, hw, code), "format")?;
            let mut ch: c_uint = config.channel_count() as c_uint;
            check((a.snd_pcm_hw_params_set_channels_near)(pcm.0, hw, &mut ch), "channels")?;
            let mut rate: c_uint = config.sample_rate.unwrap_or(48_000);
            let mut dir: c_int = 0;
            check((a.snd_pcm_hw_params_set_rate_near)(pcm.0, hw, &mut rate, &mut dir), "rate")?;
            let mut period: c_ulong = config.buffer_frames.unwrap_or(256).max(16) as c_ulong;
            check((a.snd_pcm_hw_params_set_period_size_near)(pcm.0, hw, &mut period, &mut dir), "period")?;
            let mut buffer: c_ulong = period * 3;
            check((a.snd_pcm_hw_params_set_buffer_size_near)(pcm.0, hw, &mut buffer), "buffer")?;
            check((a.snd_pcm_hw_params)(pcm.0, hw), "apply hw params")?;
            (a.snd_pcm_hw_params_get_period_size)(hw, &mut period, &mut dir);
            (a.snd_pcm_hw_params_get_buffer_size)(hw, &mut buffer);
            Ok((format, rate, ch, period as u32, buffer as u32))
        })();
        (a.snd_pcm_hw_params_free)(hw);
        let (format, rate, ch, period, buffer) = result?;
        let mut sw: *mut c_void = ptr::null_mut();
        if (a.snd_pcm_sw_params_malloc)(&mut sw) == 0 {
            (a.snd_pcm_sw_params_current)(pcm.0, sw);
            (a.snd_pcm_sw_params_set_start_threshold)(pcm.0, sw, (buffer - period) as c_ulong);
            (a.snd_pcm_sw_params_set_avail_min)(pcm.0, sw, period as c_ulong);
            (a.snd_pcm_sw_params)(pcm.0, sw);
            (a.snd_pcm_sw_params_free)(sw);
        }
        Ok((format, rate, ch, period, buffer))
    }
}

struct AlsaStream {
    info: StreamInfo,
    status: Arc<StreamStatus>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl StreamImpl for AlsaStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }
    fn status(&self) -> Arc<StreamStatus> {
        self.status.clone()
    }
}

impl Drop for AlsaStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn open(events: &Arc<EventQueue>, config: &StreamConfig, make: Make<'_>) -> Result<Box<dyn StreamImpl>, Error> {
    let a = lib()?;
    let dir = if matches!(make, Make::Output(_)) { Direction::Output } else { Direction::Input };
    let name = match &config.device {
        Some(d) => d.0.clone(),
        None if config.exclusive => "hw:0,0".into(),
        None => "default".into(),
    };
    let cname = CString::new(name.clone()).map_err(|_| Error::new(ErrorKind::NoDevice, "bad device name"))?;
    let mut handle: *mut c_void = ptr::null_mut();
    let stream = if dir == Direction::Output { STREAM_PLAYBACK } else { STREAM_CAPTURE };
    // SAFETY: a valid name and out pointer.
    audio_log!("alsa: opening the PCM {name:?} for {dir:?}");
    let r = unsafe { (a.snd_pcm_open)(&mut handle, cname.as_ptr(), stream, 0) };
    if r < 0 {
        return Err(Error::new(kind_of(r), format!("ALSA cannot open {name}: {}", strerror(a, r))));
    }
    let pcm = Pcm(handle, a);
    let (format, rate, ch, period, buffer) = configure(a, &pcm, config).inspect_err(|e| audio_log!("alsa: {e}"))?;
    audio_log!("alsa: asked for {} Hz, {} channels, {} frames; got {format:?}, {rate} Hz, {ch} channels, period {period} frames, buffer {buffer} frames", config.sample_rate.unwrap_or(48_000), config.channel_count(), config.buffer_frames.unwrap_or(256));
    let info = StreamInfo {
        host: HostKind::Alsa,
        direction: dir,
        device: DeviceId(name.clone()),
        sample_rate: rate,
        channels: ch as u16,
        buffer_frames: period,
        max_frames: period,
        latency_frames: buffer,
        format,
        exclusive: name.starts_with("hw:"),
    };
    let cb = match make {
        Make::Output(m) => Cbk::Output(m(&info)),
        Make::Input(m) => Cbk::Input(m(&info)),
    };
    let status = StreamStatus::new();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (st, sp, ev, inf) = (status.clone(), stop.clone(), Arc::downgrade(events), info.clone());
    let thread = std::thread::Builder::new()
        .name("rf-audio alsa".into())
        .spawn(move || run(pcm, cb, inf, st, sp, ev))
        .map_err(|e| Error::system(format!("cannot start the audio thread: {e}")))?;
    Ok(Box::new(AlsaStream { info, status, stop, thread: Some(thread) }))
}

/// The audio thread: callback, convert, write (or read, convert, callback).
fn run(pcm: Pcm, mut cb: Cbk, info: StreamInfo, status: Arc<StreamStatus>, stop: Arc<std::sync::atomic::AtomicBool>, events: std::sync::Weak<EventQueue>) {
    let (_p, _guard) = priority::promote_current_thread(info.sample_rate, info.buffer_frames);
    let a = pcm.1;
    let ch = info.channels as usize;
    let frames = info.buffer_frames as usize;
    let mut f = vec![0.0f32; frames * ch];
    let mut raw = vec![0u8; frames * ch * info.format.bytes()];
    let mut position = 0u64;
    // SAFETY: the handle is ours; prepare once before the loop.
    unsafe { (a.snd_pcm_prepare)(pcm.0) };
    if let Cbk::Input(_) = cb {
        // SAFETY: as above.
        unsafe { (a.snd_pcm_start)(pcm.0) };
    }
    let fail = |reason: String| {
        status.fail(reason.clone());
        if let Some(q) = events.upgrade() {
            q.push(DeviceEvent::StreamLost { device: info.device.clone(), reason });
        }
    };
    while !stop.load(Ordering::Acquire) {
        let cbinfo = CallbackInfo { position, host_time_ns: 0 };
        let r = match &mut cb {
            Cbk::Output(cb) => {
                f.fill(0.0);
                cb.process(&mut f, ch, &cbinfo);
                status.record(frames, &f);
                let (buf, frame_bytes): (*const u8, usize) = if info.format == SampleFormat::F32 {
                    (f.as_ptr().cast(), ch * 4)
                } else {
                    convert::from_f32(&f, info.format, &mut raw);
                    (raw.as_ptr(), ch * info.format.bytes())
                };
                // snd_pcm_writei may take fewer frames than given (a
                // signal, or a non-blocking plugin): write the rest too
                let mut written = 0usize;
                let mut r: c_long = 0;
                while written < frames && !stop.load(Ordering::Acquire) {
                    // SAFETY: the buffer holds `frames` frames; `written` is under it.
                    r = unsafe { (a.snd_pcm_writei)(pcm.0, buf.add(written * frame_bytes).cast(), (frames - written) as c_ulong) };
                    if r < 0 {
                        break;
                    }
                    written += r as usize;
                }
                if r < 0 { r } else { written as c_long }
            }
            Cbk::Input(cb) => {
                // SAFETY: the buffer has room for `frames` frames.
                let r = unsafe { (a.snd_pcm_readi)(pcm.0, raw.as_mut_ptr().cast(), frames as c_ulong) };
                if r > 0 {
                    let n = r as usize * ch;
                    convert::to_f32(&raw, info.format, &mut f[..n]);
                    cb.capture(&f[..n], ch, &cbinfo);
                    status.record(r as usize, &f[..n]);
                }
                r
            }
        };
        if r >= 0 {
            position += r as u64;
            continue;
        }
        let e = r as c_int;
        if -e == EPIPE || -e == ESTRPIPE {
            status.xrun();
        }
        // SAFETY: recover the handle after an error.
        let rr = unsafe { (a.snd_pcm_recover)(pcm.0, e, 1) };
        if rr < 0 {
            fail(format!("ALSA: {}", strerror(a, e)));
            return;
        }
        if let Cbk::Input(_) = cb {
            // SAFETY: as above.
            unsafe { (a.snd_pcm_start)(pcm.0) };
        }
    }
}
