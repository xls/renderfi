//! What a decoder is: a source of frames that knows nothing of clocks.
//!
//! A [`Provider`] opens a [`Source`] and gives a [`Decoder`]. The player
//! pulls frames from it on a worker thread, a few ahead of the clock, and
//! tells it where to go on a seek. The providers of a UI are asked in
//! order ([`crate::Video::add_provider`]); the first one that takes the
//! source plays it.

use std::path::PathBuf;
use std::sync::Arc;

/// Where a video comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A file on this machine.
    File(PathBuf),
    /// An `http://` or `https://` URL (or another scheme a provider knows).
    Url(String),
    /// A whole file in memory ([`crate::Video::add_source`]).
    Bytes(Arc<[u8]>),
}

/// What is known of a video once it is open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StreamInfo {
    /// The size of the pictures in pixels.
    pub width: u32,
    pub height: u32,
    /// The length in seconds. 0: not known (a live stream).
    pub duration: f64,
    /// Frames per second. 0: not known, or not constant.
    pub frame_rate: f64,
}

/// One decoded picture. The player owns the buffers and hands them to the
/// decoder again and again: fill `pixels`, do not keep it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    /// Premultiplied 0xAARRGGBB, `width * height` values, rows top to
    /// bottom (the format of `renderfi::Image`). A decoder sets the length.
    pub pixels: Vec<u32>,
    pub width: u32,
    pub height: u32,
    /// When the frame starts to show, in seconds from the start.
    pub time: f64,
    /// How long it shows, in seconds. 0: until the next frame.
    pub duration: f64,
}

/// An open video. It runs on one thread at a time (the player's worker),
/// so it needs no locks of its own.
pub trait Decoder: Send {
    /// The size, the length and the rate.
    fn info(&self) -> StreamInfo;

    /// Go to `time` (seconds): the next frame is the one that shows at
    /// that time. A time at or after the end gives the last frame.
    fn seek(&mut self, time: f64) -> Result<(), String>;

    /// Decode the next frame into `frame`. `Ok(false)`: the end, nothing
    /// was written. An error ends the playback.
    fn next_frame(&mut self, frame: &mut Frame) -> Result<bool, String>;
}

/// A kind of decoder: the built-in one, GStreamer, one of a plugin.
pub trait Provider: Send + Sync {
    /// A short name for reports ("avi", "gstreamer").
    fn id(&self) -> &'static str;

    /// Open `source`. `Ok(None)`: not a source for this provider, ask the
    /// next one. `Err`: it is, and it cannot be played (the reason). This
    /// runs on a worker thread and may wait (a network).
    fn open(&self, source: &Source) -> Result<Option<Box<dyn Decoder>>, String>;
}
