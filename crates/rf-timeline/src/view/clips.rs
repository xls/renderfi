//! Clips: audio waveforms on canvases and film strips of thumbnails.
//!
//! Both are made for the pixels on screen. A waveform is one filled shape
//! with a point per pixel column, from the peaks of the samples
//! ([`crate::Audio::min_max`]). Only the part in view, and half a view on
//! each side, is drawn; so most pans need no new drawing, and a zoom step
//! costs the same at every zoom. A film strip has image nodes only for
//! the pictures in view.

use super::TimelineView;
use crate::model::{Timeline, TrackKind};
use renderfi::canvas::Drawing;
use renderfi::{Error, Length, NodeId, Ui, atoms};
use rf_widgets::tree;

/// The waveform of a clip.
pub(super) struct Wave {
    pub canvas: NodeId,
    /// The name of the drawing.
    name: String,
    /// What the drawing was made for.
    drawn: Option<WaveKey>,
}

#[derive(Clone, Copy, PartialEq)]
struct WaveKey {
    pixels_per_frame: f64,
    /// The clip's first and last frame.
    clip: (f64, f64),
    /// The pixel columns drawn (from the clip's left edge).
    from: f32,
    to: f32,
    height: f32,
    color: u32,
}

impl Wave {
    pub(super) fn new(canvas: NodeId, name: String) -> Wave {
        Wave { canvas, name, drawn: None }
    }
}

/// The film strip of a video clip.
pub(super) struct Film {
    pub strip: NodeId,
    thumbs: Vec<NodeId>,
    /// (first picture, count, picture width, clip width) of the last sync.
    shown: Option<(usize, usize, f32, f32)>,
}

impl Film {
    pub(super) fn new(strip: NodeId) -> Film {
        Film { strip, thumbs: Vec::new(), shown: None }
    }
}

/// The part of a clip in view, in pixels from the clip's left edge, and
/// the clip's whole width. None when it is out of view.
fn visible(clip: (f64, f64), view: (f64, f64), width: f32) -> Option<(f32, f32, f32)> {
    let per_frame = width as f64 / (view.1 - view.0);
    let left = (clip.0 - view.0) * per_frame;
    let clip_width = (clip.1 - clip.0) * per_frame;
    let (from, to) = ((-left).max(0.0), (width as f64 - left).min(clip_width));
    (from < to).then_some((from as f32, to as f32, clip_width as f32))
}

impl TimelineView {
    /// The name of the image of a thumbnail.
    fn thumb_name(&self, track: usize, i: usize) -> String {
        format!("tl{}-thumb{track}-{i}", self.id)
    }

    /// Give the thumbnails of the video clips to the UI (once).
    pub(super) fn register_images(&mut self, ui: &mut Ui, model: &Timeline) {
        for (ti, track) in model.tracks.iter().enumerate() {
            let TrackKind::Video(video) = &track.kind else { continue };
            if self.images.contains(&(ti, video.thumbnails.len())) {
                continue;
            }
            for (i, t) in video.thumbnails.iter().enumerate() {
                ui.set_image(&self.thumb_name(ti, i), t.width, t.height, t.pixels.clone());
            }
            self.images.retain(|(t, _)| *t != ti);
            self.images.push((ti, video.thumbnails.len()));
        }
    }

    /// Make waveforms and film strips fit the view. True if any changed.
    pub(super) fn clips_frame(&mut self, ui: &mut Ui, model: &Timeline) -> bool {
        let width = self.view_rect(ui).width;
        let mut changed = false;
        for r in 0..self.rows.len() {
            let track = &model.tracks[self.rows[r].track];
            let Some(part) = visible((track.start, track.end), self.axis.view(), width) else { continue };
            if let Some(title) = self.rows[r].title {
                // the name stays in view when the clip's start is not
                let r = ui.set(title, atoms::PADDING, [0.0, 6.0, 0.0, 6.0 + part.0.round()]);
                debug_assert!(r.is_ok(), "clip title: {r:?}");
            }
            if self.rows[r].wave.is_some() {
                changed |= self.draw_wave(ui, model, r, part, width);
            }
            if self.rows[r].film.is_some() {
                let result = self.sync_film(ui, model, r, part);
                debug_assert!(result.is_ok(), "film strip: {result:?}");
                changed |= result.unwrap_or(false);
            }
        }
        changed
    }

    /// Draw the waveform of row `r` if the last drawing does not cover
    /// the part in view any more.
    fn draw_wave(&mut self, ui: &mut Ui, model: &Timeline, r: usize, (from, to, clip_width): (f32, f32, f32), view_width: f32) -> bool {
        let track = &model.tracks[self.rows[r].track];
        let (Some(wave), Some(audio)) = (&self.rows[r].wave, track.audio()) else { return false };
        let Some((height, color)) = ui.layout(wave.canvas).map(|l| (l.content.height, l.style.text.color)) else { return false };
        if height <= 0.0 {
            return false;
        }
        let pixels_per_frame = self.axis.pixels_per_unit(view_width as f64);
        let key = WaveKey { pixels_per_frame, clip: (track.start, track.end), from, to, height, color };
        if let Some(d) = wave.drawn
            && (WaveKey { from, to, ..d }) == key
            && d.from <= from
            && d.to >= to
        {
            return false;
        }
        // the part in view and half a view on each side, in whole columns
        let from = (from - view_width / 2.0).max(0.0).floor();
        let to = (to + view_width / 2.0).min(clip_width).ceil();
        let samples_per_pixel = audio.samples().len() as f64 / clip_width as f64;
        let mut d = Drawing::new();
        d.move_to(from, height);
        let mut x = from;
        while x < to {
            let (s0, s1) = ((x as f64 * samples_per_pixel) as usize, ((x + 1.0) as f64 * samples_per_pixel).ceil() as usize);
            let (low, high) = audio.min_max(s0, s1.max(s0 + 1));
            // the loudest sample of the column, up from the bottom
            let level = low.abs().max(high.abs()).min(1.0);
            let y = height - (level * (height - 1.0)).max(0.5);
            d.line_to(x + 0.5, y);
            x += 1.0;
        }
        d.line_to(to, height).close().fill(color);
        ui.set_drawing(&wave.name, &d);
        self.rows[r].wave.as_mut().unwrap().drawn = Some(WaveKey { from, to, ..key });
        true
    }

    /// Show the pictures of the film strip of row `r` that are in view.
    fn sync_film(&mut self, ui: &mut Ui, model: &Timeline, r: usize, (from, to, clip_width): (f32, f32, f32)) -> Result<bool, Error> {
        let ti = self.rows[r].track;
        let TrackKind::Video(video) = &model.tracks[ti].kind else { return Ok(false) };
        let (Some(film), Some(first)) = (&self.rows[r].film, video.thumbnails.first()) else { return Ok(false) };
        let Some(height) = ui.layout(film.strip).map(|l| l.content.height).filter(|h| *h > 0.0) else { return Ok(false) };
        // every picture is as wide as its shape asks at the strip's height
        let width = (height * first.width as f32 / first.height.max(1) as f32).round().max(1.0);
        let start = (from / width).floor() as usize;
        let count = ((to / width).ceil() as usize).saturating_sub(start);
        let shown = (start, count, width, clip_width);
        if film.shown == Some(shown) {
            return Ok(false);
        }
        let strip = film.strip;
        let mut thumbs = std::mem::take(&mut self.rows[r].film.as_mut().unwrap().thumbs);
        while thumbs.len() > count {
            ui.destroy(thumbs.pop().unwrap())?;
        }
        while thumbs.len() < count {
            thumbs.push(tree::add(ui, strip, usize::MAX, "image", "tl-thumb")?);
        }
        for (j, &node) in thumbs.iter().enumerate() {
            let left = (start + j) as f32 * width;
            // the picture of the time in the middle of this place
            let at = ((left + width / 2.0) / clip_width).clamp(0.0, 1.0);
            let i = ((at * video.thumbnails.len() as f32) as usize).min(video.thumbnails.len() - 1);
            ui.set(node, atoms::LEFT, Length::px(left))?;
            // a thin line between two pictures
            ui.set(node, atoms::WIDTH, Length::px(width - 1.0))?;
            ui.set(node, atoms::SRC, self.thumb_name(ti, i))?;
        }
        let film = self.rows[r].film.as_mut().unwrap();
        film.thumbs = thumbs;
        film.shown = Some(shown);
        Ok(true)
    }
}
