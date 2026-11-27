//! The app's picture for a remote tool: `Page.captureFrame`.
//!
//! The app draws its UI with the CPU renderer at the scale the tool asks
//! for, and sends only the box of pixels that changed since the frame the
//! tool has (or nothing, when nothing changed: then it does not even
//! draw). Pixels go as runs ([`pack`]): a UI has long runs of one color,
//! so a frame is small without a picture format.
//!
//! [`FrameBuffer`] is the tool's side: it puts the boxes together. It
//! needs no UI code.

use rf_util::Json;

/// Pixels (any 32-bit values) as runs: a byte `n` below 128 is followed by
/// `n + 1` pixels as they are; a byte `n` of 128 or more by one pixel that
/// repeats `n - 126` times (2 to 129). Pixels are 4 bytes, little endian.
pub fn pack(pixels: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() / 4 + 16);
    let mut i = 0;
    while i < pixels.len() {
        let p = pixels[i];
        let mut run = 1;
        while run < 129 && i + run < pixels.len() && pixels[i + run] == p {
            run += 1;
        }
        if run >= 2 {
            out.push((run + 126) as u8);
            out.extend_from_slice(&p.to_le_bytes());
            i += run;
            continue;
        }
        // pixels as they are, up to where a run of two starts
        let start = i;
        while i < pixels.len() && i - start < 128 && !(i + 1 < pixels.len() && pixels[i + 1] == pixels[i]) {
            i += 1;
        }
        if i == start {
            i += 1; // (at least one: the run of two starts after it)
        }
        out.push((i - start - 1) as u8);
        for q in &pixels[start..i] {
            out.extend_from_slice(&q.to_le_bytes());
        }
    }
    out
}

/// The other way of [`pack`]: `count` pixels, or `None` when the bytes do
/// not hold that many.
pub fn unpack(bytes: &[u8], count: usize) -> Option<Vec<u32>> {
    let mut out = Vec::with_capacity(count);
    let mut i = 0;
    let pixel = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    while i < bytes.len() && out.len() < count {
        let n = bytes[i] as usize;
        i += 1;
        if n < 128 {
            for _ in 0..=n {
                out.push(pixel(i)?);
                i += 4;
            }
        } else {
            let p = pixel(i)?;
            i += 4;
            out.extend(std::iter::repeat_n(p, n - 126));
        }
    }
    (out.len() == count).then_some(out)
}

/// The box of pixels that differ between two pictures of the same size:
/// `(x, y, width, height)`, `None` when they are the same.
pub fn changed_box(old: &[u32], new: &[u32], width: usize) -> Option<(usize, usize, usize, usize)> {
    if old.len() != new.len() || width == 0 {
        return Some((0, 0, width, new.len() / width.max(1)));
    }
    let height = new.len() / width;
    let row = |y: usize| &new[y * width..][..width] != &old[y * width..][..width];
    let top = (0..height).find(|&y| row(y))?;
    let bottom = (top..height).rev().find(|&y| row(y)).unwrap_or(top);
    let (mut left, mut right) = (width, 0);
    for y in top..=bottom {
        let (a, b) = (&old[y * width..][..width], &new[y * width..][..width]);
        if let Some(l) = (0..left).find(|&x| a[x] != b[x]) {
            left = l;
        }
        if let Some(r) = (right..width).rev().find(|&x| a[x] != b[x]) {
            right = r;
        }
    }
    Some((left, top, right + 1 - left, bottom + 1 - top))
}

/// The tool's copy of the app's picture: `Page.captureFrame` answers
/// applied one after the other.
#[derive(Clone, Debug, Default)]
pub struct FrameBuffer {
    /// The number of the frame it shows (pass it as `since`).
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    /// `width * height` pixels, premultiplied 0xAARRGGBB, row by row.
    pub pixels: Vec<u32>,
}

impl FrameBuffer {
    /// Apply an answer of `Page.captureFrame`. True when the picture
    /// changed.
    pub fn apply(&mut self, answer: &Json) -> Result<bool, String> {
        if answer.get("unchanged").as_bool() == Some(true) {
            return Ok(false);
        }
        let n = |k: &str| answer.get(k).as_u64().ok_or_else(|| format!("captureFrame: no '{k}'"));
        let (width, height) = (n("width")? as u32, n("height")? as u32);
        let (x, y, w, h) = (n("x")? as u32, n("y")? as u32, n("w")? as u32, n("h")? as u32);
        if x + w > width || y + h > height {
            return Err("captureFrame: the box is outside the picture".into());
        }
        let bytes = rf_util::json::base64_decode(answer.get("data").as_str().unwrap_or("")).ok_or("captureFrame: the data is not base64")?;
        let region = unpack(&bytes, (w * h) as usize).ok_or("captureFrame: the data does not hold the box")?;
        if (width, height) != (self.width, self.height) {
            if answer.get("full").as_bool() != Some(true) {
                return Err("captureFrame: a part of a picture of another size".into());
            }
            (self.width, self.height) = (width, height);
            self.pixels = vec![0; (width * height) as usize];
        }
        for row in 0..h {
            let at = ((y + row) * width + x) as usize;
            self.pixels[at..at + w as usize].copy_from_slice(&region[(row * w) as usize..][..w as usize]);
        }
        self.frame = n("frame")?;
        Ok(true)
    }
}

#[cfg(feature = "agent")]
mod capture {
    use super::{changed_box, pack};
    use crate::agent::{Agent, Error, Params};
    use renderfi::Ui;
    use rf_util::Json;

    /// What the app last sent: the picture the tool has.
    #[derive(Default)]
    pub(crate) struct Sent {
        frame: u64,
        scale: f32,
        width: usize,
        pixels: Vec<u32>,
        /// `Ui::paint_state` when it was drawn.
        paint: Option<(u64, u64, u64, u32, u32)>,
    }

    impl Agent {
        /// `Page.captureFrame`.
        pub(crate) fn capture_frame(&mut self, ui: &mut Ui, p: &Params) -> Result<Json, Error> {
            let (w, h) = ui.viewport();
            if w < 1.0 || h < 1.0 {
                return Err(Error::failed("the UI has no size yet (no frame was drawn)"));
            }
            let scale = p.num_or("scale", 1.0).clamp(0.05, 4.0);
            let since = p.0.get("since").as_u64();
            let sent = &mut self.sent;
            let same = since == Some(sent.frame) && sent.frame > 0 && (sent.scale - scale).abs() < 1e-6;
            // nothing changed since the frame the tool has: nothing is drawn
            if same && sent.paint == Some(ui.paint_state()) && !ui.is_animating() {
                return Ok(Json::obj([("frame", sent.frame.into()), ("unchanged", true.into())]));
            }
            let shot = ui.render(w.round() as u32, h.round() as u32, scale);
            // (the window did not get this frame: it draws its next one in any case)
            ui.request_redraw();
            let paint = Some(ui.paint_state());
            let (width, height) = (shot.width() as usize, shot.height() as usize);
            let (all, stride) = shot.pixels();
            let mut pixels = Vec::with_capacity(width * height);
            for y in 0..height {
                pixels.extend_from_slice(&all[y * stride as usize..][..width]);
            }
            let changed = if same && sent.width == width && sent.pixels.len() == pixels.len() { changed_box(&sent.pixels, &pixels, width) } else { Some((0, 0, width, height)) };
            let full = !same || sent.width != width || sent.pixels.len() != pixels.len();
            sent.paint = paint;
            let Some((x, y, bw, bh)) = changed else {
                return Ok(Json::obj([("frame", sent.frame.into()), ("unchanged", true.into())]));
            };
            let mut region = Vec::with_capacity(bw * bh);
            for row in y..y + bh {
                region.extend_from_slice(&pixels[row * width + x..][..bw]);
            }
            sent.frame += 1;
            (sent.scale, sent.width, sent.pixels) = (scale, width, pixels);
            Ok(Json::obj([
                ("frame", sent.frame.into()),
                ("width", width.into()),
                ("height", height.into()),
                ("x", x.into()),
                ("y", y.into()),
                ("w", bw.into()),
                ("h", bh.into()),
                ("full", full.into()),
                ("scale", scale.into()),
                ("encoding", "runs".into()),
                ("data", rf_util::json::base64(&pack(&region)).into()),
            ]))
        }
    }
}

#[cfg(feature = "agent")]
pub(crate) use capture::Sent;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_round_trip() {
        let mut pixels: Vec<u32> = vec![7; 300];
        pixels.extend(0..200u32);
        pixels.extend([1, 1, 2, 3, 3, 3, 4]);
        let packed = pack(&pixels);
        assert!(packed.len() < pixels.len() * 4 / 2, "{} bytes", packed.len());
        assert_eq!(unpack(&packed, pixels.len()).as_deref(), Some(&pixels[..]));
        assert_eq!(unpack(&packed, pixels.len() + 1), None);
        assert_eq!(unpack(&pack(&[5]), 1), Some(vec![5]));
        assert_eq!(pack(&[]), Vec::<u8>::new());
    }

    #[test]
    fn the_changed_box() {
        let old = vec![0u32; 6 * 4];
        let mut new = old.clone();
        assert_eq!(changed_box(&old, &new, 6), None);
        new[6 + 2] = 1; // (2, 1)
        new[2 * 6 + 4] = 1; // (4, 2)
        assert_eq!(changed_box(&old, &new, 6), Some((2, 1, 3, 2)));
        let mut fb = FrameBuffer::default();
        let full = Json::obj([("frame", 1u64.into()), ("width", 6u64.into()), ("height", 4u64.into()), ("x", 0u64.into()), ("y", 0u64.into()), ("w", 6u64.into()), ("h", 4u64.into()), ("full", true.into()), ("data", rf_util::json::base64(&pack(&old)).into())]);
        assert_eq!(fb.apply(&full), Ok(true));
        let n = &new;
        let region: Vec<u32> = (1..=2).flat_map(|y| (2..5).map(move |x| n[y * 6 + x])).collect();
        let part = Json::obj([("frame", 2u64.into()), ("width", 6u64.into()), ("height", 4u64.into()), ("x", 2u64.into()), ("y", 1u64.into()), ("w", 3u64.into()), ("h", 2u64.into()), ("data", rf_util::json::base64(&pack(&region)).into())]);
        assert_eq!(fb.apply(&part), Ok(true));
        assert_eq!((fb.frame, &fb.pixels), (2, &new));
    }
}
