//! Sample format conversion between the callbacks' `f32` and what devices
//! take. All of it is safe on the audio thread: no allocation.
//!
//! `f32` to integer clips to [-1, 1] and rounds to the nearest step. No
//! dither yet (a later step: TPDF dither for 16-bit output).

use super::SampleFormat;

/// Writes `src` (interleaved f32) into `dst` in `format`, little endian.
/// `dst` must hold `src.len() * format.bytes()` bytes; extra bytes are left.
pub fn from_f32(src: &[f32], format: SampleFormat, dst: &mut [u8]) {
    let n = src.len();
    match format {
        SampleFormat::F32 => {
            for (d, s) in dst[..n * 4].as_chunks_mut::<4>().0.iter_mut().zip(src) {
                d.copy_from_slice(&s.to_le_bytes());
            }
        }
        SampleFormat::I16 => {
            for (d, s) in dst[..n * 2].as_chunks_mut::<2>().0.iter_mut().zip(src) {
                d.copy_from_slice(&to_i16(*s).to_le_bytes());
            }
        }
        SampleFormat::I24 => {
            for (d, s) in dst[..n * 3].as_chunks_mut::<3>().0.iter_mut().zip(src) {
                let v = to_i24(*s).to_le_bytes();
                d.copy_from_slice(&v[..3]);
            }
        }
        SampleFormat::I24In32 => {
            for (d, s) in dst[..n * 4].as_chunks_mut::<4>().0.iter_mut().zip(src) {
                d.copy_from_slice(&(to_i24(*s) << 8).to_le_bytes());
            }
        }
        SampleFormat::I32 => {
            for (d, s) in dst[..n * 4].as_chunks_mut::<4>().0.iter_mut().zip(src) {
                d.copy_from_slice(&to_i32(*s).to_le_bytes());
            }
        }
    }
}

/// Reads `src` (little endian, `format`) into `dst` as f32 in [-1, 1).
/// Reads `dst.len()` samples.
pub fn to_f32(src: &[u8], format: SampleFormat, dst: &mut [f32]) {
    let n = dst.len();
    match format {
        SampleFormat::F32 => {
            for (d, s) in dst.iter_mut().zip(src[..n * 4].as_chunks::<4>().0.iter()) {
                *d = f32::from_le_bytes([s[0], s[1], s[2], s[3]]);
            }
        }
        SampleFormat::I16 => {
            for (d, s) in dst.iter_mut().zip(src[..n * 2].as_chunks::<2>().0.iter()) {
                *d = i16::from_le_bytes([s[0], s[1]]) as f32 * (1.0 / 32768.0);
            }
        }
        SampleFormat::I24 => {
            for (d, s) in dst.iter_mut().zip(src[..n * 3].as_chunks::<3>().0.iter()) {
                let v = i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8;
                *d = v as f32 * (1.0 / 8_388_608.0);
            }
        }
        SampleFormat::I24In32 | SampleFormat::I32 => {
            for (d, s) in dst.iter_mut().zip(src[..n * 4].as_chunks::<4>().0.iter()) {
                *d = i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 * (1.0 / 2_147_483_648.0);
            }
        }
    }
}

/// One f32 sample as a 16-bit integer.
#[inline]
pub fn to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// One f32 sample as a 24-bit integer (in the low 24 bits of an i32).
#[inline]
pub fn to_i24(s: f32) -> i32 {
    (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32
}

/// One f32 sample as a 32-bit integer.
#[inline]
pub fn to_i32(s: f32) -> i32 {
    // f32 cannot hold 2^31 - 1; f64 keeps the full range exact.
    (s.clamp(-1.0, 1.0) as f64 * 2_147_483_647.0).round() as i32
}

/// Copies `src` with `from` channels per frame into `dst` with `to`
/// channels per frame: channels past the end are zero, a mono destination
/// gets the mean of the first two, a mono source goes to the first two.
pub fn remap_channels(src: &[f32], from: usize, dst: &mut [f32], to: usize) {
    let frames = (src.len() / from.max(1)).min(dst.len() / to.max(1));
    if from == to {
        dst[..frames * to].copy_from_slice(&src[..frames * to]);
        return;
    }
    for f in 0..frames {
        let s = &src[f * from..f * from + from];
        let d = &mut dst[f * to..f * to + to];
        if to == 1 {
            d[0] = if from >= 2 { 0.5 * (s[0] + s[1]) } else { s[0] };
        } else if from == 1 {
            d[0] = s[0];
            d[1] = s[0];
            d[2..].fill(0.0);
        } else {
            let n = from.min(to);
            d[..n].copy_from_slice(&s[..n]);
            d[n..].fill(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_round_trips() {
        let src = [0.0f32, 0.5, -0.5, 1.0, -1.0, 2.0, -2.0, 0.25];
        for format in [SampleFormat::I16, SampleFormat::I24, SampleFormat::I24In32, SampleFormat::I32, SampleFormat::F32] {
            let mut bytes = vec![0u8; src.len() * format.bytes()];
            from_f32(&src, format, &mut bytes);
            let mut back = [0f32; 8];
            to_f32(&bytes, format, &mut back);
            for (a, b) in src.iter().zip(back) {
                let want = if format == SampleFormat::F32 { *a } else { a.clamp(-1.0, 1.0) };
                assert!((want - b).abs() < 1e-4, "{format:?}: {a} came back as {b}");
            }
        }
        assert_eq!(to_i16(1.0), 32767);
        assert_eq!(to_i16(-1.0), -32767);
        assert_eq!(to_i24(0.5), 4_194_304);
        assert_eq!(to_i32(1.0), i32::MAX);
    }

    #[test]
    fn channel_maps() {
        let stereo = [1.0, 3.0, 5.0, 7.0];
        let mut mono = [0.0; 2];
        remap_channels(&stereo, 2, &mut mono, 1);
        assert_eq!(mono, [2.0, 6.0]);
        let mut four = [9.0; 8];
        remap_channels(&stereo, 2, &mut four, 4);
        assert_eq!(four, [1.0, 3.0, 0.0, 0.0, 5.0, 7.0, 0.0, 0.0]);
        let mut st = [0.0; 4];
        remap_channels(&mono, 1, &mut st, 2);
        assert_eq!(st, [2.0, 2.0, 6.0, 6.0]);
    }
}
