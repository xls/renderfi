#!/usr/bin/env python3
"""Make the WebP test files and their reference images.

Needs ImageMagick 7 (with libwebp) and ffmpeg. Run from this folder:
    python3 gen_webp.py
Still images are encoded by magick. Animations are put together here
from single frames (so offsets, blend and dispose are what we choose),
and the reference frames come from ffmpeg's animated WebP decoder,
stacked top to bottom in one PNG.
"""

import os
import struct
import subprocess
import tempfile

TMP = tempfile.mkdtemp()


def run(*args):
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def magick(*args):
    run("magick", *args)


def chunks(data):
    """The (fourcc, payload) chunks of a RIFF WebP file."""
    assert data[:4] == b"RIFF" and data[8:12] == b"WEBP"
    pos, out = 12, []
    while pos + 8 <= len(data):
        fourcc = data[pos:pos + 4]
        n = struct.unpack("<I", data[pos + 4:pos + 8])[0]
        out.append((fourcc, data[pos + 8:pos + 8 + n]))
        pos += 8 + n + (n & 1)
    return out


def chunk(fourcc, payload):
    pad = b"\0" if len(payload) & 1 else b""
    return fourcc + struct.pack("<I", len(payload)) + payload + pad


def riff(body):
    return b"RIFF" + struct.pack("<I", 4 + len(body)) + b"WEBP" + body


def u24(v):
    return struct.pack("<I", v)[:3]


def frame_bits(src, *opts):
    """Encode one frame with magick; return its image chunks (ALPH, VP8, VP8L)."""
    out = os.path.join(TMP, "f.webp")
    magick(src, *opts, out)
    with open(out, "rb") as f:
        cs = chunks(f.read())
    return b"".join(chunk(c, p) for c, p in cs if c in (b"ALPH", b"VP8 ", b"VP8L"))


def animation(name, w, h, frames, loops=0, bg=0xFF0000FF):
    """frames: (src, x, y, w, h, ms, blend, dispose, magick options)."""
    body = chunk(b"VP8X", bytes([0x12, 0, 0, 0]) + u24(w - 1) + u24(h - 1))
    body += chunk(b"ANIM", struct.pack("<IH", bg, loops))
    for src, x, y, fw, fh, ms, blend, dispose, opts in frames:
        flags = (0 if blend else 2) | (1 if dispose else 0)
        head = u24(x // 2) + u24(y // 2) + u24(fw - 1) + u24(fh - 1) + u24(ms) + bytes([flags])
        body += chunk(b"ANMF", head + frame_bits(src, *opts))
    with open(name, "wb") as f:
        f.write(riff(body))
    # ffmpeg composites like libwebp: transparent start, no background colour.
    pattern = os.path.join(TMP, "r%02d.png")
    run("ffmpeg", "-y", "-c:v", "webp_anim", "-i", name, "-fps_mode", "passthrough", "-pix_fmt", "rgba", pattern)
    refs = [os.path.join(TMP, "r%02d.png" % (i + 1)) for i in range(len(frames))]
    magick(*refs, "-append", "-strip", "-define", "png:compression-level=9", name.replace(".webp", "_ref.png"))


def src(name, *args):
    path = os.path.join(TMP, name)
    magick(*args, path)
    return path


LL = ["-define", "webp:lossless=true", "-define", "webp:exact=true", "-define", "webp:method=6"]
LOSSY = ["-quality", "70", "-define", "webp:alpha-quality=100"]


def still(name, source, opts, ref=True):
    magick(source, *opts, name)
    if ref:
        magick(name, "-strip", "-define", "png:compression-level=9", name.replace(".webp", "_ref.png"))


# Lossless: a photo (predictor, colour transform, subtract green), alpha,
# and palettes of 2, 4 and 16 colours (pixel bundling 8, 4 and 2 per pixel).
still("ll_photo.webp", src("photo.png", "rose:", "-crop", "32x24+18+10", "+repage"), LL)
still("ll_alpha.webp", src("alpha.png", "-size", "24x24", "gradient:red-blue", "(", "-size", "24x24", "radial-gradient:white-none", ")",
                           "-compose", "CopyOpacity", "-composite"), LL)
still("ll_pal2.webp", src("p2.png", "-size", "37x9", "pattern:checkerboard", "-colors", "2"), LL)
still("ll_pal4.webp", src("p4.png", "rose:", "-crop", "33x20+20+10", "+repage", "-colors", "4"), LL)
still("ll_pal16.webp", src("p16.png", "rose:", "-crop", "29x18+10+10", "+repage", "-colors", "16"), LL)

# Lossy: plain, and with alpha (VP8L-compressed, filtered ALPH chunk).
still("lossy.webp", src("lossy.png", "rose:", "-crop", "40x30+15+8", "+repage"), LOSSY)
still("lossy_alpha.webp", src("lalpha.png", "rose:", "-crop", "36x26+20+12", "+repage", "(", "-size", "36x26", "radial-gradient:white-none", ")",
                              "-compose", "CopyOpacity", "-composite"), LOSSY + ["-define", "webp:alpha-filter=best"])

# Animations: 4 frames with offsets, both blend modes and both disposals.
bg = src("bg.png", "-size", "24x20", "gradient:yellow-green")
a1 = src("a1.png", "-size", "10x8", "xc:#3060C080")
a2 = src("a2.png", "-size", "8x8", "radial-gradient:red-none")
a3 = src("a3.png", "-size", "12x6", "gradient:#00FF0040-#FF00FFC0", "-alpha", "on")
frames = [
    (bg, 0, 0, 24, 20, 100, False, False),
    (a1, 4, 6, 10, 8, 50, True, True),
    (a2, 12, 2, 8, 8, 0, True, False),
    (a3, 2, 10, 12, 6, 70, False, False),
]
animation("anim_ll.webp", 24, 20, [f + (LL,) for f in frames], loops=3)
animation("anim_lossy.webp", 24, 20, [f + (LOSSY,) for f in frames[:2]] + [f + (LL,) for f in frames[2:]])
