//! Animated images: GIF, APNG and WebP decoders give their frames one at a
//! time through [`AnimationDecoder`], already composited onto the full
//! canvas. [`AnimatedImage`] holds all frames of a small animation.

use crate::image::{ImageBuf, Result};
use crate::provider::CancelToken;
use crate::util;

/// One composited frame: the whole canvas, and how long to show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimFrame {
    pub image: ImageBuf,
    /// Display time in milliseconds, as stored in the file (may be 0).
    pub delay_ms: u32,
}

impl AnimFrame {
    /// The time a player should show the frame: browsers show frames of
    /// 10 ms or less for 100 ms (many old GIFs say 0), so this does too.
    pub fn display_ms(&self) -> u32 {
        if self.delay_ms <= 10 { 100 } else { self.delay_ms }
    }
}

/// Gives the frames of an animation one by one. Each frame is the full
/// canvas (`width x height`), already composited with the earlier ones.
/// `Send`, so a player can decode ahead on a worker thread.
pub trait AnimationDecoder: Send {
    /// Canvas width in pixels.
    fn width(&self) -> u32;
    /// Canvas height in pixels.
    fn height(&self) -> u32;
    /// Frames in one pass of the animation.
    fn frame_count(&self) -> usize;
    /// How many times the animation plays; 0 means forever.
    fn loop_count(&self) -> u32;
    /// The next frame, or `None` after the last one.
    fn next_frame(&mut self) -> Result<Option<AnimFrame>>;
    /// Start again at the first frame.
    fn rewind(&mut self) -> Result<()>;
}

/// All frames of an animation, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimatedImage {
    pub width: u32,
    pub height: u32,
    /// How many times the animation plays; 0 means forever.
    pub loop_count: u32,
    pub frames: Vec<AnimFrame>,
}

impl AnimatedImage {
    /// Decode every frame of `decoder` (from where it is now).
    pub fn from_decoder(decoder: &mut dyn AnimationDecoder, cancel: &CancelToken) -> Result<AnimatedImage> {
        let mut frames = Vec::with_capacity(decoder.frame_count().min(4096));
        while let Some(f) = decoder.next_frame()? {
            cancel.check()?;
            frames.push(f);
        }
        Ok(AnimatedImage { width: decoder.width(), height: decoder.height(), loop_count: decoder.loop_count(), frames })
    }

    /// The length of one pass in milliseconds (with [`AnimFrame::display_ms`]).
    pub fn duration_ms(&self) -> u64 {
        self.frames.iter().map(|f| u64::from(f.display_ms())).sum()
    }

    /// The index of the frame shown `ms` milliseconds after the start, with
    /// the loop count applied (the last frame stays after the last loop).
    pub fn frame_at(&self, ms: u64) -> usize {
        let total = self.duration_ms();
        if total == 0 || self.frames.is_empty() {
            return 0;
        }
        if self.loop_count > 0 && ms >= total * u64::from(self.loop_count) {
            return self.frames.len() - 1;
        }
        let mut t = ms % total;
        for (i, f) in self.frames.iter().enumerate() {
            let d = u64::from(f.display_ms());
            if t < d {
                return i;
            }
            t -= d;
        }
        self.frames.len() - 1
    }
}

/// A still image seen as a one-frame animation.
pub(crate) struct Still {
    image: ImageBuf,
    given: bool,
}

impl Still {
    pub(crate) fn new(image: ImageBuf) -> Still {
        Still { image, given: false }
    }
}

impl AnimationDecoder for Still {
    fn width(&self) -> u32 {
        self.image.width()
    }
    fn height(&self) -> u32 {
        self.image.height()
    }
    fn frame_count(&self) -> usize {
        1
    }
    fn loop_count(&self) -> u32 {
        1
    }
    fn next_frame(&mut self) -> Result<Option<AnimFrame>> {
        if std::mem::replace(&mut self.given, true) {
            return Ok(None);
        }
        Ok(Some(AnimFrame { image: self.image.clone(), delay_ms: 0 }))
    }
    fn rewind(&mut self) -> Result<()> {
        self.given = false;
        Ok(())
    }
}

/// How a frame is drawn onto the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Blend {
    /// Replace the pixels of the frame rectangle.
    Source,
    /// Draw over them (premultiplied "source over").
    Over,
}

/// What happens to a frame's rectangle before the next frame is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dispose {
    /// Leave it.
    Keep,
    /// Clear it to transparent black.
    Clear,
    /// Put back what was there before the frame.
    Previous,
}

/// The canvas the animated decoders composite on: premultiplied
/// 0xAARRGGBB, shared by GIF, APNG and WebP so the rules live in one place.
pub(crate) struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
    /// The last drawn rectangle and how to dispose of it.
    pending: Option<(Rect, Dispose)>,
    /// Pixels under the last rectangle, for `Dispose::Previous`.
    saved: Vec<u32>,
}

/// A frame rectangle, already clipped to the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Canvas {
    /// A transparent canvas.
    pub(crate) fn new(width: u32, height: u32) -> Result<Canvas> {
        let n = util::check_size(width, height)?;
        let pixels = util::alloc(n, width, height)?;
        Ok(Canvas { width, height, pixels, pending: None, saved: Vec::new() })
    }

    /// Back to the start: transparent, nothing pending.
    pub(crate) fn reset(&mut self) {
        self.pixels.fill(0);
        self.pending = None;
    }

    /// Fill the whole canvas with one colour (premultiplied).
    pub(crate) fn fill(&mut self, color: u32) {
        self.pixels.fill(color);
    }

    /// Draw a `w x h` frame of premultiplied pixels at (x, y). Parts outside
    /// the canvas are cut off. The previous frame's disposal runs first;
    /// `dispose` is remembered for the next call.
    pub(crate) fn draw(&mut self, x: u32, y: u32, w: u32, h: u32, src: &[u32], blend: Blend, dispose: Dispose) {
        self.dispose_pending();
        let r = self.clip(x, y, w, h);
        if dispose == Dispose::Previous {
            self.saved.clear();
            for row in r.y..r.y + r.h {
                let o = (row * self.width + r.x) as usize;
                self.saved.extend_from_slice(&self.pixels[o..o + r.w as usize]);
            }
        }
        for row in 0..r.h {
            let s = ((r.y - y + row) * w + (r.x - x)) as usize;
            let Some(srow) = src.get(s..s + r.w as usize) else { break };
            let o = ((r.y + row) * self.width + r.x) as usize;
            let drow = &mut self.pixels[o..o + r.w as usize];
            match blend {
                Blend::Source => drow.copy_from_slice(srow),
                Blend::Over => {
                    for (d, &s) in drow.iter_mut().zip(srow) {
                        *d = over(s, *d);
                    }
                }
            }
        }
        self.pending = Some((r, dispose));
    }

    /// The canvas as it is now.
    pub(crate) fn image(&self) -> Result<ImageBuf> {
        ImageBuf::new(self.width, self.height, self.pixels.clone())
    }

    fn clip(&self, x: u32, y: u32, w: u32, h: u32) -> Rect {
        let x0 = x.min(self.width);
        let y0 = y.min(self.height);
        let x1 = x.saturating_add(w).min(self.width);
        let y1 = y.saturating_add(h).min(self.height);
        Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }

    fn dispose_pending(&mut self) {
        let Some((r, d)) = self.pending.take() else { return };
        if d == Dispose::Keep {
            return;
        }
        for row in 0..r.h {
            let o = ((r.y + row) * self.width + r.x) as usize;
            let drow = &mut self.pixels[o..o + r.w as usize];
            match d {
                Dispose::Keep => {}
                Dispose::Clear => drow.fill(0),
                Dispose::Previous => {
                    let s = (row * r.w) as usize;
                    if let Some(saved) = self.saved.get(s..s + r.w as usize) {
                        drow.copy_from_slice(saved);
                    }
                }
            }
        }
    }
}

/// Premultiplied "source over": `s + d * (1 - sa)`.
#[inline]
pub(crate) fn over(s: u32, d: u32) -> u32 {
    let sa = s >> 24;
    if sa == 255 || d == 0 {
        return s;
    }
    if sa == 0 {
        return d;
    }
    let k = 255 - sa;
    // two channels at a time in one u32
    let div255 = |v: u32| ((v + ((v >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let rb = div255((d & 0x00FF_00FF) * k + 0x0080_0080);
    let ag = div255(((d >> 8) & 0x00FF_00FF) * k + 0x0080_0080) << 8;
    s.wrapping_add(rb | ag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn over_matches_the_formula() {
        for &(s, d) in &[(0x8040_2010u32, 0xFFFF_FFFFu32), (0x0000_0000, 0x1234_5678), (0xFF01_0203, 0xFFFF_FFFF), (0x7F7F_0000, 0xFF00_00FF)] {
            let got = over(s, d);
            for sh in [0, 8, 16, 24] {
                let (sc, dc) = ((s >> sh) & 255, (d >> sh) & 255);
                let want = sc + (dc * (255 - (s >> 24)) + 127) / 255;
                assert!(((got >> sh) & 255).abs_diff(want) <= 1, "{s:08X} over {d:08X}: {got:08X}");
            }
        }
    }

    #[test]
    fn canvas_disposal() {
        let mut c = Canvas::new(3, 2).unwrap();
        c.fill(0xFF00_00FF);
        c.draw(1, 0, 2, 1, &[0xFFFF_0000, 0xFFFF_0000], Blend::Source, Dispose::Previous);
        assert_eq!(c.image().unwrap().pixels()[..3], [0xFF00_00FF, 0xFFFF_0000, 0xFFFF_0000]);
        // the next frame first puts the old pixels back
        c.draw(0, 1, 9, 9, &[0x8000_8000; 81], Blend::Over, Dispose::Clear);
        let px = c.image().unwrap().pixels().to_vec();
        assert_eq!(px[..3], [0xFF00_00FF; 3]);
        assert_eq!(px[3], over(0x8000_8000, 0xFF00_00FF));
        c.draw(0, 0, 1, 1, &[0xFF11_1111], Blend::Source, Dispose::Keep);
        assert_eq!(c.image().unwrap().pixels()[3..], [0, 0, 0]);
    }

    #[test]
    fn frame_times() {
        let f = |d| AnimFrame { image: ImageBuf::new(1, 1, vec![0]).unwrap(), delay_ms: d };
        let a = AnimatedImage { width: 1, height: 1, loop_count: 2, frames: vec![f(0), f(50), f(200)] };
        assert_eq!(a.duration_ms(), 350);
        assert_eq!((a.frame_at(0), a.frame_at(99), a.frame_at(100), a.frame_at(160)), (0, 0, 1, 2));
        assert_eq!(a.frame_at(350 + 120), 1);
        assert_eq!(a.frame_at(10_000), 2);
    }
}
