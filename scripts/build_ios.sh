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
#   --auto-sign      device builds: make a fitting development profile
#                    with Xcode even when one fits already (see below)
#   --no-auto-sign   device builds: never make a profile; stop and say
#                    what the closest profiles lack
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
#                      the development profile of Xcode's folders that
#                      fits best: the same bundle id, then a wildcard such
#                      as com.renderfi.*, then *. It must not be expired,
#                      must list the connected device, must allow
#                      Associated Domains (with --associated-domain) and
#                      must have a certificate in the keychain. Its
#                      entitlements are used.
#   RF_IOS_SIGN        device builds: the signing identity (its SHA-1 or
#                      its name, security find-identity -v -p codesigning).
#                      Default: a certificate of the profile that is in the
#                      keychain.
#   RF_IOS_AUTO_SIGN   device builds: 0 turns automatic signing off (as
#                      --no-auto-sign), 1 forces it (as --auto-sign).
#   RF_IOS_TEAM        automatic signing: the team id (10 characters, in
#                      Xcode > Settings > Accounts). Default: the team of
#                      the "Apple Development" certificate in the keychain,
#                      else of the profiles in Xcode's folders
#   RF_*               with --run, the other RF_ variables (RF_PLATFORM_LOG,
#                      RF_VERBOSE, RF_RENDERER, ...) are given to the app.
#   RF_IOS_DEVICE      device builds: the device (its UDID or name).
#                      Default: the first paired iPhone or iPad
#                      (xcrun devicectl list devices).
#
# Automatic signing (device builds): when no profile fits, the script does
# what Xcode's automatic signing does for a project of its own. It writes a
# small Xcode project with the bundle id, the team and the entitlements of
# the app (out/ios/signing/<bundle id>/) and builds it once with xcodebuild
# -allowProvisioningUpdates -allowProvisioningDeviceRegistration. Xcode
# then registers the device, adds the capabilities to the app id and puts
# a new development profile in its folder; the script takes that profile.
# Once per Mac: add your Apple account in Xcode > Settings > Accounts. Once
# per device: turn on Developer Mode (Settings > Privacy & Security) and
# trust the Mac.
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
auto_sign="${RF_IOS_AUTO_SIGN:-}"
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
        --auto-sign) auto_sign=1 ;;
        --no-auto-sign) auto_sign=0 ;;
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
# PlistBuddy is not on PATH on a Mac; one on PATH comes first (the tests)
plistbuddy=$(command -v PlistBuddy || echo /usr/libexec/PlistBuddy)
pb() { "$plistbuddy" -c "$1" "$plist" >/dev/null; }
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
    "$plistbuddy" -c "Delete :com.apple.developer.associated-domains" "$1" >/dev/null 2>&1 || true
    "$plistbuddy" -c "Add :com.apple.developer.associated-domains array" "$1"
    i=0
    for d in $domains; do
        "$plistbuddy" -c "Add :com.apple.developer.associated-domains:$i string webcredentials:$d" "$1"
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
    # a device: a development profile, its certificate and its entitlements.
    # scripts/ios/signing.py reads the profiles, picks one and says what the
    # others lack
    work="out/ios/$kind"
    signing() { python3 -I "$scripts/ios/signing.py" "$@"; }
    tab=$(printf '\t')
    xcode_profiles="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"
    device_profiles="$HOME/Library/MobileDevice/Provisioning Profiles"

    # the device: RF_IOS_DEVICE, else the first paired iPhone or iPad. Its
    # UDID (not the CoreDevice id) is what profiles list
    device=""
    device_name=""
    rm -f "$work/devices.json"
    xcrun devicectl list devices --json-output "$work/devices.json" >/dev/null 2>&1 || :
    if line=$(signing device --json "$work/devices.json" --want "${RF_IOS_DEVICE:-}"); then
        device="${line%%"$tab"*}"
        rest="${line#*"$tab"}"
        device_name="${rest%%"$tab"*}"
        if [ "${rest#*"$tab"}" = disabled ]; then
            echo "build_ios: warning: Developer Mode is off on $device_name: turn it on in Settings > Privacy & Security > Developer Mode" >&2
        fi
    elif [ -n "${RF_IOS_DEVICE:-}" ]; then
        device="$RF_IOS_DEVICE"
    fi

    # the identities whose keys are in the keychain
    security find-identity -v -p codesigning > "$work/identities.txt" 2>/dev/null || :
    grep -oE '[0-9A-F]{40}' "$work/identities.txt" > "$work/identity-shas.txt" || :

    # prints "<profile>\t<certificate SHA-1>"; what the profiles lack goes
    # to $work/near.txt
    find_profile() {
        set -- find --bundle-id "$bundle_id" --device "$device" --device-name "$device_name" \
            --domains "$domains" --team "${RF_IOS_TEAM:-}" "$@"
        if [ -n "${RF_IOS_SIGN:-}" ]; then
            set -- "$@" --any-cert
        else
            set -- "$@" --identities "$work/identity-shas.txt"
        fi
        signing "$@" "$xcode_profiles" "$device_profiles" 2> "$work/near.txt"
    }

    # the team for automatic signing: RF_IOS_TEAM, else the OU of the
    # "Apple Development" certificates whose keys are in the keychain, else
    # the teams of the profiles
    find_team() {
        if [ -n "${RF_IOS_TEAM:-}" ]; then echo "$RF_IOS_TEAM"; return 0; fi
        rm -rf "$work/certs"
        mkdir -p "$work/certs"
        for cn in "Apple Development" "iPhone Developer"; do
            security find-certificate -a -c "$cn" -p 2>/dev/null || :
        done | awk -v dir="$work/certs" '
            /BEGIN CERTIFICATE/ { n++; f = dir "/" n ".pem" }
            f { print > f }
            /END CERTIFICATE/ { close(f); f = "" }'
        teams=""
        for pem in "$work/certs"/*.pem; do
            [ -f "$pem" ] || continue
            sha=$(openssl x509 -noout -fingerprint -sha1 -in "$pem" 2>/dev/null | sed 's/.*=//; s/://g' | tr 'a-f' 'A-F')
            grep -qx "$sha" "$work/identity-shas.txt" || continue
            ou=$(openssl x509 -noout -subject -in "$pem" 2>/dev/null | grep -oE 'OU ?= ?[A-Z0-9]{10}' | grep -oE '[A-Z0-9]{10}$' || :)
            teams="$teams $ou"
        done
        teams=$(echo $teams | tr ' ' '\n' | grep . | sort -u || :)
        [ -n "$teams" ] || teams=$(signing teams "$xcode_profiles" "$device_profiles" | cut -f1)
        case "$(echo "$teams" | grep -c .)" in
            0) echo "build_ios: automatic signing: no team found (no Apple Development certificate in the keychain and no profile). Add your Apple account in Xcode > Settings > Accounts, or set RF_IOS_TEAM to your team id" >&2
               return 1 ;;
            1) echo "$teams" ;;
            *) echo "build_ios: automatic signing: there are several teams; set RF_IOS_TEAM to one of them:" >&2
               names=$(signing teams "$xcode_profiles" "$device_profiles")
               for t in $teams; do
                   n=$(echo "$names" | sed -n "s/^$t$tab//p" | head -1)
                   echo "  $t${n:+ ($n)}" >&2
               done
               return 1 ;;
        esac
    }

    # automatic signing: a throwaway Xcode project with the app's bundle id,
    # team and entitlements, built once so that Xcode registers the device
    # and puts a fitting development profile in its folder
    sdir="out/ios/signing/$bundle_id"
    auto_sign_run() {
        command -v xcodebuild >/dev/null || { echo "build_ios: automatic signing needs xcodebuild (install Xcode)" >&2; return 1; }
        team=$(find_team) || return 1
        rm -rf "$sdir"
        signing project --dir "$sdir" --bundle-id "$bundle_id" --team "$team" --min "$min" --domains "$domains" >/dev/null
        if command -v plutil >/dev/null; then
            plutil -lint "$sdir/Signing.xcodeproj/project.pbxproj" >/dev/null || { echo "build_ios: the generated Xcode project is not valid (a bug of build_ios.sh)" >&2; return 1; }
        fi
        if [ -n "$device" ]; then
            dest="id=$device"
        else
            dest="generic/platform=iOS"
            echo "build_ios: warning: no paired device found: the new profile lists only the devices the team has already" >&2
        fi
        echo "== automatic signing: xcodebuild makes a development profile for $bundle_id (team $team${device:+, device ${device_name:-$device}}); the log is $sdir/xcodebuild.log"
        if xcodebuild -project "$sdir/Signing.xcodeproj" -scheme Signing -configuration Debug \
            -destination "$dest" -derivedDataPath "$sdir/build" \
            -allowProvisioningUpdates -allowProvisioningDeviceRegistration \
            build CODE_SIGNING_ALLOWED=YES > "$sdir/xcodebuild.log" 2>&1; then
            return 0
        fi
        {
            echo "build_ios: automatic signing failed. The end of $sdir/xcodebuild.log:"
            tail -n 20 "$sdir/xcodebuild.log" | sed 's/^/  | /'
            xlog="$sdir/xcodebuild.log"
            if grep -qiE 'no account|no accounts|not signed in|sign in to|account .*(expired|invalid)' "$xlog"; then
                echo "Most likely: Xcode has no Apple account for the team $team."
            elif grep -qi 'developer mode' "$xlog"; then
                echo "Most likely: Developer Mode is off on the device."
            elif grep -qiE 'cannot be registered|not available\. please enter a different|failed registering bundle identifier|already (in use|taken)' "$xlog"; then
                echo "Most likely: another team has the bundle id $bundle_id: set RF_IOS_BUNDLE_ID to an id of your own (such as com.yourname.$bin)."
            elif grep -qiE 'unable to find a destination|not paired|is locked|not trusted|unavailable|is not available' "$xlog"; then
                echo "Most likely: the device is not ready: connect it, unlock it, and trust this Mac on it."
            fi
            echo "The usual causes:"
            echo "  - no Apple account in Xcode: Xcode > Settings > Accounts > + (a free account works for development)"
            echo "  - Developer Mode is off on the phone: Settings > Privacy & Security > Developer Mode, then restart it"
            echo "  - the device is not paired: connect it with a cable, unlock it, tap Trust on it"
            echo "  - another team has the bundle id: set RF_IOS_BUNDLE_ID to an id of your own"
        } >&2
        return 1
    }

    embedded="$sdir/build/Build/Products/Debug-iphoneos/Signing.app/embedded.mobileprovision"
    profile="${RF_IOS_PROFILE:-}"
    if [ -n "$profile" ]; then
        # the profile of RF_IOS_PROFILE: what it lacks is a warning
        found=$(find_profile --only "$profile") || { cat "$work/near.txt" >&2; exit 1; }
        cat "$work/near.txt" >&2
    else
        found=""
        if [ "$auto_sign" != 1 ]; then
            found=$(find_profile) || found=""
        fi
        if [ -z "$found" ]; then
            if [ "$auto_sign" = 0 ]; then
                cat "$work/near.txt" >&2
                echo "Automatic signing is off (--no-auto-sign or RF_IOS_AUTO_SIGN=0). Without it: make a fitting profile in Xcode, or set RF_IOS_PROFILE" >&2
                exit 1
            fi
            [ "$auto_sign" = 1 ] || echo "== no development profile fits $bundle_id: automatic signing"
            if auto_sign_run; then
                found=$(find_profile --extra "$embedded") || {
                    cat "$work/near.txt" >&2
                    echo "build_ios: automatic signing ran, but the new profile does not fit either (see above)" >&2
                    exit 1
                }
            else
                find_profile --extra "$embedded" >/dev/null || :
                cat "$work/near.txt" >&2
                exit 1
            fi
        fi
    fi
    profile="${found%%"$tab"*}"
    sign="${RF_IOS_SIGN:-${found#*"$tab"}}"
    info=$(signing info --profile "$profile")
    echo "== profile ${info%%"$tab"*} ($(basename "$profile"))"
    echo "== identity $sign $(grep -F "$sign" "$work/identities.txt" | sed -n 's/.*"\(.*\)".*/(\1)/p' | head -1)"
    cp "$profile" "$app/embedded.mobileprovision"
    ents="$work/$bin.entitlements"
    signing entitlements --profile "$profile" --bundle-id "$bundle_id" --domains "$domains" --out "$ents"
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
