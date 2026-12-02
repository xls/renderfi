//! How many pixels the quads of a frame cover: the number behind
//! "overdraw". A measurement, made only when it is asked for
//! ([`Builder::coverage`]); a frame pays nothing for it.

use super::{Builder, Step, device_box};

/// The pixels the instances of the last frame cover, inside their clips.
/// A pixel under three quads counts three times.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    /// Pixels of the frame's target.
    pub target_pixels: u64,
    /// Pixels the quads drawn into the frame's target cover.
    pub frame_pixels: u64,
    /// Pixels the quads drawn into pool textures cover (the content of
    /// effect layers and the passes of filters).
    pub layer_pixels: u64,
    /// The pixels of the pool textures those passes draw into, each pass
    /// counted: what the GPU clears, and loads and stores on a phone.
    pub pass_pixels: u64,
}

impl Coverage {
    /// How often a pixel of the target is written on average, with the
    /// work for effect layers counted in (1.0: each pixel once).
    pub fn overdraw(&self) -> f64 {
        (self.frame_pixels + self.layer_pixels) as f64 / self.target_pixels.max(1) as f64
    }
}

impl Builder {
    /// Measure the last frame: see [`Coverage`]. It reads every instance.
    pub fn coverage(&self) -> Coverage {
        let frame = self.frame();
        let mut c = Coverage::default();
        for step in frame.steps {
            let Step::Draw { target, first, count, size, .. } = *step else { continue };
            let pixels = size[0] as u64 * size[1] as u64;
            let mut covered = 0.0f64;
            for batch in &frame.batches[first as usize..(first + count) as usize] {
                for i in &frame.instances[batch.first as usize..(batch.first + batch.count) as usize] {
                    let Some(clip) = frame.clips.get(i.clip as usize) else { continue };
                    let r = match i.kind {
                        super::KIND_SHADOW => super::boxes::shadow_quad(i),
                        kind if kind & super::KIND_LOCAL == 0 => i.rect,
                        _ => device_box(&i.rect, clip),
                    };
                    let b = &clip.bounds;
                    let w = r[2].min(b[2]).min(size[0] as f32) - r[0].max(b[0]).max(0.0);
                    let h = r[3].min(b[3]).min(size[1] as f32) - r[1].max(b[1]).max(0.0);
                    if w > 0.0 && h > 0.0 {
                        covered += w as f64 * h as f64;
                    }
                }
            }
            match target {
                None => {
                    c.target_pixels = pixels;
                    c.frame_pixels += covered as u64;
                }
                Some(_) => {
                    c.pass_pixels += pixels;
                    c.layer_pixels += covered as u64;
                }
            }
        }
        c
    }
}
