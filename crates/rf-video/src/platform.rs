//! The decoders of this platform, in the order they are asked.
//!
//! The built-in decoder is first: it knows its files by their first bytes
//! and leaves every other source to the platform's decoder.
//!
//! | platform | decoder | state |
//! |---|---|---|
//! | every one | [`crate::avi`] | written |
//! | Linux | [`crate::gstreamer`] | written |
//! | Windows | Media Foundation | designed (below) |
//! | macOS | AVFoundation | designed (below) |
//! | web | the browser's video element | designed (below) |
//!
//! Where a decoder is not written yet, a [`NotYet`] stands in its place:
//! it takes every source and says what is missing, so the `error` event
//! of the video has a clear reason and the poster shows.
//!
//! # Windows: Media Foundation (phase 2)
//!
//! A [`crate::Decoder`] on the source reader, which is a pull source like
//! GStreamer's app sink. No crates: the COM interfaces are written by
//! hand, as rf-audio does for WASAPI.
//!
//! - open: `MFStartup`, then `MFCreateSourceReaderFromURL` (a file path or
//!   an `http(s)` URL) with the attributes
//!   `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING` (the reader
//!   converts to RGB) and `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`.
//!   Deselect all streams, select the first video stream
//!   (`SetStreamSelection`), and ask for `MFVideoFormat_RGB32` with
//!   `SetCurrentMediaType`.
//! - info: the frame size and rate from the current media type
//!   (`MF_MT_FRAME_SIZE`, `MF_MT_FRAME_RATE`), the length from
//!   `GetPresentationAttribute(MF_PD_DURATION)` (units of 100 ns).
//! - `next_frame`: `ReadSample` without a callback (it blocks), then
//!   `ConvertToContiguousBuffer`, `Lock`, copy the rows (the stride is
//!   `MF_MT_DEFAULT_STRIDE`; a negative one means the last row is first),
//!   set alpha. `MF_SOURCE_READERF_ENDOFSTREAM` is the end.
//! - `seek`: `SetCurrentPosition` with a `VT_I8` time. The reader goes to
//!   the key frame before it: read on and drop frames until the time.
//!
//! # macOS: AVFoundation (phase 2)
//!
//! Through `rf-objc`, no crates.
//!
//! - A file: `AVURLAsset`, `AVAssetReader` with an
//!   `AVAssetReaderTrackOutput` of the first video track and the pixel
//!   format `kCVPixelFormatType_32BGRA`. `next_frame` is
//!   `copyNextSampleBuffer`: lock the pixel buffer, copy the rows (by
//!   `CVPixelBufferGetBytesPerRow`), take the time from
//!   `CMSampleBufferGetPresentationTimeStamp`. A reader cannot seek: a
//!   seek makes a new reader with a `timeRange` that starts at the time.
//! - A stream (`http(s)`, HLS): an asset reader does not read those. They
//!   need `AVPlayer` with an `AVPlayerItemVideoOutput`, where the system
//!   owns the clock, as on the web: the same second kind of backend.
//!
//! # Web: the browser's video element (phase 2)
//!
//! The browser decodes and owns the clock, so this is not a
//! [`crate::Decoder`] but a second kind of backend behind the same
//! widget: a player that is told `play`, `pause`, `currentTime`,
//! `playbackRate` and `loop`, and whose events (`loadedmetadata`,
//! `playing`, `timeupdate`, `ended`, `error`) become the widget's events.
//!
//! - The platform layer's JavaScript makes a `<video>` element that is not
//!   in the page (`muted`, `playsInline`, `crossOrigin = "anonymous"`).
//! - While it plays, `requestVideoFrameCallback` tells that a new picture
//!   is there. The WebGPU backend copies it with
//!   `queue.copyExternalImageToTexture({ source: video }, ...)` into a
//!   texture that the widget draws as a render target image
//!   (`Image::target`), so no pixels go through wasm memory.
//! - A video from another origin without CORS headers cannot be copied:
//!   the browser refuses. That is an `error` with this reason.
//!
//! Until then the built-in decoder plays on the web too, inside the
//! update (the web has no threads), from bytes the app fetched itself
//! ([`crate::Video::add_source`]).

use crate::decoder::{Decoder, Provider, Source};
use std::sync::Arc;

pub(crate) fn providers() -> Vec<Arc<dyn Provider>> {
    #[allow(unused_mut)]
    let mut list: Vec<Arc<dyn Provider>> = vec![Arc::new(crate::avi::AviProvider)];
    #[cfg(all(target_os = "linux", feature = "gstreamer"))]
    list.push(Arc::new(crate::gstreamer::GstProvider));
    #[cfg(target_os = "windows")]
    list.push(Arc::new(NotYet { id: "media-foundation", name: "Media Foundation (Windows)" }));
    #[cfg(target_os = "macos")]
    list.push(Arc::new(NotYet { id: "avfoundation", name: "AVFoundation (macOS)" }));
    #[cfg(target_arch = "wasm32")]
    list.push(Arc::new(NotYet { id: "html-video", name: "the browser's video element" }));
    list
}

/// The place of a platform decoder that is not written yet.
#[cfg_attr(not(any(test, target_os = "windows", target_os = "macos", target_arch = "wasm32")), allow(dead_code))]
pub(crate) struct NotYet {
    pub id: &'static str,
    pub name: &'static str,
}

impl Provider for NotYet {
    fn id(&self) -> &'static str {
        self.id
    }

    fn open(&self, _source: &Source) -> Result<Option<Box<dyn Decoder>>, String> {
        Err(format!("this video needs {}, which rf-video does not use yet. The built-in decoder plays AVI files with RGB or Motion JPEG frames on every platform", self.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decoder_that_is_not_written_says_so() {
        let p = NotYet { id: "media-foundation", name: "Media Foundation (Windows)" };
        let why = p.open(&Source::Url("https://example.com/a.mp4".into())).err().unwrap();
        assert!(why.contains("Media Foundation") && why.contains("AVI"), "{why}");
        assert_eq!(providers()[0].id(), "avi");
    }
}
