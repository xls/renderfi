#!/bin/sh
# Build the important combinations of Cargo features with `cargo check`:
# each crate with no default features, each feature alone on top of none,
# the slim and the game presets, and everything. Run it before a release
# (it is not part of `cargo test`). See docs/guide/slim-builds.md.
#
# Usage:
#   scripts/check_features.sh           # the checks
#   scripts/check_features.sh size      # the checks, then the size table:
#                                       # hello, game HUD and slim with the
#                                       # `slim` profile, the modeler and the
#                                       # C library with `dist`; it fails
#                                       # when a build is over its limit
#   scripts/check_features.sh size-only # the size table without the checks
#
# CARGO_BUILD_JOBS limits the parallel jobs, as for any cargo command.
set -eu
cd "$(dirname "$0")/.."

# The size limits in bytes (the table it prints is in MiB, bytes / 1048576): a little above the sizes of
# docs/guide/slim-builds.md. A change that makes a small build bigger
# fails here: make it smaller, or put the feature behind a Cargo feature,
# or (when the growth is worth it) raise the limit and update the table.
# Look first where the bytes went (scripts/bloat.py): code with one copy
# per type costs the most. 2026-12-03: the limits stayed, the builds went
# down by 417 KB (the Vulkan shaders are packed, and the sorts that are
# small or seldom share one sort, rf_util::sort), to hello 5,610,168,
# slim 6,050,688 and game HUD 5,633,496 bytes.
# 2026-12-11: the limits are the sizes then plus about 1%: hello 5,758,744,
# slim 6,229,184 and game HUD 5,957,192 bytes. The growth of the core since
# 2026-12-03 is accepted: content far from the view costs nothing (the
# culling of lifted and transformed boxes), the layout and text parity
# fixes, new CSS (scroll-state queries), and paste, autofill and screen
# reader requests on the app's input path. Code a small build does not
# need was taken out first: the HTML preset, the part report and screen
# reader requests stay out of builds without their features, the Liquid
# Glass material is gone, and the widgets' default look has no comments.
# The game HUD also has its sound now (rf-audio, feature `sound`).
HELLO_LIMIT=5817000
SLIM_LIMIT=6292000
GAME_HUD_LIMIT=6017000

failed=0
check() {
    echo "== cargo check $*"
    if ! cargo check -q "$@"; then
        echo "FAILED: cargo check $*"
        failed=1
    fi
}

# check_crate <package> <feature>...: no default features, then each
# feature alone, then the defaults.
check_crate() {
    pkg=$1
    shift
    check -p "$pkg" --no-default-features
    for f in "$@"; do
        check -p "$pkg" --no-default-features --features "$f"
    done
    check -p "$pkg"
}

if [ "${1:-}" != size-only ]; then
check_crate rf-image jpeg webp gif tiff bmp ico tga qoi psd hdr dds
check_crate rf-text bidi color-emoji system-fonts hyphenation
check_crate rf-render cpu-renderer svg-filters
check_crate renderfi cpu-renderer default-fonts font-sans font-sans-bold font-mono bidi color-emoji system-fonts hyphenation components sandbox html-preset contenteditable observers virtual-lists inspect accessibility animations motion-path svg-filters images jpeg intl intl-locales
check_crate rf-intl locales
check_crate rf-widgets basic tree-view data-grid property-grid dock pickers code-editor skins autofill
check_crate rf-services autofill
check_crate rf-access bridge
check_crate rf-app cpu-renderer tools accessibility remote-inspect
check_crate rf-testkit cpu-renderer
check_crate rf-inspect agent cpu-renderer remote
check_crate modeler cpu-renderer
check_crate rf-capi cpu-renderer widgets code-editor node-graph lsp tools accessibility images font-sans store net router intl remote-inspect
check_crate rf-store ui widgets charts sqlite
check_crate rf-terminal
check_crate rf-video gstreamer

# the presets of the guide
check -p slim-builds                          # core + basic widgets, no tools, no CPU renderer, PNG and JPEG
check -p game-hud --no-default-features       # core only, no widgets, no tools, no CPU renderer
check -p game-hud --features shots            # ... with its screenshots (the CPU renderer)
check -p rf-capi --no-default-features --features font-sans,animations   # the slimmest C library
check --workspace --all-targets               # everything

if [ "$failed" != 0 ]; then
    echo "some feature combinations do not build"
    exit 1
fi
echo "all feature combinations build"
fi

case "${1:-}" in size | size-only) ;; *) exit 0 ;; esac

# ---- the size table ---------------------------------------------------------
# Each package by itself (so its features are its own). The small builds
# use the `slim` profile (dist, optimized for size, panic = "abort"); the
# modeler and the C library `dist`. Resident memory is the peak (VmHWM,
# Linux) while the app runs for two seconds on the headless platform, so
# no window opens on the screen. (A build without the CPU renderer draws
# no pixels there: its frames fail, which costs nothing.)
target=${CARGO_TARGET_DIR:-target}
cargo build -q --profile slim -p slim-builds
# the game preset: core renderfi with the sound, without the tuning panel
# (rf-widgets), which is on in the game's normal builds
cargo build -q --profile slim -p game-hud --no-default-features --features sound
cargo build -q --profile dist -p modeler
row() {
    bin=$target/$2
    RF_PLATFORM=headless RF_AUTOCLOSE_MS=2500 "$bin" >/dev/null 2>&1 &
    pid=$!
    sleep 2
    rss=$(awk '/VmHWM/ { print $2 }' "/proc/$pid/status" 2>/dev/null || echo 0)
    wait "$pid" || true
    awk -v name="$1" -v size="$(wc -c <"$bin")" -v rss="${rss:-0}" \
        'BEGIN { printf "| %-8s | %6.2f MiB | %6.1f MiB |\n", name, size / 1048576, rss / 1024 }'
}
echo "| build    |  binary   | resident  |"
echo "|----------|-----------|-----------|"
row hello slim/hello
row game-hud slim/game-hud
row slim slim/slim
row full dist/modeler

cargo build -q --profile dist -p rf-capi
full=$(wc -c <"$target/dist/librenderfi_c.so")
cargo build -q --profile slim -p rf-capi --no-default-features --features font-sans,animations
slim=$(wc -c <"$target/slim/librenderfi_c.so")
awk -v full="$full" -v slim="$slim" 'BEGIN { printf "librenderfi_c.so: %.2f MiB with every feature (dist), %.2f MiB with font-sans,animations (slim)\n", full / 1048576, slim / 1048576 }'

# ---- the limits ---------------------------------------------------------------
over=0
limit() {
    size=$(wc -c <"$target/$1")
    if [ "$size" -gt "$2" ]; then
        echo "FAILED: $1 is $size bytes, over its limit of $2 (see the top of $0)"
        over=1
    fi
}
limit slim/hello "$HELLO_LIMIT"
limit slim/slim "$SLIM_LIMIT"
limit slim/game-hud "$GAME_HUD_LIMIT"
[ "$over" = 0 ] || exit 1
echo "all builds are within their size limits"
