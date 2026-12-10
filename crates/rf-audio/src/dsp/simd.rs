//! Mixing kernels in SIMD, picked once at run time.
//!
//! [`kernels`] gives the table for the best instruction set this CPU has:
//! AVX2 (8 lanes) or SSE2 (4 lanes) on x86, NEON (4 lanes) on ARM, else
//! plain code. All of them do the same operations in the same order for
//! each sample (a multiply, then an add; no fused multiply-add), so the
//! element-wise kernels give bit-identical results on every level. Only
//! [`Kernels::sum_sq`] adds in another order per level (for meters only).
//!
//! The kernels work on the shorter of their slices.

use std::sync::OnceLock;

/// An instruction set level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    Scalar,
    Sse2,
    Avx2,
    Neon,
}

/// Mixing kernels for one level. Function pointers: one indirect call per
/// buffer, never per sample.
#[derive(Clone, Copy, Debug)]
pub struct Kernels {
    pub level: Level,
    /// `dst[i] += src[i]`
    pub add: fn(&mut [f32], &[f32]),
    /// `dst[i] += src[i] * g`
    pub add_scaled: fn(&mut [f32], &[f32], f32),
    /// `dst[i] += src[i] * g[i]`
    pub add_mul: fn(&mut [f32], &[f32], &[f32]),
    /// `dst[i] *= g`
    pub scale: fn(&mut [f32], f32),
    /// `dst[i] *= g[i]`
    pub mul: fn(&mut [f32], &[f32]),
    /// `dst[i] = src[i] * g`
    pub copy_scaled: fn(&mut [f32], &[f32], f32),
    /// `dst[i] = src[i] * g[i]`
    pub copy_mul: fn(&mut [f32], &[f32], &[f32]),
    /// The largest `|x|`.
    pub peak: fn(&[f32]) -> f32,
    /// The sum of `x * x`.
    pub sum_sq: fn(&[f32]) -> f32,
}

/// The best kernels for this CPU (detected once).
pub fn kernels() -> &'static Kernels {
    static BEST: OnceLock<&'static Kernels> = OnceLock::new();
    BEST.get_or_init(|| {
        let order = [Level::Avx2, Level::Sse2, Level::Neon, Level::Scalar];
        order.into_iter().find_map(kernels_for).unwrap_or(&SCALAR)
    })
}

/// The kernels of one level, when this CPU has it.
pub fn kernels_for(level: Level) -> Option<&'static Kernels> {
    match level {
        Level::Scalar => Some(&SCALAR),
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        Level::Avx2 if std::arch::is_x86_feature_detected!("avx2") => Some(&x86::AVX2),
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        Level::Sse2 if std::arch::is_x86_feature_detected!("sse2") => Some(&x86::SSE2),
        #[cfg(target_arch = "aarch64")]
        Level::Neon => Some(&arm::NEON),
        _ => None,
    }
}

/// Every level this CPU has (for tests and benchmarks).
pub fn levels() -> Vec<Level> {
    [Level::Scalar, Level::Sse2, Level::Avx2, Level::Neon].into_iter().filter(|l| kernels_for(*l).is_some()).collect()
}

static SCALAR: Kernels = Kernels {
    level: Level::Scalar,
    add: scalar::add,
    add_scaled: scalar::add_scaled,
    add_mul: scalar::add_mul,
    scale: scalar::scale,
    mul: scalar::mul,
    copy_scaled: scalar::copy_scaled,
    copy_mul: scalar::copy_mul,
    peak: scalar::peak,
    sum_sq: scalar::sum_sq,
};

mod scalar {
    pub fn add(d: &mut [f32], s: &[f32]) {
        for (d, s) in d.iter_mut().zip(s) {
            *d += *s;
        }
    }
    pub fn add_scaled(d: &mut [f32], s: &[f32], g: f32) {
        for (d, s) in d.iter_mut().zip(s) {
            *d += *s * g;
        }
    }
    pub fn add_mul(d: &mut [f32], s: &[f32], g: &[f32]) {
        for ((d, s), g) in d.iter_mut().zip(s).zip(g) {
            *d += *s * *g;
        }
    }
    pub fn scale(d: &mut [f32], g: f32) {
        for d in d.iter_mut() {
            *d *= g;
        }
    }
    pub fn mul(d: &mut [f32], g: &[f32]) {
        for (d, g) in d.iter_mut().zip(g) {
            *d *= *g;
        }
    }
    pub fn copy_scaled(d: &mut [f32], s: &[f32], g: f32) {
        for (d, s) in d.iter_mut().zip(s) {
            *d = *s * g;
        }
    }
    pub fn copy_mul(d: &mut [f32], s: &[f32], g: &[f32]) {
        for ((d, s), g) in d.iter_mut().zip(s).zip(g) {
            *d = *s * *g;
        }
    }
    pub fn peak(s: &[f32]) -> f32 {
        s.iter().fold(0.0f32, |m, x| m.max(x.abs()))
    }
    pub fn sum_sq(s: &[f32]) -> f32 {
        s.iter().map(|x| x * x).sum()
    }
}

/// The SIMD kernels, written once over a few vector operations that each
/// level defines (`W` lanes, `V` a vector, `ld`, `st`, `add`, `mul`,
/// `splat`, `abs`, `max`, `hmax`, `hsum`). `$feat` is the target feature.
// (other CPUs, such as wasm32, have no SIMD level here: plain code only)
#[cfg_attr(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")), allow(unused_macros))]
macro_rules! simd_kernels {
    ($feat:literal) => {
        #[target_feature(enable = $feat)]
        pub unsafe fn add_k(d: &mut [f32], s: &[f32]) {
            let n = d.len().min(s.len());
            let (dp, sp) = (d.as_mut_ptr(), s.as_ptr());
            let mut i = 0;
            // SAFETY (all kernels): i + W <= n, inside both slices.
            while i + W <= n {
                unsafe { st(dp.add(i), add(ld(dp.add(i)), ld(sp.add(i)))) };
                i += W;
            }
            while i < n {
                d[i] += s[i];
                i += 1;
            }
        }

        #[target_feature(enable = $feat)]
        pub unsafe fn add_scaled_k(d: &mut [f32], s: &[f32], g: f32) {
            let n = d.len().min(s.len());
            let (dp, sp) = (d.as_mut_ptr(), s.as_ptr());
            let gv = splat(g);
            let mut i = 0;
            while i + W <= n {
                unsafe { st(dp.add(i), add(ld(dp.add(i)), mul(ld(sp.add(i)), gv))) };
                i += W;
            }
            while i < n {
                d[i] += s[i] * g;
                i += 1;
            }
        }

        #[target_feature(enable = $feat)]
        pub unsafe fn add_mul_k(d: &mut [f32], s: &[f32], g: &[f32]) {
            let n = d.len().min(s.len()).min(g.len());
            let (dp, sp, gp) = (d.as_mut_ptr(), s.as_ptr(), g.as_ptr());
            let mut i = 0;
            while i + W <= n {
                unsafe { st(dp.add(i), add(ld(dp.add(i)), mul(ld(sp.add(i)), ld(gp.add(i))))) };
                i += W;
            }
            while i < n {
                d[i] += s[i] * g[i];
                i += 1;
            }
        }

        #[target_feature(enable = $feat)]
        pub unsafe fn scale_k(d: &mut [f32], g: f32) {
            let n = d.len();
            let dp = d.as_mut_ptr();
            let gv = splat(g);
            let mut i = 0;
            while i + W <= n {
                unsafe { st(dp.add(i), mul(ld(dp.add(i)), gv)) };
                i += W;
            }
            while i < n {
                d[i] *= g;
                i += 1;
            }
        }

        #[target_feature(enable = $feat)]
        pub unsafe fn mul_k(d: &mut [f32], g: &[f32]) {
            let n = d.len().min(g.len());
            let (dp, gp) = (d.as_mut_ptr(), g.as_ptr());
            let mut i = 0;
            while i + W <= n {
                unsafe { st(dp.add(i), mul(ld(dp.add(i)), ld(gp.add(i)))) };
                i += W;
            }
            while i < n {
                d[i] *= g[i];
                i += 1;
            }
        }

        #[target_feature(enable = $feat)]
        pub unsafe fn copy_scaled_k(d: &mut [f32], s: &[f32], g: f32) {
            let n = d.len().min(s.len());
            let (dp, sp) = (d.as_mut_ptr(), s.as_ptr());
            let gv = splat(g);
            let mut i = 0;
            while i + W <= n {
                unsafe { st(dp.add(i), mul(ld(sp.add(i)), gv)) };
                i += W;
            }
            while i < n {
                d[i] = s[i] * g;
                i += 1;
            }
        }

        #[target_feature(enable = $feat)]
        pub unsafe fn copy_mul_k(d: &mut [f32], s: &[f32], g: &[f32]) {
            let n = d.len().min(s.len()).min(g.len());
            let (dp, sp, gp) = (d.as_mut_ptr(), s.as_ptr(), g.as_ptr());
            let mut i = 0;
            while i + W <= n {
                unsafe { st(dp.add(i), mul(ld(sp.add(i)), ld(gp.add(i)))) };
                i += W;
            }
            while i < n {
                d[i] = s[i] * g[i];
                i += 1;
            }
        }

        #[target_feature(enable = $feat)]
        pub unsafe fn peak_k(s: &[f32]) -> f32 {
            let n = s.len();
            let sp = s.as_ptr();
            let mut m = splat(0.0);
            let mut i = 0;
            while i + W <= n {
                m = max(m, abs(unsafe { ld(sp.add(i)) }));
                i += W;
            }
            let mut r = hmax(m);
            while i < n {
                r = r.max(s[i].abs());
                i += 1;
            }
            r
        }

        #[target_feature(enable = $feat)]
        pub unsafe fn sum_sq_k(s: &[f32]) -> f32 {
            let n = s.len();
            let sp = s.as_ptr();
            let mut acc = splat(0.0);
            let mut i = 0;
            while i + W <= n {
                let v = unsafe { ld(sp.add(i)) };
                acc = add(acc, mul(v, v));
                i += W;
            }
            let mut r = hsum(acc);
            while i < n {
                r += s[i] * s[i];
                i += 1;
            }
            r
        }
    };
}

/// Safe entry points for a table: they call the kernels of the module the
/// macro ran in. A table is only handed out when the CPU has its level.
#[cfg_attr(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")), allow(unused_macros))]
macro_rules! simd_table {
    ($name:ident, $level:expr) => {
        pub static $name: Kernels = Kernels {
            level: $level,
            // SAFETY (all entries): the table is only given out by
            // `kernels_for` after the CPU said it has this feature.
            add: |d, s| unsafe { add_k(d, s) },
            add_scaled: |d, s, g| unsafe { add_scaled_k(d, s, g) },
            add_mul: |d, s, g| unsafe { add_mul_k(d, s, g) },
            scale: |d, g| unsafe { scale_k(d, g) },
            mul: |d, g| unsafe { mul_k(d, g) },
            copy_scaled: |d, s, g| unsafe { copy_scaled_k(d, s, g) },
            copy_mul: |d, s, g| unsafe { copy_mul_k(d, s, g) },
            peak: |s| unsafe { peak_k(s) },
            sum_sq: |s| unsafe { sum_sq_k(s) },
        };
    };
}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
mod x86 {
    use super::{Kernels, Level};

    pub mod sse2 {
        use super::{Kernels, Level};
        #[cfg(target_arch = "x86")]
        use std::arch::x86::*;
        #[cfg(target_arch = "x86_64")]
        use std::arch::x86_64::*;

        const W: usize = 4;
        #[inline]
        #[target_feature(enable = "sse2")]
        unsafe fn ld(p: *const f32) -> __m128 {
            unsafe { _mm_loadu_ps(p) }
        }
        #[inline]
        #[target_feature(enable = "sse2")]
        unsafe fn st(p: *mut f32, v: __m128) {
            unsafe { _mm_storeu_ps(p, v) }
        }
        #[inline]
        #[target_feature(enable = "sse2")]
        fn add(a: __m128, b: __m128) -> __m128 {
            _mm_add_ps(a, b)
        }
        #[inline]
        #[target_feature(enable = "sse2")]
        fn mul(a: __m128, b: __m128) -> __m128 {
            _mm_mul_ps(a, b)
        }
        #[inline]
        #[target_feature(enable = "sse2")]
        fn splat(x: f32) -> __m128 {
            _mm_set1_ps(x)
        }
        #[inline]
        #[target_feature(enable = "sse2")]
        fn abs(a: __m128) -> __m128 {
            _mm_and_ps(a, _mm_castsi128_ps(_mm_set1_epi32(0x7fff_ffff)))
        }
        #[inline]
        #[target_feature(enable = "sse2")]
        fn max(a: __m128, b: __m128) -> __m128 {
            _mm_max_ps(a, b)
        }
        #[inline]
        #[target_feature(enable = "sse2")]
        fn lanes(a: __m128) -> [f32; 4] {
            let mut out = [0.0f32; 4];
            // SAFETY: `out` has room for 4 floats.
            unsafe { _mm_storeu_ps(out.as_mut_ptr(), a) };
            out
        }
        #[inline]
        #[target_feature(enable = "sse2")]
        fn hmax(a: __m128) -> f32 {
            lanes(a).into_iter().fold(0.0, f32::max)
        }
        #[inline]
        #[target_feature(enable = "sse2")]
        fn hsum(a: __m128) -> f32 {
            let l = lanes(a);
            (l[0] + l[1]) + (l[2] + l[3])
        }

        simd_kernels!("sse2");
        simd_table!(TABLE, Level::Sse2);
    }

    pub mod avx2 {
        use super::{Kernels, Level};
        #[cfg(target_arch = "x86")]
        use std::arch::x86::*;
        #[cfg(target_arch = "x86_64")]
        use std::arch::x86_64::*;

        const W: usize = 8;
        #[inline]
        #[target_feature(enable = "avx2")]
        unsafe fn ld(p: *const f32) -> __m256 {
            unsafe { _mm256_loadu_ps(p) }
        }
        #[inline]
        #[target_feature(enable = "avx2")]
        unsafe fn st(p: *mut f32, v: __m256) {
            unsafe { _mm256_storeu_ps(p, v) }
        }
        #[inline]
        #[target_feature(enable = "avx2")]
        fn add(a: __m256, b: __m256) -> __m256 {
            _mm256_add_ps(a, b)
        }
        #[inline]
        #[target_feature(enable = "avx2")]
        fn mul(a: __m256, b: __m256) -> __m256 {
            _mm256_mul_ps(a, b)
        }
        #[inline]
        #[target_feature(enable = "avx2")]
        fn splat(x: f32) -> __m256 {
            _mm256_set1_ps(x)
        }
        #[inline]
        #[target_feature(enable = "avx2")]
        fn abs(a: __m256) -> __m256 {
            _mm256_and_ps(a, _mm256_castsi256_ps(_mm256_set1_epi32(0x7fff_ffff)))
        }
        #[inline]
        #[target_feature(enable = "avx2")]
        fn max(a: __m256, b: __m256) -> __m256 {
            _mm256_max_ps(a, b)
        }
        #[inline]
        #[target_feature(enable = "avx2")]
        fn lanes(a: __m256) -> [f32; 8] {
            let mut out = [0.0f32; 8];
            // SAFETY: `out` has room for 8 floats.
            unsafe { _mm256_storeu_ps(out.as_mut_ptr(), a) };
            out
        }
        #[inline]
        #[target_feature(enable = "avx2")]
        fn hmax(a: __m256) -> f32 {
            lanes(a).into_iter().fold(0.0, f32::max)
        }
        #[inline]
        #[target_feature(enable = "avx2")]
        fn hsum(a: __m256) -> f32 {
            let l = lanes(a);
            ((l[0] + l[1]) + (l[2] + l[3])) + ((l[4] + l[5]) + (l[6] + l[7]))
        }

        simd_kernels!("avx2");
        simd_table!(TABLE, Level::Avx2);
    }

    pub use avx2::TABLE as AVX2;
    pub use sse2::TABLE as SSE2;
    #[allow(dead_code)]
    fn _types(_: Kernels, _: Level) {}
}

#[cfg(target_arch = "aarch64")]
mod arm {
    use super::{Kernels, Level};
    use std::arch::aarch64::*;

    const W: usize = 4;
    #[inline]
    #[target_feature(enable = "neon")]
    unsafe fn ld(p: *const f32) -> float32x4_t {
        unsafe { vld1q_f32(p) }
    }
    #[inline]
    #[target_feature(enable = "neon")]
    unsafe fn st(p: *mut f32, v: float32x4_t) {
        unsafe { vst1q_f32(p, v) }
    }
    #[inline]
    #[target_feature(enable = "neon")]
    fn add(a: float32x4_t, b: float32x4_t) -> float32x4_t {
        vaddq_f32(a, b)
    }
    #[inline]
    #[target_feature(enable = "neon")]
    fn mul(a: float32x4_t, b: float32x4_t) -> float32x4_t {
        vmulq_f32(a, b)
    }
    #[inline]
    #[target_feature(enable = "neon")]
    fn splat(x: f32) -> float32x4_t {
        vdupq_n_f32(x)
    }
    #[inline]
    #[target_feature(enable = "neon")]
    fn abs(a: float32x4_t) -> float32x4_t {
        vabsq_f32(a)
    }
    #[inline]
    #[target_feature(enable = "neon")]
    fn max(a: float32x4_t, b: float32x4_t) -> float32x4_t {
        vmaxq_f32(a, b)
    }
    #[inline]
    #[target_feature(enable = "neon")]
    fn hmax(a: float32x4_t) -> f32 {
        vmaxvq_f32(a)
    }
    #[inline]
    #[target_feature(enable = "neon")]
    fn hsum(a: float32x4_t) -> f32 {
        let l = [vgetq_lane_f32::<0>(a), vgetq_lane_f32::<1>(a), vgetq_lane_f32::<2>(a), vgetq_lane_f32::<3>(a)];
        (l[0] + l[1]) + (l[2] + l[3])
    }

    simd_kernels!("neon");
    simd_table!(NEON, Level::Neon);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(n: usize, seed: u32) -> Vec<f32> {
        let mut x = seed.max(1);
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32) * 2.0 - 1.0
            })
            .collect()
    }

    /// Every level gives the same bits as plain code, for lengths that end
    /// inside a vector too.
    #[test]
    fn levels_match_scalar_bit_for_bit() {
        let s = &SCALAR;
        for k in levels().into_iter().filter_map(kernels_for) {
            for n in [0, 1, 3, 4, 7, 8, 9, 31, 64, 129] {
                let a = signal(n, 1 + n as u32);
                let b = signal(n, 99 + n as u32);
                let g = signal(n, 7 + n as u32);
                let run = |k: &Kernels| {
                    let mut out = Vec::new();
                    let mut d = a.clone();
                    (k.add)(&mut d, &b);
                    out.extend(&d);
                    (k.add_scaled)(&mut d, &b, 0.3);
                    out.extend(&d);
                    (k.add_mul)(&mut d, &b, &g);
                    out.extend(&d);
                    (k.scale)(&mut d, -1.7);
                    out.extend(&d);
                    (k.mul)(&mut d, &g);
                    out.extend(&d);
                    (k.copy_scaled)(&mut d, &b, 0.5);
                    out.extend(&d);
                    (k.copy_mul)(&mut d, &a, &g);
                    out.extend(&d);
                    out.push((k.peak)(&d));
                    out.iter().map(|x| x.to_bits()).collect::<Vec<u32>>()
                };
                assert_eq!(run(k), run(s), "{:?}, n = {n}", k.level);
                let close = ((k.sum_sq)(&a) - (s.sum_sq)(&a)).abs() <= 1e-4 * (1.0 + (s.sum_sq)(&a));
                assert!(close, "{:?} sum_sq", k.level);
            }
        }
    }

    #[test]
    fn the_best_level_is_found() {
        let k = kernels();
        if cfg!(target_arch = "x86_64") {
            assert!(matches!(k.level, Level::Avx2 | Level::Sse2));
        }
        if cfg!(target_arch = "aarch64") {
            assert_eq!(k.level, Level::Neon);
        }
        assert_eq!((k.peak)(&[0.1, -0.9, 0.5]), 0.9);
    }
}
