//! Image files for `<image src="name"/>`: decode PNG, JPEG, GIF, WebP and
//! the other rf-image formats, on the calling thread or on worker threads.
//! Animated files (GIF, APNG, WebP) play: their frames are decoded ahead
//! on the worker threads and shown by `update` when they are due.
//!
//! Decoding goes through an [`rf_image::Registry`], so an app can add its
//! own decoders (`ui.image_codecs_mut().add_decoder_first(...)`). Errors never
//! panic: they are returned and also reported by `take_warnings`.
//!
//! Async decodes wait in a queue with priorities (`pool::Queue`); the
//! image cache (image_cache.rs) decides the priority and the size of the
//! decodes of pictures from asset files.

use crate::Ui;
use crate::image_cache::Cache;
use crate::pool::{HELD, Queue, Ticket};
use rf_image::{AnimFrame, AnimationDecoder, CancelToken, DecodeOptions, Error, ImageBuf, Loaded, Registry, Source};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type Notify = Arc<dyn Fn() + Send + Sync>;

/// What a worker decodes.
pub(crate) enum Input {
    Bytes(Vec<u8>),
    File(PathBuf),
    /// A file of an asset source (read on the worker too).
    Asset(Arc<dyn crate::AssetSource>, String),
}

/// How to run one async decode.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Job {
    /// Lower runs first (`pool::Queue`).
    pub priority: u32,
    /// Decode at this size (`DecodeOptions::target`); None: the full size.
    pub target: Option<(u32, u32)>,
    /// The pixel limit for a file that is not trusted.
    pub max_pixels: Option<u64>,
    /// Also make a preview this many pixels on its longest side (0: none).
    pub preview: u32,
}

impl Job {
    /// An app's own load: first in line, the full size.
    pub(crate) fn app(max_pixels: Option<u64>) -> Job {
        Job { priority: 0, target: None, max_pixels, preview: 0 }
    }
}

/// A decoded file: a still image, or the first frame of an animation and
/// the decoder for the others.
enum Decoded {
    /// The image, the size of the picture in the file when the image is a
    /// smaller copy, and a tiny preview (when asked for).
    Still(ImageBuf, Option<(u32, u32)>, Option<ImageBuf>),
    /// The last part is the pixel limit of the load (sandboxed documents).
    Animated(AnimFrame, Box<dyn AnimationDecoder>, Option<u64>),
}

/// The next frame of an animation, under the pixel limit of its load. A
/// panic in the decoder (a broken file it did not expect) is an error,
/// not the end of the worker thread.
fn next_frame(dec: &mut dyn AnimationDecoder, limit: Option<u64>) -> Result<Option<AnimFrame>, Error> {
    rf_image::with_pixel_limit(limit, || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dec.next_frame())).unwrap_or_else(|_| Err(Error::Corrupt("the animation decoder failed".into())))
    })
}

struct Done {
    name: String,
    ticket: u64,
    result: Result<Decoded, Error>,
    /// Time the decode took, in microseconds.
    micros: u64,
    /// Bytes added to the queue's `landed` counter for this result.
    landed: usize,
}

/// An async load on its way.
struct Pending {
    id: u64,
    ticket: Arc<Ticket>,
}

/// Frames decoded ahead of time, shared with the worker that decodes them.
struct Ahead {
    /// `None` while a worker holds it, or once every frame is cached.
    decoder: Option<Box<dyn AnimationDecoder>>,
    /// Frames after the one on screen, in order.
    queue: VecDeque<AnimFrame>,
    /// A job for this animation is queued or running.
    busy: bool,
    error: Option<Error>,
    /// The pixel limit of the load.
    limit: Option<u64>,
}

/// Slack when comparing frame times (seconds).
const EPSILON: f64 = 1e-6;

/// Frames kept decoded ahead of the one on screen.
const AHEAD: usize = 3;
/// Animations up to this many bytes of pixels keep all frames after the
/// first pass, so later passes decode nothing.
const CACHE_BYTES: usize = 64 << 20;

/// An animated image on its way: which frame shows and when the next one is due.
pub(crate) struct Player {
    ahead: Arc<Mutex<Ahead>>,
    frames: usize,
    /// Passes to play; 0 = forever.
    loops: u32,
    /// Index of the frame on screen and the passes finished.
    shown: usize,
    plays: u32,
    /// Ui time (seconds) when the next frame should show.
    due: f64,
    /// Time left until `due` while paused or off screen.
    paused: Option<f64>,
    /// Every frame, filled during the first pass when they fit in `CACHE_BYTES`.
    cache: Option<Vec<Arc<AnimFrame>>>,
    finished: bool,
}

impl Player {
    fn new(first: &AnimFrame, decoder: Box<dyn AnimationDecoder>, now: f64, limit: Option<u64>) -> Player {
        let frames = decoder.frame_count().max(1);
        let loops = decoder.loop_count();
        let bytes = (decoder.width() as usize * decoder.height() as usize * 4).saturating_mul(frames);
        let cache = (bytes <= CACHE_BYTES).then(|| {
            let mut c = Vec::with_capacity(frames);
            c.push(Arc::new(first.clone()));
            c
        });
        Player {
            ahead: Arc::new(Mutex::new(Ahead { decoder: Some(decoder), queue: VecDeque::new(), busy: false, error: None, limit })),
            frames,
            loops,
            shown: 0,
            plays: 0,
            due: now + first.display_ms() as f64 / 1000.0,
            paused: None,
            cache,
            finished: false,
        }
    }

    fn cached(&self) -> bool {
        self.cache.as_ref().is_some_and(|c| c.len() == self.frames)
    }

    /// The frame after the one on screen, if it is decoded.
    fn take_next(&mut self) -> Option<Arc<AnimFrame>> {
        let next = (self.shown + 1) % self.frames;
        if self.cached() {
            return self.cache.as_ref().and_then(|c| c.get(next).cloned());
        }
        let frame = Arc::new(self.ahead.lock().ok()?.queue.pop_front()?);
        if let Some(c) = &mut self.cache
            && c.len() == next
        {
            c.push(frame.clone());
            if c.len() == self.frames
                && let Ok(mut a) = self.ahead.lock()
            {
                // all frames kept: the decoder is not needed any more
                a.decoder = None;
                a.queue.clear();
            }
        }
        Some(frame)
    }

    /// The frames to decode next, when the queue runs low.
    fn want_frames(&self) -> Option<Arc<Mutex<Ahead>>> {
        if self.cached() || self.finished {
            return None;
        }
        let mut a = self.ahead.lock().ok()?;
        if a.busy || a.decoder.is_none() || a.queue.len() >= AHEAD || a.error.is_some() {
            return None;
        }
        a.busy = true;
        Some(self.ahead.clone())
    }

    /// True when the next frame is not decoded yet.
    fn stalled(&self) -> bool {
        !self.cached() && self.ahead.lock().is_ok_and(|a| a.queue.is_empty() && a.error.is_none())
    }
}

/// Decoders, the worker threads for async loads and animation frames, the
/// animations that play, and the image cache.
pub(crate) struct Loader {
    registry: Registry,
    queue: Queue,
    done: Arc<Mutex<Vec<Done>>>,
    /// The latest async load per image name; older results are dropped.
    pending: HashMap<String, Pending>,
    next_ticket: u64,
    pub(crate) notify: Option<Notify>,
    players: HashMap<String, Player>,
    /// Sizes, priorities and the memory budget of pictures from asset files.
    pub(crate) cache: Cache,
}

/// Decode threads by default. Each decode can also use several threads
/// inside (JPEG IDCT, colour conversion), so a few workers are enough.
fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4)
}

impl Default for Loader {
    fn default() -> Self {
        Loader {
            registry: Registry::standard(),
            queue: Queue::new("renderfi-image", default_threads()),
            done: Arc::default(),
            pending: HashMap::new(),
            next_ticket: 0,
            notify: None,
            players: HashMap::new(),
            cache: Cache::default(),
        }
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // Stop running decodes; workers end when the queue is dropped.
        for p in self.pending.values() {
            p.ticket.cancel();
        }
    }
}

impl Loader {
    /// Forget an async load, stop an animation and stop managing the
    /// picture (the image was set or removed meanwhile).
    pub(crate) fn forget(&mut self, name: &str) {
        self.cancel(name);
        self.players.remove(name);
        self.cache.forget(name);
    }

    /// Cancel the async load of `name`, if there is one.
    /// Is a decode of `name` on its way?
    pub(crate) fn is_pending(&self, name: &str) -> bool {
        self.pending.contains_key(name)
    }

    pub(crate) fn cancel(&mut self, name: &str) {
        if let Some(p) = self.pending.remove(name) {
            p.ticket.cancel();
            self.cache.stats.cancelled += 1;
        }
    }

    /// Move the waiting decode of `name` in the queue.
    pub(crate) fn set_priority(&mut self, name: &str, priority: u32) {
        if let Some(p) = self.pending.get(name) {
            p.ticket.set_priority(priority);
        }
    }

    /// Wake idle decode threads (priorities changed).
    pub(crate) fn poke(&self) {
        if !self.pending.is_empty() {
            self.queue.poke();
        }
    }

    /// Decodes far from the screen wait while the cache holds `limit`
    /// bytes (with the decodes that finished and wait for `update`).
    pub(crate) fn set_fill(&self, bytes: usize, limit: usize) {
        self.queue.set_fill(bytes, limit);
    }

    /// (waiting, held, running) decodes.
    pub(crate) fn queue_counts(&self) -> (usize, usize, usize) {
        let held = self.pending.values().filter(|p| p.ticket.priority() >= HELD).count();
        (self.pending.len() - held, held, self.queue.running())
    }

    /// Change the number of decode threads. Waiting decodes go to the new
    /// threads; running ones finish on the old.
    pub(crate) fn set_threads(&mut self, threads: usize) {
        if threads == self.queue.threads() {
            return;
        }
        let old = std::mem::replace(&mut self.queue, Queue::new("renderfi-image", threads));
        drop(old); // (cancels what waited there)
        let waiting: Vec<String> = self.pending.keys().cloned().collect();
        for name in waiting {
            self.cancel(&name);
            if let Some(e) = self.cache.entries.get_mut(&name) {
                e.forget_job();
            }
        }
    }

    /// Decode `input` as image `name` on a worker; a load of the same name
    /// that waits or runs is cancelled.
    pub(crate) fn submit(&mut self, name: &str, input: Input, job: Job) {
        self.cancel(name);
        self.players.remove(name);
        self.next_ticket += 1;
        let ticket = Ticket::new(job.priority);
        self.pending.insert(name.to_string(), Pending { id: self.next_ticket, ticket: ticket.clone() });
        let (name, id, registry) = (name.to_string(), self.next_ticket, self.registry.clone());
        let (done, notify) = (self.done.clone(), self.notify.clone());
        let t = ticket.clone();
        let landed = self.queue.landed();
        self.queue.push(ticket, move || {
            if t.is_cancelled() {
                return;
            }
            let start = rf_util::time::Instant::now();
            let result = decode_input(&registry, input, t.token(), job);
            let micros = start.elapsed().as_micros() as u64;
            // a picture of the cache counts against its budget at once, so
            // that held decodes stay held before `update` takes it
            let bytes = match &result {
                Ok(Decoded::Still(img, ..)) if job.preview > 0 => img.pixels().len() * 4,
                _ => 0,
            };
            landed.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
            if let Ok(mut d) = done.lock() {
                d.push(Done { name, ticket: id, result, micros, landed: bytes });
            }
            if let Some(f) = &notify {
                f();
            }
        });
    }

    /// Decode the next frames of an animation on a worker.
    fn decode_frames(&self, ahead: Arc<Mutex<Ahead>>) {
        let notify = self.notify.clone();
        self.queue.push(Ticket::new(0), move || {
            decode_ahead(&ahead);
            if let Some(f) = &notify {
                f();
            }
        });
    }

    /// With no decode threads (the web): run decodes for a slice of time.
    /// Returns true when decodes are left.
    fn run_on_this_thread(&self) -> bool {
        self.queue.threads() == 0 && self.queue.run_for(self.cache.slice)
    }
}

/// Fill the queue of an animation. The decoder is taken out while it
/// works, so the UI thread never waits for a frame decode.
fn decode_ahead(ahead: &Arc<Mutex<Ahead>>) {
    rf_trace::zone!("image.frames");
    let Some((mut dec, queued, limit)) = ahead.lock().ok().and_then(|mut a| Some((a.decoder.take()?, a.queue.len(), a.limit))) else { return };
    let mut frames = Vec::new();
    let mut error = None;
    let mut rewound = false;
    // a strong count of 1 means the player is gone: stop
    while queued + frames.len() < AHEAD && Arc::strong_count(ahead) > 1 {
        match next_frame(dec.as_mut(), limit) {
            Ok(Some(f)) => {
                frames.push(f);
                rewound = false;
            }
            // the end of a pass: start again (twice in a row: no frames at all)
            Ok(None) if !rewound => {
                rewound = true;
                if let Err(e) = dec.rewind() {
                    error = Some(e);
                    break;
                }
            }
            Ok(None) => break,
            Err(e) => {
                error = Some(e);
                break;
            }
        }
    }
    if let Ok(mut a) = ahead.lock() {
        a.queue.extend(frames);
        a.decoder = Some(dec);
        a.error = a.error.take().or(error);
        a.busy = false;
    }
}

fn decode_input(registry: &Registry, input: Input, cancel: &CancelToken, job: Job) -> Result<Decoded, Error> {
    let src = match input {
        Input::Bytes(b) => Source::from_vec(b, None),
        Input::File(p) => Source::from_path(p)?,
        Input::Asset(src, path) => {
            let missing = || Error::Io(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{path}: no such asset")));
            let bytes = src.read(&path).ok_or_else(missing)?;
            // the name helps formats without a signature (TGA)
            Source::from_vec(bytes.into_owned(), Some(PathBuf::from(&path)))
        }
    };
    decode_source(registry, &src, cancel, job)
}

/// Decode a file: a still image, or the first frame of an animation.
fn decode_source(registry: &Registry, src: &Source<'static>, cancel: &CancelToken, job: Job) -> Result<Decoded, Error> {
    static DECODED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    rf_trace::zone!("image.decode");
    rf_trace::counter!("images decoded", DECODED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1);
    let max_pixels = job.max_pixels;
    let mut options = DecodeOptions::with_cancel(cancel.clone());
    options.max_pixels = max_pixels;
    options.target = job.target;
    // the size in the file, when the decode may give a smaller copy
    // (reading the header costs little next to the decode)
    let natural = job.target.and_then(|_| registry.probe(src).ok()).map(|m| (m.width, m.height));
    match registry.load(src, &options)? {
        Loaded::Still(img) => {
            let preview = (job.preview > 0).then(|| {
                let (w, h) = (img.width(), img.height());
                let s = job.preview as f64 / w.max(h) as f64;
                let size = |n: u32| ((n as f64 * s).round() as u32).clamp(1, n.max(1));
                if s >= 1.0 { img.clone() } else { rf_image::resize::downscale(&img, size(w), size(h)) }
            });
            Ok(Decoded::Still(img, natural, preview))
        }
        Loaded::Animated(mut dec) => {
            // under a limit, all frames together may take 8 times the
            // pixels of one image (they are kept decoded while they play)
            let all = dec.width() as u64 * dec.height() as u64 * dec.frame_count().max(1) as u64;
            if max_pixels.is_some_and(|max| all > max.saturating_mul(8)) {
                return Err(Error::TooLarge { width: dec.width(), height: dec.height() });
            }
            let first = next_frame(dec.as_mut(), max_pixels)?.ok_or_else(|| Error::Corrupt("animation without frames".into()))?;
            Ok(Decoded::Animated(first, dec, max_pixels))
        }
    }
}

impl Ui {
    /// How many frames of image `name` are kept decoded (1 for a still image).
    pub(crate) fn loader_frames(&self, name: &str) -> usize {
        self.loader.players.get(name).map_or(1, |p| if p.cache.is_some() { p.frames } else { AHEAD + 1 })
    }

    /// The image decoders (loading pictures) and encoders
    /// ([`Ui::render_to_image`]). The built-in ones are there by default.
    pub fn image_codecs(&self) -> &Registry {
        &self.loader.registry
    }

    /// Add or replace decoders and encoders, for example a faster JPEG
    /// decoder: `ui.image_codecs_mut().add_decoder_first(Arc::new(MyJpeg))`.
    pub fn image_codecs_mut(&mut self) -> &mut Registry {
        &mut self.loader.registry
    }

    /// Decode an image file in memory (PNG, JPEG, GIF, WebP, ...) and show
    /// it in `<image src="name"/>`. Animated files (GIF, APNG, WebP) play.
    /// On failure the image is left as it was, and the error is returned
    /// and reported as a warning.
    pub fn load_image(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        let opts = DecodeOptions::default();
        let r = match self.loader.registry.load(&Source::from_bytes(bytes, None), &opts) {
            Ok(Loaded::Still(img)) => Ok(Decoded::Still(img, None, None)),
            // an animation goes on decoding later: it needs its own copy of the bytes
            Ok(Loaded::Animated(_)) => decode_source(&self.loader.registry, &Source::from_vec(bytes.to_vec(), None), &opts.cancel, Job::app(None)),
            Err(e) => Err(e),
        };
        self.finish_load(name, r)
    }

    /// Like [`Ui::load_image`], from a file. The extension helps formats
    /// without a signature (TGA).
    pub fn load_image_file(&mut self, name: &str, path: impl AsRef<Path>) -> Result<(), Error> {
        let path = path.as_ref();
        let r = Source::from_path(path).and_then(|s| decode_source(&self.loader.registry, &s, &CancelToken::new(), Job::app(None)));
        self.finish_load(name, r)
    }

    /// Decode on a worker thread. The image appears at the first `update`
    /// after the decode ends; errors become warnings. A later load or
    /// `set_image` / `remove_image` of the same name wins over this one.
    pub fn load_image_async(&mut self, name: &str, bytes: Vec<u8>) {
        self.loader.cache.forget(name);
        self.loader.submit(name, Input::Bytes(bytes), Job::app(None));
    }

    /// Like [`Ui::load_image_async`]; the file is also read on the worker.
    pub fn load_image_file_async(&mut self, name: &str, path: impl Into<PathBuf>) {
        self.loader.cache.forget(name);
        self.loader.submit(name, Input::File(path.into()), Job::app(None));
    }

    /// Number of async loads not yet shown. Decodes the image cache holds
    /// back (pictures far from the screen while the cache is half full)
    /// do not count; a decode of a picture far from the screen that runs
    /// (or will run: the cache is not half full) counts, since it ends
    /// and changes the picture of its node.
    pub fn images_loading(&self) -> usize {
        let holds = self.loader.queue.holds();
        self.loader.pending.values().filter(|p| p.ticket.priority() < HELD || !holds || p.ticket.started()).count()
    }

    /// Called on a worker thread each time an async decode ends (and when
    /// frames of an animation are ready), so an event loop can wake up and
    /// call `update` (for example with `rf_platform::Waker::wake`). Set it
    /// before the first async load.
    pub fn set_image_loaded_callback(&mut self, f: impl Fn() + Send + Sync + 'static) {
        self.loader.notify = Some(Arc::new(f));
    }

    /// The index of the frame on screen and the frame count of the
    /// animated image `name`; `None` when it is not animated.
    pub fn animation_frame(&self, name: &str) -> Option<(usize, usize)> {
        self.loader.players.get(name).map(|p| (p.shown, p.frames))
    }

    /// Seconds until an animated image shows its next frame, a scroll
    /// snaps at the end of a wheel burst, a long press fires, the device's
    /// tilt that the styles read moves on (`env(device-tilt-*)`), or a timer of
    /// a native widget is due (`WidgetCx::request_tick_at`); `None` when nothing waits. An
    /// event loop that sleeps until the next event wakes up after this long
    /// and calls `update` (rf-app's `AppWindow::timeout` does). Paused,
    /// finished and off-screen animations do not count.
    pub fn next_frame_in(&self) -> Option<f64> {
        let now = self.now();
        let waits = self.loader.players.values().filter(|p| p.paused.is_none() && !p.finished).map(|p| {
            // a late frame that is still decoding: look again soon
            if now + EPSILON >= p.due && p.stalled() { 0.01 } else { (p.due - now).max(0.0) }
        });
        // decodes that run in `update` (no decode threads): soon again
        let decoding = (self.loader.queue.threads() == 0 && self.images_loading() > 0).then_some(0.0);
        waits.chain(self.scroll_wait()).chain(self.motion_event_wait()).chain(self.native_wait()).chain(self.gesture_wait()).chain(self.script_wait()).chain(self.tilt_wait()).chain(self.html_wait()).chain(decoding).reduce(f64::min)
    }

    fn finish_load(&mut self, name: &str, r: Result<Decoded, Error>) -> Result<(), Error> {
        let managed = self.loader.cache.entries.contains_key(name);
        match r {
            Ok(Decoded::Still(img, natural, preview)) => {
                let (w, h, px) = img.into_parts();
                if managed {
                    let natural = natural.unwrap_or((w, h));
                    self.loader.players.remove(name);
                    self.store_sized(name, w, h, px, natural);
                    self.cache_decoded(name, Some((w, h)), Some(natural), preview);
                } else {
                    self.set_image(name, w, h, px);
                }
                Ok(())
            }
            Ok(Decoded::Animated(first, dec, limit)) => {
                let player = Player::new(&first, dec, self.now(), limit);
                let (w, h, px) = first.image.into_parts();
                if managed {
                    self.loader.players.remove(name);
                    self.store_image(name, w, h, px);
                    self.cache_decoded(name, None, None, None);
                } else {
                    self.set_image(name, w, h, px);
                }
                if let Some(ahead) = player.want_frames() {
                    self.loader.decode_frames(ahead);
                }
                self.loader.players.insert(name.to_string(), player);
                Ok(())
            }
            Err(e) => {
                if let Some(c) = self.loader.cache.entries.get_mut(name) {
                    c.fail();
                }
                self.frame.warn(format!("image '{name}': {e}"));
                Err(e)
            }
        }
    }

    /// Show finished async decodes. Called by `update`. Without decode
    /// threads (the web) it first runs decodes for a slice of time.
    pub(crate) fn apply_loaded_images(&mut self) {
        // (also the frames of animations, which have no pending load)
        self.loader.run_on_this_thread();
        let done = match self.loader.done.lock() {
            Ok(mut d) => std::mem::take(&mut *d),
            Err(_) => return,
        };
        let dropped = self.loader.queue.take_dropped() as u64;
        self.loader.cache.stats.cancelled += dropped;
        let landed = self.loader.queue.landed();
        let mut decoded = false;
        for d in done {
            self.loader.cache.stats.decodes += 1;
            self.loader.cache.stats.decode_micros += d.micros;
            // (saturating: a decode of a queue replaced by `set_threads`
            // counted on that queue)
            let mut v = landed.load(std::sync::atomic::Ordering::Relaxed);
            while let Err(now) = landed.compare_exchange_weak(v, v.saturating_sub(d.landed), std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed) {
                v = now;
            }
            // only the latest load of a name counts
            if self.loader.pending.get(&d.name).is_none_or(|p| p.id != d.ticket) {
                continue;
            }
            self.loader.pending.remove(&d.name);
            if let Err(Error::Cancelled) = d.result {
                if let Some(c) = self.loader.cache.entries.get_mut(&d.name) {
                    c.forget_job();
                }
                continue;
            }
            let r = self.finish_load(&d.name, d.result).map_err(|e| e.to_string());
            self.asset_image_done(&d.name, r); // images of asset files (assets/mod.rs)
            decoded = true;
        }
        if decoded {
            self.make_room(); // the cache's budget (image_cache.rs)
        }
    }

    /// Move animations on: show each frame that is due. An animation whose
    /// nodes are all off screen or have `playing="false"` waits where it
    /// is. Called by `update`.
    pub(crate) fn advance_animations(&mut self) {
        if self.loader.players.is_empty() {
            return;
        }
        rf_trace::zone!("image.animate");
        let now = self.now();
        let active = self.frame.playing_images(&self.ctx, &self.input.scroll, self.viewport);
        let mut show = Vec::new();
        let mut jobs = Vec::new();
        for (name, p) in &mut self.loader.players {
            if !active.contains(name.as_str()) {
                if p.paused.is_none() {
                    p.paused = Some((p.due - now).max(0.0));
                }
                continue;
            }
            if let Some(left) = p.paused.take() {
                p.due = now + left;
            }
            // (a microsecond of slack: 0.1 + 0.2 must reach 0.3)
            if !p.finished && now + EPSILON >= p.due {
                let next = (p.shown + 1) % p.frames;
                if next == 0 && p.loops > 0 && p.plays + 1 >= p.loops {
                    p.finished = true; // the last frame stays
                } else if let Some(frame) = p.take_next() {
                    p.plays += u32::from(next == 0);
                    p.shown = next;
                    // after a long stall (or a busy app) frames do not rush to catch up
                    let from = if now - p.due > 0.25 { now } else { p.due };
                    p.due = from + frame.display_ms() as f64 / 1000.0;
                    show.push((name.clone(), frame));
                }
            }
            if let Some(e) = p.ahead.lock().ok().and_then(|mut a| a.error.take()) {
                self.frame.warn(format!("image '{name}': {e}"));
            }
            jobs.extend(p.want_frames());
        }
        for ahead in jobs {
            self.loader.decode_frames(ahead);
        }
        for (name, frame) in show {
            let img = &frame.image;
            self.store_image(&name, img.width(), img.height(), img.pixels().to_vec());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Ui;

    /// Render a small UI, write it with fatmap's PNG writer, read it back.
    #[test]
    fn png_written_by_fatmap_reads_back() {
        let mut ui = Ui::with_threads(1);
        let root = ui
            .load_markup(r#"<box style="padding: 6; gap: 4; background-color: #204080"><box style="width: 20; height: 10; background-color: rgba(255,128,0,0.5); border-radius: 4"/><text style="color: #fff">Hi</text></box>"#)
            .unwrap();
        ui.set_root(root).unwrap();
        let s = ui.render(50, 40, 1.0);
        let path = std::env::temp_dir().join(format!("renderfi-png-{}.png", std::process::id()));
        s.save(&path).unwrap();
        ui.load_image_file("shot", &path).unwrap();
        std::fs::remove_file(&path).ok();
        let img = ui.images.get("shot").unwrap();
        assert_eq!((img.width, img.height), (50, 40));
        for (y, row) in s.rows().enumerate() {
            for (x, &want) in row.iter().enumerate() {
                let got = img.pixels[y * 50 + x];
                // the file stores straight alpha: rounding may move a channel by 1
                for sh in [0, 8, 16, 24] {
                    assert!(((got >> sh) & 255).abs_diff((want >> sh) & 255) <= 1, "({x}, {y}): {got:08X} vs {want:08X}");
                }
            }
        }
    }

    #[test]
    fn broken_files_warn_and_keep_the_old_image() {
        let mut ui = Ui::with_threads(1);
        ui.set_image("a", 1, 1, vec![0xFF11_2233]);
        assert!(ui.load_image("a", b"\x89PNG\r\n\x1a\nbroken").is_err());
        assert!(ui.load_image("a", b"not an image").is_err());
        assert!(ui.load_image_file("a", "/no/such/file.png").is_err());
        assert_eq!(ui.images["a"].pixels, vec![0xFF11_2233]);
        let w = ui.take_warnings();
        assert!(w.iter().any(|w| w.contains("image 'a'") && w.contains("unknown image format")), "{w:?}");
    }

    #[test]
    fn async_loads_apply_at_update_and_latest_wins() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box style="align-items: flex-start"><image id="p" src="photo"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        let qoi = |v: u8| {
            let mut f = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
            f.extend_from_slice(&[0xFE, v, v, v, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
            f
        };
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w = woken.clone();
        ui.set_image_loaded_callback(move || {
            w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        ui.load_image_async("photo", qoi(10));
        ui.load_image_async("photo", qoi(20)); // replaces the first
        ui.load_image_async("bad", b"garbage".to_vec());
        let t = rf_util::time::Instant::now();
        while ui.images_loading() > 0 {
            assert!(t.elapsed().as_secs() < 10, "decode did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
            ui.update(100.0, 100.0);
        }
        assert_eq!(ui.images["photo"].pixels[0], 0xFF14_1414);
        let r = ui.layout(ui.find("p").unwrap()).unwrap().rect;
        assert_eq!((r.width, r.height), (3.0, 2.0));
        assert!(ui.take_warnings().iter().any(|w| w.contains("image 'bad'")));
        assert!(woken.load(std::sync::atomic::Ordering::Relaxed) >= 2);

        // set_image after an async load wins over it
        ui.load_image_async("photo", qoi(30));
        ui.set_image("photo", 1, 1, vec![0xFF00_0000]);
        assert_eq!(ui.images_loading(), 0);
        std::thread::sleep(std::time::Duration::from_millis(50));
        ui.update(100.0, 100.0);
        assert_eq!(ui.images["photo"].pixels, vec![0xFF00_0000]);
    }

    const GIF: &[u8] = include_bytes!("../../rf-image/tests/data/anim.gif");

    /// Update at `t` seconds; wait for frame `want` while frames still
    /// decode on the worker threads (at most a second).
    fn frame_at(ui: &mut Ui, t: f64, want: usize) -> usize {
        ui.set_time(t);
        let start = rf_util::time::Instant::now();
        loop {
            ui.update(100.0, 100.0);
            let shown = ui.animation_frame("gif").map_or(usize::MAX, |f| f.0);
            // wait only while the next frame is still decoding
            let decoding = ui.loader.players.get("gif").is_some_and(|p| p.stalled());
            if shown == want || !decoding || start.elapsed().as_secs_f64() > 1.0 {
                return shown;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn animated_gif_plays_through_the_frame_clock() {
        // 4 frames of 100, 200, 300 and 100 ms (50 ms shows as 100), 3 plays
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box><image id="a" src="gif"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.set_time(0.0);
        ui.load_image("gif", GIF).unwrap();
        ui.update(100.0, 100.0);
        assert_eq!(ui.animation_frame("gif"), Some((0, 4)));
        let id = ui.images["gif"].id();
        assert!((ui.next_frame_in().unwrap() - 0.1).abs() < 1e-9);
        assert_eq!(frame_at(&mut ui, 0.05, 1), 0, "not due yet");
        assert_eq!(frame_at(&mut ui, 0.1, 1), 1);
        assert_eq!(frame_at(&mut ui, 0.3, 2), 2);
        assert_eq!(frame_at(&mut ui, 0.6, 3), 3);
        // the same image, a new version: a GPU backend uploads the new frame only
        assert_eq!((ui.images["gif"].id(), ui.images["gif"].version()), (id, 4));
        // two more passes, then the last frame stays
        let mut t = 0.7;
        for pass in 1..3 {
            for f in 0..4 {
                assert_eq!(frame_at(&mut ui, t, f), f, "pass {pass}");
                t += [0.1, 0.2, 0.3, 0.1][f];
            }
        }
        assert_eq!(frame_at(&mut ui, t + 5.0, 0), 3, "finished on the last frame");
        assert_eq!(ui.next_frame_in(), None);
        // set_image stops the animation
        ui.set_image("gif", 1, 1, vec![0]);
        assert_eq!(ui.animation_frame("gif"), None);
    }

    #[test]
    fn animations_wait_off_screen_and_when_paused() {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("t", ".away { margin: 0 0 0 500 }").unwrap();
        let root = ui.load_markup(r#"<box style="align-items: flex-start"><image id="a" class="away" src="gif"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.set_time(0.0);
        ui.load_image_async("gif", GIF.to_vec());
        while ui.images_loading() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            ui.update(100.0, 100.0);
        }
        assert_eq!(frame_at(&mut ui, 5.0, 1), 0, "off screen: no progress");
        assert_eq!(ui.next_frame_in(), None);
        // on screen (from 5.0) it goes on from where it stopped: 100 ms left
        let a = ui.find("a").unwrap();
        ui.remove_class(a, "away").unwrap();
        assert_eq!(frame_at(&mut ui, 5.0, 1), 0);
        assert_eq!(frame_at(&mut ui, 5.05, 1), 0);
        assert_eq!(frame_at(&mut ui, 5.1, 1), 1);
        // playing="false" pauses with 100 of the 200 ms left; true resumes
        ui.set(a, "playing", false).unwrap();
        assert_eq!(frame_at(&mut ui, 5.2, 2), 1);
        assert_eq!(frame_at(&mut ui, 9.0, 2), 1);
        assert_eq!(ui.next_frame_in(), None);
        ui.set(a, "playing", true).unwrap();
        assert_eq!(frame_at(&mut ui, 9.0, 2), 1);
        assert!((ui.next_frame_in().unwrap() - 0.1).abs() < 1e-9);
        assert_eq!(frame_at(&mut ui, 9.05, 2), 1);
        assert_eq!(frame_at(&mut ui, 9.1, 2), 2);
    }

    #[test]
    fn app_decoders_come_first() {
        struct Fake;
        impl rf_image::DecoderProvider for Fake {
            fn id(&self) -> &'static str {
                "fake"
            }
            fn name(&self) -> &'static str {
                "Fake image"
            }
            fn extensions(&self) -> &'static [&'static str] {
                &["fake"]
            }
            fn sniff(&self, header: &[u8]) -> bool {
                header.starts_with(b"FAKE")
            }
            fn decode(&self, _: &rf_image::Source<'_>, _: &rf_image::DecodeOptions) -> rf_image::Result<rf_image::ImageBuf> {
                rf_image::ImageBuf::new(2, 1, vec![0xFFAB_CDEF; 2])
            }
        }
        let mut ui = Ui::with_threads(1);
        ui.image_codecs_mut().add_decoder_first(std::sync::Arc::new(Fake));
        ui.load_image("x", b"FAKE data").unwrap();
        assert_eq!(ui.images["x"].pixels, vec![0xFFAB_CDEF; 2]);
    }
}
