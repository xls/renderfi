//! The GStreamer provider (Linux): the formats of the web (MP4 with H.264,
//! WebM, ...), from a file or a URL.
//!
//! The libraries are opened at run time (`rf-syslib`), so a build needs no
//! GStreamer and neither does the machine that runs the app: there the
//! provider says why it cannot play, and the video shows its poster.
//!
//! The pipeline is a `playbin` that plays only the pictures (`flags=1`:
//! the sound is not decoded), with the video sink
//! `videoconvert ! BGRx ! appsink sync=false`.
//! The sink does not wait for a clock: the decoder runs as far ahead as
//! the sink's two buffers and the player's queue allow, then it blocks.
//! The player's clock (the UI clock) decides which frame shows. So the
//! decoder is a pull source like any other [`Decoder`], and pause, rate
//! and loop need nothing from GStreamer but a seek.
//!
//! Sound is not decoded (phase 1). Bytes in memory are not played (the
//! built-in decoder does those).

use crate::decoder::{Decoder, Frame, Provider, Source, StreamInfo};
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;

/// `GError`.
#[repr(C)]
pub struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

/// `GstMiniObject`: the head of buffers, samples and messages.
#[repr(C)]
pub struct MiniObject {
    type_: usize,
    refcount: c_int,
    lockstate: c_int,
    flags: c_uint,
    copy: *mut c_void,
    dispose: *mut c_void,
    free: *mut c_void,
    priv_uint: c_uint,
    priv_pointer: *mut c_void,
}

/// `GstBuffer`: the fields up to the times.
#[repr(C)]
pub struct Buffer {
    mini: MiniObject,
    pool: *mut c_void,
    pts: u64,
    dts: u64,
    duration: u64,
}

/// `GstMessage`: the fields up to the type.
#[repr(C)]
pub struct Message {
    mini: MiniObject,
    type_: c_uint,
}

/// `GstMapInfo`.
#[repr(C)]
pub struct MapInfo {
    memory: *mut c_void,
    flags: c_int,
    data: *const u8,
    size: usize,
    maxsize: usize,
    user_data: [*mut c_void; 4],
    reserved: [*mut c_void; 4],
}

rf_syslib::syslib! {
    /// The core library of GStreamer 1.x.
    pub struct Gst {
        dynamic: ["libgstreamer-1.0.so.0", "libgstreamer-1.0.so"],
        fn gst_init_check(argc: *mut c_int, argv: *mut *mut *mut c_char, error: *mut *mut GError) -> c_int;
        fn gst_parse_launch(description: *const c_char, error: *mut *mut GError) -> *mut c_void;
        fn gst_bin_get_by_name(bin: *mut c_void, name: *const c_char) -> *mut c_void;
        fn gst_element_set_state(element: *mut c_void, state: c_int) -> c_int;
        fn gst_element_query_duration(element: *mut c_void, format: c_int, duration: *mut i64) -> c_int;
        fn gst_element_seek_simple(element: *mut c_void, format: c_int, flags: c_int, position: i64) -> c_int;
        fn gst_element_get_bus(element: *mut c_void) -> *mut c_void;
        fn gst_bus_timed_pop_filtered(bus: *mut c_void, timeout: u64, types: c_int) -> *mut Message;
        fn gst_message_parse_error(message: *mut Message, error: *mut *mut GError, debug: *mut *mut c_char);
        fn gst_mini_object_unref(object: *mut c_void);
        fn gst_object_unref(object: *mut c_void);
        fn gst_sample_get_buffer(sample: *mut c_void) -> *mut Buffer;
        fn gst_sample_get_caps(sample: *mut c_void) -> *mut c_void;
        fn gst_caps_get_structure(caps: *mut c_void, index: c_uint) -> *mut c_void;
        fn gst_structure_get_int(structure: *mut c_void, name: *const c_char, value: *mut c_int) -> c_int;
        fn gst_structure_get_fraction(structure: *mut c_void, name: *const c_char, numerator: *mut c_int, denominator: *mut c_int) -> c_int;
        fn gst_buffer_map(buffer: *mut Buffer, info: *mut MapInfo, flags: c_int) -> c_int;
        fn gst_buffer_unmap(buffer: *mut Buffer, info: *mut MapInfo);
        fn gst_filename_to_uri(filename: *const c_char, error: *mut *mut GError) -> *mut c_char;
    }
}

rf_syslib::syslib! {
    /// GStreamer's app library: the sink the frames are pulled from.
    pub struct GstApp {
        dynamic: ["libgstapp-1.0.so.0", "libgstapp-1.0.so"],
        fn gst_app_sink_try_pull_sample(sink: *mut c_void, timeout: u64) -> *mut c_void;
        fn gst_app_sink_is_eos(sink: *mut c_void) -> c_int;
    }
}

rf_syslib::syslib! {
    /// GLib, which GStreamer is built on: its strings and errors are freed here.
    pub struct GLib {
        dynamic: ["libglib-2.0.so.0", "libglib-2.0.so"],
        fn g_free(memory: *mut c_void);
        fn g_error_free(error: *mut GError);
    }
}

rf_syslib::syslib! {
    /// GObject: the properties of GStreamer's elements.
    pub struct GObject {
        dynamic: ["libgobject-2.0.so.0", "libgobject-2.0.so"],
        fn g_object_get(object: *mut c_void, first_property: *const c_char, ...);
    }
}

const STATE_NULL: c_int = 1;
const STATE_PLAYING: c_int = 4;
const STATE_CHANGE_FAILURE: c_int = 0;
const FORMAT_TIME: c_int = 3;
const SEEK_FLUSH_ACCURATE: c_int = 1 | 2;
const MESSAGE_ERROR: c_int = 1 << 1;
const MAP_READ: c_int = 1;
const NO_TIME: u64 = u64::MAX;
/// How long one wait for a frame is (nanoseconds). The decoder looks for
/// an error of the pipeline between two waits.
const WAIT: u64 = 100_000_000;
/// How long a frame may take (waits): 30 seconds. After that the video
/// ends with an error.
const FIRST_FRAME_WAITS: u32 = 300;

struct Libs {
    gst: &'static Gst,
    app: &'static GstApp,
    glib: &'static GLib,
    gobject: &'static GObject,
}

/// The libraries, loaded and started once. The error is kept too.
fn libs() -> Result<&'static Libs, String> {
    static LIBS: OnceLock<Result<Libs, String>> = OnceLock::new();
    LIBS.get_or_init(|| {
        let (gst, app, glib, gobject) = (Gst::get()?, GstApp::get()?, GLib::get()?, GObject::get()?);
        let mut error: *mut GError = std::ptr::null_mut();
        // SAFETY: GStreamer takes no arguments here, and fills `error` or not.
        let ok = unsafe { (gst.gst_init_check)(std::ptr::null_mut(), std::ptr::null_mut(), &mut error) };
        let libs = Libs { gst, app, glib, gobject };
        if ok == 0 {
            return Err(format!("GStreamer does not start: {}", libs.take_error(error)));
        }
        Ok(libs)
    })
    .as_ref()
    .map_err(|why| {
        static TOLD: std::sync::Once = std::sync::Once::new();
        TOLD.call_once(|| renderfi::log_warn!("video", "no GStreamer on this machine, videos show their poster: {why}"));
        why.clone()
    })
}

/// True when GStreamer is on this machine and starts; else why not.
pub fn available() -> Result<(), String> {
    libs().map(|_| ())
}

impl Libs {
    /// The text of a `GError`, which is freed.
    fn take_error(&self, error: *mut GError) -> String {
        if error.is_null() {
            return "no reason given".into();
        }
        // SAFETY: a GError that GStreamer made has a message, and is ours to free.
        unsafe {
            let message = (*error).message;
            let text = if message.is_null() { "no reason given".into() } else { CStr::from_ptr(message).to_string_lossy().into_owned() };
            (self.glib.g_error_free)(error);
            text
        }
    }
}

/// The provider ("gstreamer"). It takes files and URLs.
pub struct GstProvider;

impl Provider for GstProvider {
    fn id(&self) -> &'static str {
        "gstreamer"
    }

    fn open(&self, source: &Source) -> Result<Option<Box<dyn Decoder>>, String> {
        let uri = match source {
            Source::Bytes(_) => return Ok(None),
            Source::Url(url) => url.clone(),
            Source::File(path) => {
                let libs = libs()?;
                let path = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
                if !path.exists() {
                    return Err(format!("cannot open {}: no such file", path.display()));
                }
                let name = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "a path with a zero byte".to_string())?;
                let mut error: *mut GError = std::ptr::null_mut();
                // SAFETY: `name` is a C string; the result is a new C string or null with `error`.
                unsafe {
                    let uri = (libs.gst.gst_filename_to_uri)(name.as_ptr(), &mut error);
                    if uri.is_null() {
                        return Err(libs.take_error(error));
                    }
                    let text = CStr::from_ptr(uri).to_string_lossy().into_owned();
                    (libs.glib.g_free)(uri.cast());
                    text
                }
            }
        };
        GstDecoder::open(&uri).map(|d| Some(Box::new(d) as Box<dyn Decoder>))
    }
}

struct GstDecoder {
    libs: &'static Libs,
    pipeline: *mut c_void,
    sink: *mut c_void,
    bus: *mut c_void,
    info: StreamInfo,
    /// The first frame, pulled when the video was opened.
    first: *mut c_void,
    /// Where the frame before ended (for frames without a time).
    last_end: f64,
}

// SAFETY: GStreamer's objects may be used from any thread, and a decoder
// is used by one thread at a time.
unsafe impl Send for GstDecoder {}

impl GstDecoder {
    fn open(uri: &str) -> Result<GstDecoder, String> {
        let libs = libs()?;
        let quoted = uri.replace('\\', "\\\\").replace('"', "\\\"");
        // (flags=1: video only)
        let description = format!("playbin uri=\"{quoted}\" flags=1 video-sink=\"videoconvert ! video/x-raw,format=BGRx ! appsink name=rfsink sync=false max-buffers=2\"");
        let description = CString::new(description).map_err(|_| "a URL with a zero byte".to_string())?;
        let mut error: *mut GError = std::ptr::null_mut();
        // SAFETY: the calls follow GStreamer's rules: the pipeline, the
        // sink and the bus are references this decoder owns until `drop`.
        unsafe {
            let pipeline = (libs.gst.gst_parse_launch)(description.as_ptr(), &mut error);
            if pipeline.is_null() {
                return Err(format!("GStreamer: {}", libs.take_error(error)));
            }
            if !error.is_null() {
                // (a pipeline with a problem that GStreamer could go around)
                libs.take_error(error);
            }
            // the app sink is inside the bin that is playbin's video sink
            let mut video_sink: *mut c_void = std::ptr::null_mut();
            (libs.gobject.g_object_get)(pipeline, c"video-sink".as_ptr(), &mut video_sink as *mut *mut c_void, std::ptr::null_mut::<c_void>());
            let sink = if video_sink.is_null() { std::ptr::null_mut() } else { (libs.gst.gst_bin_get_by_name)(video_sink, c"rfsink".as_ptr()) };
            if !video_sink.is_null() {
                (libs.gst.gst_object_unref)(video_sink);
            }
            let bus = (libs.gst.gst_element_get_bus)(pipeline);
            let mut d = GstDecoder { libs, pipeline, sink, bus, info: StreamInfo::default(), first: std::ptr::null_mut(), last_end: 0.0 };
            if sink.is_null() || bus.is_null() {
                return Err("GStreamer: the pipeline has no sink".into());
            }
            if (libs.gst.gst_element_set_state)(pipeline, STATE_PLAYING) == STATE_CHANGE_FAILURE {
                return Err(d.error().unwrap_or_else(|| "GStreamer: the pipeline does not start".into()));
            }
            // the first frame tells the size
            let mut waits = 0;
            d.first = loop {
                match d.pull()? {
                    Pulled::Sample(s) => break s,
                    Pulled::End => return Err("GStreamer: the video has no pictures".into()),
                    Pulled::Nothing if waits >= FIRST_FRAME_WAITS => return Err("GStreamer: no picture came in 30 seconds".into()),
                    Pulled::Nothing => waits += 1,
                }
            };
            let (width, height, frame_rate) = d.format(d.first);
            let mut length = 0i64;
            let known = (libs.gst.gst_element_query_duration)(pipeline, FORMAT_TIME, &mut length) != 0 && length > 0;
            d.info = StreamInfo { width, height, duration: if known { length as f64 / 1e9 } else { 0.0 }, frame_rate };
            if width == 0 || height == 0 {
                return Err("GStreamer: the pictures have no size".into());
            }
            Ok(d)
        }
    }

    /// An error message of the pipeline, if one waits.
    fn error(&self) -> Option<String> {
        // SAFETY: the bus is alive; a message that comes is ours to unref.
        unsafe {
            let message = (self.libs.gst.gst_bus_timed_pop_filtered)(self.bus, 0, MESSAGE_ERROR);
            if message.is_null() {
                return None;
            }
            let mut error: *mut GError = std::ptr::null_mut();
            let mut debug: *mut c_char = std::ptr::null_mut();
            (self.libs.gst.gst_message_parse_error)(message, &mut error, &mut debug);
            if !debug.is_null() {
                (self.libs.glib.g_free)(debug.cast());
            }
            (self.libs.gst.gst_mini_object_unref)(message.cast());
            Some(format!("GStreamer: {}", self.libs.take_error(error)))
        }
    }

    /// Wait a moment for the next sample.
    fn pull(&self) -> Result<Pulled, String> {
        // SAFETY: the sink is alive; a sample that comes is ours to unref.
        unsafe {
            let sample = (self.libs.app.gst_app_sink_try_pull_sample)(self.sink, WAIT);
            if !sample.is_null() {
                return Ok(Pulled::Sample(sample));
            }
            if let Some(why) = self.error() {
                return Err(why);
            }
            Ok(if (self.libs.app.gst_app_sink_is_eos)(self.sink) != 0 { Pulled::End } else { Pulled::Nothing })
        }
    }

    /// The width, the height and the frame rate of a sample.
    fn format(&self, sample: *mut c_void) -> (u32, u32, f64) {
        // SAFETY: the sample is alive; its caps and their structure belong to it.
        unsafe {
            let caps = (self.libs.gst.gst_sample_get_caps)(sample);
            if caps.is_null() {
                return (0, 0, 0.0);
            }
            let s = (self.libs.gst.gst_caps_get_structure)(caps, 0);
            let (mut w, mut h, mut n, mut d) = (0, 0, 0, 1);
            (self.libs.gst.gst_structure_get_int)(s, c"width".as_ptr(), &mut w);
            (self.libs.gst.gst_structure_get_int)(s, c"height".as_ptr(), &mut h);
            (self.libs.gst.gst_structure_get_fraction)(s, c"framerate".as_ptr(), &mut n, &mut d);
            (w.max(0) as u32, h.max(0) as u32, if n > 0 && d > 0 { n as f64 / d as f64 } else { 0.0 })
        }
    }
}

enum Pulled {
    Sample(*mut c_void),
    /// The end of the stream.
    End,
    /// Nothing yet.
    Nothing,
}

impl Decoder for GstDecoder {
    fn info(&self) -> StreamInfo {
        self.info
    }

    fn seek(&mut self, time: f64) -> Result<(), String> {
        // (a seek to the end gives no picture: stop inside the last frame)
        let frame = if self.info.frame_rate > 0.0 { 1.0 / self.info.frame_rate } else { 0.002 };
        let time = if self.info.duration > 0.0 { time.min(self.info.duration - frame / 2.0) } else { time }.max(0.0);
        // SAFETY: the pipeline is alive; the first sample is ours to unref.
        unsafe {
            if !self.first.is_null() {
                (self.libs.gst.gst_mini_object_unref)(std::mem::replace(&mut self.first, std::ptr::null_mut()));
            }
            if (self.libs.gst.gst_element_seek_simple)(self.pipeline, FORMAT_TIME, SEEK_FLUSH_ACCURATE, (time * 1e9) as i64) == 0 {
                return Err(self.error().unwrap_or_else(|| "GStreamer: this video cannot seek".into()));
            }
        }
        self.last_end = time;
        Ok(())
    }

    fn next_frame(&mut self, frame: &mut Frame) -> Result<bool, String> {
        let sample = if self.first.is_null() {
            // (a stream that stands still must not hold the worker for ever)
            let mut waits = 0;
            loop {
                match self.pull()? {
                    Pulled::Sample(s) => break s,
                    Pulled::End => return Ok(false),
                    Pulled::Nothing if waits >= FIRST_FRAME_WAITS => return Err("GStreamer: no picture came in 30 seconds".into()),
                    Pulled::Nothing => waits += 1,
                }
            }
        } else {
            std::mem::replace(&mut self.first, std::ptr::null_mut())
        };
        let (width, height, _) = self.format(sample);
        // SAFETY: the sample is alive until it is unreffed below; its
        // buffer belongs to it, and the mapped bytes are read while mapped.
        let copied = unsafe {
            let buffer = (self.libs.gst.gst_sample_get_buffer)(sample);
            let mut map: MapInfo = std::mem::zeroed();
            let mut copied = false;
            if !buffer.is_null() && (self.libs.gst.gst_buffer_map)(buffer, &mut map, MAP_READ) != 0 {
                let count = width as usize * height as usize;
                if count > 0 && map.size >= count * 4 {
                    // B, G, R and a byte that is not set: 0xAARRGGBB with full alpha
                    let bytes = std::slice::from_raw_parts(map.data, count * 4);
                    frame.pixels.clear();
                    frame.pixels.extend(bytes.as_chunks::<4>().0.iter().map(|b| 0xFF00_0000 | u32::from_le_bytes([b[0], b[1], b[2], 0])));
                    copied = true;
                }
                (self.libs.gst.gst_buffer_unmap)(buffer, &mut map);
            }
            if copied {
                let seconds = |t: u64| (t != NO_TIME).then_some(t as f64 / 1e9);
                frame.time = seconds((*buffer).pts).unwrap_or(self.last_end);
                frame.duration = seconds((*buffer).duration).unwrap_or(if self.info.frame_rate > 0.0 { 1.0 / self.info.frame_rate } else { 0.0 });
            }
            (self.libs.gst.gst_mini_object_unref)(sample);
            copied
        };
        if !copied {
            return Err("GStreamer: a picture could not be read".into());
        }
        (frame.width, frame.height) = (width, height);
        self.last_end = frame.time + frame.duration;
        Ok(true)
    }
}

impl Drop for GstDecoder {
    fn drop(&mut self) {
        // SAFETY: each reference is given back once.
        unsafe {
            if !self.first.is_null() {
                (self.libs.gst.gst_mini_object_unref)(self.first);
            }
            (self.libs.gst.gst_element_set_state)(self.pipeline, STATE_NULL);
            if !self.bus.is_null() {
                (self.libs.gst.gst_object_unref)(self.bus);
            }
            if !self.sink.is_null() {
                (self.libs.gst.gst_object_unref)(self.sink);
            }
            (self.libs.gst.gst_object_unref)(self.pipeline);
        }
    }
}
