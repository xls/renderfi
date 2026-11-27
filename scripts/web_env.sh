# Shared by the web scripts (build_web.sh, check_web.sh, test_web.sh): find a
# Rust toolchain that has the standard library for wasm32-unknown-unknown.
# Source it; it sets WEB_TARGET and puts the toolchain first in PATH. When
# there is none it prints why and returns 1: the caller then skips.
#
# The toolchain: RF_TOOLCHAIN_BIN (the bin folder of one), else the one in
# PATH, else rustup's 1.98.0. To add the target to a rustup toolchain:
#   rustup target add wasm32-unknown-unknown
# Without rustup, unpack the `rust-std` component for the target and the
# exact Rust version (https://static.rust-lang.org/dist/) into the
# toolchain's lib/rustlib.

WEB_TARGET=wasm32-unknown-unknown

web_has_target() {
    libdir=$("$1/rustc" --print target-libdir --target "$WEB_TARGET" 2>/dev/null) || return 1
    [ -d "$libdir" ]
}

web_toolchain() {
    for bin in "$RF_TOOLCHAIN_BIN" "$(dirname "$(command -v rustc 2>/dev/null || echo /nowhere/rustc)")" "$HOME/.rustup/toolchains/1.98.0-x86_64-unknown-linux-gnu/bin"; do
        if [ -n "$bin" ] && [ -x "$bin/cargo" ] && web_has_target "$bin"; then
            PATH="$bin:$PATH"
            export PATH
            RUSTC="$bin/rustc"
            export RUSTC
            return 0
        fi
    done
    echo "no Rust toolchain with the $WEB_TARGET target (see scripts/web_env.sh)" >&2
    return 1
}
