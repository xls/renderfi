//! The pump: it runs a decoder a few frames ahead of the player.
//!
//! The decoder fills a queue of [`QUEUE`] frames and then sleeps until the
//! player takes one. So the work follows the playback: a paused or hidden
//! video, whose player takes no frames, decodes nothing.
//!
//! - **`preload`** sets how far ahead the queue goes before the video
//!   plays ([`Preload`]): `metadata` decodes the first frame only, `auto`
//!   up to a second of frames (at most [`AUTO_BYTES`]), held until the
//!   video plays, so it starts with no wait. Playing makes it at least
//!   [`QUEUE`].
//! - A **seek** bumps a generation number and empties the queue. A frame
//!   that was being decoded for the old position is dropped when it comes.
//! - With **loop** the pump goes back to the start by itself at the end
//!   and counts the rounds (`Queued::epoch`), so the first frames of the
//!   next round are ready before the last frame of this round is shown.
//! - The **buffers** go around: the player gives back the pixels of
//!   frames it no longer shows ([`Pump::recycle`]).
//!
//! The same steps run on a worker thread, or, without threads (the web, a
//! test that wants exact frames), inside the calls of the player.

use crate::decoder::{Decoder, Frame, Provider, Source, StreamInfo};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// How many decoded frames wait for the player while it plays.
pub(crate) const QUEUE: usize = 3;
/// `preload="auto"`: the most bytes of frames held ahead (and a second of
/// frames at most).
pub(crate) const AUTO_BYTES: usize = 8 << 20;
/// `preload="auto"`: the most frames held ahead.
const AUTO_FRAMES: usize = 60;

/// What the `preload` attribute asks for before the video plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Preload {
    /// Open the file only when the video plays.
    None,
    /// Open it and decode the first frame (the size, the length and the
    /// first picture, as browsers show).
    Metadata,
    /// Open it and decode up to a second of frames ahead, held until the
    /// video plays. Also an empty or unknown value, as in HTML.
    #[default]
    Auto,
}

impl Preload {
    pub fn parse(value: &str) -> Preload {
        match value.trim().to_ascii_lowercase().as_str() {
            "none" => Preload::None,
            "metadata" => Preload::Metadata,
            _ => Preload::Auto,
        }
    }

    /// The frames the queue holds before the video plays, once its size
    /// and rate are known (`None`: before that).
    fn ahead(self, info: Option<&StreamInfo>) -> usize {
        match (self, info) {
            (Preload::Metadata, _) => 1,
            (Preload::Auto, Some(i)) => {
                let second = if i.frame_rate > 0.0 { i.frame_rate.ceil() as usize } else { 30 };
                let bytes = (i.width as usize * i.height as usize * 4).max(1);
                second.min(AUTO_BYTES / bytes).clamp(QUEUE, AUTO_FRAMES)
            }
            _ => QUEUE,
        }
    }
}

/// A decoded frame in the queue.
pub(crate) struct Queued {
    pub frame: Frame,
    /// How often the video started again (`loop`) since the last seek.
    pub epoch: u64,
}

/// What the player and the decoder share.
#[derive(Default)]
struct State {
    /// The answer of the providers, until the player takes it.
    opened: Option<Result<(StreamInfo, &'static str), String>>,
    queue: VecDeque<Queued>,
    /// Buffers for the next frames.
    free: Vec<Vec<u32>>,
    /// Counts the seeks.
    generation: u64,
    /// A seek the decoder has not done yet.
    seek: Option<f64>,
    looping: bool,
    /// The decoder is at the end (and does not loop).
    eos: bool,
    error: Option<String>,
    /// The player is gone.
    stop: bool,
    /// The decoder stops when the queue has this many frames.
    ahead: usize,
}

/// The decoder's side.
struct Core {
    /// Before the first step: what to open.
    open: Option<(Vec<Arc<dyn Provider>>, Source)>,
    preload: Preload,
    decoder: Option<Box<dyn Decoder>>,
    generation: u64,
    epoch: u64,
    /// Frames decoded since the last seek or start: a video with none
    /// cannot loop.
    since_start: u64,
}

enum Step {
    /// Something was done: look again.
    Did,
    /// Nothing to do until the player changes something.
    Idle,
    Stop,
}

/// Ask the providers in order.
fn open(providers: &[Arc<dyn Provider>], source: &Source) -> Result<(Box<dyn Decoder>, &'static str), String> {
    for p in providers {
        if let Some(d) = p.open(source)? {
            return Ok((d, p.id()));
        }
    }
    let asked: Vec<&str> = providers.iter().map(|p| p.id()).collect();
    Err(format!("no decoder plays this video (asked: {})", asked.join(", ")))
}

/// One step of the decoder's work. The lock is not held while the decoder
/// runs.
fn step<'a>(core: &mut Core, lock: &'a Mutex<State>, mut st: MutexGuard<'a, State>) -> (Step, MutexGuard<'a, State>) {
    if st.stop {
        return (Step::Stop, st);
    }
    if let Some((providers, source)) = core.open.take() {
        drop(st);
        let result = open(&providers, &source);
        st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.opened = Some(match result {
            Ok((d, id)) => {
                let info = d.info();
                // (the player may have asked for more already: it plays)
                st.ahead = st.ahead.max(core.preload.ahead(Some(&info)));
                core.decoder = Some(d);
                Ok((info, id))
            }
            Err(why) => Err(why),
        });
        return (Step::Did, st);
    }
    let Some(decoder) = core.decoder.as_mut() else { return (Step::Idle, st) };
    let fail = |st: &mut State, why: String| {
        st.error = Some(why);
    };
    if let Some(time) = st.seek.take() {
        core.generation = st.generation;
        st.eos = false;
        drop(st);
        let result = decoder.seek(time);
        (core.epoch, core.since_start) = (0, 0);
        st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(why) = result {
            fail(&mut st, why);
            core.decoder = None;
        }
        return (Step::Did, st);
    }
    // (at the end, a loop goes on only when the last round had frames:
    // a decoder that gives none after a seek must not spin)
    // (`preload="metadata"` before the video plays: one frame after the
    // start or a seek, not one more for each frame the player takes)
    let held = st.queue.len() >= st.ahead || (st.ahead == 1 && core.since_start > 0);
    if st.eos && !(st.looping && core.since_start > 0) || held {
        return (Step::Idle, st);
    }
    let again = std::mem::take(&mut st.eos);
    let looping = st.looping;
    let mut frame = Frame { pixels: st.free.pop().unwrap_or_default(), ..Frame::default() };
    drop(st);
    // (`again`: the end was reached before `loop` was set)
    let mut result = if again { Ok(false) } else { decoder.next_frame(&mut frame) };
    if matches!(result, Ok(false)) && looping && core.since_start > 0 {
        // the end of a round: the next one starts with the first frame
        result = decoder.seek(0.0).and_then(|_| decoder.next_frame(&mut frame));
        core.epoch += 1;
        core.since_start = 0;
    }
    st = lock.lock().unwrap_or_else(|e| e.into_inner());
    match result {
        // (a seek came while this frame was decoded: it is of the old place)
        Ok(true) if st.generation != core.generation => st.free.push(frame.pixels),
        Ok(true) => {
            core.since_start += 1;
            st.queue.push_back(Queued { frame, epoch: core.epoch });
        }
        Ok(false) => {
            st.free.push(frame.pixels);
            st.eos = st.generation == core.generation;
        }
        Err(why) => {
            fail(&mut st, why);
            core.decoder = None;
        }
    }
    (Step::Did, st)
}

struct Shared {
    state: Mutex<State>,
    /// The decoder's thread waits here.
    wake: Condvar,
}

/// The player's side of a decoder (see the module docs).
pub(crate) struct Pump {
    shared: Arc<Shared>,
    /// Without a thread: the decoder's side, run inside the calls.
    inline: Option<Core>,
}

impl Pump {
    /// Open `source` with the first of `providers` that takes it, and
    /// decode as far ahead as `preload` says. With `threaded` the decoder
    /// runs on a thread of its own.
    pub fn open(providers: Vec<Arc<dyn Provider>>, source: Source, threaded: bool, preload: Preload) -> Pump {
        let state = State { ahead: preload.ahead(None), ..State::default() };
        let shared = Arc::new(Shared { state: Mutex::new(state), wake: Condvar::new() });
        let mut core = Core { open: Some((providers, source)), preload, decoder: None, generation: 0, epoch: 0, since_start: 0 };
        if threaded && cfg!(not(target_arch = "wasm32")) {
            let theirs = Arc::clone(&shared);
            let spawned = std::thread::Builder::new().name("rf-video".into()).spawn(move || {
                let mut st = theirs.state.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    let (did, guard) = step(&mut core, &theirs.state, st);
                    st = match did {
                        Step::Did => guard,
                        Step::Idle => theirs.wake.wait(guard).unwrap_or_else(|e| e.into_inner()),
                        Step::Stop => break,
                    };
                }
            });
            if let Err(e) = spawned {
                shared.lock().opened = Some(Err(format!("cannot start the decoder thread: {e}")));
            }
            return Pump { shared, inline: None };
        }
        Pump { shared, inline: Some(core) }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.shared.lock()
    }

    /// Without a thread: do the decoder's work now. With one: the lock.
    fn work(&mut self) -> MutexGuard<'_, State> {
        let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(core) = self.inline.as_mut() {
            loop {
                let (did, guard) = step(core, &self.shared.state, st);
                st = guard;
                if !matches!(did, Step::Did) {
                    break;
                }
            }
        }
        st
    }

    /// True: the decoder runs on its own thread, so its answers come later.
    #[cfg(test)]
    pub fn threaded(&self) -> bool {
        self.inline.is_none()
    }

    /// The size and length, once, when the video is open; or why it is not.
    pub fn opened(&mut self) -> Option<Result<(StreamInfo, &'static str), String>> {
        self.work().opened.take()
    }

    /// An error of the decoder, once.
    pub fn error(&mut self) -> Option<String> {
        self.work().error.take()
    }

    /// The next frame in the queue: its round and its time.
    pub fn head(&mut self) -> Option<(u64, f64)> {
        self.work().queue.front().map(|q| (q.epoch, q.frame.time))
    }

    /// Take the next frame.
    pub fn pop(&mut self) -> Option<Queued> {
        let q = self.work().queue.pop_front();
        self.shared.wake.notify_one();
        q
    }

    /// Give back the pixels of a frame that is not shown any more.
    pub fn recycle(&mut self, pixels: Vec<u32>) {
        let mut st = self.lock();
        if st.free.len() < QUEUE {
            st.free.push(pixels);
        }
    }

    /// Go to `time`: the frames in the queue are dropped, and the next
    /// frame is the one that shows at `time`.
    pub fn seek(&mut self, time: f64) {
        let mut st = self.lock();
        st.generation += 1;
        st.seek = Some(time);
        st.eos = false;
        let old: Vec<Queued> = st.queue.drain(..).collect();
        for q in old {
            if st.free.len() < QUEUE {
                st.free.push(q.frame.pixels);
            }
        }
        drop(st);
        self.shared.wake.notify_one();
    }

    /// Decode at least `frames` ahead from now on (the video plays).
    pub fn ahead_at_least(&mut self, frames: usize) {
        let mut st = self.lock();
        if st.ahead < frames {
            st.ahead = frames;
            drop(st);
            self.shared.wake.notify_one();
        }
    }

    /// The decoded frames that wait in the queue.
    pub fn queued(&mut self) -> usize {
        self.work().queue.len()
    }

    /// The most frames the queue holds now (without doing any work).
    pub fn ahead(&self) -> usize {
        self.lock().ahead
    }

    /// Start again at the end, or stop there.
    pub fn set_looping(&mut self, looping: bool) {
        self.lock().looping = looping;
        self.shared.wake.notify_one();
    }

    /// True: the decoder reached the end and every frame was taken.
    pub fn ended(&mut self) -> bool {
        let st = self.work();
        st.eos && st.queue.is_empty() && st.seek.is_none()
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        // (the thread is not joined: a decoder that waits for a network
        // must not hold up the UI. It ends at its next step.)
        self.lock().stop = true;
        self.shared.wake.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avi::{AviProvider, Writer};

    fn clip(frames: u32) -> Source {
        let mut avi = Writer::new(2, 2, 10.0);
        for n in 0..frames {
            avi.frame(&[0xFF00_0000 | n; 4]);
        }
        Source::Bytes(avi.finish().into())
    }

    fn pump(frames: u32, threaded: bool) -> Pump {
        Pump::open(vec![Arc::new(AviProvider)], clip(frames), threaded, Preload::None)
    }

    /// The numbers of the frames that come, until `count` came or the end.
    fn take(p: &mut Pump, count: usize) -> Vec<(u64, u32)> {
        let mut got = Vec::new();
        let started = renderfi::time::Instant::now();
        while got.len() < count && !p.ended() && started.elapsed().as_secs() < 20 {
            match p.pop() {
                Some(q) => {
                    got.push((q.epoch, q.frame.pixels[0] & 0xFF));
                    p.recycle(q.frame.pixels);
                }
                None => std::thread::yield_now(),
            }
        }
        got
    }

    #[test]
    fn frames_come_in_order_and_the_end_is_told() {
        for threaded in [false, true] {
            let mut p = pump(5, threaded);
            assert_eq!(p.threaded(), threaded);
            let numbers: Vec<u32> = take(&mut p, 99).iter().map(|f| f.1).collect();
            assert_eq!(numbers, [0, 1, 2, 3, 4], "threaded: {threaded}");
            assert!(p.ended());
            assert!(matches!(p.opened(), Some(Ok((info, "avi"))) if info.width == 2), "the answer waits until it is taken");
        }
    }

    #[test]
    fn the_queue_is_short_and_a_seek_empties_it() {
        let mut p = pump(8, false);
        assert_eq!(p.head(), Some((0, 0.0)));
        assert_eq!(p.lock().queue.len(), QUEUE, "the decoder stops when the queue is full");
        p.seek(0.5);
        assert_eq!(take(&mut p, 99), [(0, 5), (0, 6), (0, 7)]);
    }

    #[test]
    fn preload_sets_how_far_ahead_the_queue_goes() {
        let open = |preload| Pump::open(vec![Arc::new(AviProvider)], clip(40), false, preload);
        // metadata: the first frame only, until the video plays
        let mut p = open(Preload::Metadata);
        assert_eq!(p.queued(), 1);
        let first = p.pop().unwrap();
        assert_eq!((first.frame.pixels[0] & 0xFF, p.queued()), (0, 0), "no frame follows the first");
        p.ahead_at_least(QUEUE);
        assert_eq!(p.queued(), QUEUE);
        // auto: a second of frames (10 frames at 10 per second)
        let mut p = open(Preload::Auto);
        assert_eq!((p.queued(), p.ahead()), (10, 10));
        assert_eq!(take(&mut p, 99).len(), 40, "all frames come, in order");
        // the limits: at least the queue of a playing video, at most AUTO_BYTES
        let info = |width, height, frame_rate| StreamInfo { width, height, duration: 1.0, frame_rate };
        assert_eq!(Preload::Auto.ahead(Some(&info(4, 2, 1.0))), QUEUE);
        assert_eq!(Preload::Auto.ahead(Some(&info(640, 360, 30.0))), AUTO_BYTES / (640 * 360 * 4), "9 frames of 640 x 360");
        assert_eq!(Preload::Auto.ahead(Some(&info(1920, 1080, 30.0))), QUEUE, "a large picture: the queue of a playing video");
        assert_eq!(Preload::Auto.ahead(Some(&info(4, 2, 0.0))), 30, "an unknown rate: 30 frames");
        assert_eq!(Preload::Auto.ahead(Some(&info(4, 2, 240.0))), AUTO_FRAMES);
        assert_eq!([Preload::parse("none"), Preload::parse(" Metadata "), Preload::parse(""), Preload::parse("auto")], [Preload::None, Preload::Metadata, Preload::Auto, Preload::Auto]);
    }

    #[test]
    fn a_loop_starts_again_by_itself() {
        for threaded in [false, true] {
            let mut p = pump(3, threaded);
            p.set_looping(true);
            assert_eq!(take(&mut p, 7), [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (2, 0)], "threaded: {threaded}");
            assert!(!p.ended());
            // `loop` set after the end was reached
            let mut p = pump(2, threaded);
            assert_eq!(take(&mut p, 99).len(), 2);
            assert!(p.ended());
            p.set_looping(true);
            let started = renderfi::time::Instant::now();
            while p.ended() && started.elapsed().as_secs() < 20 {
                std::thread::yield_now();
            }
            assert_eq!(take(&mut p, 2), [(1, 0), (1, 1)], "threaded: {threaded}");
        }
    }

    /// A decoder that has two frames, and none after a seek.
    struct Dry(u32);

    impl Decoder for Dry {
        fn info(&self) -> StreamInfo {
            StreamInfo { width: 1, height: 1, duration: 0.2, frame_rate: 10.0 }
        }
        fn seek(&mut self, _time: f64) -> Result<(), String> {
            self.0 = 2;
            Ok(())
        }
        fn next_frame(&mut self, frame: &mut Frame) -> Result<bool, String> {
            if self.0 >= 2 {
                return Ok(false);
            }
            *frame = Frame { pixels: vec![self.0], width: 1, height: 1, time: self.0 as f64 / 10.0, duration: 0.1 };
            self.0 += 1;
            Ok(true)
        }
    }

    struct DryProvider;

    impl Provider for DryProvider {
        fn id(&self) -> &'static str {
            "dry"
        }
        fn open(&self, _source: &Source) -> Result<Option<Box<dyn Decoder>>, String> {
            Ok(Some(Box::new(Dry(0))))
        }
    }

    #[test]
    fn a_loop_whose_next_round_has_no_frames_ends_and_does_not_spin() {
        let mut p = Pump::open(vec![Arc::new(DryProvider)], Source::Url("dry://".into()), false, Preload::None);
        p.set_looping(true);
        assert_eq!(take(&mut p, 99), [(0, 0), (0, 1)]);
        assert!(p.ended());
        assert_eq!(p.head(), None);
    }

    #[test]
    fn a_source_no_provider_takes_is_an_error() {
        let mut p = Pump::open(vec![Arc::new(AviProvider)], Source::Bytes(b"nothing".to_vec().into()), false, Preload::None);
        let why = p.opened().unwrap().unwrap_err();
        assert!(why.contains("no decoder") && why.contains("avi"), "{why}");
        assert_eq!(p.head(), None);
    }

    #[test]
    fn the_buffers_go_around() {
        let mut p = pump(40, false);
        let mut seen = std::collections::HashSet::new();
        while let Some(q) = p.pop() {
            seen.insert(q.frame.pixels.as_ptr() as usize);
            p.recycle(q.frame.pixels);
        }
        assert!(seen.len() <= QUEUE + 1, "{} buffers for 40 frames", seen.len());
    }
}
