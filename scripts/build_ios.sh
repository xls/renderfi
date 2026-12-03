#!/bin/sh
# Build a renderfi app for iOS and iPadOS as an .app bundle, and run it in
# the simulator or on a device. Needs a Mac with Xcode. (No .ps1 or .cmd
# twin: iOS apps are built on a Mac only.)
#
#   scripts/build_ios.sh <package> [options]     (or a binary, or the folder)
#
#   --sim            build for the simulator (the default)
#   --device         build for a device (arm64); needs signing, see below
#   --bin <name>     the binary of the package (when it has several)
#   --profile <p>    release (the default), dist or slim
#   --features <f>   Cargo features of the package
#   --plist <file>   a plist whose keys are added to the Info.plist
#                    (usage texts such as NSMicrophoneUsageDescription,
#                    URL schemes, more orientations)
#   --associated-domain <domain>
#                    the app's website, for the system's password picker
#                    and password autofill: adds webcredentials:<domain>
#                    to the Associated Domains entitlement (more than one:
#                    repeat it). The domain serves
#                    /.well-known/apple-app-site-association, and a device
#                    profile must allow Associated Domains
#                    (docs/guide/credentials.md)
#   --run            install and start the app: in a simulator (one that
#                    this script makes, "renderfi <device type>"; booted
#                    without the Simulator app) or on the connected device
#   --log            with --run: wait for the app and show what it prints
#                    (stdout and stderr; with RF_INSPECT=remote also the
#                    pairing code. Without --log, scripts/remote_ios.sh
#                    --code prints it from the device log)
#
# The bundle is out/ios/<sim|device>/<bin>.app.
#
# Environment:
#   RF_IOS_BUNDLE_ID   the bundle id (default: com.renderfi.<bin>)
#   RF_IOS_NAME        the name under the icon (default: <bin>)
#   RF_IOS_MIN         the oldest iOS the app runs on (default 16.0)
#   RF_IOS_ICON        the app's icon: a PNG of 1024 x 1024 pixels with no
#                      alpha channel. It goes into an asset catalog with
#                      the one 1024 icon (Xcode 14 and later), which actool
#                      compiles into the bundle (Assets.car, the smaller
#                      PNGs and the CFBundleIcons keys of the Info.plist).
#                      Without actool, sips makes the PNGs of the iPhone
#                      and the iPad home screen (120, 180, 152, 167), with
#                      CFBundleIconFiles keys; that is for tests only, the
#                      App Store wants an asset catalog. The size and the
#                      alpha channel are checked by rf-image's png_icon
#                      example (built with cargo). Without RF_IOS_ICON the
#                      app has the system's blank icon
#   RF_IOS_ICON_BACKGROUND
#                      a colour (#rrggbb, such as #ffffff): an icon with an
#                      alpha channel is put on it. Without it such an icon
#                      is used as it is, with a warning (the App Store
#                      refuses it)
#   RF_IOS_FACE_ID     the text iOS shows when the app asks for Face ID the
#                      first time (NSFaceIDUsageDescription of the
#                      Info.plist), such as "Notes uses Face ID to sign you
#                      in." Needed for rf-services' secrets behind biometry
#                      (Services::biometric, docs/guide/credentials.md):
#                      without it iOS refuses Face ID. Without the variable
#                      the Info.plist has no such key
#   RF_IOS_SIM_TYPE    the simulator's device type (default: the newest iPhone)
#   RF_IOS_PROFILE     device builds: the .mobileprovision file. Default:
#                      the development profile of Xcode's folder that fits
#                      the bundle id best (the same id, then a wildcard
#                      such as com.renderfi.*, then *), is not expired and
#                      lists the device of --run. Its entitlements are used.
#   RF_IOS_SIGN        device builds: the signing identity (its SHA-1 or
#                      its name, security find-identity -v -p codesigning).
#                      Default: a certificate of the profile that is in the
#                      keychain.
#   RF_*               with --run, the other RF_ variables (RF_PLATFORM_LOG,
#                      RF_VERBOSE, RF_RENDERER, ...) are given to the app.
#   RF_IOS_DEVICE      --device --run: the device (its UDID or name).
#                      Default: the first paired iPhone or iPad
#                      (xcrun devicectl list devices).
#
# Apps carry their files in the binary (rf-bundle in build.rs, see
# docs/guide/assets.md): the bundle needs nothing else. The Metal shaders
# are compiled when the app starts unless shaders/msl has .metallib files
# for iOS (SDK=iphoneos scripts/compile_metal_shaders.sh).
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
extra_plist=""
domains=""
run=0
log=0
while [ $# -gt 0 ]; do
    case "$1" in
        --sim) kind=sim ;;
        --device) kind=device ;;
        --bin) bin="$2"; shift ;;
        --profile) profile="$2"; shift ;;
        --features) features="$2"; shift ;;
        --plist) extra_plist="$2"; shift ;;
        --associated-domain) domains="$domains $2"; shift ;;
        --run) run=1 ;;
        --log) log=1 ;;
        -h|--help) usage 0 ;;
        -*) echo "build_ios: unknown option $1" >&2; usage 2 ;;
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
[ "$(uname)" = Darwin ] || { echo "build_ios: iOS apps are built on a Mac (Xcode)" >&2; exit 1; }
command -v xcrun >/dev/null || { echo "build_ios: xcrun not found: install Xcode" >&2; exit 1; }

min="${RF_IOS_MIN:-16.0}"
bundle_id="${RF_IOS_BUNDLE_ID:-com.renderfi.$(echo "$bin" | tr -c 'A-Za-z0-9.\n' '-')}"
name="${RF_IOS_NAME:-$bin}"

if [ "$kind" = sim ]; then
    # the simulator runs the Mac's own CPU kind
    if [ "$(uname -m)" = arm64 ]; then target=aarch64-apple-ios-sim; else target=x86_64-apple-ios; fi
    sdk=iphonesimulator
    platform=iPhoneSimulator
else
    target=aarch64-apple-ios
    sdk=iphoneos
    platform=iPhoneOS
fi
rustup target list --installed 2>/dev/null | grep -qx "$target" || {
    echo "build_ios: the Rust target $target is missing: rustup target add $target" >&2
    exit 1
}

# --- the app's icon: RF_IOS_ICON -------------------------------------------
# (before the build: the icon tool is built for the Mac, without the iOS
# SDK set below)
icon="${RF_IOS_ICON:-}"
if [ -n "$icon" ]; then
    [ -f "$icon" ] || { echo "build_ios: RF_IOS_ICON: $icon is not a file" >&2; exit 1; }
    png_icon() {
        CARGO_TARGET_DIR="$target_dir" cargo run --quiet --release --manifest-path "$scripts/../Cargo.toml" \
            -p rf-image --example png_icon -- "$@"
    }
    # "<width> <height> <none|opaque|transparent>"
    info=$(png_icon info "$icon") || exit 1
    read -r icon_w icon_h icon_alpha <<EOF
$info
EOF
    if [ "$icon_w" != 1024 ] || [ "$icon_h" != 1024 ]; then
        echo "build_ios: RF_IOS_ICON: $icon is $icon_w x $icon_h pixels; it must be 1024 x 1024" >&2
        exit 1
    fi
    if [ "$icon_alpha" != none ]; then
        if [ -n "${RF_IOS_ICON_BACKGROUND:-}" ]; then
            mkdir -p "out/ios/$kind"
            png_icon scale "$icon" --background "$RF_IOS_ICON_BACKGROUND" 1024 "out/ios/$kind/$bin-icon.png"
            echo "== the icon has an alpha channel: put on $RF_IOS_ICON_BACKGROUND"
            icon="out/ios/$kind/$bin-icon.png"
        else
            echo "build_ios: warning: $icon has an alpha channel ($icon_alpha pixels); the App Store refuses it. RF_IOS_ICON_BACKGROUND=#ffffff puts it on white" >&2
        fi
    fi
fi

# --- build -----------------------------------------------------------------
export IPHONEOS_DEPLOYMENT_TARGET="$min"
SDKROOT="$(xcrun --sdk "$sdk" --show-sdk-path)"
export SDKROOT
echo "== cargo build -p $package ($target, $profile)"
set -- build --profile "$profile" --target "$target" -p "$package" --bin "$bin"
[ -n "$features" ] && set -- "$@" --features "$features"
cargo "$@"
dir="$profile"
[ "$profile" = dev ] && dir=debug
exe="${CARGO_TARGET_DIR:-$target_dir}/$target/$dir/$bin"
[ -f "$exe" ] || { echo "build_ios: $exe was not made" >&2; exit 1; }

# --- bundle ----------------------------------------------------------------
app="out/ios/$kind/$bin.app"
rm -rf "$app"
mkdir -p "$app"
cp "$exe" "$app/$bin"
plist="$app/Info.plist"
pb() { /usr/libexec/PlistBuddy -c "$1" "$plist" >/dev/null; }
cat > "$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>$bin</string>
    <key>CFBundleIdentifier</key><string>$bundle_id</string>
    <key>CFBundleName</key><string>$name</string>
    <key>CFBundleDisplayName</key><string>$name</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>CFBundleShortVersionString</key><string>0.1</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleSupportedPlatforms</key><array><string>$platform</string></array>
    <key>DTPlatformName</key><string>$sdk</string>
    <key>MinimumOSVersion</key><string>$min</string>
    <key>LSRequiresIPhoneOS</key><true/>
    <key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
    <!-- the scene life cycle: rf-platform's scene delegate (made at run time) takes the window scene -->
    <key>UIApplicationSceneManifest</key>
    <dict>
        <key>UIApplicationSupportsMultipleScenes</key><false/>
        <key>UISceneConfigurations</key>
        <dict>
            <key>UIWindowSceneSessionRoleApplication</key>
            <array>
                <dict>
                    <key>UISceneConfigurationName</key><string>Default</string>
                    <key>UISceneDelegateClassName</key><string>RfSceneDelegate</string>
                </dict>
            </array>
        </dict>
    </dict>
    <!-- without a launch screen the app is shown in the size of an old iPhone -->
    <key>UILaunchScreen</key><dict/>
    <key>UISupportedInterfaceOrientations</key>
    <array>
        <string>UIInterfaceOrientationPortrait</string>
        <string>UIInterfaceOrientationLandscapeLeft</string>
        <string>UIInterfaceOrientationLandscapeRight</string>
    </array>
    <key>UISupportedInterfaceOrientations~ipad</key>
    <array>
        <string>UIInterfaceOrientationPortrait</string>
        <string>UIInterfaceOrientationPortraitUpsideDown</string>
        <string>UIInterfaceOrientationLandscapeLeft</string>
        <string>UIInterfaceOrientationLandscapeRight</string>
    </array>
    <!-- a mouse or a touchpad on an iPad comes as pointer events -->
    <key>UIApplicationSupportsIndirectInputEvents</key><true/>
    <!-- ProMotion: more than 60 frames per second on an iPhone -->
    <key>CADisableMinimumFrameDurationOnPhone</key><true/>
    <!-- the app's Documents folder (where a save dialog puts files) shows in the Files app -->
    <key>UIFileSharingEnabled</key><true/>
    <key>LSSupportsOpeningDocumentsInPlace</key><true/>
</dict>
</plist>
EOF
# RF_INSPECT=lan: the app listens for the desktop tools on the local network;
# RF_INSPECT=connect: it dials the desktop tool there (docs/guide/inspecting.md,
# "Remote devices"). iOS then asks the user, and wants a text that says why.
# USB (RF_INSPECT=remote) needs none.
case ",$(echo "${RF_INSPECT:-}" | tr " " ",")," in
    *,lan,*|*,connect,*) pb "Add :NSLocalNetworkUsageDescription string The renderfi developer tools on your computer connect to this app." ;;
esac
# RF_IOS_FACE_ID: the app reads secrets behind Face ID (rf-services'
# Services::biometric); iOS wants a text that says why
if [ -n "${RF_IOS_FACE_ID:-}" ]; then
    pb "Add :NSFaceIDUsageDescription string $RF_IOS_FACE_ID"
fi
# RF_IOS_ICON: the icon files in the bundle, and their keys in the Info.plist
if [ -n "$icon" ]; then
    icon_dir="out/ios/$kind/icon"
    rm -rf "$icon_dir"
    mkdir -p "$icon_dir"
    if xcrun --find actool >/dev/null 2>&1; then
        # an asset catalog with the one 1024 x 1024 icon; actool writes
        # Assets.car and the smaller PNGs into the bundle, and the keys
        # (CFBundleIcons, CFBundleIconName) into partial.plist
        iconset="$icon_dir/Assets.xcassets/AppIcon.appiconset"
        mkdir -p "$iconset"
        cp "$icon" "$iconset/icon.png"
        printf '{"info": {"author": "xcode", "version": 1}}\n' > "$icon_dir/Assets.xcassets/Contents.json"
        cat > "$iconset/Contents.json" <<EOF
{
  "images": [{"filename": "icon.png", "idiom": "universal", "platform": "ios", "size": "1024x1024"}],
  "info": {"author": "xcode", "version": 1}
}
EOF
        xcrun actool "$icon_dir/Assets.xcassets" --compile "$app" --platform "$sdk" \
            --minimum-deployment-target "$min" --app-icon AppIcon \
            --target-device iphone --target-device ipad \
            --output-partial-info-plist "$icon_dir/partial.plist" \
            --errors --warnings --output-format human-readable-text
    else
        # no actool: the PNGs of the home screen, made with sips
        echo "build_ios: warning: actool not found: the icon PNGs are made with sips (no asset catalog; the App Store wants one)" >&2
        for spec in "120 AppIcon60x60@2x.png" "180 AppIcon60x60@3x.png" "152 AppIcon76x76@2x~ipad.png" "167 AppIcon83.5x83.5@2x~ipad.png"; do
            size="${spec%% *}"
            sips -z "$size" "$size" "$icon" --out "$app/${spec#* }" >/dev/null
        done
        cat > "$icon_dir/partial.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIcons</key>
    <dict>
        <key>CFBundlePrimaryIcon</key>
        <dict>
            <key>CFBundleIconFiles</key><array><string>AppIcon60x60</string></array>
        </dict>
    </dict>
    <key>CFBundleIcons~ipad</key>
    <dict>
        <key>CFBundlePrimaryIcon</key>
        <dict>
            <key>CFBundleIconFiles</key>
            <array>
                <string>AppIcon60x60</string>
                <string>AppIcon76x76</string>
                <string>AppIcon83.5x83.5</string>
            </array>
        </dict>
    </dict>
</dict>
</plist>
EOF
    fi
    pb "Merge $icon_dir/partial.plist"
    echo "== the icon: $icon (iOS keeps home screen icons in a cache: if the old icon still shows, delete the app from the device and install it again)"
fi
if [ -n "$extra_plist" ]; then
    pb "Merge $extra_plist"
fi
plutil -lint "$plist" >/dev/null

# --- sign ------------------------------------------------------------------
# --associated-domain: webcredentials:<domain> in the entitlements file $1
add_domains() {
    [ -n "$domains" ] || return 0
    /usr/libexec/PlistBuddy -c "Delete :com.apple.developer.associated-domains" "$1" >/dev/null 2>&1 || true
    /usr/libexec/PlistBuddy -c "Add :com.apple.developer.associated-domains array" "$1"
    i=0
    for d in $domains; do
        /usr/libexec/PlistBuddy -c "Add :com.apple.developer.associated-domains:$i string webcredentials:$d" "$1"
        i=$((i + 1))
    done
}
if [ "$kind" = sim ]; then
    # the simulator takes an ad-hoc signature
    if [ -n "$domains" ]; then
        ents="out/ios/sim/$bin.entitlements"
        printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict/></plist>\n' > "$ents"
        add_domains "$ents"
        codesign --force --sign - --entitlements "$ents" --timestamp=none "$app"
    else
        codesign --force --sign - --timestamp=none "$app"
    fi
else
    work="out/ios/$kind"
    profile_plist() { security cms -D -i "$1" 2>/dev/null; }
    pget() { /usr/libexec/PlistBuddy -c "Print :$2" "$1" 2>/dev/null; }
    # the device of --run, for picking a profile that lists it
    device=""
    if [ "$run" = 1 ]; then
        device="${RF_IOS_DEVICE:-$(xcrun devicectl list devices 2>/dev/null | grep -E 'physical' | grep -E 'available|connected' | grep -oE '[0-9A-F]{8}-[0-9A-F]{16}|[0-9A-F]{8}(-[0-9A-F]{4}){3}-[0-9A-F]{12}' | head -1)}"
    fi
    profile="${RF_IOS_PROFILE:-}"
    if [ -z "$profile" ]; then
        # the best development profile: 3 the same id, 2 a wildcard of a
        # prefix, 1 the wildcard *; it must not be expired and must list
        # the device
        best=0
        now=$(date +%s)
        for f in "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"/*.mobileprovision "$HOME/Library/MobileDevice/Provisioning Profiles"/*.mobileprovision; do
            [ -f "$f" ] || continue
            profile_plist "$f" > "$work/try.plist" || continue
            [ "$(pget "$work/try.plist" Entitlements:get-task-allow)" = true ] || continue
            expires=$(date -j -f "%a %b %d %T %Z %Y" "$(pget "$work/try.plist" ExpirationDate)" +%s 2>/dev/null || echo 0)
            [ "$expires" -gt "$now" ] || continue
            if [ -n "$device" ] && ! grep -q "$device" "$work/try.plist"; then continue; fi
            # --associated-domain: the profile must allow the entitlement
            if [ -n "$domains" ] && ! pget "$work/try.plist" Entitlements:com.apple.developer.associated-domains >/dev/null; then continue; fi
            id=$(pget "$work/try.plist" Entitlements:application-identifier); id="${id#*.}"
            case "$bundle_id" in
                "$id") score=3 ;;
                *) case "$id" in
                       '*') score=1 ;;
                       *'*') case "$bundle_id" in ${id%\*}*) score=2 ;; *) score=0 ;; esac ;;
                       *) score=0 ;;
                   esac ;;
            esac
            if [ "$score" -gt "$best" ]; then best=$score; profile="$f"; fi
        done
        [ -n "$profile" ] || {
            if [ -n "$domains" ]; then
                echo "build_ios: no development profile fits $bundle_id${device:+ and the device $device} with the Associated Domains capability, which --associated-domain needs (a wildcard profile never has it). In Xcode: a project with the bundle id $bundle_id, automatic signing, Signing & Capabilities > + Capability > Associated Domains, then build it once so Xcode makes the profile. Or leave out --associated-domain" >&2
                exit 1
            fi
            echo "build_ios: no development profile fits $bundle_id${device:+ and the device $device}. Make one in Xcode (any project, automatic signing, this device), or set RF_IOS_PROFILE and RF_IOS_BUNDLE_ID" >&2
            exit 1
        }
    fi
    profile_plist "$profile" > "$work/profile.plist"
    echo "== profile $(pget "$work/profile.plist" Name) ($(basename "$profile"))"
    if [ -n "$domains" ] && ! pget "$work/profile.plist" Entitlements:com.apple.developer.associated-domains >/dev/null; then
        echo "build_ios: the profile $(pget "$work/profile.plist" Name) has no Associated Domains capability, so iOS would refuse to install the app signed with --associated-domain. Add the capability to the app id (Xcode: Signing & Capabilities > + Capability > Associated Domains) and use the new profile, or leave out --associated-domain" >&2
        exit 1
    fi
    sign="${RF_IOS_SIGN:-}"
    if [ -z "$sign" ]; then
        # a certificate of the profile whose key is in the keychain
        ids=$(security find-identity -v -p codesigning | grep -oE '[0-9A-F]{40}')
        n=$(plutil -extract DeveloperCertificates raw "$work/profile.plist" 2>/dev/null || echo 0)
        i=0
        while [ "$i" -lt "$n" ]; do
            sha=$(plutil -extract "DeveloperCertificates.$i" raw "$work/profile.plist" | base64 -d | openssl dgst -sha1 | awk '{print toupper($NF)}')
            if echo "$ids" | grep -qx "$sha"; then sign="$sha"; break; fi
            i=$((i + 1))
        done
        [ -n "$sign" ] || { echo "build_ios: no certificate of the profile is in the keychain: set RF_IOS_SIGN" >&2; exit 1; }
    fi
    cp "$profile" "$app/embedded.mobileprovision"
    ents="$work/$bin.entitlements"
    /usr/libexec/PlistBuddy -x -c 'Print :Entitlements' "$work/profile.plist" > "$ents"
    # a wildcard profile: the app's own id
    team=$(pget "$work/profile.plist" Entitlements:com.apple.developer.team-identifier)
    /usr/libexec/PlistBuddy -c "Set :application-identifier $team.$bundle_id" "$ents"
    add_domains "$ents"
    codesign --force --sign "$sign" --entitlements "$ents" --timestamp=none "$app"
fi
echo "== $app"

[ "$run" = 1 ] || exit 0

# --- run -------------------------------------------------------------------
# the RF_ variables of this shell, for the app (not the RF_IOS_ ones), as
# JSON for devicectl (values may hold spaces and quotes)
app_env_json=$(python3 -I -c 'import json, os; print(json.dumps({k: v for k, v in os.environ.items() if k.startswith("RF_") and not k.startswith("RF_IOS_")}))')

if [ "$kind" = device ]; then
    set -- --terminate-existing
    [ "$app_env_json" != "{}" ] && set -- "$@" --environment-variables "$app_env_json"
    [ -n "$device" ] || { echo "build_ios: no paired device found (xcrun devicectl list devices)" >&2; exit 1; }
    xcrun devicectl device install app --device "$device" "$app"
    echo "== $bundle_id starts on $device"
    if [ "$log" = 1 ]; then
        exec xcrun devicectl device process launch "$@" --console --device "$device" "$bundle_id"
    fi
    xcrun devicectl device process launch "$@" --device "$device" "$bundle_id"
    case "${RF_INSPECT:-}" in
        *connect*) echo "== the app dials ${RF_INSPECT_HOST:-RF_INSPECT_HOST (not set)}: rf-inspect-ui --listen must run there; the first time iOS asks to allow the local network" ;;
        *remote*|*lan*) echo "== the pairing code: in the banner at the top of the app's screen, or scripts/remote_ios.sh --code" ;;
    esac
    exit 0
fi

# A simulator of our own, booted without the Simulator app (no window).
# the newest iOS runtime, and the newest iPhone it runs (python3 comes
# with Xcode's command line tools)
pick=$(xcrun simctl list -j runtimes available | python3 -I -c '
import json, sys, os
rts = [r for r in json.load(sys.stdin)["runtimes"] if r.get("platform") == "iOS" and r.get("isAvailable")]
if not rts:
    sys.exit(0)
rt = max(rts, key=lambda r: [int(x) for x in r["version"].split(".")])
want = os.environ.get("RF_IOS_SIM_TYPE", "")
types = [t["identifier"] for t in rt.get("supportedDeviceTypes", []) if t.get("productFamily") == "iPhone"]
if want:
    types = [t for t in rt.get("supportedDeviceTypes", []) if want in (t["identifier"], t["name"])]
    types = [t["identifier"] for t in types]
print(rt["identifier"], types[-1] if types else "")
')
runtime="${pick%% *}"
type="${pick#* }"
[ -n "$runtime" ] && [ -n "$type" ] || { echo "build_ios: no iPhone simulator found: install an iOS runtime in Xcode" >&2; exit 1; }
sim_name="renderfi $(echo "$type" | sed 's/.*SimDeviceType\.//') $(echo "$runtime" | sed 's/.*SimRuntime\.//')"
udid="$(xcrun simctl list devices available | sed -n "s/^ *$sim_name (\([0-9A-F-]*\)).*/\1/p" | head -1)"
if [ -z "$udid" ]; then
    udid="$(xcrun simctl create "$sim_name" "$type" "$runtime")"
    echo "== made the simulator $sim_name ($udid)"
fi
xcrun simctl bootstatus "$udid" -b >/dev/null
xcrun simctl install "$udid" "$app"
# simctl gives the app the variables named SIMCTL_CHILD_<name>
for name in $(env | sed -n 's/^\(RF_[A-Za-z0-9_]*\)=.*/\1/p' | grep -v '^RF_IOS_'); do
    eval "export SIMCTL_CHILD_$name=\"\$$name\""
done
echo "== $bundle_id runs in $sim_name ($udid); stop it with: xcrun simctl terminate $udid $bundle_id"
echo "   shut the simulator down with: xcrun simctl shutdown $udid"
if [ "$log" = 1 ]; then
    exec xcrun simctl launch --console-pty --terminate-running-process "$udid" "$bundle_id"
fi
xcrun simctl launch --terminate-running-process "$udid" "$bundle_id"
