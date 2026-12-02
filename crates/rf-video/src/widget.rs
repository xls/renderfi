//! The `video` element: a native widget around a [`Player`].
//!
//! The widget is driven by two kinds of [`Event::Frame`]:
//! - its **timer** (`request_tick_at`), set for the time the next frame of
//!   the video is due. It fires whether the widget can be seen or not, and
//!   nothing is painted for it;
//! - a **frame** (`request_frame`), asked for when the timer fired and a
//!   picture is due. The engine gives it only to a widget that can be
//!   seen, in the same update when it can, and paints the widget after it.
//!
//! So a video that plays and can be seen wakes the app once per video
//! frame. One that cannot be seen asks for a frame, does not get it, and
//! sets no more timers until it does: it costs nothing (a video that does
//! not loop keeps one timer, for its end). The engine sends the timers of
//! an update before its frames; the widget tells the two apart by the time
//! its timer was set for.

use crate::decoder::{Provider, Source};
use crate::player::{Happened, Player};
use crate::pump::{Preload, Pump};
use crate::{Ready, VideoCommand, VideoInfo, VideoState};
use renderfi::native::{Event, Handled, NativeWidget, Painter, Rect, Size, WidgetCx};
use renderfi::style::{ObjectFit, ObjectPlace};
use renderfi::{NodeId, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What the videos of one UI share ([`crate::Video`]).
pub(crate) struct Shared {
    pub config: Mutex<Config>,
}

pub(crate) struct Config {
    pub providers: Vec<Arc<dyn Provider>>,
    /// Files in memory, by the name a `src` uses.
    pub sources: HashMap<String, Arc<[u8]>>,
    /// Decode on a thread per video.
    pub threads: bool,
    /// Where the paths of `src` start.
    pub root: PathBuf,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Config> {
        self.config.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The source a `src` names.
    fn source(&self, src: &str) -> Source {
        let c = self.lock();
        if let Some(bytes) = c.sources.get(src) {
            return Source::Bytes(Arc::clone(bytes));
        }
        match src.strip_prefix("file://") {
            Some(path) => Source::File(path.into()),
            None if src.contains("://") => Source::Url(src.into()),
            None => Source::File(c.root.join(src)),
        }
    }
}

pub(crate) struct VideoWidget {
    shared: Arc<Shared>,
    player: Player,
    /// The `src` that is open ("" for none).
    src: Arc<str>,
    /// The time the engine's timer of this widget is set for.
    timer: Option<f64>,
    /// A frame was asked for and did not come yet.
    asked: bool,
    /// The values of the node's properties that the widget saw last (or,
    /// for the time, wrote itself). A property with another value was
    /// set by the app. What the widget writes lands after the callback
    /// and comes back as a change: the player has that state already,
    /// and doing it twice does nothing.
    wrote_time: f64,
    wrote_ended: bool,
    wrote_ready: i64,
    seen_paused: bool,
    seen_rate: f64,
    seen_poster: Arc<str>,
    /// The poster children that the widget hid, and their `display`.
    hidden: Vec<(NodeId, Value)>,
}

fn number(v: Value) -> f64 {
    match v {
        Value::Float(f) => f,
        Value::Int(i) => i as f64,
        _ => 0.0,
    }
}

impl VideoWidget {
    pub fn new(shared: Arc<Shared>, cx: &mut WidgetCx) -> VideoWidget {
        let mut w = VideoWidget {
            shared,
            player: Player::new(),
            src: "".into(),
            timer: None,
            asked: false,
            wrote_time: 0.0,
            wrote_ended: false,
            wrote_ready: 0,
            seen_paused: true,
            seen_rate: 1.0,
            seen_poster: "".into(),
            hidden: Vec::new(),
        };
        if cx.prop_bool("autoplay") && cx.prop_bool("paused") {
            // (`seen_paused` stays: the node has the old value until this
            // callback is over; then `play` is called once more, for nothing)
            w.player.play(cx.time());
            cx.set("paused", false);
        }
        w.sync(cx);
        w.after(cx);
        w
    }

    /// The children of the node with the type `name`.
    fn children_of_type(cx: &WidgetCx, name: &str) -> Vec<NodeId> {
        let ctx = cx.context();
        let Some(ty) = ctx.lookup_atom(name).and_then(|a| ctx.registry().find(a)) else { return Vec::new() };
        cx.children().iter().copied().filter(|c| ctx.node(*c).is_some_and(|n| ctx.registry().is_a(n.ty, ty))).collect()
    }

    /// The `src` of the node, or of its first `<source>` child that has one.
    fn wanted_src(cx: &WidgetCx) -> Arc<str> {
        let own = cx.prop_string("src");
        if !own.is_empty() {
            return own;
        }
        let ctx = cx.context();
        Self::children_of_type(cx, "source").into_iter().find_map(|c| match ctx.get(c, "src") {
            Ok(Value::String(s)) if !s.is_empty() => Some(s),
            _ => None,
        }).unwrap_or_default()
    }

    /// Make the player follow the node's properties.
    fn sync(&mut self, cx: &mut WidgetCx) {
        let now = cx.time();
        let src = Self::wanted_src(cx);
        if src != self.src {
            // another video (or none): the picture of the old one goes
            self.src = src;
            self.player.unload();
            self.asked = false;
            cx.request_repaint();
        }
        // The poster is the first `img` child (the HTML preset makes it):
        // it shows what `poster` names, also when that is a binding or
        // the app sets it later.
        let poster = cx.prop_string("poster");
        if poster != self.seen_poster {
            if let Some(img) = Self::children_of_type(cx, "img").first() {
                cx.set_on(*img, "src", &*poster);
            }
            self.seen_poster = poster;
        }
        let looping = cx.prop_bool("loop");
        if looping != self.player.looping {
            self.player.set_looping(looping);
        }
        let rate = number(cx.prop("playback-rate"));
        if rate != self.seen_rate {
            self.seen_rate = rate;
            self.player.set_rate(now, rate);
        }
        let paused = cx.prop_bool("paused");
        if paused != self.seen_paused {
            self.seen_paused = paused;
            match paused {
                true => self.player.pause(now),
                false => self.player.play(now),
            }
        }
        self.open(cx);
        let time = number(cx.prop("current-time"));
        if (time - self.wrote_time).abs() > 1e-9 {
            // (not what the player wrote: the app moves the video)
            self.wrote_time = time;
            self.player.seek(now, time);
        }
    }

    /// Open the source when there is one and it is wanted: at once, or,
    /// with `preload="none"`, when the video plays. `preload` also says
    /// how many frames are decoded ahead before it plays ([`Preload`]).
    fn open(&mut self, cx: &mut WidgetCx) {
        let preload = Preload::parse(&cx.prop_string("preload"));
        let wanted = !self.player.paused || preload != Preload::None;
        if self.src.is_empty() || !wanted || self.player.is_open() || self.player.error.is_some() {
            return;
        }
        let (providers, threads) = {
            let c = self.shared.lock();
            (c.providers.clone(), c.threads)
        };
        self.player.load(Pump::open(providers, self.shared.source(&self.src), threads, preload));
    }

    /// After anything happened: send the player's events, write its state
    /// to the node, and ask for the next call.
    fn after(&mut self, cx: &mut WidgetCx) {
        let now = cx.time();
        self.player.poll(now);
        for e in std::mem::take(&mut self.player.events) {
            let time = self.player.time(now);
            match e {
                Happened::LoadedMetadata => {
                    let info = self.player.info.unwrap_or_default();
                    cx.set("duration", info.duration);
                    cx.set("video-width", info.width as i64);
                    cx.set("video-height", info.height as i64);
                    cx.request_layout();
                    cx.fire("loadedmetadata", info.duration);
                }
                Happened::Playing => cx.fire("playing", time),
                Happened::Pause => cx.fire("pause", time),
                Happened::TimeUpdate => {
                    if time != self.wrote_time {
                        self.wrote_time = time;
                        cx.set("current-time", time);
                    }
                    cx.fire("timeupdate", time);
                }
                Happened::Ended => cx.fire("ended", time),
                Happened::Error(why) => {
                    renderfi::log_warn!("video", "{}: {why}", self.src);
                    cx.request_repaint();
                    cx.fire("error", why);
                }
            }
        }
        if self.player.ended != self.wrote_ended {
            self.wrote_ended = self.player.ended;
            cx.set("ended", self.wrote_ended);
        }
        let ready = match (&self.player.info, &self.player.image) {
            (Some(_), Some(_)) => 4,
            (Some(_), None) => 1,
            _ => 0,
        };
        if ready != self.wrote_ready {
            self.wrote_ready = ready;
            cx.set("ready-state", ready);
        }
        self.poster(cx);
        if !self.asked && self.player.wants_show(now) {
            self.asked = true;
            cx.request_frame();
        }
        if let Some(at) = self.player.timer(now, self.asked)
            && self.timer != Some(at)
        {
            self.timer = Some(at);
            cx.request_tick_at(at);
        }
    }

    /// The poster is the `img` children. It shows until the video played
    /// or was moved and has a picture, and again when it has none.
    fn poster(&mut self, cx: &mut WidgetCx) {
        let hide = self.player.started && self.player.image.is_some();
        if hide == !self.hidden.is_empty() {
            return;
        }
        if hide {
            for c in Self::children_of_type(cx, "img") {
                let was = cx.context().get(c, "display").unwrap_or(Value::Null);
                cx.set_on(c, "display", "none");
                self.hidden.push((c, was));
            }
            if self.hidden.is_empty() {
                // (no poster: nothing to look for again)
                self.hidden.push((NodeId::NULL, Value::Null));
            }
        } else {
            for (c, was) in self.hidden.drain(..) {
                if cx.context().node(c).is_some() {
                    cx.set_on(c, "display", was);
                }
            }
        }
    }

    /// [`crate::video`]: do `info.command` and tell the state.
    pub fn command(&mut self, cx: &mut WidgetCx, info: &VideoInfo) -> VideoState {
        let now = cx.time();
        match info.command {
            VideoCommand::Query => {}
            VideoCommand::Play => {
                self.player.play(now);
                cx.set("paused", false);
                self.open(cx);
            }
            VideoCommand::Pause => {
                self.player.pause(now);
                cx.set("paused", true);
            }
            VideoCommand::Seek => {
                self.player.seek(now, info.time);
                self.wrote_time = info.time.max(0.0);
                cx.set("current-time", self.wrote_time);
            }
            VideoCommand::SetRate => {
                self.player.set_rate(now, info.rate);
                cx.set("playback-rate", self.player.rate);
            }
        }
        if info.command != VideoCommand::Query {
            self.after(cx);
        }
        let stream = self.player.info.unwrap_or_default();
        VideoState {
            ready: match (&self.player.info, &self.player.image) {
                (Some(_), Some(_)) => Ready::Frame,
                (Some(_), None) => Ready::Metadata,
                _ => Ready::Nothing,
            },
            paused: self.player.paused,
            ended: self.player.ended,
            time: self.player.time(now),
            duration: stream.duration,
            width: stream.width,
            height: stream.height,
            frame_rate: stream.frame_rate,
            rate: self.player.rate,
            looping: self.player.looping,
            backend: self.player.backend,
            error: self.player.error.clone(),
            frames_shown: self.player.frames.0,
            frames_dropped: self.player.frames.1,
            buffered: self.player.buffered(),
        }
    }
}

impl NativeWidget for VideoWidget {
    /// The size of the pictures, once it is known (CSS wins over it).
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        self.player.info.map(|i| Size::new(i.width as f32, i.height as f32))
    }

    /// The frame, placed by `object-fit` and `object-position`. Without a
    /// frame nothing is drawn: what is behind the video shows.
    fn paint(&mut self, cx: &mut WidgetCx, painter: &mut Painter) {
        let Some(image) = &self.player.image else { return };
        let size = cx.size();
        let place = cx.style().and_then(|s| s.paint.object.as_deref().copied()).unwrap_or(ObjectPlace::DEFAULT);
        let (w, h) = place.fit.unwrap_or(ObjectFit::Contain).size((image.width as f32, image.height as f32), (size.width, size.height));
        let (x, y) = place.place((w, h), [0.0, 0.0, size.width, size.height]);
        // (`cover` and `none` can be larger than the box)
        let cut = x < -0.01 || y < -0.01 || x + w > size.width + 0.01 || y + h > size.height + 0.01;
        if cut {
            painter.push_clip(Rect::new(0.0, 0.0, size.width, size.height), 0.0);
        }
        painter.draw_image(image, Rect::new(x, y, w, h));
        if cut {
            painter.pop_clip();
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        let Event::Frame { time } = *event else { return Handled::No };
        if self.timer.is_some_and(|at| time >= at) {
            // the timer
            self.timer = None;
        } else if std::mem::take(&mut self.asked) {
            // a frame: the widget can be seen and is painted after this
            self.player.show(time);
        }
        self.after(cx);
        Handled::Yes
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, _changed: &[renderfi::Atom]) {
        self.sync(cx);
        self.after(cx);
    }

    fn heap_bytes(&self) -> usize {
        // the frame that shows, the queue (`preload`) and the spare buffers
        self.player.image.as_ref().map_or(0, |i| i.pixels.len() * 4 * (1 + self.player.ahead() + crate::pump::QUEUE))
    }
}
