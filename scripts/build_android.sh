#!/bin/sh
# Build a renderfi app for Android as an APK, and run it in the emulator or
# on a device. Needs the Android SDK (platform-tools, build-tools, a
# platform, the NDK; the emulator and a system image for --sim) and a JDK.
# Twins: build_android.ps1, build_android.cmd.
#
#   scripts/build_android.sh <package> [options]     (or a binary, or the folder)
#
#   --sim            the emulator (the default): a running one, else the
#                    AVD of RF_ANDROID_AVD (else the first one), started
#                    in a window
#   --headless       with --sim: start the emulator without a window (for
#                    agents and CI)
#   --device         the device connected over adb
#   --bin <name>     the binary of the package (when it has several)
#   --profile <p>    release (the default), dist or slim
#   --features <f>   Cargo features of the package
#   --abi <abi>      arm64-v8a (the default) or x86_64 (an Intel emulator)
#   --associated-domain <domain>
#                    the app's website, for the system's password picker:
#                    the manifest gets the asset_statements entry that
#                    points at https://<domain>/.well-known/assetlinks.json
#                    (repeat it for more than one; docs/guide/credentials.md)
#   --jar <file>     a .jar or .aar library whose classes go into the APK
#                    (repeat it): androidx.credentials and what it needs,
#                    for the password picker before Android 14. Only the
#                    classes are taken; resources and manifest entries of
#                    an .aar are not
#   --run            install and start the app
#   --log            with --run: show what the app prints (logcat)
#
# The APK is out/android/<bin>.apk.
#
# The program is linked as lib<bin>.so that exports `main` and
# `ANativeActivity_onCreate` (rf-platform): Android's NativeActivity loads
# it and the app's own main runs (docs/platforms/android.md).
#
# Environment:
#   ANDROID_HOME        the SDK (default ~/Library/Android/sdk on macOS,
#                       ~/Android/Sdk elsewhere)
#   RF_ANDROID_NDK      the NDK (default: the newest in $ANDROID_HOME/ndk)
#   RF_ANDROID_ID       the package id (default: com.renderfi.<bin>)
#   RF_ANDROID_NAME     the name under the icon (default: <bin>)
#   RF_ANDROID_MIN      the oldest API level (default 30)
#   RF_ANDROID_AVD      --sim: the AVD to start when no emulator runs
#   RF_ANDROID_SERIAL   the adb serial to use (default: the first that fits)
#   RF_ANDROID_KEYSTORE the signing keystore (default: the debug keystore,
#                       ~/.android/debug.keystore, made when missing)
#   RF_ANDROID_RES      the app's icon as a res folder, as Android Studio
#                       makes it: mipmap-*/ic_launcher.png (and
#                       ic_launcher_round.png, ic_launcher_foreground.png),
#                       mipmap-anydpi-v26/ic_launcher.xml (the adaptive
#                       icon), values/ic_launcher_background.xml. aapt2
#                       compiles all its files into the APK. The manifest
#                       gets android:icon="@mipmap/ic_launcher", and
#                       android:roundIcon="@mipmap/ic_launcher_round" when
#                       the folder has it
#   RF_ANDROID_ICON     the app's icon as one square PNG of at least 192 x
#                       192 pixels: it is scaled to mipmap-mdpi 48, hdpi 72,
#                       xhdpi 96, xxhdpi 144 and xxxhdpi 192 (ic_launcher.png)
#                       by rf-image's png_icon example (built with cargo).
#                       Set RF_ANDROID_RES or RF_ANDROID_ICON, not both.
#                       Without them the app has the system's default icon
#   RF_*                with --run, the other RF_ variables are given to
#                       the app (through the system properties
#                       debug.renderfi.env and debug.renderfi.env2, 91
#                       bytes each, which rf-platform reads)
set -eu
# cargo runs in the current folder: the renderfi workspace or an app's own
# project (out/ goes there too); the helpers come from renderfi's scripts
scripts="$(cd "$(dirname "$0")" && pwd)"

usage() { sed -n '2,/^set -eu/p' "$0" | sed 's/^# \{0,1\}//; /^set -eu/d'; exit "${1:-0}"; }

package=""
kind=sim
bin=""
profile=release
features=""
abi=arm64-v8a
domains=""
jars=""
run=0
log=0
headless=0
while [ $# -gt 0 ]; do
    case "$1" in
        --sim) kind=sim ;;
        --device) kind=device ;;
        --bin) bin="$2"; shift ;;
        --profile) profile="$2"; shift ;;
        --features) features="$2"; shift ;;
        --abi) abi="$2"; shift ;;
        --associated-domain) domains="$domains $2"; shift ;;
        --jar) jars="$jars $(cd "$(dirname "$2")" && pwd)/$(basename "$2")"; shift ;;
        --run) run=1 ;;
        --log) log=1; run=1 ;;
        --headless) headless=1 ;;
        -h|--help) usage 0 ;;
        -*) echo "build_android: unknown option $1" >&2; usage 2 ;;
        *) package="$1" ;;
    esac
    shift
done
[ -n "$package$bin" ] || usage 2
# the package and the binary as cargo finds them: a package, a binary or a
# folder (web-3d, web_3d, examples/web_3d), or only --bin
found=$(python3 "$scripts/cargo_bin.py" "${package:-$bin}" "$([ -n "$package" ] && echo "$bin")") || exit 1
read -r package bin target_dir <<EOF
$found
EOF

# --- the SDK, the NDK and the tools ------------------------------------------
case "$(uname)" in
    Darwin) host=darwin-x86_64; sdk_default="$HOME/Library/Android/sdk" ;;
    *) host=linux-x86_64; sdk_default="$HOME/Android/Sdk" ;;
esac
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$sdk_default}}"
[ -d "$sdk" ] || { echo "build_android: no Android SDK at $sdk (set ANDROID_HOME)" >&2; exit 1; }
newest() { /bin/ls -1 "$1" 2>/dev/null | sort -V | tail -1; }
ndk="${RF_ANDROID_NDK:-$sdk/ndk/$(newest "$sdk/ndk")}"
build_tools="$sdk/build-tools/$(newest "$sdk/build-tools")"
platform="$sdk/platforms/$(newest "$sdk/platforms")"
adb="$sdk/platform-tools/adb"
for need in "$ndk/toolchains/llvm/prebuilt/$host/bin" "$build_tools/aapt2" "$platform/android.jar"; do
    [ -e "$need" ] || { echo "build_android: missing $need (install it with sdkmanager)" >&2; exit 1; }
done
[ -n "${JAVA_HOME:-}" ] || { [ -x /usr/libexec/java_home ] && JAVA_HOME=$(/usr/libexec/java_home 2>/dev/null) && export JAVA_HOME; } || true
min="${RF_ANDROID_MIN:-30}"
case "$abi" in
    arm64-v8a) target=aarch64-linux-android ;;
    x86_64) target=x86_64-linux-android ;;
    *) echo "build_android: unknown ABI $abi" >&2; exit 2 ;;
esac
rustup target list --installed 2>/dev/null | grep -qx "$target" || {
    echo "build_android: the Rust target $target is missing: rustup target add $target" >&2
    exit 1
}
lib=$(echo "$bin" | tr '-' '_')
app_id="${RF_ANDROID_ID:-com.renderfi.$lib}"
name="${RF_ANDROID_NAME:-$bin}"

# --- the app's icon: RF_ANDROID_RES or RF_ANDROID_ICON --------------------------
# (before the build: the icon tool is built for this computer, without the
# Android flags below)
work="out/android/$bin"
rm -rf "$work"
mkdir -p "$work/lib/$abi"
res_dir="${RF_ANDROID_RES:-}"
icon="${RF_ANDROID_ICON:-}"
if [ -n "$res_dir" ] && [ -n "$icon" ]; then
    echo "build_android: set RF_ANDROID_RES or RF_ANDROID_ICON, not both" >&2
    exit 2
fi
if [ -n "$res_dir" ]; then
    [ -d "$res_dir" ] || { echo "build_android: RF_ANDROID_RES: $res_dir is not a folder" >&2; exit 1; }
    mkdir -p "$work/res"
    cp -RL "$res_dir/." "$work/res/"
fi
if [ -n "$icon" ]; then
    [ -f "$icon" ] || { echo "build_android: RF_ANDROID_ICON: $icon is not a file" >&2; exit 1; }
    for d in mdpi hdpi xhdpi xxhdpi xxxhdpi; do mkdir -p "$work/res/mipmap-$d"; done
    echo "== the icon: $icon"
    CARGO_TARGET_DIR="$target_dir" cargo run --quiet --release --manifest-path "$scripts/../Cargo.toml" \
        -p rf-image --example png_icon -- scale "$icon" \
        48 "$work/res/mipmap-mdpi/ic_launcher.png" 72 "$work/res/mipmap-hdpi/ic_launcher.png" \
        96 "$work/res/mipmap-xhdpi/ic_launcher.png" 144 "$work/res/mipmap-xxhdpi/ic_launcher.png" \
        192 "$work/res/mipmap-xxxhdpi/ic_launcher.png"
fi
# whether a mipmap folder of the res folder has the resource $1
has_mipmap() {
    for f in "$work"/res/mipmap*/"$1".*; do
        [ -e "$f" ] && return 0
    done
    return 1
}
icon_attrs=""
if has_mipmap ic_launcher; then
    icon_attrs=' android:icon="@mipmap/ic_launcher"'
    if has_mipmap ic_launcher_round; then
        icon_attrs="$icon_attrs"' android:roundIcon="@mipmap/ic_launcher_round"'
    fi
elif [ -n "$res_dir" ]; then
    echo "build_android: RF_ANDROID_RES: $res_dir has no mipmap*/ic_launcher (name the res folder itself)" >&2
    exit 1
fi

# --- build: the program as lib<bin>.so ----------------------------------------
tc="$ndk/toolchains/llvm/prebuilt/$host/bin"
upper=$(echo "$target" | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${upper}_LINKER=$tc/$target$min-clang"
export "CC_$(echo "$target" | tr '-' '_')=$tc/$target$min-clang"
export "AR_$(echo "$target" | tr '-' '_')=$tc/llvm-ar"
# a shared object that exports the entry points (see the top)
# (rustc also passes -pie for a program; with -shared clang warns that it
# is unused: -Wno-unused-command-line-argument keeps the build quiet)
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wno-unused-command-line-argument -C link-arg=-shared -C link-arg=-Wl,-soname,lib$lib.so -C link-arg=-Wl,--export-dynamic-symbol=main -C link-arg=-Wl,-u,ANativeActivity_onCreate -C link-arg=-Wl,--export-dynamic-symbol=ANativeActivity_onCreate"
# its own target folder: these flags would build everything again elsewhere
export CARGO_TARGET_DIR="${RF_ANDROID_TARGET_DIR:-$target_dir/android}"
echo "== cargo build -p $package ($target, $profile)"
set -- build --profile "$profile" --target "$target" -p "$package" --bin "$bin"
[ -n "$features" ] && set -- "$@" --features "$features"
cargo "$@"
dir="$profile"
[ "$profile" = dev ] && dir=debug
so="$CARGO_TARGET_DIR/$target/$dir/$bin"
[ -f "$so" ] || { echo "build_android: $so was not made" >&2; exit 1; }
"$tc/llvm-readelf" --dyn-syms "$so" | grep -q ' ANativeActivity_onCreate$' || {
    echo "build_android: $so does not export ANativeActivity_onCreate (rf-platform not linked?)" >&2
    exit 1
}

# --- the APK ------------------------------------------------------------------
"$tc/llvm-strip" --strip-debug -o "$work/lib/$abi/lib$lib.so" "$so"
# --associated-domain: the app's websites (Digital Asset Links), as a
# string resource that the manifest's asset_statements entry names
assets_meta=""
if [ -n "$domains" ]; then
    statements=""
    for d in $domains; do
        statements="$statements${statements:+, }{\\\"include\\\": \\\"https://$d/.well-known/assetlinks.json\\\"}"
    done
    mkdir -p "$work/res/values"
    # (a name of its own: the folder of RF_ANDROID_RES may have a strings.xml)
    cat > "$work/res/values/renderfi_asset_statements.xml" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<resources>
    <string name="asset_statements" translatable="false">[$statements]</string>
</resources>
EOF
    assets_meta='<meta-data android:name="asset_statements" android:resource="@string/asset_statements"/>'
fi
# the resources (the icon, the asset statements), compiled one file at a
# time (resource file names have no spaces; hidden files are skipped)
compiled=""
if [ -d "$work/res" ]; then
    mkdir -p "$work/compiled"
    for f in $(find "$work/res" -type f ! -name '.*' | sort); do
        "$build_tools/aapt2" compile -o "$work/compiled" "$f"
    done
    compiled=$(find "$work/compiled" -name '*.flat' | sort)
fi
cat > "$work/AndroidManifest.xml" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="$app_id" android:versionCode="1" android:versionName="0.1">
    <uses-sdk android:minSdkVersion="$min" android:targetSdkVersion="35"/>
    <!-- Vulkan 1.3 when the device has it; the app falls back otherwise -->
    <uses-feature android:name="android.hardware.vulkan.version" android:version="0x403000" android:required="false"/>
    <uses-permission android:name="android.permission.INTERNET"/>
    <uses-permission android:name="android.permission.VIBRATE"/>
    <uses-permission android:name="android.permission.RECORD_AUDIO"/>
    <!-- rf-services' notifications (Android 13+ asks the user at the first one) -->
    <uses-permission android:name="android.permission.POST_NOTIFICATIONS"/>
    <!-- rf-services' secrets behind biometry (BiometricPrompt; granted at
         install, no question to the user) -->
    <uses-permission android:name="android.permission.USE_BIOMETRIC"/>
    <!-- usesCleartextTraffic: http:// works, as on the other systems
         (rf-net sends it through Java, which refuses it by default) -->
    <application android:label="$name"$icon_attrs android:hasCode="true" android:extractNativeLibs="false"
        android:usesCleartextTraffic="true"
        android:theme="@android:style/Theme.DeviceDefault.NoActionBar">
        <!-- the app's files for other apps, as content:// URLs with a grant
             (opening and sharing a file: crates/rf-platform/android/com/renderfi/Files.java) -->
        <provider android:name="com.renderfi.Files" android:authorities="$app_id.files"
            android:exported="false" android:grantUriPermissions="true"/>
        <!-- the app's websites for the password picker (--associated-domain) -->
        $assets_meta
        <!-- one activity for the app's whole life: no new one on a turn,
             a size change or a dark mode switch (the app gets Resized);
             singleTask: a click on a notification comes to onNewIntent -->
        <activity android:name="com.renderfi.RenderfiActivity" android:exported="true"
            android:launchMode="singleTask"
            android:configChanges="orientation|screenSize|smallestScreenSize|screenLayout|keyboard|keyboardHidden|navigation|uiMode|density|fontScale|layoutDirection|locale"
            android:windowSoftInputMode="adjustResize">
            <meta-data android:name="android.app.lib_name" android:value="$lib"/>
            <intent-filter>
                <action android:name="android.intent.action.MAIN"/>
                <category android:name="android.intent.category.LAUNCHER"/>
            </intent-filter>
        </activity>
    </application>
</manifest>
EOF
"$build_tools/aapt2" link -o "$work/base.apk" --manifest "$work/AndroidManifest.xml" -I "$platform/android.jar" $compiled
# the Java side: RenderfiActivity (crates/rf-platform/android), as classes.dex
# every Java file of the activity's folder (the activity and its helpers)
platform_dir=$(python3 "$scripts/cargo_bin.py" --dir rf-platform) || exit 1
java_src=$(find "$platform_dir/android" -name '*.java')
mkdir -p "$work/classes" "$work/dex"
javac -nowarn --release 11 -classpath "$platform/android.jar" -d "$work/classes" $java_src
# --jar: the classes of the libraries (an .aar's classes.jar)
lib_jars=""
for j in $jars; do
    case "$j" in
        *.aar)
            out="$work/aar/$(basename "$j" .aar)"
            mkdir -p "$out"
            unzip -q -o "$j" classes.jar -d "$out"
            lib_jars="$lib_jars $out/classes.jar"
            ;;
        *) lib_jars="$lib_jars $j" ;;
    esac
done
"$build_tools/d8" --min-api "$min" --lib "$platform/android.jar" --output "$work/dex" $(find "$work/classes" -name '*.class') $lib_jars
(cd "$work/dex" && zip -q -0 ../base.apk classes.dex)
# the library stored, not compressed (extractNativeLibs false), aligned to
# 16 KB pages
(cd "$work" && zip -q -0 -r base.apk lib)
"$build_tools/zipalign" -f -P 16 4 "$work/base.apk" "$work/aligned.apk"
keystore="${RF_ANDROID_KEYSTORE:-$HOME/.android/debug.keystore}"
if [ ! -f "$keystore" ]; then
    mkdir -p "$(dirname "$keystore")"
    keytool -genkeypair -keystore "$keystore" -storepass android -keypass android -alias androiddebugkey \
        -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US" >/dev/null 2>&1
fi
apk="out/android/$bin.apk"
"$build_tools/apksigner" sign --ks "$keystore" --ks-pass pass:android --key-pass pass:android --out "$apk" "$work/aligned.apk"
echo "== $apk"

[ "$run" = 1 ] || exit 0

# --- run ----------------------------------------------------------------------
pick() {
    # the first adb device that is an emulator ($1 = yes) or not
    "$adb" devices | awk -v emu="$1" 'NR > 1 && $2 == "device" { e = ($1 ~ /^emulator-/); if ((emu == "yes") == e) { print $1; exit } }'
}
serial="${RF_ANDROID_SERIAL:-}"
if [ -z "$serial" ] && [ "$kind" = sim ]; then
    serial=$(pick yes)
    if [ -z "$serial" ]; then
        emulator="$sdk/emulator/emulator"
        avd="${RF_ANDROID_AVD:-$("$emulator" -list-avds | head -1)}"
        [ -n "$avd" ] || { echo "build_android: no AVD: make one with avdmanager (docs/platforms/android.md)" >&2; exit 1; }
        # (one emulator per AVD: a second one for the same AVD ends at once)
        if [ "$headless" = 1 ]; then
            echo "== starting the emulator $avd (no window; stop it with: $adb -s emulator-5584 emu kill)"
            nohup "$emulator" -avd "$avd" -no-window -no-audio -no-boot-anim -gpu host -port 5584 > out/android/emulator.log 2>&1 &
        else
            echo "== starting the emulator $avd in a window (its log: out/android/emulator.log)"
            nohup "$emulator" -avd "$avd" -gpu host -port 5584 > out/android/emulator.log 2>&1 &
        fi
        serial=emulator-5584
        "$adb" -s "$serial" wait-for-device
        until [ "$("$adb" -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; do sleep 1; done
    fi
elif [ -z "$serial" ]; then
    serial=$(pick no)
fi
[ -n "$serial" ] || { echo "build_android: no $kind found (adb devices)" >&2; exit 1; }
"$adb" -s "$serial" install -r "$apk" >/dev/null
# the RF_ variables of this shell, for the app: the system property that
# rf-platform reads at start (`NAME=value;...`, at most 91 bytes); what does
# not fit goes into debug.renderfi.env2 ("-" when nothing: no old value stays)
app_env=""
app_env2=""
while IFS= read -r kv; do
    [ -n "$kv" ] || continue
    if [ -z "$app_env2" ] && [ $((${#app_env} + ${#kv} + 1)) -le 91 ]; then app_env="${app_env:+$app_env;}$kv"; else app_env2="${app_env2:+$app_env2;}$kv"; fi
done <<EOF
$(env | grep -E '^RF_' | grep -v '^RF_ANDROID_')
EOF
"$adb" -s "$serial" shell setprop debug.renderfi.env "'$app_env'"
"$adb" -s "$serial" shell setprop debug.renderfi.env2 "'${app_env2:--}'"
set -- shell am start -S -n "$app_id/com.renderfi.RenderfiActivity"
"$adb" -s "$serial" logcat -c
"$adb" -s "$serial" "$@" >/dev/null
echo "== $app_id runs on $serial"
if [ "$log" = 1 ]; then
    sleep 1
    pid=$("$adb" -s "$serial" shell pidof "$app_id" | tr -d '\r')
    exec "$adb" -s "$serial" logcat -v brief --pid="$pid"
fi
