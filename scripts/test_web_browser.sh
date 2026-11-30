#!/bin/sh
# Test the modeler's web build in a real browser: headless Chromium.
#
#   scripts/test_web_browser.sh             # build the modeler, then test it
#   scripts/test_web_browser.sh --no-build  # test the build in out/web/modeler
#
# Deno runs web/tests/browser.mjs: it serves the build on a free port of
# this machine (scripts/serve_web.py), starts Chromium without a window
# (--headless=new) and works with the page through the DevTools protocol,
# as a user does: File > Open with the mouse and a GLB in the browser's
# file picker, a GLB dropped onto the outliner, File > Save as a download,
# and Ctrl+O. Each must work, and the console must have no error.
# Pictures of each step are in out/web/test/browser/.
#
# Chromium is found on the PATH (chromium, google-chrome, ...), or named by
# RF_CHROMIUM. RF_CHROMIUM_FLAGS replaces the GPU flags (on Linux the
# default is the GPU through Vulkan: --enable-features=Vulkan
# --use-angle=vulkan). Without Deno, Chromium or a toolchain for the web,
# the script says what it skips and ends with success.
#
# web/tests/files.mjs (in scripts/test_web.sh) checks the same without a
# browser.
set -e
cd "$(dirname "$0")/.."
deno=$(command -v deno || true)
if [ -z "$deno" ]; then
    echo "test_web_browser: SKIPPED (deno is not installed)"
    exit 0
fi
if [ "$1" != "--no-build" ]; then
    . scripts/web_env.sh
    if ! web_toolchain; then
        echo "test_web_browser: SKIPPED (no toolchain for the web)"
        exit 0
    fi
    mkdir -p out/web/test
    scripts/build_web.sh modeler > out/web/test/modeler-browser.build.log 2>&1 || { cat out/web/test/modeler-browser.build.log; exit 1; }
fi
"$deno" run --allow-all --quiet web/tests/browser.mjs out/web/modeler out/web/test/browser
