#!/usr/bin/env python3
"""Make the small colour emoji fonts under crates/rf-text/tests/fonts.

They are subsets (a few glyphs each) of real emoji fonts, one per colour
glyph format, so the tests do not depend on installed fonts:

  NotoColrV1-subset.ttf   COLR version 1   from Noto-COLRv1.ttf
  TwemojiColrV0-subset.ttf COLR version 0  from Twemoji.Mozilla.ttf
  NotoCbdt-subset.ttf     CBDT/CBLC (PNG)  from NotoColorEmoji.ttf
  NotoSbix-subset.ttf     sbix (PNG)       the CBDT subset, repacked
  TwemojiSvg-subset.ttf   SVG table        from TwitterColorEmoji-SVGinOT.ttf

Needs fontTools and lxml (pip install fonttools lxml). Run:

  python3 scripts/make_test_emoji_fonts.py <dir with the source fonts>

Sources:
  https://github.com/googlefonts/noto-emoji (tag v2.047, fonts/)
  https://github.com/mozilla/twemoji-colr/releases (v0.7.0)
  https://github.com/13rac1/twemoji-color-font/releases (v15.1.0)
"""

import struct
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables.DefaultTable import DefaultTable

OUT = Path(__file__).resolve().parent.parent / "crates/rf-text/tests/fonts"

# grinning face, red heart, thumbs up, the skin tones, the family members,
# the regional indicators D E J P, rainbow, digit 1, '#', the keycap mark,
# the joiner and both variation selectors, a white flag (rainbow flag)
FULL = (
    [0x1F600, 0x2764, 0x1F44D, 0x1F468, 0x1F469, 0x1F467, 0x1F466, 0x1F308, 0x1F3F3]
    + list(range(0x1F3FB, 0x1F400))
    + [0x1F1E9, 0x1F1EA, 0x1F1EF, 0x1F1F5]
    + [0x31, 0x23, 0x20E3, 0x200D, 0xFE0E, 0xFE0F, 0x20]
)
# pictures are large: fewer glyphs
SMALL = [0x1F600, 0x2764, 0x1F44D, 0x1F3FD, 0x1F1E9, 0x1F1EA, 0x31, 0x20E3, 0x200D, 0xFE0F, 0x20]
TINY = [0x1F600, 0x2764, 0x20]


def make_subset(src, dst, unicodes, drop=()):
    opts = subset.Options()
    opts.layout_features = ["*"]
    opts.name_IDs = [1, 2, 4, 6]
    opts.notdef_outline = True
    opts.glyph_names = False
    opts.drop_tables += list(drop)
    font = TTFont(src)
    s = subset.Subsetter(opts)
    s.populate(unicodes=unicodes)
    s.subset(font)
    font.save(dst)
    print(f"{dst.name}: {dst.stat().st_size} bytes, {font['maxp'].numGlyphs} glyphs")
    return font


def cbdt_to_sbix(src, dst):
    """Repack the PNGs of a CBDT font into an sbix table."""
    font = TTFont(src)
    cbdt, cblc = font["CBDT"], font["CBLC"]
    order = font.getGlyphOrder()
    ppem = cblc.strikes[0].bitmapSizeTable.ppemX
    pngs = {}
    for name, glyph in cbdt.strikeData[0].items():
        m = glyph.metrics
        # sbix: the origin is the bottom left corner of the picture
        pngs[name] = (m.BearingX, m.BearingY - m.height, glyph.imageData)
    offsets = [0]
    body = b""
    for name in order:
        if name in pngs:
            x, y, data = pngs[name]
            body += struct.pack(">hh4s", x, y, b"png ") + data
        offsets.append(len(body))
    head = 4 + 4 * len(offsets)
    strike = struct.pack(">HH", ppem, 72) + b"".join(struct.pack(">L", head + o) for o in offsets) + body
    raw = struct.pack(">HHLL", 1, 1, 1, 12) + strike
    table = DefaultTable("sbix")  # kept as raw bytes
    table.data = raw
    del font["CBDT"], font["CBLC"]
    font["sbix"] = table
    font.save(dst)
    print(f"{dst.name}: {dst.stat().st_size} bytes")


def main():
    src = Path(sys.argv[1])
    find = lambda name: next(src.rglob(name))
    OUT.mkdir(parents=True, exist_ok=True)
    make_subset(find("Noto-COLRv1.ttf"), OUT / "NotoColrV1-subset.ttf", FULL)
    make_subset(find("Twemoji.Mozilla.ttf"), OUT / "TwemojiColrV0-subset.ttf", FULL, drop=["FFTM"])
    make_subset(find("NotoColorEmoji.ttf"), OUT / "NotoCbdt-subset.ttf", SMALL)
    cbdt_to_sbix(OUT / "NotoCbdt-subset.ttf", OUT / "NotoSbix-subset.ttf")
    make_subset(find("TwitterColorEmoji-SVGinOT.ttf"), OUT / "TwemojiSvg-subset.ttf", TINY, drop=["FFTM"])


if __name__ == "__main__":
    main()
