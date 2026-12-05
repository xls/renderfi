#!/bin/sh
# Build everything the repository has with warnings as errors, and fail on
# any warning: of rustc and rustdoc (RUSTFLAGS and RUSTDOCFLAGS are
# "-D warnings"), of cargo itself (for example two examples with the same
# name, "output filename collision"), of build scripts (cargo:warning) and
# of the C and C++ compilers (-Wall -Wextra -Werror).
# Twins: check_warnings.ps1, check_warnings.cmd.
#
# Usage: scripts/check_warnings.sh [step...]
#   scripts/check_warnings.sh              every step
#   scripts/check_warnings.sh rust c       only these steps
#
# The steps:
#   rust       the workspace, all targets: `cargo check` (debug) and
#              `cargo build --release`
#   doc        `cargo doc --workspace --no-deps`
#   features   the feature combinations of scripts/check_features.sh
#   cross      scripts/check_windows.sh, check-apple.sh, check_web.sh and
#              check_android.sh (each skips a target that is not installed)
#   templates  templates/app and templates/plugin, all targets
#   ssh        examples/ssh-client (a project of its own, with crates from
#              crates.io: skipped when they cannot be fetched)
#   c          the C and C++ examples, the bindings, the script hosts and
#              the example plugin, compiled (not linked) with the flags of
#              their build scripts and -Werror. AngelScript and QuickJS
#              themselves are upstream code and are not checked; a host
#              whose sources are not fetched is skipped.
#
# The builds go to <target>/warnings (CARGO_TARGET_DIR or target), so the
# flags do not make the usual builds start again. Each step writes its
# output to <target>/warnings/logs/<step>.log.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
target=${CARGO_TARGET_DIR:-$root/target}/warnings
logs=$target/logs
mkdir -p "$logs"
export CARGO_TARGET_DIR="$target"
export RUSTFLAGS="-D warnings"
export RUSTDOCFLAGS="-D warnings"

steps=${*:-rust doc features cross templates ssh c}
failed=""

# run <name> <command...>: run a command with its output in a log; it fails
# when the command fails or prints a warning
run() {
    name=$1
    shift
    log="$logs/$name.log"
    echo "== $name: $*"
    if ! "$@" >"$log" 2>&1; then
        tail -n 40 "$log"
        echo "FAILED: $name (all of it in $log)"
        failed="$failed $name"
    elif grep -E 'warning(\[[^]]*\])?:' "$log"; then
        echo "FAILED: $name prints warnings (all of it in $log)"
        failed="$failed $name"
    fi
}

# compile <name> <compiler> <flags...> <file>: compile one file, no linking
compile() {
    name=$1
    shift
    run "c-$name" "$@" -Werror -c -o /dev/null
}

for step in $steps; do
    case $step in
    rust)
        run rust-check cargo check --workspace --all-targets
        run rust-release cargo build --release --workspace --all-targets
        ;;
    doc)
        run doc cargo doc --workspace --no-deps
        ;;
    features)
        run features scripts/check_features.sh
        ;;
    cross)
        run cross-windows scripts/check_windows.sh check
        run cross-apple scripts/check-apple.sh check
        run cross-web scripts/check_web.sh check
        run cross-android scripts/check_android.sh check
        ;;
    templates)
        for t in app plugin; do
            run "template-$t" cargo build --release --all-targets --manifest-path "templates/$t/Cargo.toml" --target-dir "$target/templates"
        done
        ;;
    ssh)
        if cargo fetch -q --manifest-path examples/ssh-client/Cargo.toml >/dev/null 2>&1; then
            run ssh-client cargo build --release --all-targets --manifest-path examples/ssh-client/Cargo.toml --target-dir "$target/ssh-client"
        else
            echo "== ssh-client: skipped (its crates cannot be fetched)"
        fi
        ;;
    c)
        cc=${CC:-cc}
        cxx=${CXX:-c++}
        for f in examples/c/*.c; do
            compile "$(basename "$f")" "$cc" -std=c11 -Wall -Wextra -pedantic -O2 -Iinclude "$f"
        done
        for f in examples/cpp/*.cpp; do
            compile "$(basename "$f")" "$cxx" -std=c++20 -Wall -Wextra -pedantic -O2 -Iinclude "$f"
        done
        plugin="-std=c11 -Wall -Wextra -O2 -Iinclude -Iexamples/plugins/gauge"
        compile gauge "$cc" $plugin -fPIC -fvisibility=hidden -DRF_PLUGIN_DYNAMIC examples/plugins/gauge/gauge.c
        compile plugin-app "$cc" $plugin examples/plugins/app/main.c
        compile plugin-app-static "$cc" $plugin -DRF_STATIC_PLUGINS examples/plugins/app/main.c
        as_dir=third_party/angelscript/sdk
        if [ -f "$as_dir/angelscript/include/angelscript.h" ]; then
            as="-std=c++17 -O2 -Wall -Wextra -isystem $as_dir/angelscript/include -isystem $as_dir/add_on/scriptarray -isystem $as_dir/add_on/scriptstdstring -isystem $as_dir/add_on/scriptmath -isystem $as_dir/add_on/scripthelper -isystem $as_dir/add_on -Iinclude -Ibindings/angelscript"
            for f in bindings/angelscript/renderfi_as.cpp examples/angelscript/host.cpp examples/angelscript/completion.cpp; do
                compile "as-$(basename "$f")" "$cxx" $as "$f"
            done
        else
            echo "== AngelScript host: skipped (scripts/bootstrap_angelscript.sh gets AngelScript)"
        fi
        if [ -f third_party/quickjs/quickjs-amalgam.c ]; then
            qjs="-std=c++17 -O2 -Wall -Wextra -isystem third_party/quickjs -Iinclude -Ibindings/quickjs -Iexamples/quickjs"
            for f in bindings/quickjs/renderfi_qjs.cpp examples/quickjs/host.cpp examples/quickjs/test.cpp examples/quickjs/completion.cpp examples/quickjs/tsparse.cpp; do
                compile "qjs-$(basename "$f")" "$cxx" $qjs "$f"
            done
        else
            echo "== QuickJS host: skipped (scripts/bootstrap_quickjs.sh gets QuickJS)"
        fi
        ;;
    *)
        echo "unknown step $step (rust doc features cross templates ssh c)" >&2
        exit 2
        ;;
    esac
done

if [ -n "$failed" ]; then
    echo "check_warnings: FAILED:$failed"
    exit 1
fi
echo "check_warnings: no warnings"
