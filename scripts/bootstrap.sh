#!/bin/sh
# Get the third-party code renderfi builds with: today only fatmap, the CPU
# renderer (C). It clones the repository named in third_party/fatmap.lock into
# third_party/fatmap and checks out the pinned commit. Run it once after
# cloning renderfi, and again after the lock file changes. A clone that is
# already there is fetched and moved to the pinned commit; local changes in it
# stop the script.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
lock="$root/third_party/fatmap.lock"
dir="$root/third_party/fatmap"
url=$(sed -n 's/^url *= *//p' "$lock")
commit=$(sed -n 's/^commit *= *//p' "$lock")
if [ ! -d "$dir/.git" ] && [ ! -f "$dir/.git" ]; then
    git clone --quiet "$url" "$dir"
fi
if [ -n "$(git -C "$dir" status --porcelain)" ]; then
    echo "third_party/fatmap has local changes; commit or remove them first" >&2
    exit 1
fi
if ! git -C "$dir" cat-file -e "$commit^{commit}" 2>/dev/null; then
    git -C "$dir" fetch --quiet origin
fi
git -C "$dir" checkout --quiet --detach "$commit"
echo "fatmap at $(git -C "$dir" log -1 --format='%h %s' | cut -c1-72)"
