//! Ed25519 signatures (RFC 8032), written here because the workspace uses
//! no outside crates. Used to sign and check asset bundles (`sign.rs`).
//!
//! - Numbers modulo 2^255 - 19 are five 51-bit limbs; points are in
//!   extended coordinates (X : Y : Z : T) with the complete addition law.
//! - Everything that touches a secret (making a public key, signing) runs
//!   the same steps for every key: no branch and no table index depends
//!   on secret bits. Checking a signature uses only public values.
//! - Checking is strict: the point encodings must be canonical and S must
//!   be below the group order.

use crate::sha512::sha512;
use std::sync::OnceLock;

// ---- the field: integers modulo p = 2^255 - 19 -----------------------------------

const MASK: u64 = (1 << 51) - 1;

/// A number modulo p. Limbs stay below 2^52 between operations.
#[derive(Clone, Copy)]
struct Fe([u64; 5]);

const ZERO: Fe = Fe([0; 5]);
const ONE: Fe = Fe([1, 0, 0, 0, 0]);

impl Fe {
    fn from_bytes(b: &[u8; 32]) -> Fe {
        let w = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().expect("8 bytes"));
        // bit 255 is not part of the number
        Fe([w(0) & MASK, (w(6) >> 3) & MASK, (w(12) >> 6) & MASK, (w(19) >> 1) & MASK, (w(24) >> 12) & MASK])
    }

    /// Bring the limbs below 2^51 (plus a small rest in limb 0).
    fn carry(self) -> Fe {
        let mut h = self.0;
        for _ in 0..2 {
            let mut c = 0;
            for l in &mut h {
                *l += c;
                c = *l >> 51;
                *l &= MASK;
            }
            h[0] += 19 * c;
        }
        Fe(h)
    }

    /// The one canonical encoding (the number is below p).
    fn to_bytes(self) -> [u8; 32] {
        let mut h = self.carry().0;
        // q = 1 when h >= p: then h + 19 overflows 2^255
        let mut q = (h[0] + 19) >> 51;
        for l in &h[1..] {
            q = (l + q) >> 51;
        }
        h[0] += 19 * q;
        let mut c = 0;
        for l in &mut h {
            *l += c;
            c = *l >> 51;
            *l &= MASK;
        }
        let mut out = [0u8; 32];
        let mut acc: u128 = 0;
        let mut bits = 0;
        let mut i = 0;
        for l in h {
            acc |= (l as u128) << bits;
            bits += 51;
            while bits >= 8 && i < 32 {
                out[i] = acc as u8;
                acc >>= 8;
                bits -= 8;
                i += 1;
            }
        }
        if i < 32 {
            out[i] = acc as u8;
        }
        out
    }

    fn add(self, o: Fe) -> Fe {
        let mut h = self.0;
        for (a, b) in h.iter_mut().zip(o.0) {
            *a += b;
        }
        Fe(h).carry()
    }

    fn sub(self, o: Fe) -> Fe {
        // add 4p first so no limb goes below zero
        const P4: [u64; 5] = [4 * (MASK - 18), 4 * MASK, 4 * MASK, 4 * MASK, 4 * MASK];
        let mut h = self.0;
        for i in 0..5 {
            h[i] = h[i] + P4[i] - o.0[i];
        }
        Fe(h).carry()
    }

    fn neg(self) -> Fe {
        ZERO.sub(self)
    }

    fn mul(self, o: Fe) -> Fe {
        let a = self.0.map(u128::from);
        let b = o.0.map(u128::from);
        let b19 = o.0.map(|x| u128::from(x) * 19);
        let c = [
            a[0] * b[0] + a[1] * b19[4] + a[2] * b19[3] + a[3] * b19[2] + a[4] * b19[1],
            a[0] * b[1] + a[1] * b[0] + a[2] * b19[4] + a[3] * b19[3] + a[4] * b19[2],
            a[0] * b[2] + a[1] * b[1] + a[2] * b[0] + a[3] * b19[4] + a[4] * b19[3],
            a[0] * b[3] + a[1] * b[2] + a[2] * b[1] + a[3] * b[0] + a[4] * b19[4],
            a[0] * b[4] + a[1] * b[3] + a[2] * b[2] + a[3] * b[1] + a[4] * b[0],
        ];
        let mut h = [0u64; 5];
        let mut carry: u128 = 0;
        for i in 0..5 {
            let v = c[i] + carry;
            h[i] = (v as u64) & MASK;
            carry = v >> 51;
        }
        // carry < 2^77: fold it in (2^255 = 19 mod p)
        let v = u128::from(h[0]) + carry * 19;
        h[0] = (v as u64) & MASK;
        h[1] += (v >> 51) as u64;
        Fe(h)
    }

    fn square(self) -> Fe {
        self.mul(self)
    }

    /// self^(2^n).
    fn square_n(self, n: u32) -> Fe {
        let mut x = self;
        for _ in 0..n {
            x = x.square();
        }
        x
    }

    /// self^(2^250 - 1) and self^11, the shared start of `invert` and `pow_p58`.
    fn pow_250(self) -> (Fe, Fe) {
        let z2 = self.square();
        let z9 = z2.square_n(2).mul(self);
        let z11 = z9.mul(z2);
        let z_5_0 = z11.square().mul(z9); // 2^5 - 1
        let z_10_0 = z_5_0.square_n(5).mul(z_5_0);
        let z_20_0 = z_10_0.square_n(10).mul(z_10_0);
        let z_40_0 = z_20_0.square_n(20).mul(z_20_0);
        let z_50_0 = z_40_0.square_n(10).mul(z_10_0);
        let z_100_0 = z_50_0.square_n(50).mul(z_50_0);
        let z_200_0 = z_100_0.square_n(100).mul(z_100_0);
        let z_250_0 = z_200_0.square_n(50).mul(z_50_0);
        (z_250_0, z11)
    }

    /// 1 / self (self^(p - 2)); 0 for 0.
    fn invert(self) -> Fe {
        let (z, z11) = self.pow_250();
        z.square_n(5).mul(z11) // 2^255 - 21
    }

    /// self^((p - 5) / 8), for square roots.
    fn pow_p58(self) -> Fe {
        let (z, _) = self.pow_250();
        z.square_n(2).mul(self) // 2^252 - 3
    }

    fn is_zero(self) -> bool {
        self.to_bytes() == [0; 32]
    }

    /// The lowest bit of the canonical value (the "sign" of x).
    fn is_odd(self) -> u8 {
        self.to_bytes()[0] & 1
    }

    /// `b` when `pick` is 1, else `a`, without a branch.
    fn select(a: Fe, b: Fe, pick: u8) -> Fe {
        let m = 0u64.wrapping_sub(u64::from(pick));
        let mut h = a.0;
        for (x, y) in h.iter_mut().zip(b.0) {
            *x ^= m & (*x ^ y);
        }
        Fe(h)
    }
}

/// Curve numbers made once: d, 2d, sqrt(-1) and the base point.
struct Consts {
    d: Fe,
    d2: Fe,
    sqrt_m1: Fe,
    base: Point,
}

fn fe_small(n: u64) -> Fe {
    Fe([n, 0, 0, 0, 0])
}

fn consts() -> &'static Consts {
    static C: OnceLock<Consts> = OnceLock::new();
    C.get_or_init(|| {
        // d = -121665 / 121666
        let d = fe_small(121665).neg().mul(fe_small(121666).invert());
        // sqrt(-1) = 2^((p - 1) / 4) = (2^((p - 5) / 8))^2 * 2
        let sqrt_m1 = fe_small(2).pow_p58().square().mul(fe_small(2));
        // the base point has y = 4/5 and an even x
        let mut by = [0x66u8; 32];
        by[0] = 0x58;
        let base = decompress(&by, d, sqrt_m1).expect("the base point is on the curve");
        Consts { d, d2: d.add(d), sqrt_m1, base }
    })
}

// ---- the curve: -x^2 + y^2 = 1 + d x^2 y^2 --------------------------------------------

/// A point as (X : Y : Z : T) with x = X/Z, y = Y/Z, xy = T/Z.
#[derive(Clone, Copy)]
struct Point {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

const IDENTITY: Point = Point { x: ZERO, y: ONE, z: ONE, t: ZERO };

impl Point {
    /// The complete addition law: right for every pair of points, also
    /// for equal points and the identity.
    fn add(self, o: Point) -> Point {
        let a = self.y.sub(self.x).mul(o.y.sub(o.x));
        let b = self.y.add(self.x).mul(o.y.add(o.x));
        let c = self.t.mul(consts().d2).mul(o.t);
        let d = self.z.add(self.z).mul(o.z);
        let (e, f, g, h) = (b.sub(a), d.sub(c), d.add(c), b.add(a));
        Point { x: e.mul(f), y: g.mul(h), z: f.mul(g), t: e.mul(h) }
    }

    fn double(self) -> Point {
        let a = self.x.square();
        let b = self.y.square();
        let c = self.z.square();
        let c = c.add(c);
        let e = self.x.add(self.y).square().sub(a).sub(b);
        let g = b.sub(a);
        let f = g.sub(c);
        let h = a.add(b).neg();
        Point { x: e.mul(f), y: g.mul(h), z: f.mul(g), t: e.mul(h) }
    }

    fn neg(self) -> Point {
        Point { x: self.x.neg(), y: self.y, z: self.z, t: self.t.neg() }
    }

    fn select(a: Point, b: Point, pick: u8) -> Point {
        Point { x: Fe::select(a.x, b.x, pick), y: Fe::select(a.y, b.y, pick), z: Fe::select(a.z, b.z, pick), t: Fe::select(a.t, b.t, pick) }
    }

    /// `scalar` (little endian) times the point. The same doublings and
    /// additions run for every scalar: each bit only picks which result is kept.
    fn mul(self, scalar: &[u8; 32]) -> Point {
        let mut r = IDENTITY;
        for i in (0..256).rev() {
            r = r.double();
            let bit = (scalar[i / 8] >> (i % 8)) & 1;
            r = Point::select(r, r.add(self), bit);
        }
        r
    }

    /// The 32 byte encoding: y, with the sign of x in the top bit.
    fn compress(self) -> [u8; 32] {
        let zi = self.z.invert();
        let (x, y) = (self.x.mul(zi), self.y.mul(zi));
        let mut out = y.to_bytes();
        out[31] |= x.is_odd() << 7;
        out
    }
}

/// The point of an encoding, or None when there is none (not on the
/// curve, or not the canonical encoding).
fn decompress(b: &[u8; 32], d: Fe, sqrt_m1: Fe) -> Option<Point> {
    let sign = b[31] >> 7;
    let y = Fe::from_bytes(b);
    // y must be below p: encode it again and compare
    let mut canon = y.to_bytes();
    canon[31] |= sign << 7;
    if canon != *b {
        return None;
    }
    // x^2 = (y^2 - 1) / (d y^2 + 1)
    let yy = y.square();
    let u = yy.sub(ONE);
    let v = d.mul(yy).add(ONE);
    let v3 = v.square().mul(v);
    let v7 = v3.square().mul(v);
    let mut x = u.mul(v3).mul(u.mul(v7).pow_p58());
    let vxx = v.mul(x.square());
    if !vxx.sub(u).is_zero() {
        if !vxx.add(u).is_zero() {
            return None;
        }
        x = x.mul(sqrt_m1);
    }
    if x.is_zero() && sign == 1 {
        return None;
    }
    if x.is_odd() != sign {
        x = x.neg();
    }
    Some(Point { x, y, z: ONE, t: x.mul(y) })
}

// ---- scalars: integers modulo the group order L -----------------------------------------

/// L = 2^252 + 27742317777372353535851937790883648493, little endian limbs.
const L: [u64; 4] = [0x5812631a5cf5d3ed, 0x14def9dea2f79cd6, 0, 0x1000000000000000];

/// `x` (little endian limbs, up to 512 bits) modulo L. One shift and one
/// masked subtraction per bit, the same for every value.
fn reduce(x: &[u64; 8]) -> [u8; 32] {
    let mut r = [0u64; 4];
    for i in (0..512).rev() {
        let bit = (x[i / 64] >> (i % 64)) & 1;
        // r = 2r + bit (r < L < 2^253, so nothing is lost)
        let mut carry = bit;
        for l in &mut r {
            let top = *l >> 63;
            *l = (*l << 1) | carry;
            carry = top;
        }
        // r -= L when r >= L
        let mut t = [0u64; 4];
        let mut borrow = 0u64;
        for j in 0..4 {
            let (d, b1) = r[j].overflowing_sub(L[j]);
            let (d, b2) = d.overflowing_sub(borrow);
            t[j] = d;
            borrow = u64::from(b1 | b2);
        }
        let keep = 0u64.wrapping_sub(borrow); // all ones when r < L
        for j in 0..4 {
            r[j] = (r[j] & keep) | (t[j] & !keep);
        }
    }
    let mut out = [0u8; 32];
    for (o, l) in out.chunks_exact_mut(8).zip(r) {
        o.copy_from_slice(&l.to_le_bytes());
    }
    out
}

fn limbs<const N: usize>(b: &[u8]) -> [u64; N] {
    let mut out = [0u64; N];
    for (o, c) in out.iter_mut().zip(b.chunks_exact(8)) {
        *o = u64::from_le_bytes(c.try_into().expect("8 bytes"));
    }
    out
}

/// A 64 byte hash as a scalar.
fn reduce_hash(h: &[u8; 64]) -> [u8; 32] {
    reduce(&limbs::<8>(h))
}

/// (a * b + c) mod L.
fn mul_add(a: &[u8; 32], b: &[u8; 32], c: &[u8; 32]) -> [u8; 32] {
    let (a, b, c) = (limbs::<4>(a), limbs::<4>(b), limbs::<4>(c));
    let mut p = [0u64; 8];
    for i in 0..4 {
        let mut carry: u128 = 0;
        for j in 0..4 {
            let v = u128::from(a[i]) * u128::from(b[j]) + u128::from(p[i + j]) + carry;
            p[i + j] = v as u64;
            carry = v >> 64;
        }
        p[i + 4] = carry as u64;
    }
    let mut carry = 0u64;
    for (i, l) in p.iter_mut().enumerate() {
        let (s, c1) = l.overflowing_add(if i < 4 { c[i] } else { 0 });
        let (s, c2) = s.overflowing_add(carry);
        *l = s;
        carry = u64::from(c1 | c2);
    }
    reduce(&p)
}

/// Is the scalar below L (the only form a signature may use)?
fn is_canonical(s: &[u8; 32]) -> bool {
    let s = limbs::<4>(s);
    for i in (0..4).rev() {
        if s[i] != L[i] {
            return s[i] < L[i];
        }
    }
    false
}

// ---- keys and signatures ---------------------------------------------------------------------

/// The secret scalar and the prefix made from a 32 byte seed.
fn expand(seed: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    let h = sha512(&[seed]);
    let mut a: [u8; 32] = h[..32].try_into().expect("32 bytes");
    a[0] &= 248;
    a[31] &= 127;
    a[31] |= 64;
    (a, h[32..].try_into().expect("32 bytes"))
}

/// The public key of a secret key (the 32 byte seed).
pub fn public_key(seed: &[u8; 32]) -> [u8; 32] {
    let (a, _) = expand(seed);
    consts().base.mul(&a).compress()
}

/// Sign `message` with the secret key `seed`. The signature is 64 bytes.
pub fn sign(seed: &[u8; 32], message: &[u8]) -> [u8; 64] {
    let (a, prefix) = expand(seed);
    let base = consts().base;
    let public = base.mul(&a).compress();
    let r = reduce_hash(&sha512(&[&prefix, message]));
    let big_r = base.mul(&r).compress();
    let k = reduce_hash(&sha512(&[&big_r, &public, message]));
    let s = mul_add(&k, &a, &r);
    let mut sig = [0u8; 64];
    sig[..32].copy_from_slice(&big_r);
    sig[32..].copy_from_slice(&s);
    sig
}

/// Is `signature` the signature of `message` under the public key?
pub fn verify(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    let c = consts();
    let big_r: [u8; 32] = signature[..32].try_into().expect("32 bytes");
    let s: [u8; 32] = signature[32..].try_into().expect("32 bytes");
    if !is_canonical(&s) {
        return false;
    }
    let Some(a) = decompress(public, c.d, c.sqrt_m1) else { return false };
    if decompress(&big_r, c.d, c.sqrt_m1).is_none() {
        return false;
    }
    let k = reduce_hash(&sha512(&[&big_r, public, message]));
    // S B - k A must be R
    let check = c.base.mul(&s).add(a.mul(&k).neg());
    check.compress() == big_r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex<const N: usize>(s: &str) -> [u8; N] {
        let v: Vec<u8> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect();
        v.try_into().unwrap()
    }

    fn unhex_vec(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// RFC 8032, section 7.1: (secret key, public key, message, signature).
    const VECTORS: &[(&str, &str, &str, &str)] = &[
        (
            "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
            "",
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
        ),
        (
            "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
            "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
            "72",
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        ),
        (
            "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
            "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
            "af82",
            "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
        ),
        (
            // TEST SHA(abc)
            "833fe62409237b9d62ec77587520911e9a759cec1d19755b7da901b96dca3d42",
            "ec172b93ad5e563bf4932c70e1245034c35467ef2efd4d64ebf819683467e2bf",
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
            "dc2a4459e7369633a52b1bf277839a00201009a3efbf3ecb69bea2186c26b58909351fc9ac90b3ecfdfbc7c66431e0303dca179c138ac17ad9bef1177331a704",
        ),
    ];

    #[test]
    fn rfc_8032_vectors() {
        for (secret, public, message, signature) in VECTORS {
            let (seed, public, message, signature) = (unhex::<32>(secret), unhex::<32>(public), unhex_vec(message), unhex::<64>(signature));
            assert_eq!(public_key(&seed), public, "public key of {secret}");
            assert_eq!(sign(&seed, &message), signature, "signature of {secret}");
            assert!(verify(&public, &message, &signature));
        }
    }

    #[test]
    fn changed_inputs_fail() {
        let seed = [7u8; 32];
        let public = public_key(&seed);
        let sig = sign(&seed, b"the bundle");
        assert!(verify(&public, b"the bundle", &sig));
        assert!(!verify(&public, b"the bundlf", &sig));
        assert!(!verify(&public_key(&[8u8; 32]), b"the bundle", &sig));
        for i in 0..64 {
            let mut bad = sig;
            bad[i] ^= 1;
            assert!(!verify(&public, b"the bundle", &bad), "bit flip in byte {i}");
        }
    }

    #[test]
    fn strict_checks() {
        let seed = [1u8; 32];
        let public = public_key(&seed);
        let sig = sign(&seed, b"m");
        // S + L is the same number modulo L, but not a canonical signature
        let mut s = limbs::<4>(&sig[32..]);
        let mut carry = 0u64;
        for (a, b) in s.iter_mut().zip(L) {
            let (v, c1) = a.overflowing_add(b);
            let (v, c2) = v.overflowing_add(carry);
            *a = v;
            carry = u64::from(c1 | c2);
        }
        let mut bad = sig;
        for (o, l) in bad[32..].chunks_exact_mut(8).zip(s) {
            o.copy_from_slice(&l.to_le_bytes());
        }
        assert!(!verify(&public, b"m", &bad), "S + L must be refused");
        // a y that is not below p is not a canonical point
        let mut y = [0xffu8; 32];
        y[31] = 0x7f;
        assert!(!verify(&y, b"m", &sig));
    }

    #[test]
    fn field_and_scalar_basics() {
        let c = consts();
        // sqrt(-1)^2 = -1
        assert!(c.sqrt_m1.square().add(ONE).is_zero());
        // x * (1/x) = 1
        let x = Fe::from_bytes(&[0x5a; 32]);
        assert_eq!(x.mul(x.invert()).to_bytes(), ONE.to_bytes());
        // p encodes as 0
        let mut p = [0xffu8; 32];
        p[0] = 0xed;
        p[31] = 0x7f;
        assert_eq!(Fe::from_bytes(&p).to_bytes(), [0; 32]);
        // L * B is the identity
        let mut l = [0u8; 32];
        for (o, v) in l.chunks_exact_mut(8).zip(L) {
            o.copy_from_slice(&v.to_le_bytes());
        }
        assert_eq!(c.base.mul(&l).compress(), IDENTITY.compress());
        // L reduces to 0, L + 1 to 1
        let mut wide = [0u64; 8];
        wide[..4].copy_from_slice(&L);
        assert_eq!(reduce(&wide), [0; 32]);
        wide[0] += 1;
        assert_eq!(reduce(&wide)[0], 1);
        // 2 B by addition and by doubling
        assert_eq!(c.base.add(c.base).compress(), c.base.double().compress());
    }
}
