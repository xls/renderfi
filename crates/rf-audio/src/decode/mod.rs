//! Audio file decoders, our own code: WAV and FLAC.
//!
//! Next (see docs/audio.md): Ogg Vorbis, Opus and MP3, and streaming from
//! disk for long files (the FLAC reader already decodes frame by frame).

pub mod flac;
pub mod wav;

/// PCM read from a file: interleaved f32 samples in [-1, 1).
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    pub sample_rate: u32,
    pub channels: u16,
    /// Bits per sample in the file (16, 24, 32 for float...).
    pub bits: u16,
    /// Interleaved samples, frames * channels long.
    pub samples: Vec<f32>,
}

impl Decoded {
    /// Length in frames.
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
}

/// Why a file could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError(pub String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for DecodeError {}

/// Decodes a whole file, finding the format from its first bytes.
pub fn decode(bytes: &[u8]) -> Result<Decoded, DecodeError> {
    if wav::is_wav(bytes) {
        wav::decode(bytes)
    } else if flac::is_flac(bytes) {
        flac::decode(bytes)
    } else {
        Err(DecodeError("not a WAV or FLAC file".into()))
    }
}
