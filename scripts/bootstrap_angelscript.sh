#!/bin/sh
# Get AngelScript for the example script host (examples/angelscript). It
# downloads the SDK zip named in third_party/angelscript.lock, checks its
# SHA-256 and unpacks it into third_party/angelscript (git-ignored). Nothing
# happens when that version is there already. Needs curl or wget, and unzip
# or python3.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
lock="$root/third_party/angelscript.lock"
dir="$root/third_party/angelscript"
url=$(sed -n 's/^url *= *//p' "$lock")
version=$(sed -n 's/^version *= *//p' "$lock")
sha=$(sed -n 's/^sha256 *= *//p' "$lock")
if [ -f "$dir/.version" ] && [ "$(cat "$dir/.version")" = "$version" ]; then
    echo "angelscript $version is there"
    exit 0
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
zip="$tmp/angelscript.zip"
if command -v curl >/dev/null 2>&1; then
    curl -fsSL -o "$zip" "$url"
elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$zip" "$url"
else
    echo "bootstrap_angelscript: need curl or wget" >&2
    exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
    got=$(sha256sum "$zip" | cut -d' ' -f1)
else
    got=$(shasum -a 256 "$zip" | cut -d' ' -f1)
fi
if [ "$got" != "$sha" ]; then
    echo "bootstrap_angelscript: the download has SHA-256 $got, the lock file wants $sha" >&2
    exit 1
fi
mkdir -p "$tmp/x"
if command -v unzip >/dev/null 2>&1; then
    unzip -q "$zip" -d "$tmp/x"
else
    python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' "$zip" "$tmp/x"
fi
rm -rf "$dir"
mkdir -p "$dir"
mv "$tmp/x/sdk" "$dir/sdk"
echo "$version" > "$dir/.version"
echo "angelscript $version in third_party/angelscript"
