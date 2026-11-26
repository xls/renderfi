#!/usr/bin/env python3
"""An independent BC6H reference decoder, written from the bit layout tables
of the Direct3D 11 BC6H format documentation (the field lists below are
copied in that notation). It makes the bc6h*.dds test files and prints the
FNV-1a hash of the decoded half-float RGBA samples that tests/bc.rs checks.

    python3 bc6h_ref.py --write    # write the files and print the hashes
"""
import random
import struct
import sys

# mode bits, transformed, endpoint bits, delta bits (r, g, b), layout
MODES = {
    0b00: (True, 10, (5, 5, 5), "gy[4] by[4] bz[4] rw[9:0] gw[9:0] bw[9:0] rx[4:0] gz[4] gy[3:0] gx[4:0] bz[0] gz[3:0] bx[4:0] bz[1] by[3:0] ry[4:0] bz[2] rz[4:0] bz[3] d[4:0]"),
    0b01: (True, 7, (6, 6, 6), "gy[5] gz[4] gz[5] rw[6:0] bz[0] bz[1] by[4] gw[6:0] by[5] bz[2] gy[4] bw[6:0] bz[3] bz[5] bz[4] rx[5:0] gy[3:0] gx[5:0] gz[3:0] bx[5:0] by[3:0] ry[5:0] rz[5:0] d[4:0]"),
    0b00010: (True, 11, (5, 4, 4), "rw[9:0] gw[9:0] bw[9:0] rx[4:0] rw[10] gy[3:0] gx[3:0] gw[10] bz[0] gz[3:0] bx[3:0] bw[10] bz[1] by[3:0] ry[4:0] bz[2] rz[4:0] bz[3] d[4:0]"),
    0b00110: (True, 11, (4, 5, 4), "rw[9:0] gw[9:0] bw[9:0] rx[3:0] rw[10] gz[4] gy[3:0] gx[4:0] gw[10] gz[3:0] bx[3:0] bw[10] bz[1] by[3:0] ry[3:0] bz[0] bz[2] rz[3:0] gy[4] bz[3] d[4:0]"),
    0b01010: (True, 11, (4, 4, 5), "rw[9:0] gw[9:0] bw[9:0] rx[3:0] rw[10] by[4] gy[3:0] gx[3:0] gw[10] bz[0] gz[3:0] bx[4:0] bw[10] by[3:0] ry[3:0] bz[1] bz[2] rz[3:0] bz[4] bz[3] d[4:0]"),
    0b01110: (True, 9, (5, 5, 5), "rw[8:0] by[4] gw[8:0] gy[4] bw[8:0] bz[4] rx[4:0] gz[4] gy[3:0] gx[4:0] bz[0] gz[3:0] bx[4:0] bz[1] by[3:0] ry[4:0] bz[2] rz[4:0] bz[3] d[4:0]"),
    0b10010: (True, 8, (6, 5, 5), "rw[7:0] gz[4] by[4] gw[7:0] bz[2] gy[4] bw[7:0] bz[3] bz[4] rx[5:0] gy[3:0] gx[4:0] bz[0] gz[3:0] bx[4:0] bz[1] by[3:0] ry[5:0] rz[5:0] d[4:0]"),
    0b10110: (True, 8, (5, 6, 5), "rw[7:0] bz[0] by[4] gw[7:0] gy[5] gy[4] bw[7:0] gz[5] bz[4] rx[4:0] gz[4] gy[3:0] gx[5:0] gz[3:0] bx[4:0] bz[1] by[3:0] ry[4:0] bz[2] rz[4:0] bz[3] d[4:0]"),
    0b11010: (True, 8, (5, 5, 6), "rw[7:0] bz[1] by[4] gw[7:0] by[5] gy[4] bw[7:0] bz[5] bz[4] rx[4:0] gz[4] gy[3:0] gx[4:0] bz[0] gz[3:0] bx[5:0] by[3:0] ry[4:0] bz[2] rz[4:0] bz[3] d[4:0]"),
    0b11110: (False, 6, (6, 6, 6), "rw[5:0] gz[4] bz[0] bz[1] by[4] gw[5:0] gy[5] by[5] bz[2] gy[4] bw[5:0] gz[5] bz[3] bz[5] bz[4] rx[5:0] gy[3:0] gx[5:0] gz[3:0] bx[5:0] by[3:0] ry[5:0] rz[5:0] d[4:0]"),
    0b00011: (False, 10, (10, 10, 10), "rw[9:0] gw[9:0] bw[9:0] rx[9:0] gx[9:0] bx[9:0]"),
    0b00111: (True, 11, (9, 9, 9), "rw[9:0] gw[9:0] bw[9:0] rx[8:0] rw[10] gx[8:0] gw[10] bx[8:0] bw[10]"),
    0b01011: (True, 12, (8, 8, 8), "rw[9:0] gw[9:0] bw[9:0] rx[7:0] rw[10:11] gx[7:0] gw[10:11] bx[7:0] bw[10:11]"),
    0b01111: (True, 16, (4, 4, 4), "rw[9:0] gw[9:0] bw[9:0] rx[3:0] rw[10:15] gx[3:0] gw[10:15] bx[3:0] bw[10:15]"),
}

# The first 32 two-subset partitions, one string per shape.
PART = """0011001100110011 0001000100010001 0111011101110111 0001001100110111
0000000100010011 0011011101111111 0001001101111111 0000000100110111
0000000000010011 0011011111111111 0000000101111111 0000000000010111
0001011111111111 0000000011111111 0000111111111111 0000000000001111
0000100011101111 0111000100000000 0000000010001110 0111001100010000
0011000100000000 0000100011001110 0000000010001100 0111001100110001
0011000100010000 0000100010001100 0110011001100110 0011011001101100
0001011111101000 0000111111110000 0111000110001110 0011100110011100""".split()
ANCHOR = [15] * 16 + [15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2]
W3 = [0, 9, 18, 27, 37, 46, 55, 64]
W4 = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64]


def bits_of(block):
    v = int.from_bytes(block, "little")
    return [(v >> i) & 1 for i in range(128)]


def parse_layout(text):
    """[(field, bit)] in stream order. "rw[9:0]" stores bit 0 first;
    "rw[10:15]" (reversed) stores bit 15 first."""
    out = []
    for item in text.split():
        name, rng = item[:-1].split("[")
        if ":" in rng:
            a, b = map(int, rng.split(":"))
            order = range(b, a + 1) if a > b else range(b, a - 1, -1)
        else:
            order = [int(rng)]
        out += [(name, i) for i in order]
    return out


def sext(v, n):
    v &= (1 << n) - 1
    return v - (1 << n) if v >> (n - 1) else v


def unq(v, n, signed):
    if not signed:
        if n >= 15:
            return v
        if v == 0:
            return 0
        if v == (1 << n) - 1:
            return 0xFFFF
        return ((v << 16) + 0x8000) >> n
    if n >= 16:
        return v
    s, v = v < 0, abs(v)
    if v == 0:
        q = 0
    elif v >= (1 << (n - 1)) - 1:
        q = 0x7FFF
    else:
        q = ((v << 15) + 0x4000) >> (n - 1)
    return -q if s else q


def to_half(v, signed):
    if not signed:
        return (v * 31) >> 6
    if v < 0:
        return 0x8000 | ((-v * 31) >> 5)
    return (v * 31) >> 5


def decode(block, signed):
    """16 texels of (r, g, b) half-float bits."""
    b = bits_of(block)
    pos = 0

    def take(n):
        nonlocal pos
        v = sum(b[pos + i] << i for i in range(n))
        pos += n
        return v

    mode = take(2)
    if mode > 1:
        mode |= take(3) << 2
    if mode not in MODES:
        return [(0, 0, 0)] * 16
    transformed, epb, deltas, layout = MODES[mode]
    f = {}
    for name, bit in parse_layout(layout):
        f[name] = f.get(name, 0) | (b[pos] << bit)
        pos += 1
    two = "d" in f
    names = ["w", "x", "y", "z"] if two else ["w", "x"]
    ends = {}
    for ci, c in enumerate("rgb"):
        w = f.get(c + "w", 0)
        if signed:
            w = sext(w, epb)
        ends[(c, "w")] = unq(w, epb, signed)
        for k in names[1:]:
            x = f.get(c + k, 0)
            if transformed:
                x = (sext(x, deltas[ci]) + w) & ((1 << epb) - 1)
                if signed:
                    x = sext(x, epb)
            elif signed:
                x = sext(x, epb)
            ends[(c, k)] = unq(x, epb, signed)
    out = []
    if two:
        shape = f["d"]
        anchors = {0, ANCHOR[shape]}
        idx = [take(2 if i in anchors else 3) for i in range(16)]
    else:
        idx = [take(3 if i == 0 else 4) for i in range(16)]
    for i in range(16):
        if two:
            s = int(PART[f["d"]][i])
            e0, e1 = names[2 * s], names[2 * s + 1]
            wt = W3[idx[i]]
        else:
            e0, e1, wt = "w", "x", W4[idx[i]]
        px = []
        for c in "rgb":
            v = ((64 - wt) * ends[(c, e0)] + wt * ends[(c, e1)] + 32) >> 6
            px.append(to_half(v, signed))
        out.append(tuple(px))
    return out


def dds(w, h, dxgi, data):
    hdr = [0] * 31
    hdr[0], hdr[1], hdr[2], hdr[3], hdr[18], hdr[19] = 124, 0x1007, h, w, 32, 4
    hdr[20] = struct.unpack("<I", b"DX10")[0]
    return b"DDS " + struct.pack("<31I", *hdr) + struct.pack("<5I", dxgi, 3, 0, 1, 0) + data


def blocks(seed):
    """Two random blocks per mode and one reserved block, 8 x 4 blocks."""
    rnd = random.Random(seed)
    out = []
    for mode in list(MODES) * 2 + [0b10011, 0b11111, 0b10111, 0b11011]:
        n = 2 if mode < 2 else 5
        v = (rnd.getrandbits(128) >> n << n) | mode
        out.append(v.to_bytes(16, "little"))
    return out


def fnv(samples):
    h = 0xCBF29CE484222325
    for s in samples:
        for byte in struct.pack("<H", s):
            h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def main():
    for name, dxgi, signed, seed in (("bc6h_u.dds", 95, False, 1), ("bc6h_s.dds", 96, True, 2)):
        bl = blocks(seed)
        bw, bh = 8, len(bl) // 8
        # The image is 30 x 15 texels: the last block column and row are cut.
        w, h = bw * 4 - 2, bh * 4 - 1
        texels = [decode(b, signed) for b in bl]
        samples = []
        for y in range(h):
            for x in range(w):
                r, g, b = texels[(y // 4) * bw + x // 4][(y % 4) * 4 + x % 4]
                samples += [r, g, b, 0x3C00]
        if "--write" in sys.argv:
            with open(name, "wb") as fh:
                fh.write(dds(w, h, dxgi, b"".join(bl)))
        print(f"{name}: {w} x {h}, hash 0x{fnv(samples):016X}, texel (0,0) {texels[0][0]}")


if __name__ == "__main__":
    main()
