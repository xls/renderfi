//! WAV files: read and write.
//!
//! Reads RIFF and RF64 (WAV over 4 GB) with PCM at 8 (unsigned), 16, 24
//! and 32 bits, IEEE float at 32 and 64 bits, and the "extensible" header
//! of both. A `data` size that runs past the end of the file (a recorder
//! that never finished its header) is cut at the end. Writes 16-bit,
//! 24-bit and 32-bit float PCM.

use super::{DecodeError, Decoded};

/// True for a RIFF or RF64 WAVE file.
pub fn is_wav(b: &[u8]) -> bool {
    b.len() >= 12 && (&b[0..4] == b"RIFF" || &b[0..4] == b"RF64") && &b[8..12] == b"WAVE"
}

fn err(m: &str) -> DecodeError {
    DecodeError(format!("WAV: {m}"))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Int,
    Float,
}

/// Decodes a whole WAV file.
pub fn decode(b: &[u8]) -> Result<Decoded, DecodeError> {
    if !is_wav(b) {
        return Err(err("no RIFF/WAVE header"));
    }
    let rf64 = &b[0..4] == b"RF64";
    let mut ds64_data: Option<u64> = None;
    let mut fmt: Option<(Kind, u16, u32, u16)> = None; // kind, channels, rate, bits
    let mut at = 12usize;
    while at + 8 <= b.len() {
        let id = &b[at..at + 4];
        let size32 = u32_at(b, at + 4).ok_or_else(|| err("cut chunk"))?;
        let body = at + 8;
        let mut size = size32 as u64;
        match id {
            b"ds64" => {
                ds64_data = u64_at(b, body + 8);
            }
            b"fmt " => {
                let tag = u16_at(b, body).ok_or_else(|| err("cut fmt chunk"))?;
                let channels = u16_at(b, body + 2).ok_or_else(|| err("cut fmt chunk"))?;
                let rate = u32_at(b, body + 4).ok_or_else(|| err("cut fmt chunk"))?;
                let bits = u16_at(b, body + 14).ok_or_else(|| err("cut fmt chunk"))?;
                // extensible: the real tag is the first two bytes of the sub-format GUID
                let tag = if tag == 0xFFFE { u16_at(b, body + 24).ok_or_else(|| err("cut extensible header"))? } else { tag };
                let kind = match tag {
                    1 => Kind::Int,
                    3 => Kind::Float,
                    t => return Err(err(&format!("format {t:#x} is not PCM or float"))),
                };
                if channels == 0 || rate == 0 {
                    return Err(err("no channels or no rate"));
                }
                let ok = match kind {
                    Kind::Int => matches!(bits, 8 | 16 | 24 | 32),
                    Kind::Float => matches!(bits, 32 | 64),
                };
                if !ok {
                    return Err(err(&format!("{bits}-bit samples are not supported")));
                }
                fmt = Some((kind, channels, rate, bits));
            }
            b"data" => {
                let (kind, channels, rate, bits) = fmt.ok_or_else(|| err("data before fmt"))?;
                if rf64 && size32 == u32::MAX {
                    size = ds64_data.unwrap_or(u64::MAX);
                }
                let end = (body as u64).saturating_add(size).min(b.len() as u64) as usize;
                let data = &b[body.min(end)..end];
                return Ok(Decoded { sample_rate: rate, channels, bits, samples: samples(data, kind, bits) });
            }
            _ => {}
        }
        // chunks are padded to an even size
        let next = (body as u64).saturating_add(size).saturating_add(size & 1);
        if next > b.len() as u64 {
            break;
        }
        at = next as usize;
    }
    Err(err("no data chunk"))
}

fn samples(data: &[u8], kind: Kind, bits: u16) -> Vec<f32> {
    let bytes = bits as usize / 8;
    let n = data.len() / bytes;
    let mut out = Vec::with_capacity(n);
    let chunks = data[..n * bytes].chunks_exact(bytes);
    match (kind, bits) {
        (Kind::Int, 8) => out.extend(chunks.map(|c| (c[0] as f32 - 128.0) * (1.0 / 128.0))),
        (Kind::Int, 16) => out.extend(chunks.map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 * (1.0 / 32768.0))),
        (Kind::Int, 24) => out.extend(chunks.map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 * (1.0 / 8_388_608.0))),
        (Kind::Int, _) => out.extend(chunks.map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 * (1.0 / 2_147_483_648.0))),
        (Kind::Float, 32) => out.extend(chunks.map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))),
        (Kind::Float, _) => out.extend(chunks.map(|c| f64::from_le_bytes(c.try_into().unwrap_or([0; 8])) as f32)),
    }
    out
}

/// The sample format of a WAV file to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WavFormat {
    I16,
    I24,
    F32,
}

/// Writes interleaved samples as a WAV file.
pub fn encode(sample_rate: u32, channels: u16, samples: &[f32], format: WavFormat) -> Vec<u8> {
    let (tag, bits): (u16, u16) = match format {
        WavFormat::I16 => (1, 16),
        WavFormat::I24 => (1, 24),
        WavFormat::F32 => (3, 32),
    };
    let block = channels as u32 * bits as u32 / 8;
    let data_len = samples.len() as u32 * bits as u32 / 8;
    let mut b = Vec::with_capacity(44 + data_len as usize + 1);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len + (data_len & 1)).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&tag.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&sample_rate.to_le_bytes());
    b.extend_from_slice(&(sample_rate * block).to_le_bytes());
    b.extend_from_slice(&(block as u16).to_le_bytes());
    b.extend_from_slice(&bits.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    use crate::device::convert::{to_i16, to_i24};
    for &s in samples {
        match format {
            WavFormat::I16 => b.extend_from_slice(&to_i16(s).to_le_bytes()),
            WavFormat::I24 => b.extend_from_slice(&to_i24(s).to_le_bytes()[..3]),
            WavFormat::F32 => b.extend_from_slice(&s.to_le_bytes()),
        }
    }
    if data_len & 1 == 1 {
        b.push(0);
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * 0.05).sin() * 0.8).collect()
    }

    #[test]
    fn round_trips() {
        let s = tone(301 * 2);
        for (f, tol) in [(WavFormat::I16, 1.0 / 16000.0), (WavFormat::I24, 1e-6), (WavFormat::F32, 0.0)] {
            let bytes = encode(44_100, 2, &s, f);
            let d = decode(&bytes).unwrap();
            assert_eq!((d.sample_rate, d.channels, d.frames()), (44_100, 2, 301));
            for (a, b) in s.iter().zip(&d.samples) {
                assert!((a - b).abs() <= tol, "{f:?}: {a} {b}");
            }
        }
    }

    #[test]
    fn odd_sizes_extensible_and_cut_files() {
        // 24-bit mono with an odd data size, a padding byte, then a LIST chunk
        let mut bytes = encode(48_000, 1, &tone(3), WavFormat::I24);
        bytes.extend_from_slice(b"LIST\x04\x00\x00\x00abcd");
        assert_eq!(decode(&bytes).unwrap().frames(), 3);
        // an extensible header (tag 0xFFFE, float sub-format)
        let mut x = Vec::new();
        x.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
        x.extend_from_slice(&40u32.to_le_bytes());
        x.extend_from_slice(&0xFFFEu16.to_le_bytes());
        x.extend_from_slice(&1u16.to_le_bytes());
        x.extend_from_slice(&8000u32.to_le_bytes());
        x.extend_from_slice(&32000u32.to_le_bytes());
        x.extend_from_slice(&4u16.to_le_bytes());
        x.extend_from_slice(&32u16.to_le_bytes());
        x.extend_from_slice(&22u16.to_le_bytes());
        x.extend_from_slice(&32u16.to_le_bytes());
        x.extend_from_slice(&4u32.to_le_bytes());
        x.extend_from_slice(&3u16.to_le_bytes());
        x.extend_from_slice(&[0; 14]);
        x.extend_from_slice(b"data\xff\xff\xff\xff");
        x.extend_from_slice(&0.5f32.to_le_bytes());
        x.extend_from_slice(&(-0.25f32).to_le_bytes());
        let d = decode(&x).unwrap();
        assert_eq!(d.samples, [0.5, -0.25]);
        // 8-bit is unsigned
        let mut e = encode(8000, 1, &[], WavFormat::I16);
        e[34] = 8;
        e.truncate(40);
        e.extend_from_slice(&2u32.to_le_bytes());
        e.extend_from_slice(&[128, 255]);
        assert_eq!(decode(&e).unwrap().samples, [0.0, 127.0 / 128.0]);
    }

    #[test]
    fn bad_files_are_errors_not_panics() {
        assert!(decode(b"RIFF").is_err());
        assert!(decode(b"RIFF\0\0\0\0WAVE").is_err());
        let good = encode(8000, 1, &tone(10), WavFormat::I16);
        for cut in 0..good.len() {
            let _ = decode(&good[..cut]);
        }
        let mut bad = good.clone();
        bad[20] = 0x55;
        assert!(decode(&bad).is_err());
    }
}
