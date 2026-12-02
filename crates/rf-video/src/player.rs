//! The player: which frame shows at which time.
//!
//! The media clock is the UI clock. The player keeps an anchor (a media
//! time at a UI time) and the rate, and works the media time out from the
//! UI time it is given. Nothing is counted per frame, so a test that sets
//! the UI clock moves a video like an animation, and a video that nobody
//! looked at for a minute is at the right place when it shows again.
//!
//! The widget calls two things:
//! - [`Player::poll`], when its timer fires: what does not need the
//!   picture (the video is open, the end is reached, `timeupdate`);
//! - [`Player::show`], when the widget can be seen and a frame is drawn:
//!   take the frames that are due from the pump and keep the last one.
//!
//! [`Player::timer`] says when to call again. A paused, ended or broken
//! player wants no call at all.

use crate::decoder::StreamInfo;
use crate::pump::{Pump, QUEUE, Queued};
use renderfi::Image;
use std::sync::Arc;

/// A frame shows when its time is this close (seconds of the video): the
/// sums of the clock are not exact, and nobody sees a tenth of a
/// millisecond.
const EPS: f64 = 1e-4;
/// A timer is set this much before its time (seconds), so the time is
/// reached when it fires.
const EARLY: f64 = 1e-6;
/// The longest time between two `timeupdate` events (seconds), as in browsers.
pub(crate) const TIME_UPDATE: f64 = 0.25;
/// How often a player whose decoder runs on a thread looks for its answer
/// while it waits for one (seconds).
const LOOK_AGAIN: f64 = 0.02;
/// A player this far behind its clock (seconds) does not decode its way
/// there: it seeks.
const BEHIND: f64 = 0.5;

/// What the player tells the app (the events of an HTML video element).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Happened {
    LoadedMetadata,
    Playing,
    Pause,
    TimeUpdate,
    Ended,
    Error(String),
}

pub(crate) struct Player {
    pump: Option<Pump>,
    pub info: Option<StreamInfo>,
    /// The provider that plays ("avi", "gstreamer").
    pub backend: &'static str,
    pub error: Option<String>,
    pub paused: bool,
    pub ended: bool,
    pub looping: bool,
    pub rate: f64,
    /// The clock runs.
    running: bool,
    /// The next frame of the pump shows as soon as it is there, whatever
    /// its time: the first frame, the frame after a seek, the frame the
    /// decoder was late with. The clock stands until then.
    waiting: bool,
    /// Send `playing` when the clock starts.
    announce: bool,
    /// The media time `anchor_media` is at the UI time `anchor_ui`.
    anchor_media: f64,
    anchor_ui: f64,
    /// The round (`loop`) of the frame that shows.
    epoch: u64,
    /// The frame that shows, and the media times it starts and ends at.
    pub image: Option<Arc<Image>>,
    shown: (f64, f64),
    /// Frames that showed before: their pixels go back to the pump when
    /// no display list holds them any more.
    retired: Vec<Arc<Image>>,
    /// The UI time of the last `timeupdate`.
    updated: f64,
    /// A seek asked for before the video was open.
    seek_first: Option<f64>,
    /// The video played or was moved: the poster is not shown any more.
    pub started: bool,
    pub events: Vec<Happened>,
    /// Frames shown, and frames that were due but never shown.
    pub frames: (u64, u64),
}

impl Player {
    pub fn new() -> Player {
        Player {
            pump: None,
            info: None,
            backend: "",
            error: None,
            paused: true,
            ended: false,
            looping: false,
            rate: 1.0,
            running: false,
            waiting: false,
            announce: false,
            anchor_media: 0.0,
            anchor_ui: 0.0,
            epoch: 0,
            image: None,
            shown: (0.0, 0.0),
            retired: Vec::new(),
            updated: 0.0,
            seek_first: None,
            started: false,
            events: Vec::new(),
            frames: (0, 0),
        }
    }

    /// Play what `pump` decodes, from the start. The frame that shows
    /// stays until the first frame of the new video is there.
    pub fn load(&mut self, mut pump: Pump) {
        pump.set_looping(self.looping);
        if !self.paused {
            pump.ahead_at_least(QUEUE);
        }
        self.pump = Some(pump);
        (self.info, self.error, self.backend) = (None, None, "");
        (self.running, self.waiting, self.ended) = (false, true, false);
        (self.anchor_media, self.epoch, self.shown) = (0.0, 0, (0.0, 0.0));
        self.started = !self.paused || self.seek_first.is_some();
        self.announce = !self.paused;
    }

    /// Close the video. The picture goes away.
    pub fn unload(&mut self) {
        *self = Player { paused: self.paused, looping: self.looping, rate: self.rate, events: std::mem::take(&mut self.events), ..Player::new() };
    }

    pub fn is_open(&self) -> bool {
        self.pump.is_some()
    }

    /// The decoded frames that wait to be shown.
    pub fn buffered(&mut self) -> usize {
        self.pump.as_mut().map_or(0, |p| p.queued())
    }

    /// The most frames that wait to be shown (for the memory count).
    pub fn ahead(&self) -> usize {
        self.pump.as_ref().map_or(0, |p| p.ahead())
    }

    /// The length in seconds, when the container tells it.
    fn length(&self) -> Option<f64> {
        self.info.map(|i| i.duration).filter(|d| *d > 0.0)
    }

    /// The media time at the UI time `now`.
    pub fn time(&self, now: f64) -> f64 {
        let t = if self.running { self.anchor_media + (now - self.anchor_ui) * self.rate } else { self.anchor_media };
        self.length().map_or(t, |d| t.min(d)).max(0.0)
    }

    /// The media time, not held at the end (a video that loops goes past it).
    fn raw_time(&self, now: f64) -> f64 {
        if self.running { self.anchor_media + (now - self.anchor_ui) * self.rate } else { self.anchor_media }
    }

    /// Where a round ends: the length, or the end of the last frame when
    /// that is later (or the length is not known).
    fn round_end(&self) -> f64 {
        self.length().map_or(self.shown.1, |d| d.max(self.shown.1))
    }

    fn fail(&mut self, why: String) {
        if self.info.is_none() {
            // (it never played: no picture of an older video stays)
            self.image = None;
        }
        self.pump = None;
        (self.running, self.waiting) = (false, false);
        self.error = Some(why.clone());
        self.events.push(Happened::Error(why));
    }

    pub fn play(&mut self, now: f64) {
        if !self.paused && !self.ended {
            return;
        }
        self.paused = false;
        self.announce = true;
        // (`preload="metadata"` decoded one frame: a playing video wants more)
        if let Some(p) = self.pump.as_mut() {
            p.ahead_at_least(QUEUE);
        }
        if self.ended || self.length().is_some_and(|d| self.anchor_media >= d - EPS) {
            self.seek(now, 0.0);
        }
        self.started = true;
        if self.info.is_some() && !self.waiting && self.image.is_some() && self.pump.is_some() {
            self.start(now);
        }
    }

    /// The clock starts.
    fn start(&mut self, now: f64) {
        self.running = true;
        self.anchor_ui = now;
        self.updated = now;
        if std::mem::take(&mut self.announce) {
            self.events.push(Happened::Playing);
        }
    }

    pub fn pause(&mut self, now: f64) {
        if self.paused {
            return;
        }
        self.anchor_media = self.time(now);
        (self.running, self.paused, self.announce) = (false, true, false);
        if !self.ended {
            self.events.push(Happened::TimeUpdate);
            self.events.push(Happened::Pause);
        }
    }

    /// Go to the media time `time`. The clock stands until the frame of
    /// that time is there; a player that plays goes on from it.
    pub fn seek(&mut self, _now: f64, time: f64) {
        let time = self.length().map_or(time, |d| time.min(d)).max(0.0);
        self.started = true;
        if self.info.is_none() {
            // (not open yet: when it is)
            self.seek_first = Some(time);
            return;
        }
        let Some(pump) = self.pump.as_mut() else { return };
        pump.seek(time);
        (self.anchor_media, self.epoch) = (time, 0);
        (self.running, self.waiting, self.ended, self.started) = (false, true, false, true);
        self.events.push(Happened::TimeUpdate);
    }

    pub fn set_rate(&mut self, now: f64, rate: f64) {
        self.anchor_media = self.raw_time(now);
        self.anchor_ui = now;
        self.rate = if rate.is_finite() { rate.max(0.0) } else { 1.0 };
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
        if let Some(p) = self.pump.as_mut() {
            p.set_looping(looping);
        }
    }

    /// The work that needs no picture. Cheap; called when a timer fires.
    pub fn poll(&mut self, now: f64) {
        let Some(pump) = self.pump.as_mut() else { return };
        if self.info.is_none() {
            match pump.opened() {
                Some(Ok((info, backend))) => {
                    (self.info, self.backend) = (Some(info), backend);
                    self.events.push(Happened::LoadedMetadata);
                    if let Some(t) = self.seek_first.take() {
                        self.seek(now, t);
                    }
                }
                Some(Err(why)) => return self.fail(why),
                None => return,
            }
        }
        let Some(pump) = self.pump.as_mut() else { return };
        if let Some(why) = pump.error() {
            return self.fail(why);
        }
        if !self.running {
            return;
        }
        let (at_end, has_next) = (pump.ended(), pump.head().is_some());
        let t = self.raw_time(now);
        let end = match self.length() {
            Some(d) => Some(d),
            None if at_end => Some(self.shown.1),
            None => None,
        };
        if !self.looping && end.is_some_and(|e| t >= e - EPS) {
            return self.finish(end.unwrap_or(t));
        }
        if !has_next && !at_end && t > self.shown.1 + EPS {
            // the decoder is late: the clock stands at the end of the
            // frame that shows, until the next one is there
            (self.anchor_media, self.running, self.waiting) = (self.shown.1, false, true);
            return;
        }
        if now - self.updated >= TIME_UPDATE - EPS {
            self.updated = now;
            self.events.push(Happened::TimeUpdate);
        }
    }

    /// The end of a video that does not loop: the clock stops there and
    /// the last frame stays.
    fn finish(&mut self, end: f64) {
        (self.ended, self.running, self.anchor_media) = (true, false, end);
        self.events.push(Happened::TimeUpdate);
        self.events.push(Happened::Ended);
        // (frames that were due and are not shown yet are in the queue:
        // `show` takes them. When the player was not shown for longer,
        // the last frame is far away: go there.)
        let frame = self.info.map_or(0.0, |i| if i.frame_rate > 0.0 { 1.0 / i.frame_rate } else { 0.0 });
        if end - self.shown.1 > BEHIND.max(4.0 * frame)
            && let Some(p) = self.pump.as_mut()
        {
            p.seek(end);
            (self.epoch, self.waiting) = (0, true);
        }
    }

    /// True: [`Player::show`] has something to do at `now`.
    pub fn wants_show(&mut self, now: f64) -> bool {
        let t = self.raw_time(now);
        let (running, waiting, ended, epoch, round_end, shown_end) = (self.running, self.waiting, self.ended, self.epoch, self.round_end(), self.shown.1);
        let Some(pump) = self.pump.as_mut() else { return false };
        match pump.head() {
            Some(_) if waiting => true,
            Some((e, time)) if running || ended => {
                if e > epoch {
                    running && t >= round_end - EPS
                } else {
                    time <= t + EPS
                }
            }
            Some(_) => false,
            None => running && t - shown_end > BEHIND && !pump.ended(),
        }
    }

    /// Take the frames that are due at `now` and keep the last one. True:
    /// the picture changed. Only called when the widget can be seen.
    pub fn show(&mut self, now: f64) -> bool {
        if self.pump.is_none() {
            return false;
        }
        let mut t = self.raw_time(now);
        if self.running && t - self.shown.1 > BEHIND && !self.pump.as_mut().is_some_and(|p| p.ended()) {
            // Nobody saw this player for a while and the clock went on.
            // Go to where the clock is; with `loop`, in the round it is in.
            let to = match self.length() {
                Some(d) if self.looping => t % d,
                Some(d) => t.min(d),
                None if self.looping && self.pump.as_mut().is_some_and(|p| p.head().is_some_and(|(e, _)| e > self.epoch)) => 0.0,
                None => t,
            };
            if let Some(p) = self.pump.as_mut() {
                p.seek(to);
            }
            (self.anchor_media, self.epoch, self.running, self.waiting) = (to, 0, false, true);
        }
        let mut last: Option<Queued> = None;
        let mut taken = 0;
        while let Some((epoch, time)) = self.pump.as_mut().and_then(|p| p.head()) {
            if self.waiting {
                self.waiting = false;
                if epoch != self.epoch {
                    // (the decoder was late at the end of a round)
                    (self.epoch, self.anchor_media) = (epoch, time);
                }
                self.anchor_media = self.anchor_media.max(time);
                t = self.anchor_media;
                if !self.paused && !self.ended {
                    self.start(now);
                }
            } else if epoch > self.epoch {
                // the next round starts when this one is over
                let end = self.round_end();
                if !self.running || t < end - EPS {
                    break;
                }
                self.anchor_media -= end;
                t -= end;
                self.epoch = epoch;
            } else if time > t + EPS || !(self.running || self.ended) {
                break;
            }
            let Some(pump) = self.pump.as_mut() else { break };
            let Some(q) = pump.pop() else { break };
            taken += 1;
            if let Some(skipped) = last.replace(q) {
                pump.recycle(skipped.frame.pixels);
            }
        }
        let Some(q) = last else { return false };
        self.frames.0 += 1;
        self.frames.1 += taken - 1;
        self.present(q);
        true
    }

    /// `q` is the frame that shows now.
    fn present(&mut self, q: Queued) {
        let f = q.frame;
        let length = if f.duration > 0.0 { f.duration } else { self.info.map_or(0.0, |i| if i.frame_rate > 0.0 { 1.0 / i.frame_rate } else { 0.0 }) };
        self.shown = (f.time, f.time + length);
        // The same image with a new version: the renderers keep one place
        // for it and draw it as a picture that changes.
        let image = match &self.image {
            Some(old) => old.next(f.width, f.height, f.pixels),
            None => Image::new(f.width, f.height, f.pixels),
        };
        if let Some(old) = self.image.replace(Arc::new(image)) {
            self.retired.push(old);
        }
        // A display list may still hold the frame before this one. The
        // ones before that are free: their pixels are the next buffers.
        let mut held = Vec::new();
        for old in self.retired.drain(..) {
            match Arc::try_unwrap(old) {
                Ok(image) => {
                    if let Some(p) = self.pump.as_mut() {
                        p.recycle(image.pixels);
                    }
                }
                Err(old) => held.push(old),
            }
        }
        // (never more than two wait)
        let extra = held.len().saturating_sub(2);
        self.retired.extend(held.into_iter().skip(extra));
    }

    /// When to call [`Player::poll`] again (a UI time), if at all.
    /// `asked`: the widget asked for a frame to show the next picture in
    /// and did not get it yet (it cannot be seen): then no frame is
    /// waited for, only the end.
    pub fn timer(&mut self, now: f64, asked: bool) -> Option<f64> {
        let t = self.raw_time(now);
        let (round_end, epoch, shown_end, length) = (self.round_end(), self.epoch, self.shown.1, self.length());
        let pump = self.pump.as_mut()?;
        if self.info.is_none() {
            return Some(now + LOOK_AGAIN);
        }
        let head = pump.head();
        if self.waiting {
            // (the frame is there: the widget asks for a frame to show it in)
            return (head.is_none() && !pump.ended()).then_some(now + LOOK_AGAIN);
        }
        if !self.running || self.rate <= 0.0 {
            return None;
        }
        let mut due = f64::INFINITY;
        if !asked {
            due = match head {
                Some((e, _)) if e > epoch => round_end,
                Some((_, time)) => time,
                // (no frame is ready: it is due when the one that shows
                // ends; after the last one, none comes)
                None if pump.ended() => f64::INFINITY,
                None => shown_end,
            };
        }
        if !self.looping {
            // (the end, also for a player that cannot be seen)
            match length {
                Some(d) => due = due.min(d),
                None if pump.ended() => due = due.min(shown_end),
                None => {}
            }
        }
        let mut at = now + (due - t).max(0.0) / self.rate - EARLY;
        if !asked {
            at = at.min(self.updated + TIME_UPDATE);
        }
        at.is_finite().then_some(at.max(now + 1e-4))
    }
}
