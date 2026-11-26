//! BC6H and BC7 (BPTC) block decoders, written from the Khronos Data Format
//! Specification and the Direct3D 11 documentation.
//!
//! Each block is 16 bytes for 4 x 4 texels. BC7 gives RGBA8; BC6H gives
//! linear RGB as half floats (signed or unsigned), returned as f32.

use crate::deep::f16_to_f32;

/// Reads a block as a little-endian bit stream, lowest bit first.
struct Bits(u128);

impl Bits {
    fn new(block: &[u8]) -> Bits {
        let mut b = [0u8; 16];
        b.copy_from_slice(&block[..16]);
        Bits(u128::from_le_bytes(b))
    }

    #[inline]
    fn get(&mut self, n: u32) -> u32 {
        let v = (self.0 & ((1u128 << n) - 1)) as u32;
        self.0 >>= n;
        v
    }
}

/// The partition (subset) of each texel, 2 bits per texel, texel 0 in the
/// low bits. Row 0: two subsets, row 1: three subsets.
const PARTITIONS: [[u32; 64]; 2] = [
    [
        0x50505050, 0x40404040, 0x54545454, 0x54505040, 0x50404000, 0x55545450, 0x55545040, 0x54504000,
        0x50400000, 0x55555450, 0x55544000, 0x54400000, 0x55555440, 0x55550000, 0x55555500, 0x55000000,
        0x55150100, 0x00004054, 0x15010000, 0x00405054, 0x00004050, 0x15050100, 0x05010000, 0x40505054,
        0x00404050, 0x05010100, 0x14141414, 0x05141450, 0x01155440, 0x00555500, 0x15014054, 0x05414150,
        0x44444444, 0x55005500, 0x11441144, 0x05055050, 0x05500550, 0x11114444, 0x41144114, 0x44111144,
        0x15055054, 0x01055040, 0x05041050, 0x05455150, 0x14414114, 0x50050550, 0x41411414, 0x00141400,
        0x00041504, 0x00105410, 0x10541000, 0x04150400, 0x50410514, 0x41051450, 0x05415014, 0x14054150,
        0x41050514, 0x41505014, 0x40011554, 0x54150140, 0x50505500, 0x00555050, 0x15151010, 0x54540404,
    ],
    [
        0xAA685050, 0x6A5A5040, 0x5A5A4200, 0x5450A0A8, 0xA5A50000, 0xA0A05050, 0x5555A0A0, 0x5A5A5050,
        0xAA550000, 0xAA555500, 0xAAAA5500, 0x90909090, 0x94949494, 0xA4A4A4A4, 0xA9A59450, 0x2A0A4250,
        0xA5945040, 0x0A425054, 0xA5A5A500, 0x55A0A0A0, 0xA8A85454, 0x6A6A4040, 0xA4A45000, 0x1A1A0500,
        0x0050A4A4, 0xAAA59090, 0x14696914, 0x69691400, 0xA08585A0, 0xAA821414, 0x50A4A450, 0x6A5A0200,
        0xA9A58000, 0x5090A0A8, 0xA8A09050, 0x24242424, 0x00AA5500, 0x24924924, 0x24499224, 0x50A50A50,
        0x500AA550, 0xAAAA4444, 0x66660000, 0xA5A0A5A0, 0x50A050A0, 0x69286928, 0x44AAAA44, 0x66666600,
        0xAA444444, 0x54A854A8, 0x95809580, 0x96969600, 0xA85454A8, 0x80959580, 0xAA141414, 0x96960000,
        0xAAAA1414, 0xA05050A0, 0xA0A5A5A0, 0x96000000, 0x40804080, 0xA9A8A9A8, 0xAAAAAA44, 0x2A4A5254,
    ],
];

/// The anchor texel of subset 1 in two-subset partitions.
const ANCHOR_2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2, //
    15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15,
];

/// The anchor texels of subsets 1 and 2 in three-subset partitions.
const ANCHOR_3: [[u8; 64]; 2] = [
    [
        3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5, 15, 15, //
        8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5, 10, 8, 13, 15, 12, 3, 3,
    ],
    [
        15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6, 10, 15, 15, 10, 8, //
        15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
    ],
];

/// Interpolation weights for 2, 3 and 4-bit indices.
const WEIGHTS: [&[u32]; 3] = [
    &[0, 21, 43, 64],
    &[0, 9, 18, 27, 37, 46, 55, 64],
    &[0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64],
];

#[inline]
fn weight(bits: u32, index: u32) -> u32 {
    WEIGHTS[bits as usize - 2][index as usize]
}

/// The subset of every texel, and a mask of the anchor texels (texels
/// whose index has one bit less).
fn partition(subsets: usize, shape: usize) -> (u32, u32) {
    match subsets {
        2 => (PARTITIONS[0][shape], 1 | 1 << ANCHOR_2[shape]),
        3 => (PARTITIONS[1][shape], 1 | 1 << ANCHOR_3[0][shape] | 1 << ANCHOR_3[1][shape]),
        _ => (0, 1),
    }
}

/// Read 16 indices of `bits` bits each; anchor texels have one bit less.
fn indices(r: &mut Bits, bits: u32, anchors: u32) -> [u32; 16] {
    std::array::from_fn(|i| r.get(bits - (anchors >> i & 1)))
}

/// One BC7 mode: subsets, partition bits, rotation bits, index selection
/// bit, colour bits, alpha bits, p-bits per endpoint (1) or per subset (2)
/// or none (0), index bits, second index bits.
struct Bc7Mode {
    subsets: usize,
    partition_bits: u32,
    rotation_bits: u32,
    select_bits: u32,
    color_bits: u32,
    alpha_bits: u32,
    pbits: u8,
    index_bits: u32,
    index2_bits: u32,
}

#[allow(clippy::too_many_arguments)]
const fn m7(s: usize, pb: u32, rb: u32, isb: u32, cb: u32, ab: u32, p: u8, ib: u32, ib2: u32) -> Bc7Mode {
    Bc7Mode {
        subsets: s,
        partition_bits: pb,
        rotation_bits: rb,
        select_bits: isb,
        color_bits: cb,
        alpha_bits: ab,
        pbits: p,
        index_bits: ib,
        index2_bits: ib2,
    }
}

const BC7_MODES: [Bc7Mode; 8] = [
    m7(3, 4, 0, 0, 4, 0, 1, 3, 0),
    m7(2, 6, 0, 0, 6, 0, 2, 3, 0),
    m7(3, 6, 0, 0, 5, 0, 0, 2, 0),
    m7(2, 6, 0, 0, 7, 0, 1, 2, 0),
    m7(1, 0, 2, 1, 5, 6, 0, 2, 3),
    m7(1, 0, 2, 0, 7, 8, 0, 2, 2),
    m7(1, 0, 0, 0, 7, 7, 1, 4, 0),
    m7(2, 6, 0, 0, 5, 5, 1, 2, 0),
];

/// Decode one BC7 block (16 bytes) into 16 RGBA8 texels (64 bytes).
/// Reserved mode blocks give transparent black.
pub(crate) fn bc7(block: &[u8], tile: &mut [u8]) {
    let mut r = Bits::new(block);
    let mode = (r.0 as u32 & 0xFF).trailing_zeros() as usize;
    if mode >= 8 {
        tile[..64].fill(0);
        return;
    }
    r.get(mode as u32 + 1);
    let m = &BC7_MODES[mode];
    let shape = r.get(m.partition_bits) as usize;
    let rotation = r.get(m.rotation_bits);
    let select = r.get(m.select_bits);
    let n = m.subsets * 2;

    // Endpoints: all red values, then green, blue and alpha.
    let mut ep = [[255u32; 4]; 6];
    for c in 0..4 {
        let bits = if c < 3 { m.color_bits } else { m.alpha_bits };
        if bits > 0 {
            for e in &mut ep[..n] {
                e[c] = r.get(bits);
            }
        }
    }
    let mut pbit = [0u32; 6];
    match m.pbits {
        1 => pbit[..n].iter_mut().for_each(|p| *p = r.get(1)),
        2 => {
            for s in 0..m.subsets {
                let p = r.get(1);
                pbit[2 * s] = p;
                pbit[2 * s + 1] = p;
            }
        }
        _ => {}
    }
    let has_p = u32::from(m.pbits != 0);
    for (e, &p) in ep[..n].iter_mut().zip(&pbit) {
        for (c, v) in e.iter_mut().enumerate() {
            let bits = if c < 3 { m.color_bits } else { m.alpha_bits };
            if bits > 0 {
                // Add the p-bit, then widen to 8 bits by repeating the top bits.
                let total = bits + has_p;
                let x = (*v << has_p | p) << (8 - total);
                *v = x | x >> total;
            }
        }
    }

    let (subset_of, anchors) = partition(m.subsets, shape);
    let idx = indices(&mut r, m.index_bits, anchors);
    let idx2 = if m.index2_bits > 0 { indices(&mut r, m.index2_bits, 1) } else { idx };
    // Mode 4 swaps the two index sets when the selection bit is set.
    let ((ci, cb), (ai, ab)) = if select == 1 {
        ((&idx2, m.index2_bits), (&idx, m.index_bits))
    } else if m.index2_bits > 0 {
        ((&idx, m.index_bits), (&idx2, m.index2_bits))
    } else {
        ((&idx, m.index_bits), (&idx, m.index_bits))
    };
    for (i, px) in tile.as_chunks_mut::<4>().0.iter_mut().take(16).enumerate() {
        let s = (subset_of >> (2 * i) & 3) as usize;
        let (e0, e1) = (&ep[2 * s], &ep[2 * s + 1]);
        let wc = weight(cb, ci[i]);
        let wa = weight(ab, ai[i]);
        let mix = |c: usize, w: u32| ((64 - w) * e0[c] + w * e1[c] + 32) >> 6;
        let mut p = [mix(0, wc) as u8, mix(1, wc) as u8, mix(2, wc) as u8, mix(3, wa) as u8];
        if rotation > 0 {
            p.swap(3, rotation as usize - 1);
        }
        *px = p;
    }
}

// BC6H endpoint fields. Each subset has two endpoints: w, x (subset 0) and
// y, z (subset 1), with red, green and blue values.
const RW: u8 = 0;
const RX: u8 = 1;
const RY: u8 = 2;
const RZ: u8 = 3;
const GW: u8 = 4;
const GX: u8 = 5;
const GY: u8 = 6;
const GZ: u8 = 7;
const BW: u8 = 8;
const BX: u8 = 9;
const BY: u8 = 10;
const BZ: u8 = 11;
/// The partition shape.
const D: u8 = 12;

/// One BC6H mode: its mode bits, endpoint precision, delta precision of
/// red, green and blue (equal to the endpoint precision when the endpoints
/// are not transformed), and the bit layout after the mode bits as runs of
/// (field, lowest bit, bit count).
struct Bc6Mode {
    code: u32,
    two_subsets: bool,
    transformed: bool,
    bits: u32,
    delta: [u32; 3],
    layout: &'static [(u8, u8, u8)],
}

/// The mode bits are 2 bits for modes 1 and 2, 5 bits for the others.
const BC6_MODES: [Bc6Mode; 14] = [
    Bc6Mode {
        code: 0b00,
        two_subsets: true,
        transformed: true,
        bits: 10,
        delta: [5, 5, 5],
        layout: &[
            (GY, 4, 1), (BY, 4, 1), (BZ, 4, 1), (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 5), (GZ, 4, 1),
            (GY, 0, 4), (GX, 0, 5), (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 5), (BZ, 1, 1), (BY, 0, 4), (RY, 0, 5),
            (BZ, 2, 1), (RZ, 0, 5), (BZ, 3, 1), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b01,
        two_subsets: true,
        transformed: true,
        bits: 7,
        delta: [6, 6, 6],
        layout: &[
            (GY, 5, 1), (GZ, 4, 2), (RW, 0, 7), (BZ, 0, 2), (BY, 4, 1), (GW, 0, 7), (BY, 5, 1), (BZ, 2, 1),
            (GY, 4, 1), (BW, 0, 7), (BZ, 3, 1), (BZ, 5, 1), (BZ, 4, 1), (RX, 0, 6), (GY, 0, 4), (GX, 0, 6),
            (GZ, 0, 4), (BX, 0, 6), (BY, 0, 4), (RY, 0, 6), (RZ, 0, 6), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b00010,
        two_subsets: true,
        transformed: true,
        bits: 11,
        delta: [5, 4, 4],
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 5), (RW, 10, 1), (GY, 0, 4), (GX, 0, 4), (GW, 10, 1),
            (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 4), (BW, 10, 1), (BZ, 1, 1), (BY, 0, 4), (RY, 0, 5), (BZ, 2, 1),
            (RZ, 0, 5), (BZ, 3, 1), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b00110,
        two_subsets: true,
        transformed: true,
        bits: 11,
        delta: [4, 5, 4],
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 4), (RW, 10, 1), (GZ, 4, 1), (GY, 0, 4), (GX, 0, 5),
            (GW, 10, 1), (GZ, 0, 4), (BX, 0, 4), (BW, 10, 1), (BZ, 1, 1), (BY, 0, 4), (RY, 0, 4), (BZ, 0, 1),
            (BZ, 2, 1), (RZ, 0, 4), (GY, 4, 1), (BZ, 3, 1), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b01010,
        two_subsets: true,
        transformed: true,
        bits: 11,
        delta: [4, 4, 5],
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 4), (RW, 10, 1), (BY, 4, 1), (GY, 0, 4), (GX, 0, 4),
            (GW, 10, 1), (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 5), (BW, 10, 1), (BY, 0, 4), (RY, 0, 4), (BZ, 1, 2),
            (RZ, 0, 4), (BZ, 4, 1), (BZ, 3, 1), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b01110,
        two_subsets: true,
        transformed: true,
        bits: 9,
        delta: [5, 5, 5],
        layout: &[
            (RW, 0, 9), (BY, 4, 1), (GW, 0, 9), (GY, 4, 1), (BW, 0, 9), (BZ, 4, 1), (RX, 0, 5), (GZ, 4, 1),
            (GY, 0, 4), (GX, 0, 5), (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 5), (BZ, 1, 1), (BY, 0, 4), (RY, 0, 5),
            (BZ, 2, 1), (RZ, 0, 5), (BZ, 3, 1), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b10010,
        two_subsets: true,
        transformed: true,
        bits: 8,
        delta: [6, 5, 5],
        layout: &[
            (RW, 0, 8), (GZ, 4, 1), (BY, 4, 1), (GW, 0, 8), (BZ, 2, 1), (GY, 4, 1), (BW, 0, 8), (BZ, 3, 2),
            (RX, 0, 6), (GY, 0, 4), (GX, 0, 5), (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 5), (BZ, 1, 1), (BY, 0, 4),
            (RY, 0, 6), (RZ, 0, 6), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b10110,
        two_subsets: true,
        transformed: true,
        bits: 8,
        delta: [5, 6, 5],
        layout: &[
            (RW, 0, 8), (BZ, 0, 1), (BY, 4, 1), (GW, 0, 8), (GY, 5, 1), (GY, 4, 1), (BW, 0, 8), (GZ, 5, 1),
            (BZ, 4, 1), (RX, 0, 5), (GZ, 4, 1), (GY, 0, 4), (GX, 0, 6), (GZ, 0, 4), (BX, 0, 5), (BZ, 1, 1),
            (BY, 0, 4), (RY, 0, 5), (BZ, 2, 1), (RZ, 0, 5), (BZ, 3, 1), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b11010,
        two_subsets: true,
        transformed: true,
        bits: 8,
        delta: [5, 5, 6],
        layout: &[
            (RW, 0, 8), (BZ, 1, 1), (BY, 4, 1), (GW, 0, 8), (BY, 5, 1), (GY, 4, 1), (BW, 0, 8), (BZ, 5, 1),
            (BZ, 4, 1), (RX, 0, 5), (GZ, 4, 1), (GY, 0, 4), (GX, 0, 5), (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 6),
            (BY, 0, 4), (RY, 0, 5), (BZ, 2, 1), (RZ, 0, 5), (BZ, 3, 1), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b11110,
        two_subsets: true,
        transformed: false,
        bits: 6,
        delta: [6, 6, 6],
        layout: &[
            (RW, 0, 6), (GZ, 4, 1), (BZ, 0, 2), (BY, 4, 1), (GW, 0, 6), (GY, 5, 1), (BY, 5, 1), (BZ, 2, 1),
            (GY, 4, 1), (BW, 0, 6), (GZ, 5, 1), (BZ, 3, 1), (BZ, 5, 1), (BZ, 4, 1), (RX, 0, 6), (GY, 0, 4),
            (GX, 0, 6), (GZ, 0, 4), (BX, 0, 6), (BY, 0, 4), (RY, 0, 6), (RZ, 0, 6), (D, 0, 5),
        ],
    },
    Bc6Mode {
        code: 0b00011,
        two_subsets: false,
        transformed: false,
        bits: 10,
        delta: [10, 10, 10],
        layout: &[(RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 10), (GX, 0, 10), (BX, 0, 10)],
    },
    Bc6Mode {
        code: 0b00111,
        two_subsets: false,
        transformed: true,
        bits: 11,
        delta: [9, 9, 9],
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 9), (RW, 10, 1), (GX, 0, 9), (GW, 10, 1), (BX, 0, 9),
            (BW, 10, 1),
        ],
    },
    // Modes 13 and 14 store the high endpoint bits in reverse order: one
    // run per bit, highest bit first.
    Bc6Mode {
        code: 0b01011,
        two_subsets: false,
        transformed: true,
        bits: 12,
        delta: [8, 8, 8],
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 8), (RW, 11, 1), (RW, 10, 1), (GX, 0, 8), (GW, 11, 1),
            (GW, 10, 1), (BX, 0, 8), (BW, 11, 1), (BW, 10, 1),
        ],
    },
    Bc6Mode {
        code: 0b01111,
        two_subsets: false,
        transformed: true,
        bits: 16,
        delta: [4, 4, 4],
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 4), (RW, 15, 1), (RW, 14, 1), (RW, 13, 1), (RW, 12, 1),
            (RW, 11, 1), (RW, 10, 1), (GX, 0, 4), (GW, 15, 1), (GW, 14, 1), (GW, 13, 1), (GW, 12, 1), (GW, 11, 1),
            (GW, 10, 1), (BX, 0, 4), (BW, 15, 1), (BW, 14, 1), (BW, 13, 1), (BW, 12, 1), (BW, 11, 1), (BW, 10, 1),
        ],
    },
];

#[inline]
fn sign_extend(v: i32, bits: u32) -> i32 {
    let s = 32 - bits;
    (v << s) >> s
}

/// Endpoint value to a 16-bit (unsigned) or 15-bit plus sign interpolation
/// value.
fn unquantize(v: i32, bits: u32, signed: bool) -> i32 {
    if !signed {
        if bits >= 15 || v == 0 {
            v
        } else if v == (1 << bits) - 1 {
            0xFFFF
        } else {
            ((v << 16) + 0x8000) >> bits
        }
    } else if bits >= 16 {
        v
    } else {
        let m = v.abs();
        let q = if m == 0 {
            0
        } else if m >= (1 << (bits - 1)) - 1 {
            0x7FFF
        } else {
            ((m << 15) + 0x4000) >> (bits - 1)
        };
        if v < 0 { -q } else { q }
    }
}

/// An interpolated value to half-float bits.
fn finish(v: i32, signed: bool) -> u16 {
    if !signed {
        ((v * 31) >> 6) as u16
    } else if v < 0 {
        0x8000 | (((-v) * 31) >> 5) as u16
    } else {
        ((v * 31) >> 5) as u16
    }
}

/// Decode one BC6H block (16 bytes) into 16 linear RGBA f32 texels (64
/// values, alpha 1). Reserved mode blocks give black.
pub(crate) fn bc6h(block: &[u8], signed: bool, tile: &mut [f32]) {
    let mut r = Bits::new(block);
    let mut code = r.get(2);
    if code >= 2 {
        code |= r.get(3) << 2;
    }
    let Some(m) = BC6_MODES.iter().find(|m| m.code == code) else {
        for px in tile.as_chunks_mut::<4>().0.iter_mut().take(16) {
            *px = [0.0, 0.0, 0.0, 1.0];
        }
        return;
    };
    let mut f = [0i32; 13];
    for &(field, low, count) in m.layout {
        f[usize::from(field)] |= (r.get(u32::from(count)) << low) as i32;
    }
    let subsets = if m.two_subsets { 2 } else { 1 };
    let mask = (1i32 << m.bits) - 1;
    // ep[endpoint][channel], as interpolation values
    let mut ep = [[0i32; 3]; 4];
    for c in 0..3 {
        let mut w = f[c * 4];
        if signed {
            w = sign_extend(w, m.bits);
        }
        ep[0][c] = unquantize(w, m.bits, signed);
        for (k, e) in ep.iter_mut().enumerate().take(subsets * 2).skip(1) {
            let mut x = f[c * 4 + k];
            if m.transformed {
                x = (w + sign_extend(x, m.delta[c])) & mask;
                if signed {
                    x = sign_extend(x, m.bits);
                }
            } else if signed {
                x = sign_extend(x, m.bits);
            }
            e[c] = unquantize(x, m.bits, signed);
        }
    }
    let (subset_of, anchors, bits) = if m.two_subsets {
        let (p, a) = partition(2, f[usize::from(D)] as usize);
        (p, a, 3)
    } else {
        (0, 1, 4)
    };
    let idx = indices(&mut r, bits, anchors);
    for (i, px) in tile.as_chunks_mut::<4>().0.iter_mut().take(16).enumerate() {
        let s = (subset_of >> (2 * i) & 3) as usize;
        let w = weight(bits, idx[i]) as i32;
        let (e0, e1) = (&ep[2 * s], &ep[2 * s + 1]);
        let mix = |c: usize| f16_to_f32(finish(((64 - w) * e0[c] + w * e1[c] + 32) >> 6, signed));
        *px = [mix(0), mix(1), mix(2), 1.0];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_consistent() {
        for shape in 0..64 {
            let p2 = PARTITIONS[0][shape];
            let p3 = PARTITIONS[1][shape];
            assert_eq!(p2 & 3, 0);
            assert_eq!(p2 >> (2 * ANCHOR_2[shape]) & 3, 1, "2-subset shape {shape}");
            assert_eq!(p3 & 3, 0);
            assert_eq!(p3 >> (2 * ANCHOR_3[0][shape]) & 3, 1, "3-subset shape {shape}");
            assert_eq!(p3 >> (2 * ANCHOR_3[1][shape]) & 3, 2, "3-subset shape {shape}");
        }
        // Every BC6H layout fills 82 bits (two subsets) or 65 bits (one).
        for m in &BC6_MODES {
            let mode_bits = if m.code < 2 { 2 } else { 5 };
            let n: u32 = m.layout.iter().map(|&(_, _, c)| u32::from(c)).sum::<u32>() + mode_bits;
            assert_eq!(n, if m.two_subsets { 82 } else { 65 }, "mode {:05b}", m.code);
        }
    }

    #[test]
    fn bc7_mode6_by_hand() {
        // Mode 6: R0=127 R1=0, G0=0 G1=127, B0=B1=64, A0=A1=127, p-bits 1 and
        // 0, indices 0..15 (texel 0 is the anchor with 3 bits).
        let mut v: u128 = 1 << 6;
        let mut pos = 7;
        let mut put = |val: u128, n: u32| {
            v |= val << pos;
            pos += n;
        };
        for x in [127, 0, 0, 127, 64, 64, 127, 127] {
            put(x, 7);
        }
        put(1, 1);
        put(0, 1);
        put(0, 3);
        for i in 1..16 {
            put(i, 4);
        }
        let mut tile = [0u8; 64];
        bc7(&v.to_le_bytes(), &mut tile);
        // e0 = (127<<1|1) = 255, e1 = (0<<1|0) = 0 for red.
        // green e0 = (0<<1|1) = 1
        assert_eq!(&tile[..4], &[255, 1, 129, 255]);
        // index 15: weight 64, all of endpoint 1: red 0, green 254, blue 128, alpha 254
        assert_eq!(&tile[60..], &[0, 254, 128, 254]);
        // index 8: weight 34: (30 * 255 + 34 * 0 + 32) >> 6 = 120
        assert_eq!(tile[32], 120);
    }

    #[test]
    fn bc6h_mode11_by_hand() {
        // Mode 11 (00011): 10-bit endpoints, no transform. Red 0 -> 1023,
        // green 512 -> 512, blue 1023 -> 0; all indices 0 except texel 15.
        let mut v: u128 = 0b00011;
        let mut pos = 5;
        let mut put = |val: u128, n: u32| {
            v |= val << pos;
            pos += n;
        };
        for x in [0, 512, 1023, 1023, 512, 0] {
            put(x, 10);
        }
        put(0, 3);
        for i in 1..16 {
            put(if i == 15 { 15 } else { 0 }, 4);
        }
        let mut tile = [0f32; 64];
        bc6h(&v.to_le_bytes(), false, &mut tile);
        // 512 -> ((512 << 16) + 0x8000) >> 10 = 32800 -> * 31 >> 6 = 15887 = 0x3E0F
        assert_eq!(&tile[..4], &[0.0, f16_to_f32(0x3E0F), f16_to_f32(0x7BFF), 1.0]);
        assert_eq!(&tile[60..], &[f16_to_f32(0x7BFF), f16_to_f32(0x3E0F), 0.0, 1.0]);
    }
}
