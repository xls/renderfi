#!/bin/sh
# Tests the device signing of build_ios.sh (the profile search, what the
# near misses lack, automatic signing) on any system, with fake Mac tools
# on PATH: uname, xcrun, xcodebuild, security, PlistBuddy, plutil,
# codesign, rustup and cargo. openssl and python3 are the real ones. The
# fake xcodebuild "downloads" a profile as Xcode would. Nothing here runs
# the real xcodebuild: that path is checked on a Mac only.
#
#   scripts/tests/build_ios_signing.sh
#
# The files go to target/ios-signing-test of the repository.
set -eu
repo="$(cd "$(dirname "$0")/../.." && pwd)"
T="$repo/target/ios-signing-test"
rm -rf "$T"
mkdir -p "$T/bin" "$T/home" "$T/proj" "$T/fake"
FAKE="$T/fake"
export FAKE
command -v openssl >/dev/null || { echo "build_ios_signing: needs openssl" >&2; exit 1; }

# --- certificates: two of team TEAM123456, one of OTHER98765 ---------------
cert() {
    openssl req -x509 -newkey rsa:2048 -nodes -days 30 -keyout "$FAKE/$1.key" -out "$FAKE/$1.pem" \
        -subj "/UID=U$1/CN=Apple Development: Test ($1)/OU=$2/O=Test $2/C=US" 2>/dev/null
    openssl x509 -in "$FAKE/$1.pem" -outform der -out "$FAKE/$1.der"
    openssl x509 -noout -fingerprint -sha1 -in "$FAKE/$1.pem" | sed 's/.*=//; s/://g' | tr 'a-f' 'A-F' > "$FAKE/$1.sha"
}
cert mine TEAM123456
cert other OTHER98765
cert lost TEAM123456   # its key is not in the keychain
MINE=$(cat "$FAKE/mine.sha")
OTHER=$(cat "$FAKE/other.sha")
UDID=00008110-001A2B3C4D5E801E
# keychain $1...: the identities (certificates with keys) in the keychain
keychain() {
    : > "$FAKE/identities"
    : > "$FAKE/certs.pem"
    i=1
    for c in "$@"; do
        echo "  $i) $(cat "$FAKE/$c.sha") \"Apple Development: Test ($c)\"" >> "$FAKE/identities"
        cat "$FAKE/$c.pem" >> "$FAKE/certs.pem"
        i=$((i + 1))
    done
    echo "     $# valid identities found" >> "$FAKE/identities"
    cat "$FAKE/lost.pem" >> "$FAKE/certs.pem"
}

# --- profiles ----------------------------------------------------------------
cat > "$FAKE/mkprofile.py" <<'EOF'
# mkprofile.py <out> key=value...: a profile as a plain plist (the fake
# security cms -D prints it as it is)
import datetime, plistlib, sys, os
kv = dict(a.split("=", 1) for a in sys.argv[2:])
team = kv.get("team", "TEAM123456")
now = datetime.datetime.utcnow().replace(microsecond=0)
ents = {
    "application-identifier": f"{team}.{kv['id']}",
    "com.apple.developer.team-identifier": team,
    "get-task-allow": kv.get("dev", "1") == "1",
    "keychain-access-groups": [f"{team}.*"],
}
if kv.get("domains") == "1":
    ents["com.apple.developer.associated-domains"] = "*"
p = {
    "AppIDName": "test",
    "Name": kv.get("name", "test"),
    "UUID": kv["uuid"],
    "TeamIdentifier": [team],
    "TeamName": f"Test {team}",
    "CreationDate": now - datetime.timedelta(days=int(kv.get("age", "1"))),
    "ExpirationDate": now + datetime.timedelta(days=int(kv.get("days", "300"))),
    "Entitlements": ents,
    "DeveloperCertificates": [open(os.path.join(os.environ["FAKE"], c + ".der"), "rb").read() for c in kv.get("certs", "mine").split(",")],
}
if kv.get("devices"):
    p["ProvisionedDevices"] = kv["devices"].split(",")
with open(sys.argv[1], "wb") as f:
    plistlib.dump(p, f)
EOF
PROFILES="$T/home/Library/Developer/Xcode/UserData/Provisioning Profiles"
profile() { u="$1"; shift; mkdir -p "$PROFILES"; python3 -W ignore "$FAKE/mkprofile.py" "$PROFILES/$u.mobileprovision" uuid="$u" "$@"; }

# --- the fake tools ----------------------------------------------------------
tool() { cat > "$T/bin/$1"; chmod +x "$T/bin/$1"; }
tool uname <<'EOF'
#!/bin/sh
[ "${1:-}" = -m ] && echo arm64 || echo Darwin
EOF
tool rustup <<'EOF'
#!/bin/sh
printf 'aarch64-apple-ios\naarch64-apple-ios-sim\n'
EOF
tool cargo <<'EOF'
#!/bin/sh
case "$1" in
    metadata) printf '{"target_directory": "%s", "packages": [{"name": "demo", "manifest_path": "%s/demo/Cargo.toml", "targets": [{"name": "demo", "kind": ["bin"]}]}]}\n' "$CARGO_TARGET_DIR" "$PWD" ;;
    build) target=""; while [ $# -gt 0 ]; do [ "$1" = --target ] && target="$2"; shift; done
           mkdir -p "$CARGO_TARGET_DIR/$target/release"; echo exe > "$CARGO_TARGET_DIR/$target/release/demo" ;;
esac
EOF
tool xcrun <<'EOF'
#!/bin/sh
case "$*" in
    *--show-sdk-path*) echo /fake/sdk ;;
    "--find actool") exit 1 ;;
    "devicectl list devices --json-output "*) [ -f "$FAKE/devices.json" ] && cp "$FAKE/devices.json" "$5" ;;
    *) echo "xcrun $*" >> "$FAKE/xcrun.log" ;;
esac
EOF
tool security <<'EOF'
#!/bin/sh
case "$1" in
    find-identity) cat "$FAKE/identities" ;;
    find-certificate) case "$*" in *"Apple Development"*) cat "$FAKE/certs.pem" ;; esac ;;
    cms) cat "$4" ;;
    *) exit 1 ;;
esac
EOF
tool PlistBuddy <<'EOF'
#!/bin/sh
exit 0
EOF
tool codesign <<'EOF'
#!/bin/sh
echo "codesign $*" >> "$FAKE/codesign.log"
EOF
# plutil -lint: an XML plist, or an old-style one (project.pbxproj) read
# by a small parser that also checks that every object id it refers to
# is defined
cat > "$FAKE/lint.py" <<'EOF'
import plistlib, re, sys
data = open(sys.argv[1], "rb").read()
try:
    plistlib.loads(data)
    sys.exit(0)
except Exception:
    pass
text = re.sub(r"/\*.*?\*/", "", data.decode("utf-8"), flags=re.S)
text = re.sub(r"^//.*$", "", text, flags=re.M)
pos = 0
def ws():
    global pos
    while pos < len(text) and text[pos].isspace():
        pos += 1
def value():
    global pos
    ws()
    c = text[pos]
    if c == "{":
        pos += 1; d = {}
        while True:
            ws()
            if text[pos] == "}":
                pos += 1; return d
            k = value(); ws()
            assert text[pos] == "=", f"= expected at {pos}"; pos += 1
            v = value(); ws()
            assert text[pos] == ";", f"; expected at {pos}"; pos += 1
            d[k] = v
    if c == "(":
        pos += 1; a = []
        while True:
            ws()
            if text[pos] == ")":
                pos += 1; return a
            a.append(value()); ws()
            if text[pos] == ",":
                pos += 1
            else:
                assert text[pos] == ")", f") expected at {pos}"
    if c == '"':
        pos += 1; s = ""
        while text[pos] != '"':
            if text[pos] == "\\":
                pos += 1
            s += text[pos]; pos += 1
        pos += 1; return s
    m = re.compile(r"[A-Za-z0-9_$/:.\-]+").match(text, pos)
    assert m, f"a value expected at {pos}: {text[pos:pos+20]!r}"
    pos = m.end(); return m.group(0)
try:
    root = value(); ws()
    assert pos == len(text), "text after the end"
    objs = root["objects"]
    ids = set(objs)
    assert root["rootObject"] in ids
    for k, o in objs.items():
        assert "isa" in o, k
        for v in o.values():
            for x in (v if isinstance(v, list) else [v]):
                if isinstance(x, str) and re.fullmatch(r"RF[0-9A-F]{22}", x):
                    assert x in ids, f"{k} refers to {x}, which is not defined"
except (AssertionError, IndexError, KeyError) as e:
    print(f"{sys.argv[1]}: not a valid plist: {e}", file=sys.stderr)
    sys.exit(1)
EOF
tool plutil <<'EOF'
#!/bin/sh
[ "$1" = -lint ] || exit 1
echo "$2" >> "$FAKE/plutil.log"
python3 "$FAKE/lint.py" "$2"
EOF
# xcodebuild: logs its arguments; makes the profile Xcode would make for
# the project (its bundle id, team and entitlements; the device of
# -destination), or fails as told by $FAKE/xcodebuild-fail
tool xcodebuild <<'EOF'
#!/bin/sh
printf '%s\n' "$@" > "$FAKE/xcodebuild.args"
if [ -f "$FAKE/xcodebuild-fail" ]; then cat "$FAKE/xcodebuild-fail"; exit 65; fi
proj=""; dest=""
while [ $# -gt 0 ]; do
    case "$1" in -project) proj="$2" ;; -destination) dest="$2" ;; esac
    shift
done
pbx="$proj/project.pbxproj"
id=$(sed -n 's/.*PRODUCT_BUNDLE_IDENTIFIER = "*\([^";]*\)"*;.*/\1/p' "$pbx" | head -1)
team=$(sed -n 's/.*DEVELOPMENT_TEAM = "*\([^";]*\)"*;.*/\1/p' "$pbx" | head -1)
domains=0
grep -q associated-domains "$proj/../Signing.entitlements" && domains=1
dir="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"
mkdir -p "$dir"
certs=mine
[ "$team" = OTHER98765 ] && certs=other
python3 -W ignore "$FAKE/mkprofile.py" "$dir/fresh0001.mobileprovision" uuid=fresh0001 id="$id" team="$team" \
    domains="$domains" devices="${dest#id=}" certs="$certs" age=0 name="iOS Team Provisioning Profile: $id"
echo "** BUILD SUCCEEDED **"
EOF

cat > "$FAKE/devices.json" <<EOF
{"result": {"devices": [
  {"identifier": "11111111-2222-3333-4444-555555555555",
   "deviceProperties": {"name": "Test iPhone", "developerModeStatus": "enabled"},
   "hardwareProperties": {"udid": "$UDID", "platform": "iOS", "reality": "physical"},
   "connectionProperties": {"pairingState": "paired", "tunnelState": "connected"}}
]}}
EOF

# --- running the script --------------------------------------------------------
fails=0
ok() { echo "ok: $1"; }
bad() { echo "FAIL: $1" >&2; fails=$((fails + 1)); }
has() { grep -qF -- "$2" "$1" 2>/dev/null || bad "$3: $1 has no '$2'"; }
hasnt() { if grep -qF -- "$2" "$1"; then bad "$3: $1 has '$2'"; fi; }
reset() {
    rm -rf "$T/home/Library" "$T/proj/out"
    rm -f "$FAKE/xcodebuild.args" "$FAKE/xcodebuild-fail" "$FAKE/codesign.log" "$FAKE/plutil.log"
    keychain mine
}
# build <name> <args>...: runs build_ios.sh demo <args> in the fake project;
# its output goes to $T/<name>.out, its exit code to $status. $t_team,
# $t_profile and $t_auto are RF_IOS_TEAM, RF_IOS_PROFILE and
# RF_IOS_AUTO_SIGN for this one run
t_team=""; t_profile=""; t_auto=""
build() {
    name="$1"; shift
    status=0
    (cd "$T/proj" && env -u RF_IOS_SIGN -u RF_IOS_DEVICE -u RF_IOS_ICON \
        HOME="$T/home" PATH="$T/bin:$PATH" CARGO_TARGET_DIR="$T/target" RF_IOS_BUNDLE_ID=com.example.demo \
        RF_IOS_TEAM="$t_team" RF_IOS_PROFILE="$t_profile" RF_IOS_AUTO_SIGN="$t_auto" \
        sh "$repo/scripts/build_ios.sh" demo "$@") > "$T/$name.out" 2>&1 || status=$?
    t_team=""; t_profile=""; t_auto=""
}
SIGNDIR="$T/proj/out/ios/signing/com.example.demo"
REL=out/ios/signing/com.example.demo

# 1. no profile: automatic signing makes one, and the app is signed with it
reset
build auto --device --associated-domain example.com
o="$T/auto.out"
if [ "$status" = 0 ]; then ok "auto: the build ends well"; else bad "auto: exit $status"; cat "$o" >&2; fi
a="$FAKE/xcodebuild.args"
if [ -f "$a" ]; then
    for want in -allowProvisioningUpdates -allowProvisioningDeviceRegistration "id=$UDID" CODE_SIGNING_ALLOWED=YES \
        -scheme Signing -configuration Debug build "$REL/Signing.xcodeproj" "$REL/build"; do
        grep -qxF -- "$want" "$a" || bad "auto: xcodebuild without $want"
    done
    ok "auto: xcodebuild's arguments"
else
    bad "auto: xcodebuild did not run"
fi
pbx="$SIGNDIR/Signing.xcodeproj/project.pbxproj"
has "$pbx" "PRODUCT_BUNDLE_IDENTIFIER = com.example.demo;" auto
has "$pbx" "DEVELOPMENT_TEAM = TEAM123456;" auto
has "$pbx" "DevelopmentTeam = TEAM123456;" auto
has "$pbx" "CODE_SIGN_STYLE = Automatic;" auto
has "$pbx" 'IPHONEOS_DEPLOYMENT_TARGET = "16.0";' auto
has "$pbx" "CODE_SIGN_ENTITLEMENTS = Signing.entitlements;" auto
has "$SIGNDIR/Signing.xcodeproj/xcshareddata/xcschemes/Signing.xcscheme" 'BlueprintIdentifier = "RF0000000000000000000008"' auto
has "$FAKE/plutil.log" "$REL/Signing.xcodeproj/project.pbxproj" "auto: plutil -lint checked the project"
python3 "$FAKE/lint.py" "$pbx" && ok "auto: the project parses, every object it names is defined" || bad "auto: the project does not parse"
python3 -c 'import plistlib,sys; e=plistlib.load(open(sys.argv[1],"rb")); assert e=={"com.apple.developer.associated-domains":["webcredentials:example.com"]}, e' \
    "$SIGNDIR/Signing.entitlements" && ok "auto: the project's entitlements" || bad "auto: the project's entitlements"
has "$o" "== no development profile fits com.example.demo: automatic signing" auto
has "$o" "== profile iOS Team Provisioning Profile: com.example.demo (fresh0001.mobileprovision)" auto
has "$o" "== identity $MINE (Apple Development: Test (mine))" auto
has "$FAKE/codesign.log" "--sign $MINE" auto
ents="$T/proj/out/ios/device/demo.entitlements"
python3 -c 'import plistlib,sys; e=plistlib.load(open(sys.argv[1],"rb")); assert e["application-identifier"]=="TEAM123456.com.example.demo" and e["com.apple.developer.associated-domains"]==["webcredentials:example.com"] and e["get-task-allow"] is True, e' \
    "$ents" && ok "auto: the app's entitlements" || bad "auto: the app's entitlements"
cmp -s "$PROFILES/fresh0001.mobileprovision" "$T/proj/out/ios/device/demo.app/embedded.mobileprovision" \
    && ok "auto: the new profile is in the bundle" || bad "auto: embedded.mobileprovision"

# 2. a fitting profile: no automatic signing
reset
profile fit1 id=com.example.demo devices="$UDID" domains=1 name="Demo dev"
build fits --device --associated-domain example.com
if [ "$status" = 0 ] && [ ! -f "$FAKE/xcodebuild.args" ]; then ok "fits: no xcodebuild"; else bad "fits: exit $status, or xcodebuild ran"; cat "$T/fits.out" >&2; fi
has "$T/fits.out" "== profile Demo dev (fit1.mobileprovision)" fits

# 3. --auto-sign makes a profile even when one fits; the same id and
# newer wins
build forced --device --auto-sign
if [ "$status" = 0 ] && [ -f "$FAKE/xcodebuild.args" ]; then ok "forced: xcodebuild ran"; else bad "forced: exit $status, or no xcodebuild"; fi
has "$T/forced.out" "(fresh0001.mobileprovision)" forced

# 4. near misses, with --no-auto-sign: what each lacks, the closest first
reset
profile aaaa0001 id=com.example.demo domains=1 devices=00008030-000000000000002E name="Old dev"
profile bbbb0002 id=com.example.demo dev=0 domains=1 name="Store"
profile cccc0003 id=com.example.demo devices="$UDID" domains=1 days=-62 name="Expired"
profile dddd0004 id='com.example.*' devices="$UDID" name="Wildcard"
profile eeee0005 id=com.example.demo devices="$UDID" name="No domains"
profile ffff0006 id=com.example.demo devices="$UDID" domains=1 certs=lost name="Lost key"
profile 99990007 id=net.other.app devices="$UDID" domains=1 name="Other app"
build near --device --associated-domain example.com --no-auto-sign
o="$T/near.out"
[ "$status" != 0 ] && ok "near: --no-auto-sign stops" || bad "near: exit 0"
[ -f "$FAKE/xcodebuild.args" ] && bad "near: xcodebuild ran"
has "$o" "build_ios: no development profile fits com.example.demo with the device Test iPhone and the Associated Domains capability." near
has "$o" "com.example.demo development profile aaaa0001 (Old dev): does not list this device (Test iPhone)" near
has "$o" "com.example.demo profile bbbb0002 (Store): a Store (distribution) profile, not a development one; does not list this device (Test iPhone)" near
has "$o" "com.example.demo development profile cccc0003 (Expired): expired " near
has "$o" "com.example.* development profile dddd0004 (Wildcard): wildcard, cannot have Associated Domains" near
has "$o" "com.example.demo development profile eeee0005 (No domains): no Associated Domains capability" near
has "$o" "com.example.demo development profile ffff0006 (Lost key): its certificate is not in the keychain" near
has "$o" "1 other profile is for other app ids." near
has "$o" "Automatic signing is off (--no-auto-sign or RF_IOS_AUTO_SIGN=0)" near
hasnt "$o" "Other app" near
# the Store profile lacks two things: it comes after those that lack one
first=$(grep -n "(Store)" "$o" | cut -d: -f1)
last_one=$(grep -n "(Lost key)\|(No domains)\|(Old dev)" "$o" | tail -1 | cut -d: -f1)
[ "$first" -gt "$last_one" ] && ok "near: ranked by what they lack" || bad "near: the ranking"
# a same-id profile comes before the wildcard with the same number of problems
[ "$(grep -n "(Wildcard)" "$o" | cut -d: -f1)" -gt "$(grep -n "(No domains)" "$o" | cut -d: -f1)" ] \
    && ok "near: the same id before a wildcard" || bad "near: wildcard ranking"
t_auto=0; build near_env --device --associated-domain example.com
[ "$status" != 0 ] && [ ! -f "$FAKE/xcodebuild.args" ] && ok "near: RF_IOS_AUTO_SIGN=0 stops" || bad "near: RF_IOS_AUTO_SIGN=0"

# 5. automatic signing fails: the end of the log and the causes
touch "$FAKE/xcodebuild-fail"
printf 'note: Using new build system\nerror: No Accounts: Add a new account in Accounts settings.\n** BUILD FAILED **\n' > "$FAKE/xcodebuild-fail"
build failed --device --associated-domain example.com
o="$T/failed.out"
[ "$status" != 0 ] && ok "failed: stops" || bad "failed: exit 0"
has "$o" "build_ios: automatic signing failed. The end of out/ios/signing/com.example.demo/xcodebuild.log:" failed
has "$o" "  | error: No Accounts: Add a new account in Accounts settings." failed
has "$o" "Most likely: Xcode has no Apple account for the team TEAM123456." failed
has "$o" "Developer Mode is off on the phone" failed
has "$o" "another team has the bundle id" failed
has "$o" "(No domains): no Associated Domains capability" failed

# 6. the team: several in the keychain; RF_IOS_TEAM picks one
reset
keychain mine other
build teams --device
has "$T/teams.out" "there are several teams; set RF_IOS_TEAM to one of them:" teams
has "$T/teams.out" "  OTHER98765" teams
has "$T/teams.out" "  TEAM123456" teams
t_team=OTHER98765; build team_env --device
[ "$status" = 0 ] && ok "team: RF_IOS_TEAM" || { bad "team: exit $status"; cat "$T/team_env.out" >&2; }
has "$SIGNDIR/Signing.xcodeproj/project.pbxproj" "DEVELOPMENT_TEAM = OTHER98765;" team_env
has "$T/team_env.out" "== identity $OTHER" team_env
# no certificate: the team of the profiles
reset
keychain
profile tttt0001 id=net.other.app team=PROF000001
build team_prof --device
has "$SIGNDIR/Signing.xcodeproj/project.pbxproj" "DEVELOPMENT_TEAM = PROF000001;" team_prof

# 7. RF_IOS_PROFILE without Associated Domains stops; with them it is used
reset
profile gggg0001 id='com.example.*' devices="$UDID" name="Mine wild"
t_profile="$PROFILES/gggg0001.mobileprovision"; build given --device --associated-domain example.com
[ "$status" != 0 ] && ok "given: no Associated Domains stops" || bad "given: exit 0"
has "$T/given.out" "has no Associated Domains capability" given
t_profile="$PROFILES/gggg0001.mobileprovision"; build given2 --device
[ "$status" = 0 ] && [ ! -f "$FAKE/xcodebuild.args" ] && ok "given: used as it is" || bad "given: exit $status"

# 8. the simulator is as before: an ad-hoc signature, no profile
reset
build sim --sim
[ "$status" = 0 ] && ok "sim: the build ends well" || bad "sim: exit $status"
has "$FAKE/codesign.log" "codesign --force --sign - --timestamp=none out/ios/sim/demo.app" sim
[ -f "$FAKE/xcodebuild.args" ] && bad "sim: xcodebuild ran"

if [ "$fails" = 0 ]; then
    echo "build_ios_signing: all checks passed"
else
    echo "build_ios_signing: $fails checks failed (the outputs are in $T)" >&2
    exit 1
fi
