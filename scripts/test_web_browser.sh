#!/bin/sh
# Test web builds in a real browser: headless Chromium.
#
#   scripts/test_web_browser.sh             # build the modeler, the autofill probe and the audio probe, then test them
#   scripts/test_web_browser.sh --no-build  # test the builds in out/web/modeler, out/web/web-autofill and out/web/web-audio
#
# Deno runs three tests. Each serves its build on a free port of this machine
# (scripts/serve_web.py), starts Chromium without a window (--headless=new)
# and works with the page through the DevTools protocol, as a user does
# (web/tests/chromium.mjs):
#
# - web/tests/browser.mjs, the modeler: File > Open with the mouse and a
#   GLB in the browser's file picker, a GLB dropped onto the outliner,
#   File > Save as a download, and Ctrl+O. Pictures of each step are in
#   out/web/test/browser/.
# - web/tests/autofill.mjs, the autofill probe (web-autofill, a program of
#   examples/web_hello): the hidden <form> of a sign-in, typing into its
#   inputs, a fill as the browser does it, Tab, and the submit that lets
#   the browser offer to save the password.
# - web/tests/audio.mjs, the audio probe (web-audio, a program of
#   examples/web_hello): rf-audio's Web Audio host waits for the first
#   gesture, then its AudioWorklet plays a tone (samples that are not
#   silent, with no break).
#
# Each step must work, and the console must have no error.
#
# Chromium is found on the PATH (chromium, google-chrome, ...), or named by
# RF_CHROMIUM. RF_CHROMIUM_FLAGS replaces the GPU flags (on Linux the
# default is the GPU through Vulkan: --enable-features=Vulkan
# --use-angle=vulkan). Without Deno, Chromium or a toolchain for the web,
# the script says what it skips and ends with success.
#
# web/tests/files.mjs (in scripts/test_web.sh) checks the modeler's files
# without a browser.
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
    RF_WEB_NAME=web-autofill scripts/build_web.sh web-hello web-autofill > out/web/test/web-autofill.build.log 2>&1 || { cat out/web/test/web-autofill.build.log; exit 1; }
    RF_WEB_NAME=web-audio scripts/build_web.sh web-hello web-audio > out/web/test/web-audio.build.log 2>&1 || { cat out/web/test/web-audio.build.log; exit 1; }
fi
status=0
"$deno" run --allow-all --quiet web/tests/browser.mjs out/web/modeler out/web/test/browser || status=1
"$deno" run --allow-all --quiet web/tests/autofill.mjs out/web/web-autofill || status=1
"$deno" run --allow-all --quiet web/tests/audio.mjs out/web/web-audio || status=1
exit $status
