//! Video for renderfi apps: the `video` element as a player.
//!
//! An optional crate: the renderfi core does not use it. Without it the
//! HTML preset's `<video>` is a placeholder that shows the poster.
//!
//! ```no_run
//! let mut ui = renderfi::Ui::new();
//! rf_video::install(&mut ui).unwrap(); // before the HTML preset and the markup
//! let root = ui.load_markup(r#"<video src="clip.avi" autoplay loop muted style="width: 320px; height: 180px; object-fit: cover"/>"#).unwrap();
//! ui.set_root(root).unwrap();
//! ```
//!
//! - The element takes HTML's attributes (`src`, `poster`, `autoplay`,
//!   `loop`, `muted`, ...), and the DOM properties of a video are node
//!   properties: `paused`, `current-time`, `playback-rate`, `duration`,
//!   `ended`. Its events are actions: `on-loadedmetadata`, `on-playing`,
//!   `on-pause`, `on-ended`, `on-timeupdate`, `on-error`.
//! - [`video`] is the one function for code: a command in a [`VideoInfo`],
//!   the state back as a [`VideoState`].
//! - Decoders are [`Provider`]s. Built in: [`avi`] (AVI with RGB or
//!   Motion JPEG frames; every platform). On Linux: GStreamer, opened at
//!   run time, for the formats of the web. Add your own with
//!   [`Video::add_provider`].
//!
//! This is phase 1: pictures only, no sound. `docs/guide/video.md` is the
//! guide page; `docs/DESIGN.md` (2.13) has the design.

pub mod avi;
mod decoder;
#[cfg(all(target_os = "linux", feature = "gstreamer"))]
pub mod gstreamer;
mod platform;
mod player;
mod pump;
mod widget;

pub use decoder::{Decoder, Frame, Provider, Source, StreamInfo};

use renderfi::native::prop;
use renderfi::{Error, Kind, NodeId, Ui, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use widget::{Config, Shared, VideoWidget};

/// The handler properties of a video and the events they send.
pub const EVENTS: [&str; 6] = ["loadedmetadata", "playing", "pause", "ended", "timeupdate", "error"];

/// What the videos of one UI share: the decoders, the files in memory and
/// the settings. [`install`] gives it; a clone is the same thing.
#[derive(Clone)]
pub struct Video {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Video {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Video").field("providers", &self.providers()).finish()
    }
}

impl Video {
    fn config(&self) -> std::sync::MutexGuard<'_, Config> {
        self.shared.config.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Give a whole video file in memory a name: `<video src="name">`
    /// plays it. For a clip that is part of the program
    /// (`include_bytes!`), or one the app made or downloaded itself.
    pub fn add_source(&self, name: &str, bytes: impl Into<Arc<[u8]>>) {
        self.config().sources.insert(name.to_string(), bytes.into());
    }

    /// Add a decoder. It is asked before the ones that are there, so it
    /// can take a format from them.
    pub fn add_provider(&self, provider: Arc<dyn Provider>) {
        self.config().providers.insert(0, provider);
    }

    /// The names of the decoders, in the order they are asked.
    pub fn providers(&self) -> Vec<&'static str> {
        self.config().providers.iter().map(|p| p.id()).collect()
    }

    /// The folder that the paths of `src` start at (default: the folder
    /// the app runs in).
    pub fn set_root(&self, dir: impl Into<PathBuf>) {
        self.config().root = dir.into();
    }

    /// False: decode inside the UI's update, not on a thread per video.
    /// Each frame is then there exactly when its time comes, which a test
    /// that steps the clock wants; a large video holds up the UI. For
    /// videos that are opened after the call. The web has no threads and
    /// always works this way.
    pub fn set_threads(&self, threads: bool) {
        self.config().threads = threads;
    }
}

/// Put the `video` type into a UI as a player. Call it once per `Ui`,
/// before the HTML preset is turned on (`Ui::use_html_preset`, or markup
/// with `<link rel="preset" href="html">`) and before markup that uses
/// the type: the preset keeps a `video` that is there.
pub fn install(ui: &mut Ui) -> Result<Video, Error> {
    if ui.context().lookup_atom("video").is_some_and(|a| ui.context().registry().find(a).is_some()) {
        return Err(Error::InvalidArgument("rf_video::install: the type `video` is there already. Call install once, before the HTML preset is turned on"));
    }
    let shared = Arc::new(Shared { config: Mutex::new(Config { providers: platform::providers(), sources: HashMap::new(), threads: true, root: PathBuf::new() }) });
    let text = |name: &str, doc: &str| prop(name, Kind::String, "").with_doc(doc);
    let flag = |name: &str, doc: &str| prop(name, Kind::Bool, false).with_doc(doc);
    let mut props = vec![
        text("src", "The video: a file path, a file://, http:// or https:// URL, or the name of bytes given with Video::add_source. Empty: the src of the first <source> child."),
        text("poster", "A picture that shows until the video plays (HTML preset; in RFML an img child)."),
        flag("autoplay", "Play as soon as the first frame is there."),
        flag("loop", "Start again at the end."),
        flag("muted", "No sound. Phase 1 has no sound either way."),
        flag("controls", "Kept; no controls are drawn yet."),
        flag("playsinline", "Kept; a video is always inline."),
        text("preload", "'none': the video is opened only when it plays. 'metadata': it is opened and its first frame is decoded. 'auto' (the default): up to a second of frames is decoded and held, so it starts with no wait."),
        prop("paused", Kind::Bool, true).with_doc("True: the video does not play. Set it to false to play, to true to pause."),
        prop("current-time", Kind::Float, 0.0).with_doc("The position in seconds. The player writes it with each timeupdate; set it to seek."),
        prop("playback-rate", Kind::Float, 1.0).with_doc("The speed: 1 is normal, 2 is double, 0 holds the picture."),
        prop("duration", Kind::Float, 0.0).with_doc("The length in seconds (0: not known). Set by the player."),
        flag("ended", "The video reached its end and does not loop. Set by the player."),
        prop("video-width", Kind::Int, 0i64).with_doc("The width of the pictures in pixels. Set by the player."),
        prop("video-height", Kind::Int, 0i64).with_doc("The height of the pictures in pixels. Set by the player."),
        prop("ready-state", Kind::Int, 0i64).with_doc("0: nothing, 1: the size and length are known, 4: a frame is there. Set by the player."),
    ];
    for event in EVENTS {
        props.push(text(&format!("on-{event}"), &format!("Action name sent (event '{event}'); the payload is the position in seconds (loadedmetadata: the length; error: the reason).")));
    }
    let defaults = [("display", Value::from("block")), ("role", Value::from("image")), ("label", Value::from("Video"))];
    let theirs = Arc::clone(&shared);
    ui.register_native("video", "box", props, &defaults, move |cx| Box::new(VideoWidget::new(Arc::clone(&theirs), cx)))?;
    Ok(Video { shared })
}

/// What [`video`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VideoCommand {
    /// Only tell the state.
    #[default]
    Query,
    /// Play (`paused` goes false). After the end: from the start.
    Play,
    /// Pause (`paused` goes true).
    Pause,
    /// Go to [`VideoInfo::time`].
    Seek,
    /// Set the speed to [`VideoInfo::rate`].
    SetRate,
}

/// A command for a video ([`video`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VideoInfo {
    pub command: VideoCommand,
    /// For [`VideoCommand::Seek`]: the position in seconds.
    pub time: f64,
    /// For [`VideoCommand::SetRate`]: 1 is normal speed.
    pub rate: f64,
}

/// How much of a video is there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ready {
    /// Nothing yet, no source, or an error.
    #[default]
    Nothing,
    /// The size and the length are known.
    Metadata,
    /// A frame is there.
    Frame,
}

/// The state of a video ([`video`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VideoState {
    pub ready: Ready,
    pub paused: bool,
    pub ended: bool,
    /// The position in seconds, at the UI's clock now.
    pub time: f64,
    /// The length in seconds. 0: not known.
    pub duration: f64,
    /// The size of the pictures.
    pub width: u32,
    pub height: u32,
    /// Frames per second of the file. 0: not known.
    pub frame_rate: f64,
    /// The speed (`playback-rate`).
    pub rate: f64,
    pub looping: bool,
    /// The decoder that plays it ("avi", "gstreamer"), or "".
    pub backend: &'static str,
    /// Why it cannot play.
    pub error: Option<String>,
    /// Frames that were shown, and frames that were due and were skipped
    /// (the UI was slower than the video).
    pub frames_shown: u64,
    pub frames_dropped: u64,
    /// Decoded frames that wait to be shown: before the video plays, one
    /// with `preload="metadata"`, up to a second of frames with
    /// `preload="auto"` (the default).
    pub buffered: usize,
}

/// Do a command on the video `node` and tell its state at the UI's clock.
/// `None`: `node` is not a video. The properties of the node do the same
/// (`paused`, `current-time`, `playback-rate`); this is for code that
/// wants it done now, and for the state.
///
/// ```no_run
/// # let (mut ui, node) = (renderfi::Ui::new(), renderfi::NodeId::NULL);
/// use rf_video::{VideoCommand, VideoInfo};
/// rf_video::video(&mut ui, node, &VideoInfo { command: VideoCommand::Seek, time: 12.5, ..Default::default() });
/// let state = rf_video::video(&mut ui, node, &VideoInfo::default()).unwrap();
/// println!("{} of {} s", state.time, state.duration);
/// ```
pub fn video(ui: &mut Ui, node: NodeId, info: &VideoInfo) -> Option<VideoState> {
    ui.with_native::<VideoWidget, _>(node, |w, cx| w.command(cx, info))
}
