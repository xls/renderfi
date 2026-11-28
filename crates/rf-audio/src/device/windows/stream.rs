//! WASAPI streams: agree a format with the device, then run the callback
//! on an audio thread of our own, woken by the device's event.

use std::ptr::{null, null_mut};
use std::thread::JoinHandle;

use super::com::{AudioClient, CaptureClient, Clock, Device, Enumerator, RenderClient};
use super::ffi::*;
use super::logic::*;
use super::err;
use crate::device::*;

/// The callback maker of an output or an input stream.
pub enum Make<'a> {
    Output(MakeOutput<'a>),
    Input(MakeInput<'a>),
}

/// What the device agreed to.
struct Opened {
    client: AudioClient,
    /// Channels in the device buffer (may differ from the callback's).
    dev_channels: u16,
    rate: u32,
    format: SampleFormat,
    /// The usual frames per wake-up (shared mode; exclusive mode uses the
    /// buffer size).
    period: u32,
    exclusive: bool,
}

fn as_format(w: &WAVEFORMATEXTENSIBLE) -> *const WAVEFORMATEX {
    (w as *const WAVEFORMATEXTENSIBLE).cast()
}

fn activate(device: &Device) -> Result<AudioClient, Error> {
    device.activate().map_err(|hr| err("IMMDevice::Activate", hr))
}

/// Shared mode. With the mix format as it is when the asked channels and
/// rate match it (and small `IAudioClient3` periods when a buffer size is
/// asked); else float32 at the asked channels and rate, converted by the
/// engine; else the mix format with our own channel remap.
fn open_shared(device: &Device, config: &StreamConfig) -> Result<Opened, Error> {
    let mut client = activate(device)?;
    let mix = client.mix_format().map_err(|hr| err("GetMixFormat", hr))?;
    let h = mix.header();
    let (mix_ch, mix_rate) = (h.nChannels, h.nSamplesPerSec);
    let (default_hns, _) = client.device_period().map_err(|hr| err("GetDevicePeriod", hr))?;
    let mix_format = sample_format_of(h.wFormatTag, h.wBitsPerSample, mix.extensible());
    let asked_ch = config.channel_count();
    let rate = config.sample_rate.unwrap_or(mix_rate);
    let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
    let buffer_hns = |r| config.buffer_frames.map(|f| hns_from_frames(f, r)).unwrap_or(0);

    if asked_ch == mix_ch
        && rate == mix_rate
        && let Some(format) = mix_format
    {
        if let Some(asked) = config.buffer_frames
            && let Some((c3, [def, fund, min, max])) = client.engine_periods(mix.as_ptr())
            && let Some(period) = shared_period_frames(asked, def, fund, min, max)
        {
            if AudioClient::initialize_shared_small(&c3, flags, period, mix.as_ptr()).is_ok() {
                return Ok(Opened { client, dev_channels: mix_ch, rate, format, period, exclusive: false });
            }
            // a failed Initialize may leave the client unusable: start over
            drop(c3);
            client = activate(device)?;
        }
        client.initialize(AUDCLNT_SHAREMODE_SHARED, flags, buffer_hns(rate), 0, mix.as_ptr()).map_err(|hr| err("IAudioClient::Initialize", hr))?;
        return Ok(Opened { client, dev_channels: mix_ch, rate, format, period: frames_from_hns(default_hns, rate), exclusive: false });
    }

    let want = wave_format(asked_ch, rate, SampleFormat::F32);
    let convert = flags | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let first = match client.initialize(AUDCLNT_SHAREMODE_SHARED, convert, buffer_hns(rate), 0, as_format(&want)) {
        Ok(()) => {
            return Ok(Opened { client, dev_channels: asked_ch, rate, format: SampleFormat::F32, period: frames_from_hns(default_hns, rate), exclusive: false });
        }
        Err(hr) => hr,
    };
    // The engine would not convert: take the mix format, remap channels
    // ourselves, and run at the mix rate (StreamInfo says so).
    let Some(format) = mix_format else {
        return Err(err("IAudioClient::Initialize", first));
    };
    let client = activate(device)?;
    client
        .initialize(AUDCLNT_SHAREMODE_SHARED, flags, buffer_hns(mix_rate), 0, mix.as_ptr())
        .map_err(|_| err("IAudioClient::Initialize", first))?;
    Ok(Opened { client, dev_channels: mix_ch, rate: mix_rate, format, period: frames_from_hns(default_hns, mix_rate), exclusive: false })
}

/// Exclusive mode: the first format the device takes, at the asked rate
/// (or the mix rate), with a period the driver accepts.
fn open_exclusive(device: &Device, config: &StreamConfig) -> Result<Opened, Error> {
    let mut client = activate(device)?;
    let h = client.mix_format().map_err(|hr| err("GetMixFormat", hr))?.header();
    let (mix_ch, mix_rate) = (h.nChannels, h.nSamplesPerSec);
    let (_, min_hns) = client.device_period().map_err(|hr| err("GetDevicePeriod", hr))?;
    let asked_ch = config.channel_count();
    let mut rates = vec![config.sample_rate.unwrap_or(mix_rate)];
    if rates[0] != mix_rate {
        rates.push(mix_rate);
    }
    let candidates = exclusive_candidates(asked_ch, mix_ch);
    let pick = rates.iter().flat_map(|&r| candidates.iter().map(move |&(c, f)| (r, c, f))).find(|&(r, c, f)| client.supports_exclusive(as_format(&wave_format(c, r, f))));
    let Some((rate, channels, format)) = pick else {
        return Err(Error::new(ErrorKind::Unsupported, format!("the device takes none of our exclusive formats ({asked_ch} or {mix_ch} channels at {} Hz)", rates[0])));
    };
    let wf = wave_format(channels, rate, format);
    let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
    let mut period = exclusive_period(config.buffer_frames, min_hns, rate);
    match client.initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, flags, period, period, as_format(&wf)) {
        Ok(()) => {}
        Err(AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED) => {
            // The driver wants another size: it tells it through
            // GetBufferSize; ask again with that, on a new client.
            let frames = client.buffer_size().map_err(|hr| err("GetBufferSize", hr))?;
            period = hns_from_frames(frames, rate);
            client = activate(device)?;
            client.initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, flags, period, period, as_format(&wf)).map_err(|hr| err("IAudioClient::Initialize (aligned)", hr))?;
        }
        Err(hr) => return Err(err("IAudioClient::Initialize", hr)),
    }
    Ok(Opened { client, dev_channels: channels, rate, format, period: frames_from_hns(period, rate), exclusive: true })
}

/// The device's event and our stop event.
struct Events {
    audio: HANDLE,
    stop: HANDLE,
}

// SAFETY: event handles are kernel objects that any thread may wait on or
// set; we close them only on drop, after the audio thread ended.
unsafe impl Send for Events {}
// SAFETY: as above.
unsafe impl Sync for Events {}

impl Events {
    fn new() -> Result<Events, Error> {
        // SAFETY: no attributes, no name; auto reset for the device, manual
        // reset for stop (it stays set).
        let (audio, stop) = unsafe { (CreateEventW(null(), 0, 0, null()), CreateEventW(null(), 1, 0, null())) };
        let e = Events { audio, stop };
        if audio.is_null() || stop.is_null() {
            return Err(Error::system("CreateEventW failed"));
        }
        Ok(e)
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        for h in [self.audio, self.stop] {
            if !h.is_null() {
                // SAFETY: a handle from CreateEventW, closed once.
                unsafe { CloseHandle(h) };
            }
        }
    }
}

pub fn open(enumerator: &Enumerator, events: &Arc<EventQueue>, config: &StreamConfig, make: Make<'_>) -> Result<Box<dyn StreamImpl>, Error> {
    let direction = match make {
        Make::Output(_) => Direction::Output,
        Make::Input(_) => Direction::Input,
    };
    let device = match &config.device {
        Some(id) => enumerator.device(&id.0).map_err(|hr| Error::new(ErrorKind::NoDevice, hr_message(&format!("no WASAPI device {id}"), hr)))?,
        None => enumerator
            .default(if direction == Direction::Output { eRender } else { eCapture })
            .map_err(|hr| Error::new(ErrorKind::NoDevice, hr_message(&format!("no default {direction:?} device"), hr)))?,
    };
    if device.direction().map_err(|hr| err("IMMEndpoint::GetDataFlow", hr))? != direction {
        return Err(Error::new(ErrorKind::NoDevice, format!("device {} is not an {direction:?} device", config.device.clone().unwrap_or_default())));
    }
    let id = DeviceId(device.id().unwrap_or_default());
    let o = if config.exclusive { open_exclusive(&device, config)? } else { open_shared(&device, config)? };

    let handles = Arc::new(Events::new()?);
    o.client.set_event(handles.audio).map_err(|hr| err("SetEventHandle", hr))?;
    let total = o.client.buffer_size().map_err(|hr| err("GetBufferSize", hr))?.max(1);
    let latency = o.client.stream_latency().unwrap_or(0);
    let period = if o.exclusive { total } else { o.period.clamp(1, total) };
    let cb_channels = config.channel_count();
    let info = StreamInfo {
        host: HostKind::Wasapi,
        direction,
        device: id.clone(),
        sample_rate: o.rate,
        channels: cb_channels,
        buffer_frames: period,
        max_frames: total,
        latency_frames: total + frames_from_hns(latency, o.rate),
        format: o.format,
        exclusive: o.exclusive,
    };

    // Get the services before `make`, so most failures come before it.
    let (side, written) = match make {
        Make::Output(make) => {
            let render = o.client.render_client().map_err(|hr| err("GetService(IAudioRenderClient)", hr))?;
            let cb = make(&info);
            // Start with a buffer of silence, so the first wake-up has time.
            render.get(total).map_err(|hr| err("IAudioRenderClient::GetBuffer", hr))?;
            render.release(total, AUDCLNT_BUFFERFLAGS_SILENT).map_err(|hr| err("IAudioRenderClient::ReleaseBuffer", hr))?;
            (Side::Output { render, cb }, total as u64)
        }
        Make::Input(make) => {
            let capture = o.client.capture_client().map_err(|hr| err("GetService(IAudioCaptureClient)", hr))?;
            (Side::Input { capture, cb: make(&info) }, 0)
        }
    };
    let clock = match direction {
        Direction::Output => o.client.clock().ok().and_then(|c| c.frequency().ok().filter(|&f| f > 0).map(|f| (c, f))),
        Direction::Input => None,
    };

    let max = total as usize;
    let (cb_ch, dev_ch) = (cb_channels as usize, o.dev_channels as usize);
    let status = StreamStatus::new();
    let period_ms = period as u64 * 1000 / o.rate.max(1) as u64;
    let worker = Worker {
        client: o.client.clone(),
        clock,
        audio: handles.audio,
        stop: handles.stop,
        _events: handles.clone(),
        status: status.clone(),
        queue: events.clone(),
        device: id,
        cb_ch,
        dev_ch,
        format: o.format,
        rate: o.rate,
        total,
        exclusive: o.exclusive,
        timeout_ms: (2 * period_ms).max(20) as u32,
        position: 0,
        written,
        // all the memory the loop needs, made here
        scratch: vec![0.0; max * cb_ch],
        remapped: if cb_ch != dev_ch { vec![0.0; max * dev_ch] } else { Vec::new() },
    };

    o.client.start().map_err(|hr| err("IAudioClient::Start", hr))?;
    let (rate, prio_frames) = (o.rate, period);
    let thread = std::thread::Builder::new().name("rf-audio wasapi".into()).spawn(move || {
        // SAFETY: the reserved argument must be null.
        let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
        let (_promotion, guard) = priority::promote_current_thread(rate, prio_frames);
        worker.run(side);
        drop(guard);
        if hr >= 0 {
            // SAFETY: balances our own CoInitializeEx; the worker and all
            // its COM pointers are gone.
            unsafe { CoUninitialize() };
        }
    });
    let thread = match thread {
        Ok(t) => t,
        Err(e) => {
            o.client.stop();
            return Err(Error::system(format!("cannot start the audio thread: {e}")));
        }
    };
    Ok(Box::new(WasapiStream { info, status, client: o.client, thread: Some(thread), events: handles }))
}

struct WasapiStream {
    info: StreamInfo,
    status: Arc<StreamStatus>,
    client: AudioClient,
    thread: Option<JoinHandle<()>>,
    /// Dropped after `client` (fields drop in order), so the client never
    /// holds a closed event.
    events: Arc<Events>,
}

impl StreamImpl for WasapiStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }
    fn status(&self) -> Arc<StreamStatus> {
        self.status.clone()
    }
}

impl Drop for WasapiStream {
    fn drop(&mut self) {
        // SAFETY: a live event handle (we hold the Arc).
        unsafe { SetEvent(self.events.stop) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.client.stop();
    }
}

enum Side {
    Output { render: RenderClient, cb: Box<dyn OutputCallback> },
    Input { capture: CaptureClient, cb: Box<dyn InputCallback> },
}

/// Everything the audio thread uses, made before it starts.
struct Worker {
    client: AudioClient,
    /// Output only: the device clock and its frequency, for host times.
    clock: Option<(Clock, u64)>,
    audio: HANDLE,
    stop: HANDLE,
    /// Keeps `audio` and `stop` open while the thread runs.
    _events: Arc<Events>,
    status: Arc<StreamStatus>,
    queue: Arc<EventQueue>,
    device: DeviceId,
    cb_ch: usize,
    dev_ch: usize,
    format: SampleFormat,
    rate: u32,
    /// The device buffer in frames.
    total: u32,
    exclusive: bool,
    timeout_ms: u32,
    /// Frames given to or taken from callbacks.
    position: u64,
    /// Output: frames written to the device, silence included.
    written: u64,
    /// Callback samples (max frames times callback channels).
    scratch: Vec<f32>,
    /// Device samples when the channel counts differ.
    remapped: Vec<f32>,
}

// SAFETY: the raw handles are event handles (see `Events`), kept open by
// `_events`; everything else is Send.
unsafe impl Send for Worker {}

impl Worker {
    fn run(mut self, mut side: Side) {
        let handles = [self.stop, self.audio];
        let result = loop {
            // SAFETY: two live event handles.
            let w = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, self.timeout_ms) };
            let r = match w {
                WAIT_OBJECT_0 => break Ok(()),
                w if w == WAIT_OBJECT_0 + 1 => match &mut side {
                    Side::Output { render, cb } => self.render(render, cb.as_mut()),
                    Side::Input { capture, cb } => self.capture(capture, cb.as_mut()),
                },
                // No event for two periods: ask the device, which tells us
                // when it is gone.
                WAIT_TIMEOUT => self.client.padding().map(|_| ()),
                _ => Err(E_FAIL),
            };
            if let Err(hr) = r {
                break Err(hr);
            }
        };
        if let Err(hr) = result {
            let what = if is_lost(hr) { "WASAPI stream lost" } else { "WASAPI stream failed" };
            let reason = hr_message(what, hr);
            self.status.fail(reason.clone());
            self.queue.push(DeviceEvent::StreamLost { device: self.device.clone(), reason });
        }
    }

    /// When the first frame not yet played reaches the speaker.
    fn render_time(&self) -> u64 {
        match &self.clock {
            Some((clock, freq)) => match clock.position() {
                Ok((pos, qpc)) => render_time_ns(self.written, pos, *freq, qpc, self.rate),
                Err(_) => 0,
            },
            None => 0,
        }
    }

    fn render(&mut self, render: &RenderClient, cb: &mut dyn OutputCallback) -> Result<(), HRESULT> {
        let padding = if self.exclusive { 0 } else { self.client.padding()? };
        let frames = self.total.saturating_sub(padding).min(self.total);
        if frames == 0 {
            return Ok(());
        }
        if !self.exclusive && padding == 0 && self.position > 0 {
            // the device played everything we gave: it ran dry
            self.status.xrun();
        }
        let info = CallbackInfo { position: self.position, host_time_ns: self.render_time() };
        let data = render.get(frames)?;
        let (n, dev_n) = (frames as usize * self.cb_ch, frames as usize * self.dev_ch);
        if self.format == SampleFormat::F32 && self.cb_ch == self.dev_ch && data.align_offset(4) == 0 {
            // SAFETY: GetBuffer gave room for `frames` frames of f32 samples
            // in `dev_ch` channels, aligned (checked), ours until
            // ReleaseBuffer.
            let out = unsafe { std::slice::from_raw_parts_mut(data.cast::<f32>(), dev_n) };
            out.fill(0.0);
            cb.process(out, self.cb_ch, &info);
            self.status.record(frames as usize, out);
        } else {
            let buf = &mut self.scratch[..n];
            buf.fill(0.0);
            cb.process(buf, self.cb_ch, &info);
            self.status.record(frames as usize, buf);
            let src: &[f32] = if self.cb_ch == self.dev_ch {
                buf
            } else {
                convert::remap_channels(buf, self.cb_ch, &mut self.remapped[..dev_n], self.dev_ch);
                &self.remapped[..dev_n]
            };
            // SAFETY: GetBuffer gave room for `frames` frames in the device
            // format, ours until ReleaseBuffer.
            let bytes = unsafe { std::slice::from_raw_parts_mut(data, dev_n * self.format.bytes()) };
            convert::from_f32(src, self.format, bytes);
        }
        render.release(frames, 0)?;
        self.position += frames as u64;
        self.written += frames as u64;
        Ok(())
    }

    fn capture(&mut self, capture: &CaptureClient, cb: &mut dyn InputCallback) -> Result<(), HRESULT> {
        let block = self.dev_ch * self.format.bytes();
        loop {
            if capture.next_packet_size()? == 0 {
                return Ok(());
            }
            let p = capture.get()?;
            if p.flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY != 0 && self.position > 0 {
                // samples were lost before this packet
                self.status.xrun();
            }
            let silent = p.flags & AUDCLNT_BUFFERFLAGS_SILENT != 0 || p.data.is_null();
            let base_ns = if p.flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR == 0 { p.qpc_hns * 100 } else { 0 };
            let mut done = 0u32;
            while done < p.frames {
                let frames = (p.frames - done).min(self.total);
                let host_time_ns = if base_ns == 0 { 0 } else { base_ns + done as u64 * 1_000_000_000 / self.rate.max(1) as u64 };
                let info = CallbackInfo { position: self.position, host_time_ns };
                let (n, dev_n) = (frames as usize * self.cb_ch, frames as usize * self.dev_ch);
                if silent {
                    let buf = &mut self.scratch[..n];
                    buf.fill(0.0);
                    cb.capture(buf, self.cb_ch, &info);
                } else {
                    // SAFETY: the packet holds `p.frames` frames of `block`
                    // bytes; `done` is under it.
                    let src = unsafe { p.data.add(done as usize * block) };
                    if self.format == SampleFormat::F32 && self.cb_ch == self.dev_ch && src.align_offset(4) == 0 {
                        // SAFETY: `frames` frames of aligned (checked) f32
                        // samples, valid until ReleaseBuffer.
                        let s = unsafe { std::slice::from_raw_parts(src.cast::<f32>(), dev_n) };
                        cb.capture(s, self.cb_ch, &info);
                    } else {
                        // SAFETY: `frames` frames in the device format, valid
                        // until ReleaseBuffer.
                        let bytes = unsafe { std::slice::from_raw_parts(src, dev_n * self.format.bytes()) };
                        let buf = &mut self.scratch[..n];
                        if self.cb_ch == self.dev_ch {
                            convert::to_f32(bytes, self.format, buf);
                        } else {
                            let dev = &mut self.remapped[..dev_n];
                            convert::to_f32(bytes, self.format, dev);
                            convert::remap_channels(dev, self.dev_ch, buf, self.cb_ch);
                        }
                        cb.capture(buf, self.cb_ch, &info);
                    }
                }
                self.status.record(frames as usize, &[]);
                self.position += frames as u64;
                done += frames;
            }
            capture.release(p.frames)?;
        }
    }
}
