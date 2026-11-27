//! PCM in memory, for the clip player.

use crate::decode::Decoded;
use crate::dsp::interp::PAD;

/// Audio in memory: one or two channels of `f32`, one block per channel
/// with [`PAD`] zero samples before and after, so the interpolators can
/// read past the ends with no checks. Made on the app's thread and shared
/// with the audio thread in an `Arc` (read only there).
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    sample_rate: u32,
    channels: u16,
    frames: usize,
    data: Box<[f32]>,
}

impl Clip {
    /// A clip from interleaved samples with `channels` per frame. The
    /// mixer is stereo: a clip keeps at most the first two channels.
    pub fn from_interleaved(sample_rate: u32, channels: u16, samples: &[f32]) -> Clip {
        let ch = channels.max(1) as usize;
        let frames = samples.len() / ch;
        let keep = ch.min(2);
        let stride = frames + 2 * PAD;
        let mut data = vec![0.0f32; stride * keep];
        for c in 0..keep {
            let dst = &mut data[c * stride + PAD..c * stride + PAD + frames];
            for (d, frame) in dst.iter_mut().zip(samples.chunks_exact(ch)) {
                *d = frame[c];
            }
        }
        Clip { sample_rate, channels: keep as u16, frames, data: data.into_boxed_slice() }
    }

    /// A clip from one buffer per channel (at most two are kept; the
    /// shortest sets the length).
    pub fn from_planar(sample_rate: u32, channels: &[&[f32]]) -> Clip {
        let keep = channels.len().clamp(1, 2);
        let frames = channels.iter().take(keep).map(|c| c.len()).min().unwrap_or(0);
        let stride = frames + 2 * PAD;
        let mut data = vec![0.0f32; stride * keep];
        for (c, src) in channels.iter().take(keep).enumerate() {
            data[c * stride + PAD..c * stride + PAD + frames].copy_from_slice(&src[..frames]);
        }
        Clip { sample_rate, channels: keep as u16, frames, data: data.into_boxed_slice() }
    }

    /// A clip from a decoded file.
    pub fn from_decoded(d: &Decoded) -> Clip {
        Clip::from_interleaved(d.sample_rate, d.channels, &d.samples)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 1 or 2.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Length in frames.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Length in seconds.
    pub fn seconds(&self) -> f64 {
        self.frames as f64 / self.sample_rate.max(1) as f64
    }

    /// One channel with its padding: frame `i` is at index `PAD + i`.
    #[inline]
    pub fn padded(&self, channel: usize) -> &[f32] {
        let stride = self.frames + 2 * PAD;
        let c = channel.min(self.channels as usize - 1);
        &self.data[c * stride..(c + 1) * stride]
    }

    /// One channel without padding.
    pub fn channel(&self, channel: usize) -> &[f32] {
        &self.padded(channel)[PAD..PAD + self.frames]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        let c = Clip::from_interleaved(48_000, 3, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!((c.channels(), c.frames()), (2, 2));
        assert_eq!(c.channel(0), [1.0, 4.0]);
        assert_eq!(c.channel(1), [2.0, 5.0]);
        assert_eq!(c.padded(0).len(), 2 + 2 * PAD);
        assert_eq!(c.padded(0)[PAD - 1], 0.0);
        let m = Clip::from_planar(44_100, &[&[0.5, 0.25, 0.125]]);
        assert_eq!(m.channels(), 1);
        assert_eq!(m.channel(1), [0.5, 0.25, 0.125]);
    }
}
