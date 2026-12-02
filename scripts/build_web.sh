#!/bin/sh
# Build a renderfi app for the web.
#
#   scripts/build_web.sh <package> [binary] [cargo arguments]
#   scripts/build_web.sh showcase
#   scripts/build_web.sh game-hud
#   scripts/build_web.sh web-hello
#
# Writes out/web/<package>/ with:
#   index.html    the page (web/index.html with the package as its title)
#   renderfi.js   the loader (web/renderfi.js)
#   app.wasm      the program, for wasm32-unknown-unknown
#   assets/       the package's assets folder, when it has one (for apps
#                 that load files from the page with HttpAssets)
#   ...           the files the package lists in `web.files`, each line
#                 "<place in the page's folder> <file, from the package>"
# and prints the size of app.wasm, as it is and gzipped.
#
# Then: python3 scripts/serve_web.py out/web/<package>
#
# More arguments go to cargo (`--no-default-features`, `--features x`), and
# RF_WEB_NAME names the folder under out/web when it is not the package's
# name (two builds of one package).
#
# RF_WEB_PROFILE picks the Cargo profile (default `web`: optimized for size,
# see Cargo.toml; `release` builds faster). `wasm-opt` makes the file
# smaller still when it is installed; without it that step is skipped.
# See docs/platforms/web.md.
#
# It builds the project of the folder it runs in: the renderfi workspace,
# or an app's own project (run renderfi's script from the app's folder;
# out/web goes there). A project without a `web` profile gets `release`.
set -e
# the loader, the page and the helpers come from renderfi
rf_root="$(cd "$(dirname "$0")/.." && pwd)"
package=$1
[ -n "$package" ] || { echo "usage: scripts/build_web.sh <package> [binary] [cargo arguments]" >&2; exit 2; }
binary=${2:-$package}
shift
[ $# -gt 0 ] && shift
name=${RF_WEB_NAME:-$package}
# the `web` profile is renderfi's (Cargo.toml); another project may have none
root_manifest=$(cargo locate-project --workspace --message-format plain)
if [ -n "${RF_WEB_PROFILE:-}" ]; then
    profile=$RF_WEB_PROFILE
elif grep -q '^\[profile\.web\]' "$root_manifest"; then
    profile=web
else
    profile=release
fi

. "$rf_root/scripts/web_env.sh"
web_toolchain || exit 1

cargo build --profile "$profile" --target "$WEB_TARGET" -p "$package" --bin "$binary" "$@"

# (the folder of a profile has the profile's name; `dev` is in `debug`)
target_dir=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')
built=${CARGO_TARGET_DIR:-$target_dir}/$WEB_TARGET/$([ "$profile" = dev ] && echo debug || echo "$profile")/$binary.wasm
[ -f "$built" ] || { echo "build_web: $built is missing" >&2; exit 1; }

out=out/web/$name
mkdir -p "$out"
if command -v wasm-opt >/dev/null 2>&1; then
    # the WebAssembly features rustc's wasm32 target uses by default:
    # wasm-opt rejects a file that uses features it was not told about
    wasm-opt -Oz \
        --enable-bulk-memory --enable-bulk-memory-opt --enable-nontrapping-float-to-int \
        --enable-sign-ext --enable-mutable-globals --enable-multivalue --enable-reference-types \
        "$built" -o "$out/app.wasm"
    echo "build_web: wasm-opt -Oz"
else
    cp "$built" "$out/app.wasm"
    echo "build_web: wasm-opt is not installed (the file stays as rustc made it)"
fi
cp "$rf_root/web/renderfi.js" "$out/renderfi.js"
sed "s|<title>renderfi</title>|<title>$name</title>|" "$rf_root/web/index.html" > "$out/index.html"

# the package's folder, from Cargo
manifest=$(cargo metadata --no-deps --format-version 1 | python3 -c '
import json, sys
name = sys.argv[1]
for p in json.load(sys.stdin)["packages"]:
    if p["name"] == name:
        print(p["manifest_path"])
' "$package")
folder=$(dirname "$manifest")
if [ -d "$folder/assets" ]; then
    rm -rf "$out/assets"
    cp -r "$folder/assets" "$out/assets"
fi
if [ -f "$folder/web.files" ]; then
    grep -v '^#' "$folder/web.files" | while read -r place file; do
        [ -n "$place" ] || continue
        mkdir -p "$out/$(dirname "$place")"
        cp "$folder/$file" "$out/$place"
    done
fi

# the list of apps for serve_web.py's default folder
{
    echo '<!doctype html><meta charset="utf-8"><title>renderfi web builds</title><body style="font: 16px system-ui; margin: 2em"><h1>renderfi web builds</h1><ul>'
    for dir in out/web/*/; do
        name=$(basename "$dir")
        echo "<li><a href=\"$name/\">$name</a></li>"
    done
    echo '</ul>'
} > out/web/index.html

raw=$(wc -c < "$out/app.wasm")
zipped=$(gzip -9 -c "$out/app.wasm" | wc -c)
echo "build_web: $out/app.wasm: $raw bytes, $zipped bytes gzipped"
echo "build_web: python3 $rf_root/scripts/serve_web.py $out   # then open http://localhost:8000/"
