"""Write the PNG and JPEG test fixtures in this folder.

PNGs are written here (with zlib, so they use real deflate blocks); JPEGs
are made from a gradient with ImageMagick and cjpeg. The pixel formulas are
repeated in ../formats.rs, which checks the decoded pixels.

    python3 gen.py
"""
import os
import struct
import subprocess
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
W, H = 13, 11


def sample16(x, y, ch):
    return ((x * 37 + y * 91 + ch * 53) * 2179) % 65536


def chunk(kind, body):
    c = struct.pack('>I', len(body)) + kind + body
    return c + struct.pack('>I', zlib.crc32(kind + body) & 0xFFFFFFFF)


ADAM7 = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)]


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def filter_rows(rows, bpp):
    """Filter each row with type (row index % 5), so every filter is used."""
    out = b''
    prev = bytes(len(rows[0])) if rows else b''
    for i, row in enumerate(rows):
        f = i % 5
        enc = bytearray()
        for j, v in enumerate(row):
            a = row[j - bpp] if j >= bpp else 0
            b = prev[j]
            c = prev[j - bpp] if j >= bpp else 0
            pred = [0, a, b, (a + b) // 2, paeth(a, b, c)][f]
            enc.append((v - pred) & 255)
        out += bytes([f]) + bytes(enc)
        prev = row
    return out


def pack_row(values, depth):
    if depth == 16:
        return b''.join(struct.pack('>H', v) for v in values)
    if depth == 8:
        return bytes(values)
    out = bytearray()
    per = 8 // depth
    for i in range(0, len(values), per):
        byte = 0
        for k, v in enumerate(values[i:i + per]):
            byte |= v << (8 - depth * (k + 1))
        out.append(byte)
    return bytes(out)


def pixel_values(x, y, color, depth):
    if color == 3:
        return [(x + y * 13) % (1 << depth)]
    n = {0: 1, 2: 3, 4: 2, 6: 4}[color]
    return [sample16(x, y, ch) >> (16 - depth) for ch in range(n)]


def png(color, depth, interlace, trns):
    n = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[color]
    bpp = max(1, n * depth // 8)
    passes = ADAM7 if interlace else [(0, 0, 1, 1)]
    raw = b''
    for (x0, y0, dx, dy) in passes:
        xs = list(range(x0, W, dx))
        ys = list(range(y0, H, dy))
        if not xs or not ys:
            continue
        rows = []
        for y in ys:
            vals = []
            for x in xs:
                vals += pixel_values(x, y, color, depth)
            rows.append(pack_row(vals, depth))
        raw += filter_rows(rows, bpp)
    out = b'\x89PNG\r\n\x1a\n'
    out += chunk(b'IHDR', struct.pack('>IIBBBBB', W, H, depth, color, 0, 0, interlace))
    if color == 3:
        count = min(256, 1 << depth)
        out += chunk(b'PLTE', b''.join(bytes([i * 7 % 256, i * 13 % 256, i * 29 % 256]) for i in range(count)))
        out += chunk(b'tRNS', bytes(i * 17 % 256 for i in range(count)))
    elif trns:
        key = pixel_values(0, 0, color, depth)
        out += chunk(b'tRNS', b''.join(struct.pack('>H', v) for v in key))
    data = zlib.compress(raw, 9)
    # split the stream over two IDAT chunks
    out += chunk(b'IDAT', data[:len(data) // 2]) + chunk(b'IDAT', data[len(data) // 2:])
    out += chunk(b'IEND', b'')
    return out


def main():
    cases = [(0, d) for d in (1, 2, 4, 8, 16)] + [(2, 8), (2, 16), (4, 8), (4, 16), (6, 8), (6, 16)]
    cases += [(3, d) for d in (1, 2, 4, 8)]
    for color, depth in cases:
        for interlace in (0, 1):
            trns = color in (0, 2) and depth in (8, 16) and not interlace
            name = f'c{color}d{depth}{"i" if interlace else ""}{"t" if trns else ""}.png'
            with open(os.path.join(HERE, name), 'wb') as f:
                f.write(png(color, depth, interlace, trns))

    # JPEG: a 48 x 32 gradient, r = x * 255 / 47, g = y * 255 / 31, b = 160.
    ppm = os.path.join(HERE, 'gradient.ppm')
    with open(ppm, 'wb') as f:
        f.write(b'P6\n48 32\n255\n')
        for y in range(32):
            for x in range(48):
                f.write(bytes([x * 255 // 47, y * 255 // 31, 160]))
    jpegs = {
        'g420.jpg': ['magick', ppm, '-quality', '95', '-sampling-factor', '2x2'],
        'g422.jpg': ['magick', ppm, '-quality', '95', '-sampling-factor', '2x1'],
        'g444.jpg': ['magick', ppm, '-quality', '95', '-sampling-factor', '1x1'],
        'g440.jpg': ['magick', ppm, '-quality', '95', '-sampling-factor', '1x2'],
        'gprog.jpg': ['magick', ppm, '-quality', '95', '-interlace', 'JPEG'],
        'ggray.jpg': ['magick', ppm, '-quality', '95', '-colorspace', 'Gray'],
        'gcmyk.jpg': ['magick', ppm, '-quality', '95', '-colorspace', 'CMYK'],
    }
    for name, cmd in jpegs.items():
        subprocess.run(cmd + [os.path.join(HERE, name)], check=True)
    subprocess.run(['cjpeg', '-quality', '95', '-restart', '1', '-outfile', os.path.join(HERE, 'grst.jpg'), ppm], check=True)
    subprocess.run(['cjpeg', '-quality', '95', '-progressive', '-restart', '1', '-outfile',
                    os.path.join(HERE, 'gprogrst.jpg'), ppm], check=True)
    os.remove(ppm)


main()
