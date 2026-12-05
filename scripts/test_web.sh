#!/bin/sh
# Test the web build without a browser.
#
#   scripts/test_web.sh           # build and test hello, the effects gallery, the 3D demo and the 3D views, the showcase,
#                                 # the game HUD, the modeler and the showcase's screen reader copy (showcase-access)
#   scripts/test_web.sh web-hello # one app
#
# What runs (see web/tests/):
# 1. The apps are built for wasm32-unknown-unknown (scripts/build_web.sh).
#    The hello app is built twice: with its fonts in the program, and
#    without (web-hello-slim), where it fetches its font from the page.
# 2. Node (or Deno) runs each app with a host of the test in the place of
#    the page and a GPU that only records: the app starts, takes pointer,
#    wheel and key input through the exported functions, and draws frames.
#    A probe app (web-events) writes every event it gets: the test sends
#    what a page sends for DOM events (pointer, wheel, keys, text, IME,
#    focus, clipboard, drops, size, look) and checks each event.
#    For the hello app the bytes it gives the GPU (instances, clips, draw
#    calls) must be the bytes the native GPU builder makes for the same UI
#    and the same input (examples/web_hello/examples/web_hello_reference.rs).
# 3. With Deno, which has a real WebGPU: the WGSL shaders are compiled and
#    the apps are drawn by the GPU into a texture. The hello app's pixels
#    are compared with rf-vulkan's picture of the same frames (Linux).
#    So are the effects gallery's (web-effects): blur, backdrop-filter,
#    blend modes, masks, group opacity, 3D (web/tests/effects.mjs).
#    And the 3D test views of examples/web_3d (web-3d-views): the built-in
#    3D pipeline with every draw style, textures and materials, with 4x
#    MSAA and with one sample (web/tests/scene3d.mjs).
#    The showcase runs the smoke test, then web/tests/demos.mjs opens its
#    demos of math, charts, Markdown, forms, the store, requests, image
#    files and fonts by the page's address (?demo=...): each must draw with
#    no warning in the console and no WebGPU validation error. The 3D demo of the
#    site (web-3d, a product viewer) runs the smoke test; its first picture
#    must show the 3D shape (its colors). The modeler
#    (apps/modeler) runs the smoke test; its first picture must show the
#    default scene in its four 3D views. Then File > Open, Ctrl+O, a drop
#    of a file and File > Save run on a fake DOM: the file picker opens
#    inside the input event, and the picked GLB loads (web/tests/files.mjs).
#    scripts/test_web_browser.sh does the same in a real Chromium.
#    Pictures to look at are in out/web/test/.
# 4. Screen reader support (showcase-access: the showcase with rf-app's
#    `accessibility` feature): the loader's own DOM host runs on a small
#    fake DOM; the test turns the copy of the tree on, as a screen reader
#    user does, and checks roles, names, clicks, the focus, typing, a
#    slider and the live region (web/tests/access.mjs). The same build
#    takes a phone's touch events (pointerType "touch") on the canvas: a
#    finger drag scrolls the demo list, a tap opens a demo, a tap on the
#    filter field focuses the hidden text field for the on-screen keyboard
#    (web/tests/touch.mjs).
#
# Nothing here opens a window. Without a toolchain for the target, or
# without node and deno, the script says what it skips and ends with success.
set -e
cd "$(dirname "$0")/.."
. scripts/web_env.sh
if ! web_toolchain; then
    echo "test_web: SKIPPED (no toolchain for the web)"
    exit 0
fi
node=$(command -v node || true)
deno=$(command -v deno || true)
if [ -z "$node" ] && [ -z "$deno" ]; then
    echo "test_web: SKIPPED (neither node nor deno is installed)"
    exit 0
fi
# Deno runs the same scripts as Node, and has WebGPU
run() {
    if [ -n "$deno" ]; then
        "$deno" run --allow-all --quiet "$@"
    else
        "$node" "$@"
    fi
}

apps=${*:-web-events web-hello web-hello-slim web-effects web-3d web-3d-views showcase showcase-access game-hud modeler}
shots=out/web/test
mkdir -p "$shots"
# The native reference needs a native build; the system's cargo does it.
native_cargo=${RF_NATIVE_CARGO:-cargo}

status=0
echo "== the WGSL shaders"
run web/tests/shaders.mjs || status=1
for app in $apps; do
    echo "== $app"
    # web-hello-slim: the hello app without the fonts in the program; it
    # fetches its font from the page (here: from the test's host)
    # web-events: the probe of the window backend, a second program of
    # the hello package
    # showcase-access: the showcase with the screen reader bridge
    slim=
    package=$app
    binary=$app
    case $app in
    web-hello-slim)
        slim=--no-default-features
        package=web-hello
        binary=web-hello
        ;;
    web-events)
        package=web-hello
        ;;
    web-3d-views)
        package=web-3d
        ;;
    showcase-access)
        slim="--features rf-app/accessibility"
        package=showcase
        binary=showcase
        ;;
    esac
    RF_WEB_NAME=$app scripts/build_web.sh "$package" "$binary" $slim > "$shots/$app.build.log" 2>&1 || { cat "$shots/$app.build.log"; exit 1; }
    tail -n 2 "$shots/$app.build.log" | head -n 1
    wasm=out/web/$app/app.wasm
    case $app in
    web-events)
        run web/tests/events.mjs "$wasm" || status=1
        ;;
    web-hello | web-hello-slim)
        mkdir -p "$shots/$app"
        # (the native build must not see the web toolchain's RUSTC)
        env -u RUSTC PATH="$(echo "$PATH" | cut -d: -f2-)" "$native_cargo" run --release -q -p web-hello --example web_hello_reference $slim -- --pixels "$shots/$app" > "$shots/$app/reference.txt"
        run web/tests/hello.mjs "$wasm" "$shots/$app/reference.txt" --pixels "$shots/$app" || status=1
        ;;
    web-effects)
        mkdir -p "$shots/$app"
        env -u RUSTC PATH="$(echo "$PATH" | cut -d: -f2-)" "$native_cargo" run --release -q -p web-effects --example web_effects_reference -- --pixels "$shots/$app" > "$shots/$app/reference.txt"
        run web/tests/effects.mjs "$wasm" "$shots/$app" || status=1
        ;;
    web-3d-views)
        mkdir -p "$shots/$app"
        env -u RUSTC PATH="$(echo "$PATH" | cut -d: -f2-)" "$native_cargo" run --release -q -p web-3d --example web_3d_reference -- --pixels "$shots/$app" > "$shots/$app/reference.txt"
        run web/tests/scene3d.mjs "$wasm" "$shots/$app" || status=1
        ;;
    web-3d)
        # the product viewer: the first picture shows the shape (its shades)
        run web/tests/smoke.mjs "$wasm" 1280 800 --pixels "$shots" --colors 8000 || status=1
        ;;
    showcase)
        run web/tests/smoke.mjs "$wasm" 1280 820 --pixels "$shots" || status=1
        # the demos of crates the web build once left out, opened by the
        # page's address (?demo=...)
        run web/tests/demos.mjs "$wasm" --pixels "$shots" text/math input/math-editor input/forms widgets/charts widgets/markdown \
            app/store@282,155 app/net@298,187 pictures/formats text/fonts || status=1
        ;;
    modeler)
        # the default scene in four 3D views (render targets, GPU picking):
        # the first picture shows them (their colors)
        run web/tests/smoke.mjs "$wasm" 1600 1000 --pixels "$shots" --colors 2700 || status=1
        # the file picker, drops of files and downloads
        run web/tests/files.mjs "$wasm" || status=1
        ;;
    showcase-access)
        run web/tests/access.mjs "$wasm" || status=1
        run web/tests/touch.mjs "$wasm" || status=1
        ;;
    *)
        run web/tests/smoke.mjs "$wasm" 1280 720 --pixels "$shots" || status=1
        ;;
    esac
done
[ $status -eq 0 ] && echo "test_web: passed" || echo "test_web: FAILED"
exit $status
