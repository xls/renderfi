#!/bin/sh
# Fetch the Unicode bidi conformance files that the tests of rf-text run in
# full (crates/rf-text/tests/bidi.rs): BidiTest.txt and BidiCharacterTest.txt.
#
#   sh scripts/fetch_unicode_tests.sh
#
# They are 15 MB together, so they are not in the repository: they go to
# third_party/unicode/ (ignored by git). Without them the full tests are
# skipped, and the small samples in crates/rf-text/tests/data still run.
#
# The version must be the one of the tables (scripts/gen_bidi.py writes it
# to crates/rf-text/src/bidi_table.rs). For a new Unicode version, change
# VERSION and the two checksums here.
set -eu

VERSION=18.0.0
BASE="https://www.unicode.org/Public/$VERSION/ucd"
DIR="$(cd "$(dirname "$0")/.." && pwd)/third_party/unicode"

# name and SHA-256 of each file
FILES="
BidiTest.txt 9af2f882a4ab50912e388f069a673b94eacd82fa6d07d20a3ff7f3c759e905aa
BidiCharacterTest.txt 045b24d2c8ab066951bd32fe8c6b4de34647f72b5b1c7df0265f24ab53573e01
"

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

mkdir -p "$DIR"
echo "$FILES" | while read -r name sum; do
    [ -n "$name" ] || continue
    file="$DIR/$name"
    if [ -f "$file" ] && [ "$(sha256 "$file")" = "$sum" ]; then
        echo "$name: already there"
        continue
    fi
    echo "$name: download $BASE/$name"
    curl -fsSL --retry 3 -o "$file.part" "$BASE/$name"
    got="$(sha256 "$file.part")"
    if [ "$got" != "$sum" ]; then
        rm -f "$file.part"
        echo "$name: wrong SHA-256: got $got, expected $sum" >&2
        exit 1
    fi
    mv "$file.part" "$file"
done
echo "The files are in $DIR"
