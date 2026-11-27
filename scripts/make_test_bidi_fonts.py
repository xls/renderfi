#!/usr/bin/env python3
"""Make the small Arabic and Hebrew fonts under crates/rf-text/tests/fonts.

They are subsets of Noto fonts (OFL 1.1, see assets/fonts/OFL.txt), so the
right-to-left tests and goldens do not depend on installed fonts:

  NotoSansArabicUI-subset.ttf  from NotoSansArabicUI-Regular.ttf
  NotoSansHebrew-subset.ttf    from NotoSansHebrew-Regular.ttf

The Arabic font is the UI face: its joining forms are single substitutions
(init, medi, fina), lam-alef is a ligature (rlig), and marks are placed by
GPOS mark-to-base, mark-to-ligature and mark-to-mark. That is the set of
lookups rf-text handles.

Needs fontTools (pip install fonttools). Run:

  python3 scripts/make_test_bidi_fonts.py <dir with the source fonts>

Sources: https://github.com/notofonts/arabic and
https://github.com/notofonts/hebrew (or the noto-fonts package of a distro,
e.g. /usr/share/fonts/noto).
"""

import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

OUT = Path(__file__).resolve().parent.parent / "crates/rf-text/tests/fonts"

# space, the Arabic letters and marks, comma, semicolon, question mark,
# tatweel, the Arabic-Indic digits, superscript alef, and the Persian
# letters peh, tcheh, jeh, keheh, gaf and farsi yeh
ARABIC = (
    [0x20, 0x60C, 0x61B, 0x61F, 0x670, 0x67E, 0x686, 0x698, 0x6A9, 0x6AF, 0x6CC]
    + list(range(0x621, 0x63B))
    + list(range(0x640, 0x653))
    + list(range(0x660, 0x66A))
)
# space, the Hebrew letters, the points, maqaf, and shin and sin dots
HEBREW = [0x20, 0x5BE, 0x5C1, 0x5C2] + list(range(0x5B0, 0x5BD)) + list(range(0x5D0, 0x5EB))

FONTS = [
    ("NotoSansArabicUI-Regular.ttf", "NotoSansArabicUI-subset.ttf", ARABIC),
    ("NotoSansHebrew-Regular.ttf", "NotoSansHebrew-subset.ttf", HEBREW),
]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    src = Path(sys.argv[1])
    for name, out_name, chars in FONTS:
        font = TTFont(src / name)
        opts = subset.Options()
        opts.layout_features = ["*"]
        opts.hinting = False
        opts.notdef_outline = True
        opts.name_IDs = [1, 2, 13, 14]
        opts.drop_tables += ["DSIG"]
        sub = subset.Subsetter(opts)
        sub.populate(unicodes=chars)
        sub.subset(font)
        out = OUT / out_name
        font.save(out)
        print(f"{out}: {out.stat().st_size} bytes", file=sys.stderr)


if __name__ == "__main__":
    main()
