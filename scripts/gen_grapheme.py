#!/usr/bin/env python3
"""Generate the grapheme cluster tables of rf-text from the Unicode data files.

Run: python3 scripts/gen_grapheme.py

Writes:
- crates/rf-text/src/grapheme_table.rs: a two-stage table with one property
  byte per code point, plus two small range tables for rare emoji properties.
- crates/rf-text/tests/data/GraphemeBreakTest.txt: the official test file
  without its comments.

The data files come from https://www.unicode.org/Public/UCD/latest/ucd/ .
They are downloaded once into a cache directory under the system temp
directory. Delete that directory to fetch a newer Unicode version.

The property byte:
- bits 0-3: Grapheme_Cluster_Break class (the order of GCB below)
- bit 4:    Extended_Pictographic
- bits 5-6: Indic_Conjunct_Break (0 none, 1 Consonant, 2 Linker, 3 Extend)
- bit 7:    Emoji_Presentation
"""

import re
import sys
import tempfile
import urllib.request
from pathlib import Path

BASE = "https://www.unicode.org/Public/UCD/latest/ucd/"
FILES = [
    "auxiliary/GraphemeBreakProperty.txt",
    "emoji/emoji-data.txt",
    "DerivedCoreProperties.txt",
    "auxiliary/GraphemeBreakTest.txt",
]
CACHE = Path(tempfile.gettempdir()) / "renderfi-ucd-cache"
ROOT = Path(__file__).resolve().parent.parent

# The order here is the class number in the table. grapheme.rs uses the same
# numbers.
GCB = [
    "Other", "CR", "LF", "Control", "Extend", "ZWJ", "Regional_Indicator",
    "Prepend", "SpacingMark", "L", "V", "T", "LV", "LVT",
]
INCB = ["None", "Consonant", "Linker", "Extend"]
EXT_PICT = 0x10
INCB_SHIFT = 5
EMOJI_PRESENTATION = 0x80


def fetch(name):
    """The text of one data file. Downloads it when it is not in the cache."""
    path = CACHE / name.replace("/", "_")
    if not path.exists():
        CACHE.mkdir(parents=True, exist_ok=True)
        print(f"download {BASE + name}", file=sys.stderr)
        with urllib.request.urlopen(BASE + name) as response:
            data = response.read()
        tmp = path.with_suffix(".part")
        tmp.write_bytes(data)
        tmp.rename(path)
    return path.read_text(encoding="utf-8")


def version(text):
    """The Unicode version from the file header.

    Most files start with '# Name-18.0.0.txt'. emoji-data.txt has a line
    '# Version: 18.0.0' instead.
    """
    head = text[:1000]
    m = re.match(r"# \S+-(\d+\.\d+\.\d+)\.txt", head) or re.search(r"^# Version: (\d+\.\d+\.\d+)$", head, re.M)
    if not m:
        sys.exit("no Unicode version in the file header")
    return m.group(1)


def properties(text):
    """Yield (first, last, fields) for each data line. Comments are dropped."""
    for line in text.splitlines():
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        fields = [f.strip() for f in line.split(";")]
        first, _, last = fields[0].partition("..")
        yield int(first, 16), int(last or first, 16), fields[1:]


def ranges(cps):
    """Sorted code points -> merged (first, last) ranges."""
    out = []
    for cp in sorted(cps):
        if out and out[-1][1] == cp - 1:
            out[-1][1] = cp
        else:
            out.append([cp, cp])
    return out


def byte_rows(data, per_line=32):
    return [
        "    " + ",".join(str(b) for b in data[i : i + per_line]) + ","
        for i in range(0, len(data), per_line)
    ]


def range_table(name, doc, rs):
    lines = [f"/// {doc}", "#[rustfmt::skip]", f"pub(crate) static {name}: [(u32, u32); {len(rs)}] = ["]
    for i in range(0, len(rs), 6):
        lines.append("    " + ", ".join(f"(0x{a:X}, 0x{b:X})" for a, b in rs[i : i + 6]) + ",")
    lines.append("];")
    return lines


def main():
    texts = {name: fetch(name) for name in FILES}
    versions = {version(t) for t in texts.values()}
    if len(versions) != 1:
        sys.exit(f"the cached files have different Unicode versions: {sorted(versions)}")
    uni = versions.pop()

    prop = bytearray(0x110000)
    for a, b, (name,) in properties(texts["auxiliary/GraphemeBreakProperty.txt"]):
        for cp in range(a, b + 1):
            prop[cp] |= GCB.index(name)

    emoji = set()
    modifier = set()
    modifier_base = set()
    for a, b, (name,) in properties(texts["emoji/emoji-data.txt"]):
        cps = range(a, b + 1)
        if name == "Emoji":
            emoji.update(cps)
        elif name == "Emoji_Modifier":
            modifier.update(cps)
        elif name == "Emoji_Modifier_Base":
            modifier_base.update(cps)
        elif name == "Extended_Pictographic":
            for cp in cps:
                prop[cp] |= EXT_PICT
        elif name == "Emoji_Presentation":
            for cp in cps:
                prop[cp] |= EMOJI_PRESENTATION

    for a, b, fields in properties(texts["DerivedCoreProperties.txt"]):
        if fields[0] == "InCB":
            for cp in range(a, b + 1):
                prop[cp] |= INCB.index(fields[1]) << INCB_SHIFT

    # grapheme.rs relies on these facts. Stop when a new Unicode version
    # breaks one of them.
    gcb_of = lambda cp: GCB[prop[cp] & 15]
    incb_of = lambda cp: INCB[prop[cp] >> INCB_SHIFT & 3]
    for cp in range(0x110000):
        if prop[cp] & EXT_PICT or incb_of(cp) == "Consonant":
            assert gcb_of(cp) == "Other", hex(cp)
        if incb_of(cp) == "Linker":
            assert gcb_of(cp) in ("Other", "Extend"), hex(cp)
        if incb_of(cp) == "Extend":
            assert gcb_of(cp) in ("Extend", "ZWJ"), hex(cp)
        if 0x20 <= cp < 0x7F:
            assert prop[cp] == 0, hex(cp)
    assert all(prop[cp] & 15 == GCB.index("Control") for cp in (*range(0x20), 0x7F) if cp not in (10, 13))
    assert ranges(modifier) == [[0x1F3FB, 0x1F3FF]]
    ri = [cp for cp in range(0x110000) if gcb_of(cp) == "Regional_Indicator"]
    assert ranges(ri) == [[0x1F1E6, 0x1F1FF]]
    assert sorted(cp for cp in emoji if cp < 0x80) == sorted(map(ord, "#*0123456789"))

    # Two stages. Everything from `limit` on has the property byte 0.
    top = max(cp for cp in range(0x110000) if prop[cp])
    limit = (top | 0xFF) + 1
    blocks = []
    index = {}
    stage1 = []
    for start in range(0, limit, 256):
        block = bytes(prop[start : start + 256])
        if block not in index:
            index[block] = len(blocks)
            blocks.append(block)
        stage1.append(index[block])
    assert len(blocks) <= 256

    emoji_ranges = ranges(emoji)
    base_ranges = ranges(modifier_base)
    size = len(stage1) + 256 * len(blocks) + 8 * (len(emoji_ranges) + len(base_ranges))

    src = [
        "// Generated by scripts/gen_grapheme.py. Do not edit.",
        f"// Unicode {uni}.",
        f"// Table size: {size} bytes ({len(stage1)} stage 1 + {len(blocks)} blocks of 256",
        f"// + {len(emoji_ranges)} emoji ranges + {len(base_ranges)} modifier base ranges of 8).",
        "",
        "/// The Unicode version of the tables.",
        f'pub const UNICODE_VERSION: &str = "{uni}";',
        "",
        "/// Code points from here on have the property byte 0.",
        f"pub(crate) const LIMIT: u32 = 0x{limit:X};",
        "",
        "/// Code point >> 8 -> block number.",
        "#[rustfmt::skip]",
        f"pub(crate) static STAGE1: [u8; {len(stage1)}] = [",
        *byte_rows(stage1),
        "];",
        "",
        "/// Block number -> one property byte per code point.",
        "#[rustfmt::skip]",
        f"pub(crate) static BLOCKS: [[u8; 256]; {len(blocks)}] = [",
    ]
    for block in blocks:
        src += ["    [", *("    " + row for row in byte_rows(block)), "    ],"]
    src += [
        "];",
        "",
        *range_table("EMOJI", "Characters with Emoji=Yes, sorted.", emoji_ranges),
        "",
        *range_table("EMOJI_MODIFIER_BASE", "Characters with Emoji_Modifier_Base=Yes, sorted.", base_ranges),
        "",
    ]
    out = ROOT / "crates/rf-text/src/grapheme_table.rs"
    out.write_text("\n".join(src))
    print(f"{out}: Unicode {uni}, {size} bytes", file=sys.stderr)

    # The test file: keep only the data part of each line.
    tests = [f"# GraphemeBreakTest, Unicode {uni}. Comments removed by scripts/gen_grapheme.py."]
    for line in texts["auxiliary/GraphemeBreakTest.txt"].splitlines():
        line = line.split("#", 1)[0].strip()
        if line:
            tests.append(" ".join(line.split()))
    out = ROOT / "crates/rf-text/tests/data/GraphemeBreakTest.txt"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(tests) + "\n", encoding="utf-8")
    print(f"{out}: {len(tests) - 1} tests, {out.stat().st_size} bytes", file=sys.stderr)


if __name__ == "__main__":
    main()
