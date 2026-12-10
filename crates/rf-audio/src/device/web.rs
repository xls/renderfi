//! The Web Audio host (`wasm32-unknown-unknown`, a page in a browser).
//!
//! No crates: the page's side is the loader `web/renderfi.js` of this
//! repository, as for the window (`rf-platform`). Rust imports
//! `env.rf_audio_*` and exports `rf_audio_*`.
//!
//! - **The design.** One `AudioContext` for the page, and one
//!   `AudioWorkletNode` per output stream. The worklet runs on the
//!   browser's audio thread, but it cannot call the program: the program
//!   has no threads and its memory is not shared (that needs the headers
//!   `Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy`,
//!   which GitHub Pages cannot send). So the worklet keeps a queue of
//!   samples. When the queue gets short, it asks the page's main thread
//!   for more (a message); the main thread runs the app's callback in
//!   whole buffers (the export `rf_audio_render`) and posts the samples back. This
//!   works on any page with no special headers. The callback runs on the
//!   main thread, between the page's other tasks; it still must not
//!   allocate, as on every host.
//! - **Latency.** The queue holds about [`LEAD_MS`] of sound, so the main
//!   thread may be busy for about two frames at 60 fps (a frame that
//!   drops) with no gap. The stream's `latency_frames` is that lead, plus
//!   one render quantum (128 frames), plus the browser's own output
//!   latency (`baseLatency` and `outputLatency`). At 48 kHz with the
//!   default buffer: 2048 + 128 frames, about 45 ms, and the browser's.
//!   A gap (the queue ran dry) counts as an xrun.
//! - **The user's gesture.** Browsers play no sound before the user did
//!   something in the page. The context is made when the first stream
//!   opens, and starts suspended then; the loader resumes it at the first
//!   pointer down, pointer up, key down or touch end in the page. Until then the main
//!   thread runs the callback on a timer and drops what it makes, so
//!   sounds asked for before the gesture play silently (they are not kept
//!   for later) and the app gets no error.
//! - **The rate.** The stream runs at the context's rate (the device's,
//!   often 48000 or 44100). [`StreamConfig::sample_rate`] is not asked of
//!   the browser: the stream reports the real rate, and the engine
//!   resamples, as on the other hosts.
//! - **A hidden tab.** The host does what the browser does: when the
//!   browser suspends the context (a phone puts the page away), the
//!   worklet stops asking and the callback stops. A later gesture resumes
//!   it. The host never resumes the context by itself.
//! - **Devices.** One output, `web-output`: the device the browser plays
//!   to. No input yet (that needs `getUserMedia`).
//!
//! [`StreamConfig::sample_rate`]: super::StreamConfig::sample_rate

/// The id of the one output device.
pub const OUTPUT: &str = "web-output";

/// Frames of one render quantum of Web Audio (one call of the worklet).
pub const QUANTUM: u32 = 128;

/// Frames per callback when the config asks for no size.
pub const DEFAULT_BUFFER: u32 = 256;

/// How much sound the worklet's queue holds ahead, in milliseconds (the
/// lead is rounded up to whole buffers).
pub const LEAD_MS: u32 = 40;

/// Frames per callback: what the config asks for (or
/// [`DEFAULT_BUFFER`]), in whole render quanta from 128 to 4096.
pub fn buffer_frames(asked: Option<u32>) -> u32 {
    asked.unwrap_or(DEFAULT_BUFFER).clamp(QUANTUM, 4096).div_ceil(QUANTUM) * QUANTUM
}

/// Frames the worklet keeps queued: [`LEAD_MS`] at `rate`, in whole
/// buffers, and at least two buffers.
pub fn lead_frames(rate: u32, buffer: u32) -> u32 {
    let want = (rate as u64 * LEAD_MS as u64).div_ceil(1000) as u32;
    want.div_ceil(buffer).max(2) * buffer
}

/// The stream's latency in frames: the lead, one render quantum, and the
/// browser's own output latency (`seconds`).
pub fn latency_frames(rate: u32, lead: u32, seconds: f64) -> u32 {
    lead + QUANTUM + (seconds.max(0.0) * rate as f64).round() as u32
}

#[cfg(target_arch = "wasm32")]
pub(crate) use host::host;

#[cfg(target_arch = "wasm32")]
mod host {
    use super::*;
    use crate::device::*;
    use std::cell::{Cell, RefCell};

    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// 1 when the page has Web Audio with `AudioWorklet` (a secure
        /// page: `https://` or `localhost`).
        fn rf_audio_available() -> u32;
        /// Makes the page's `AudioContext` (once; suspended until the
        /// user's first gesture) and gives its sample rate. 0: none.
        fn rf_audio_rate() -> f64;
        /// The context's output latency in seconds (`baseLatency` and
        /// `outputLatency`).
        fn rf_audio_latency() -> f64;
        /// Starts the worklet of stream `id`: `buffer` frames per call of
        /// `rf_audio_render`, `lead` frames kept queued.
        fn rf_audio_open(id: u32, channels: u32, buffer: u32, lead: u32);
        /// Stops the worklet of stream `id`.
        fn rf_audio_close(id: u32);
    }

    /// What the main thread runs for one stream.
    struct Slot {
        id: u32,
        cb: Box<dyn OutputCallback>,
        /// Interleaved, `max_frames` times `channels`, made at open.
        buffer: Vec<f32>,
        channels: usize,
        max_frames: usize,
        position: u64,
        status: Arc<StreamStatus>,
        events: Arc<EventQueue>,
        device: DeviceId,
    }

    thread_local! {
        static SLOTS: RefCell<Vec<Slot>> = const { RefCell::new(Vec::new()) };
        static NEXT: Cell<u32> = const { Cell::new(1) };
    }

    /// Runs the callback of stream `id` for `frames` frames (at most the
    /// stream's `max_frames`) and gives the samples (interleaved, `frames`
    /// times the channels), or null when the stream is closed. The loader
    /// calls it when the worklet asks for more, and before the user's
    /// gesture to drop sounds. No allocation.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_audio_render(id: u32, frames: u32) -> *const f32 {
        SLOTS.with(|s| {
            let mut slots = s.borrow_mut();
            let Some(slot) = slots.iter_mut().find(|s| s.id == id) else { return std::ptr::null() };
            let n = (frames as usize).min(slot.max_frames);
            let buf = &mut slot.buffer[..n * slot.channels];
            buf.fill(0.0);
            let info = CallbackInfo { position: slot.position, host_time_ns: 0 };
            slot.cb.process(buf, slot.channels, &info);
            slot.status.record(n, buf);
            slot.position += n as u64;
            buf.as_ptr()
        })
    }

    /// The worklet's queue ran dry `n` times since the last call.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_audio_xruns(id: u32, n: u32) {
        SLOTS.with(|s| {
            if let Some(slot) = s.borrow().iter().find(|s| s.id == id) {
                slot.status.add_xruns(n);
            }
        });
    }

    /// The worklet of stream `id` could not start (the loader wrote why
    /// to the console): the stream ends.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_audio_failed(id: u32) {
        let lost = SLOTS.with(|s| s.borrow().iter().find(|s| s.id == id).map(|s| (s.status.clone(), s.events.clone(), s.device.clone())));
        if let Some((status, events, device)) = lost {
            let reason = "the browser did not start the AudioWorklet".to_string();
            status.fail(reason.clone());
            events.push(DeviceEvent::StreamLost { device, reason });
        }
    }

    pub(crate) fn host(events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
        // SAFETY: an import of the loader with no arguments.
        if unsafe { rf_audio_available() } == 0 {
            return Err(Error::unavailable("this page has no Web Audio with AudioWorklet (it needs a secure page: https:// or localhost)"));
        }
        Ok(Box::new(WebHost { events }))
    }

    struct WebHost {
        events: Arc<EventQueue>,
    }

    fn output_device() -> DeviceInfo {
        DeviceInfo {
            id: DeviceId(OUTPUT.into()),
            name: "Web Audio output".into(),
            direction: Direction::Output,
            is_default: true,
            channels: 2,
            sample_rates: Vec::new(),
            default_rate: 0,
            buffer_range: Some((QUANTUM, 4096)),
            exclusive: false,
        }
    }

    impl HostImpl for WebHost {
        fn kind(&self) -> HostKind {
            HostKind::WebAudio
        }

        fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
            Ok(vec![output_device()])
        }

        fn default_reason(&self, direction: Direction) -> String {
            match direction {
                Direction::Output => "the one output of the page: the browser picks the device".into(),
                Direction::Input => "the web host has no input".into(),
            }
        }

        fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
            if let Some(id) = &config.device
                && id.0 != OUTPUT
            {
                return Err(Error::new(ErrorKind::NoDevice, format!("the web host has one output, {OUTPUT}, not {id}")));
            }
            // SAFETY: an import of the loader with no arguments.
            let rate = unsafe { rf_audio_rate() };
            if rate.is_nan() || rate < 1.0 {
                return Err(Error::system("the page could not make an AudioContext"));
            }
            let rate = rate.round() as u32;
            let buffer = buffer_frames(config.buffer_frames);
            let lead = lead_frames(rate, buffer);
            // SAFETY: an import of the loader with no arguments.
            let latency = latency_frames(rate, lead, unsafe { rf_audio_latency() });
            let channels = config.channel_count();
            let info = StreamInfo {
                host: HostKind::WebAudio,
                direction: Direction::Output,
                device: DeviceId(OUTPUT.into()),
                sample_rate: rate,
                channels,
                buffer_frames: buffer,
                max_frames: buffer,
                latency_frames: latency,
                format: SampleFormat::F32,
                exclusive: false,
            };
            let cb = make(&info);
            let id = NEXT.with(|n| {
                let id = n.get();
                n.set(id.wrapping_add(1).max(1));
                id
            });
            let status = StreamStatus::new();
            SLOTS.with(|s| {
                s.borrow_mut().push(Slot {
                    id,
                    cb,
                    buffer: vec![0.0; buffer as usize * channels as usize],
                    channels: channels as usize,
                    max_frames: buffer as usize,
                    position: 0,
                    status: status.clone(),
                    events: self.events.clone(),
                    device: info.device.clone(),
                })
            });
            // SAFETY: an import of the loader; plain numbers.
            unsafe { rf_audio_open(id, channels as u32, buffer, lead) };
            Ok(Box::new(WebStream { id, info, status }))
        }

        fn open_input(&self, _config: &StreamConfig, _make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
            Err(Error::new(ErrorKind::Unsupported, "the web host has no input yet"))
        }
    }

    struct WebStream {
        id: u32,
        info: StreamInfo,
        status: Arc<StreamStatus>,
    }

    impl StreamImpl for WebStream {
        fn info(&self) -> &StreamInfo {
            &self.info
        }
        fn status(&self) -> Arc<StreamStatus> {
            self.status.clone()
        }
    }

    impl Drop for WebStream {
        fn drop(&mut self) {
            // SAFETY: an import of the loader; a plain number.
            unsafe { rf_audio_close(self.id) };
            // (the callback is dropped here, on the main thread, where it ran)
            let slot = SLOTS.with(|s| {
                let mut v = s.borrow_mut();
                v.iter().position(|s| s.id == self.id).map(|i| v.swap_remove(i))
            });
            drop(slot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_are_whole_quanta() {
        assert_eq!(buffer_frames(None), 256);
        assert_eq!(buffer_frames(Some(1)), 128);
        assert_eq!(buffer_frames(Some(200)), 256);
        assert_eq!(buffer_frames(Some(512)), 512);
        assert_eq!(buffer_frames(Some(100_000)), 4096);
    }

    #[test]
    fn the_lead_is_about_40_ms_in_whole_buffers() {
        // 48 kHz: 1920 frames, rounded up to 8 buffers of 256
        assert_eq!(lead_frames(48_000, 256), 2048);
        // 44.1 kHz: 1764 frames, 7 buffers
        assert_eq!(lead_frames(44_100, 256), 1792);
        // big buffers: at least two
        assert_eq!(lead_frames(48_000, 4096), 8192);
        assert_eq!(lead_frames(48_000, 128), 1920);
    }

    #[test]
    fn the_latency_adds_the_quantum_and_the_browsers_part() {
        assert_eq!(latency_frames(48_000, 2048, 0.0), 2176);
        assert_eq!(latency_frames(48_000, 2048, 0.01), 2656);
        assert_eq!(latency_frames(48_000, 2048, -1.0), 2176);
    }
}
