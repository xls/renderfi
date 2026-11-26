//! SIMD versions of the hot loops. This is the only module with `unsafe`:
//! it calls `std::arch` intrinsics, after checking at run time that the
//! CPU has the instructions. The tests compare every path with the scalar
//! reference, bit for bit.

use super::IdctFn;

/// The AVX2 inverse DCT for 8-bit samples, when the CPU has AVX2.
pub(super) fn idct_u8() -> Option<IdctFn<u8>> {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        return Some(x86::idct_u8);
    }
    None
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    #![allow(unsafe_code)]
    use super::super::idct::{self, Lanes};
    use std::arch::x86_64::*;

    /// Eight f32 lanes in an AVX register. Values of this type are only
    /// made inside `idct_u8_avx2`, which runs only on CPUs with AVX2.
    #[derive(Clone, Copy)]
    struct V(__m256);

    impl Lanes for V {
        #[inline(always)]
        fn add(self, o: V) -> V {
            // SAFETY: see the type: the CPU has AVX.
            V(unsafe { _mm256_add_ps(self.0, o.0) })
        }
        #[inline(always)]
        fn sub(self, o: V) -> V {
            // SAFETY: as above.
            V(unsafe { _mm256_sub_ps(self.0, o.0) })
        }
        #[inline(always)]
        fn mul(self, k: f32) -> V {
            // SAFETY: as above.
            V(unsafe { _mm256_mul_ps(self.0, _mm256_set1_ps(k)) })
        }
        #[inline(always)]
        fn transpose(m: [V; 8]) -> [V; 8] {
            // SAFETY: as above.
            unsafe {
                let t0 = _mm256_unpacklo_ps(m[0].0, m[1].0);
                let t1 = _mm256_unpackhi_ps(m[0].0, m[1].0);
                let t2 = _mm256_unpacklo_ps(m[2].0, m[3].0);
                let t3 = _mm256_unpackhi_ps(m[2].0, m[3].0);
                let t4 = _mm256_unpacklo_ps(m[4].0, m[5].0);
                let t5 = _mm256_unpackhi_ps(m[4].0, m[5].0);
                let t6 = _mm256_unpacklo_ps(m[6].0, m[7].0);
                let t7 = _mm256_unpackhi_ps(m[6].0, m[7].0);
                let u0 = _mm256_shuffle_ps::<0x44>(t0, t2);
                let u1 = _mm256_shuffle_ps::<0xEE>(t0, t2);
                let u2 = _mm256_shuffle_ps::<0x44>(t1, t3);
                let u3 = _mm256_shuffle_ps::<0xEE>(t1, t3);
                let u4 = _mm256_shuffle_ps::<0x44>(t4, t6);
                let u5 = _mm256_shuffle_ps::<0xEE>(t4, t6);
                let u6 = _mm256_shuffle_ps::<0x44>(t5, t7);
                let u7 = _mm256_shuffle_ps::<0xEE>(t5, t7);
                [
                    V(_mm256_permute2f128_ps::<0x20>(u0, u4)),
                    V(_mm256_permute2f128_ps::<0x20>(u1, u5)),
                    V(_mm256_permute2f128_ps::<0x20>(u2, u6)),
                    V(_mm256_permute2f128_ps::<0x20>(u3, u7)),
                    V(_mm256_permute2f128_ps::<0x31>(u0, u4)),
                    V(_mm256_permute2f128_ps::<0x31>(u1, u5)),
                    V(_mm256_permute2f128_ps::<0x31>(u2, u6)),
                    V(_mm256_permute2f128_ps::<0x31>(u3, u7)),
                ]
            }
        }
    }

    pub(super) fn idct_u8(blk: &[i16; 64], q: &[f32; 64], out: &mut [u8], stride: usize) {
        if out.len() < 7 * stride + 8 {
            return;
        }
        // SAFETY: this function is only handed out after AVX2 was detected,
        // and `out` holds 8 rows of 8 bytes `stride` apart (checked above).
        unsafe { idct_u8_avx2(blk, q, out, stride) }
    }

    #[target_feature(enable = "avx2")]
    unsafe fn idct_u8_avx2(blk: &[i16; 64], q: &[f32; 64], out: &mut [u8], stride: usize) {
        let p = blk.as_ptr();
        let o = out.as_mut_ptr();
        // SAFETY: 64 coefficients and 64 quantization values are read; the
        // 8 rows written lie in `out` (checked by the caller).
        unsafe {
            let raw: [__m128i; 8] = std::array::from_fn(|i| _mm_loadu_si128(p.add(i * 8) as *const __m128i));
            // DC only: every output is the DC value, as in the scalar path
            let mut ac = _mm_insert_epi16::<0>(raw[0], 0);
            for r in &raw[1..] {
                ac = _mm_or_si128(ac, *r);
            }
            let res = if _mm_testz_si128(ac, ac) == 1 {
                let v = (*p as f32) * q[0];
                [V(_mm256_set1_ps(v)); 8]
            } else {
                let rows: [V; 8] = std::array::from_fn(|i| {
                    let c = _mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(raw[i]));
                    V(_mm256_mul_ps(c, _mm256_loadu_ps(q.as_ptr().add(i * 8))))
                });
                idct::idct(rows)
            };
            // level shift, round, clamp (in f32, like the scalar path), then pack
            let (bias, hi) = (_mm256_set1_ps(128.5), _mm256_set1_ps(255.0));
            let ints: [__m256i; 8] = std::array::from_fn(|i| {
                let v = _mm256_min_ps(_mm256_max_ps(_mm256_add_ps(res[i].0, bias), _mm256_setzero_ps()), hi);
                _mm256_cvttps_epi32(v)
            });
            let order = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
            for h in 0..2 {
                let a = _mm256_packs_epi32(ints[4 * h], ints[4 * h + 1]);
                let b = _mm256_packs_epi32(ints[4 * h + 2], ints[4 * h + 3]);
                // bytes: rows 4h..4h+3, 8 each, after the reorder
                let bytes = _mm256_permutevar8x32_epi32(_mm256_packus_epi16(a, b), order);
                let lo = _mm256_castsi256_si128(bytes);
                let hi = _mm256_extracti128_si256::<1>(bytes);
                let y = 4 * h;
                _mm_storel_epi64(o.add(y * stride) as *mut __m128i, lo);
                _mm_storel_epi64(o.add((y + 1) * stride) as *mut __m128i, _mm_unpackhi_epi64(lo, lo));
                _mm_storel_epi64(o.add((y + 2) * stride) as *mut __m128i, hi);
                _mm_storel_epi64(o.add((y + 3) * stride) as *mut __m128i, _mm_unpackhi_epi64(hi, hi));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::idct;

    /// Random blocks, sparse blocks and hostile ones (extreme values).
    fn blocks() -> Vec<([i16; 64], [u16; 64])> {
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut out = Vec::new();
        for i in 0..3000 {
            let kind = i % 6;
            let blk: [i16; 64] = std::array::from_fn(|j| match kind {
                0 => (rnd() % 200) as i16 - 100,
                1 => rnd() as i16,
                2 => [i16::MIN, i16::MAX, 0, -1][(rnd() % 4) as usize],
                3 if j == 0 => rnd() as i16,
                3 => 0,
                4 if rnd() % 8 == 0 => (rnd() % 64) as i16 - 32,
                _ => 0,
            });
            let q: [u16; 64] = std::array::from_fn(|_| match kind {
                1 | 2 => [1, 255, 65535, rnd() as u16][(rnd() % 4) as usize],
                _ => (rnd() % 60 + 1) as u16,
            });
            out.push((blk, q));
        }
        out
    }

    #[test]
    fn simd_idct_matches_scalar_bit_for_bit() {
        let Some(fast) = super::idct_u8() else { return };
        for (blk, q) in blocks() {
            let qs = idct::scaled_quant(&q);
            let (mut a, mut b) = ([7u8; 8 * 11], [7u8; 8 * 11]);
            idct::block::<u8>(&blk, &qs, &mut a, 11);
            fast(&blk, &qs, &mut b, 11);
            assert_eq!(a, b, "{blk:?} {q:?}");
        }
    }
}
