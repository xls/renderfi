#!/usr/bin/env python3
"""Generate the bidi and Arabic joining tables of rf-text from the Unicode data files.

Run: python3 scripts/gen_bidi.py

Writes:
- crates/rf-text/src/bidi_table.rs: a two-stage table with one property
  byte per code point, the mirrored characters and the paired brackets.
- crates/rf-text/tests/data/BidiTestSample.txt and
  BidiCharacterTestSample.txt: a few hundred lines of the official test
  files, picked by the rules in `class_sample` and `character_sample`.
  The full files (15 MB) are not in the repository: the tests read them
  from third_party/unicode/, see scripts/fetch_unicode_tests.sh.

The data files are fetched and cached like those of gen_grapheme.py.

The property byte:
- bits 0-4: Bidi_Class (the order of CLASSES below)
- bits 5-7: Joining_Type (the order of JOINING below)
"""

import re
import sys

from gen_grapheme import ROOT, byte_rows, fetch, properties, version

FILES = [
    "extracted/DerivedBidiClass.txt",
    "extracted/DerivedJoiningType.txt",
    "BidiMirroring.txt",
    "BidiBrackets.txt",
    "BidiTest.txt",
    "BidiCharacterTest.txt",
]

# The order here is the class number in the table. bidi.rs uses the same
# numbers. L and U come first, so the byte of a plain character is 0.
CLASSES = [
    "L", "R", "AL", "EN", "ES", "ET", "AN", "CS", "NSM", "BN", "B", "S", "WS", "ON",
    "LRE", "LRO", "RLE", "RLO", "PDF", "LRI", "RLI", "FSI", "PDI",
]
JOINING = ["U", "R", "D", "C", "L", "T"]
JOINING_SHIFT = 5

# The long names used by the '@missing' lines of DerivedBidiClass.txt.
LONG = {
    "Left_To_Right": "L",
    "Right_To_Left": "R",
    "Arabic_Letter": "AL",
    "European_Terminator": "ET",
    "Boundary_Neutral": "BN",
}


def stripped(text):
    """The data part of every line: no comments, no empty lines."""
    out = []
    for line in text.splitlines():
        line = line.split("#", 1)[0].strip()
        if line:
            out.append(line)
    return out


def class_sample(lines, groups=60, per_group=2):
    """A sample of BidiTest.txt: its lines come in groups with one result
    (an '@Levels' and an '@Reorder' line, then the class sequences that give
    it). Takes groups spread evenly over the file, and of each the first and
    the last sequences."""
    found = []
    for line in lines:
        if line.startswith("@Levels"):
            found.append([line, "", []])
        elif line.startswith("@Reorder"):
            found[-1][1] = line
        elif not line.startswith("@"):
            found[-1][2].append(line)
    found = [g for g in found if g[2]]
    step = len(found) / groups
    out = []
    for k in range(groups):
        levels, reorder, data = found[int(k * step)]
        picked = data[: per_group - 1] + data[-1:]
        out += [levels, reorder, *dict.fromkeys(picked)]
    return out


def character_sample(lines, head=40, per_kind=12, longest=10):
    """A sample of BidiCharacterTest.txt: the first lines (the examples of
    UAX #9 and the bracket cases written by hand), then short lines spread
    evenly over the file for each kind of text: isolates, embeddings and
    overrides, brackets, and numbers."""
    kinds = [
        {0x2066, 0x2067, 0x2068, 0x2069},
        {0x202A, 0x202B, 0x202C, 0x202D, 0x202E},
        {0x28, 0x29, 0x5B, 0x5D, 0x7B, 0x7D, 0x2329, 0x232A, 0x3008, 0x3009},
        set(range(0x30, 0x3A)) | set(range(0x660, 0x66A)) | {0x2B, 0x2C, 0x2E, 0x24},
    ]
    out = lines[:head]
    rest = lines[head:]
    for kind in kinds:
        short = []
        for line in rest:
            cps = [int(h, 16) for h in line.split(";", 1)[0].split()]
            if len(cps) <= longest and kind & set(cps):
                short.append(line)
        step = len(short) / per_kind
        out += [short[int(k * step)] for k in range(per_kind)]
    return list(dict.fromkeys(out))


def main():
    texts = {name: fetch(name) for name in FILES}
    versions = {version(t) for t in texts.values()}
    if len(versions) != 1:
        sys.exit(f"the cached files have different Unicode versions: {sorted(versions)}")
    uni = versions.pop()

    prop = bytearray(0x110000)
    # Defaults for code points that are not listed, in file order (a later
    # line wins), then the listed ones.
    bidi = texts["extracted/DerivedBidiClass.txt"]
    for m in re.finditer(r"^# @missing: ([0-9A-F]+)\.\.([0-9A-F]+); (\w+)$", bidi, re.M):
        cls = CLASSES.index(LONG[m.group(3)])
        for cp in range(int(m.group(1), 16), int(m.group(2), 16) + 1):
            prop[cp] = cls
    for a, b, (name,) in properties(bidi):
        for cp in range(a, b + 1):
            prop[cp] = CLASSES.index(name)
    for a, b, (name,) in properties(texts["extracted/DerivedJoiningType.txt"]):
        for cp in range(a, b + 1):
            prop[cp] |= JOINING.index(name) << JOINING_SHIFT

    # bidi.rs relies on these facts.
    assert all(prop[cp] == 0 for cp in range(0x41, 0x5B))
    # no character below U+0590 is R, AL, AN or an RTL control
    rtl = {CLASSES.index(c) for c in ("R", "AL", "AN", "RLE", "RLO", "RLI", "FSI")}
    assert min(cp for cp in range(0x110000) if prop[cp] & 31 in rtl) == 0x590

    mirror = []
    for a, _, fields in properties(texts["BidiMirroring.txt"]):
        mirror.append((a, int(fields[0], 16)))
    mirror.sort()
    brackets = []
    for a, _, fields in properties(texts["BidiBrackets.txt"]):
        if fields[1] != "n":
            brackets.append((a, int(fields[0], 16), fields[1] == "o"))
    brackets.sort()

    # Two stages. Everything from `limit` on has the property byte 0, but
    # for the tail ranges that are checked here and coded in bidi.rs.
    top = max(cp for cp in range(0xE0000) if prop[cp])
    limit = (top | 0xFF) + 1
    bn = CLASSES.index("BN")
    for cp in range(limit, 0x110000):
        plain = 0
        if cp & 0xFFFE == 0xFFFE or 0xE0000 <= cp <= 0xE0FFF:
            plain = bn
        if 0xE0100 <= cp <= 0xE01EF:
            plain = CLASSES.index("NSM") | JOINING.index("T") << JOINING_SHIFT
        if cp in (0xE0001, *range(0xE0020, 0xE0080)):
            plain = bn | JOINING.index("T") << JOINING_SHIFT
        assert prop[cp] == plain, hex(cp)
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

    size = len(stage1) + 256 * len(blocks) + 8 * len(mirror) + 12 * len(brackets)
    src = [
        "// Generated by scripts/gen_bidi.py. Do not edit.",
        f"// Unicode {uni}.",
        f"// Table size: {size} bytes ({len(stage1)} stage 1 + {len(blocks)} blocks of 256",
        f"// + {len(mirror)} mirror pairs + {len(brackets)} brackets).",
        "",
        "/// The Unicode version of the tables.",
        f'pub const UNICODE_VERSION: &str = "{uni}";',
        "",
        "/// Code points from here on are not in the table.",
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
        "/// (character, its mirror image), sorted (Bidi_Mirroring_Glyph).",
        "#[rustfmt::skip]",
        f"pub(crate) static MIRROR: [(u32, u32); {len(mirror)}] = [",
    ]
    for i in range(0, len(mirror), 8):
        src.append("    " + ", ".join(f"(0x{a:X}, 0x{b:X})" for a, b in mirror[i : i + 8]) + ",")
    src += [
        "];",
        "",
        "/// (bracket, the other bracket of the pair, is the opening one), sorted.",
        "#[rustfmt::skip]",
        f"pub(crate) static BRACKETS: [(u32, u32, bool); {len(brackets)}] = [",
    ]
    for i in range(0, len(brackets), 5):
        row = ", ".join(f"(0x{a:X}, 0x{b:X}, {str(o).lower()})" for a, b, o in brackets[i : i + 5])
        src.append("    " + row + ",")
    src += ["];", ""]
    out = ROOT / "crates/rf-text/src/bidi_table.rs"
    out.write_text("\n".join(src))
    print(f"{out}: Unicode {uni}, {size} bytes", file=sys.stderr)

    for name, sample in (("BidiTest", class_sample), ("BidiCharacterTest", character_sample)):
        lines = [f"# A sample of {name}.txt, Unicode {uni}, made by scripts/gen_bidi.py."]
        lines += sample(stripped(texts[name + ".txt"]))
        out = ROOT / "crates/rf-text/tests/data" / (name + "Sample.txt")
        out.write_text("\n".join(lines) + "\n", encoding="utf-8")
        print(f"{out}: {len(lines) - 1} lines, {out.stat().st_size} bytes", file=sys.stderr)


if __name__ == "__main__":
    main()
