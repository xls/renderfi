//! The inverse DCT: the AAN (Arai, Agui, Nakajima) algorithm in f32, as in
//! libjpeg's `jidctflt.c`. The scale factors of the algorithm are folded
//! into the quantization table ([`scaled_quant`]).
//!
//! The algorithm is written once, over [`Lanes`] (8 f32 values: one row of
//! a block). The scalar path uses `[f32; 8]`; the SIMD path (`simd.rs`)
//! uses vector registers. Both do the same f32 operations in the same
//! order (no fused multiply-add), so their output is the same, bit for bit.
//! It cannot overflow: f32 holds any product of an i16 and a u16.

use super::Sample;

/// Eight f32 values, one row of a block.
pub(super) trait Lanes: Copy {
    fn add(self, o: Self) -> Self;
    fn sub(self, o: Self) -> Self;
    fn mul(self, k: f32) -> Self;
    /// Swap rows and columns of an 8 x 8 matrix.
    fn transpose(m: [Self; 8]) -> [Self; 8];
}

impl Lanes for [f32; 8] {
    #[inline(always)]
    fn add(self, o: Self) -> Self {
        std::array::from_fn(|i| self[i] + o[i])
    }
    #[inline(always)]
    fn sub(self, o: Self) -> Self {
        std::array::from_fn(|i| self[i] - o[i])
    }
    #[inline(always)]
    fn mul(self, k: f32) -> Self {
        std::array::from_fn(|i| self[i] * k)
    }
    #[inline(always)]
    fn transpose(m: [Self; 8]) -> [Self; 8] {
        std::array::from_fn(|r| std::array::from_fn(|c| m[c][r]))
    }
}

/// One 8-point inverse DCT on 8 lanes at once.
#[inline(always)]
fn idct_1d<L: Lanes>(x: [L; 8]) -> [L; 8] {
    const SQRT2: f32 = std::f32::consts::SQRT_2;
    // even part
    let t10 = x[0].add(x[4]);
    let t11 = x[0].sub(x[4]);
    let t13 = x[2].add(x[6]);
    let t12 = x[2].sub(x[6]).mul(SQRT2).sub(t13);
    let e0 = t10.add(t13);
    let e3 = t10.sub(t13);
    let e1 = t11.add(t12);
    let e2 = t11.sub(t12);
    // odd part
    let z13 = x[5].add(x[3]);
    let z10 = x[5].sub(x[3]);
    let z11 = x[1].add(x[7]);
    let z12 = x[1].sub(x[7]);
    let o7 = z11.add(z13);
    let o11 = z11.sub(z13).mul(SQRT2);
    let z5 = z10.add(z12).mul(1.847_759);
    let o10 = z5.sub(z12.mul(1.082_392_2));
    let o12 = z5.sub(z10.mul(2.613_126));
    let o6 = o12.sub(o7);
    let o5 = o11.sub(o6);
    let o4 = o10.sub(o5);
    [e0.add(o7), e1.add(o6), e2.add(o5), e3.add(o4), e3.sub(o4), e2.sub(o5), e1.sub(o6), e0.sub(o7)]
}

/// The 2D inverse DCT. `rows[v]` holds the dequantized coefficients of
/// row `v` (lane `u`); the result holds output row `y` (lane `x`).
#[inline(always)]
pub(super) fn idct<L: Lanes>(rows: [L; 8]) -> [L; 8] {
    L::transpose(idct_1d(L::transpose(idct_1d(rows))))
}

/// The quantization table with the AAN scale factors and the final 1/8
/// folded in.
pub(super) fn scaled_quant(q: &[u16; 64]) -> [f32; 64] {
    let s = |k: usize| if k == 0 { 1.0 } else { (k as f64 * std::f64::consts::PI / 16.0).cos() * std::f64::consts::SQRT_2 };
    std::array::from_fn(|i| (q[i] as f64 * s(i / 8) * s(i % 8) / 8.0) as f32)
}

/// Inverse DCT of one block (natural order, quantized) into 8 rows of
/// `out`, `stride` apart. The reference path, used when no SIMD path fits.
pub(super) fn block<S: Sample>(blk: &[i16; 64], q: &[f32; 64], out: &mut [S], stride: usize) {
    if out.len() < 7 * stride + 8 {
        return;
    }
    if blk[1..].iter().all(|&c| c == 0) {
        // DC only: every output is the DC value (the full transform gives
        // exactly the same, it only adds zeros).
        let v = S::from_f32(blk[0] as f32 * q[0]);
        for y in 0..8 {
            out[y * stride..y * stride + 8].fill(v);
        }
        return;
    }
    let rows: [[f32; 8]; 8] = std::array::from_fn(|v| std::array::from_fn(|u| blk[v * 8 + u] as f32 * q[v * 8 + u]));
    let res = idct(rows);
    for (y, r) in res.iter().enumerate() {
        for (o, &v) in out[y * stride..y * stride + 8].iter_mut().zip(r) {
            *o = S::from_f32(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The inverse DCT straight from its definition, in f64.
    fn reference(f: &[f64; 64]) -> [f64; 64] {
        let c = |u: usize| if u == 0 { std::f64::consts::FRAC_1_SQRT_2 } else { 1.0 };
        let pi = std::f64::consts::PI;
        std::array::from_fn(|i| {
            let (y, x) = (i / 8, i % 8);
            let mut s = 0.0;
            for v in 0..8 {
                for u in 0..8 {
                    s += c(u) * c(v) * f[v * 8 + u] * ((2 * x + 1) as f64 * u as f64 * pi / 16.0).cos() * ((2 * y + 1) as f64 * v as f64 * pi / 16.0).cos();
                }
            }
            s / 4.0
        })
    }

    #[test]
    fn aan_matches_the_definition() {
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as i64
        };
        let q = [1u16; 64];
        let qs = scaled_quant(&q);
        for _ in 0..200 {
            let blk: [i16; 64] = std::array::from_fn(|_| (rnd() % 512 - 256) as i16);
            let f: [f64; 64] = std::array::from_fn(|i| blk[i] as f64);
            let want = reference(&f);
            let rows: [[f32; 8]; 8] = std::array::from_fn(|v| std::array::from_fn(|u| blk[v * 8 + u] as f32 * qs[v * 8 + u]));
            let got = idct(rows);
            for i in 0..64 {
                assert!((got[i / 8][i % 8] as f64 - want[i]).abs() < 0.01, "{i}: {} vs {}", got[i / 8][i % 8], want[i]);
            }
        }
    }
}
