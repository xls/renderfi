#!/usr/bin/env python3
"""The signing helper of build_ios.sh for device builds.

    python3 signing.py device --json <devicectl list devices json> [--want <udid or name>]
    python3 signing.py find --bundle-id <id> [--device <udid>] [--domains "<d> ..."]
                            [--team <team>] [--identities <file> | --any-cert]
                            [--only <profile>] [--extra <profile>]... <folder>...
    python3 signing.py entitlements --profile <p> --bundle-id <id> [--domains "..."] --out <file>
    python3 signing.py info --profile <p>
    python3 signing.py teams <folder>...
    python3 signing.py project --dir <folder> --bundle-id <id> --team <team>
                               --min <iOS version> [--domains "..."]

device: the paired iPhone or iPad (the first, or the one named by --want)
from the JSON of `xcrun devicectl list devices --json-output`. Prints
"<udid>\t<name>\t<developer mode>". The UDID is the one that provisioning
profiles list (not the CoreDevice identifier).

find: the development profile that fits best. It must be a development
profile (get-task-allow), not be expired, list --device (when given), allow
the Associated Domains capability (with --domains), be of --team (when
given) and have a certificate whose SHA-1 is in --identities (one per line;
--any-cert skips this: RF_IOS_SIGN names the identity). Of those, the same
bundle id wins over a wildcard of a prefix (com.renderfi.*), which wins
over *; then the newest. Prints "<profile>\t<certificate SHA-1>". When none
fits, it prints the closest profiles and what each lacks, and ends with 1.
--only checks one profile (RF_IOS_PROFILE): it prints what the profile
lacks as warnings and ends with 1 only when it cannot work at all (no
Associated Domains for --domains, no certificate in the keychain).

entitlements: the entitlements the app is signed with: the profile's, with
the app's own application-identifier (for a wildcard profile) and the
entitlements of extra_entitlements() (--associated-domain).

project: a throwaway Xcode project with one iOS app target, automatic
signing, the bundle id and the team, whose entitlements file holds the
same extra_entitlements(). xcodebuild -allowProvisioningUpdates builds it
so that Xcode registers the device and makes a development profile that
fits the app, as it does for a project of its own.

Python's standard library only (Xcode's command line tools have Python 3.9).
"""
import datetime
import glob
import hashlib
import json
import os
import plistlib
import shutil
import subprocess
import sys


def fail(msg):
    print(f"build_ios: {msg}", file=sys.stderr)
    sys.exit(1)


def args_of(argv, multi=(), flags=()):
    """--name value pairs (names in multi may repeat), flags, and the rest."""
    out = {m: [] for m in multi}
    rest = []
    i = 0
    while i < len(argv):
        a = argv[i]
        if a.startswith("--"):
            key = a[2:]
            if key in flags:
                out[key] = True
                i += 1
                continue
            if i + 1 >= len(argv):
                fail(f"signing.py: {a} needs a value")
            if key in multi:
                out[key].append(argv[i + 1])
            else:
                out[key] = argv[i + 1]
            i += 2
        else:
            rest.append(a)
            i += 1
    return out, rest


# --- the entitlements renderfi adds -------------------------------------------

def extra_entitlements(domains):
    """The entitlements the script adds to the profile's. The throwaway
    project asks Xcode for exactly these, so the profile it makes allows
    them."""
    ents = {}
    if domains:
        ents["com.apple.developer.associated-domains"] = [f"webcredentials:{d}" for d in domains]
    return ents


# --- profiles -----------------------------------------------------------------

def read_profile(path):
    """The plist inside a .mobileprovision (a CMS envelope), or None."""
    data = None
    if shutil.which("security"):
        try:
            r = subprocess.run(["security", "cms", "-D", "-i", path], capture_output=True, timeout=30)
            if r.returncode == 0 and r.stdout:
                data = r.stdout
        except (OSError, subprocess.SubprocessError):
            data = None
    if data is None:
        # the plist is in the envelope as it is: take it out
        try:
            with open(path, "rb") as f:
                raw = f.read()
        except OSError:
            return None
        start = raw.find(b"<?xml")
        end = raw.find(b"</plist>")
        if start < 0 or end < 0:
            return None
        data = raw[start:end + len(b"</plist>")]
    try:
        p = plistlib.loads(data)
    except Exception:
        return None
    return p if isinstance(p, dict) else None


def utc_now():
    return datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None)


def naive(d):
    if isinstance(d, datetime.datetime) and d.tzinfo is not None:
        return d.astimezone(datetime.timezone.utc).replace(tzinfo=None)
    return d


def app_id(p):
    """The bundle id part of the profile's application-identifier."""
    ident = p.get("Entitlements", {}).get("application-identifier", "")
    return ident.split(".", 1)[1] if "." in ident else ident


def team_of(p):
    ents = p.get("Entitlements", {})
    team = ents.get("com.apple.developer.team-identifier")
    if not team:
        ids = p.get("TeamIdentifier") or []
        team = ids[0] if ids else ""
    return team


def bundle_score(bundle_id, ident):
    """3 the same id, 2 a wildcard of a prefix, 1 the wildcard *, 0 no fit."""
    if ident == bundle_id:
        return 3
    if ident == "*":
        return 1
    if ident.endswith("*") and bundle_id.startswith(ident[:-1]):
        return 2
    return 0


def cert_shas(p):
    out = []
    for der in p.get("DeveloperCertificates", []) or []:
        if isinstance(der, bytes):
            out.append(hashlib.sha1(der).hexdigest().upper())
    return out


def kind_of(p):
    """'development', or the kind of distribution profile."""
    if p.get("Entitlements", {}).get("get-task-allow") is True:
        return "development"
    if p.get("ProvisionsAllDevices"):
        return "an Enterprise (distribution) profile"
    if p.get("ProvisionedDevices"):
        return "an Ad Hoc (distribution) profile"
    return "a Store (distribution) profile"


def judge(path, p, opts):
    """(bundle score, problems, chosen certificate SHA-1)."""
    bundle_id = opts["bundle_id"]
    ident = app_id(p)
    score = bundle_score(bundle_id, ident)
    problems = []
    kind = kind_of(p)
    if kind != "development":
        problems.append(f"{kind}, not a development one")
    exp = naive(p.get("ExpirationDate"))
    if isinstance(exp, datetime.datetime) and exp <= utc_now():
        problems.append(f"expired {exp.strftime('%Y-%m-%d')}")
    if opts["domains"]:
        if score in (1, 2):
            problems.append("wildcard, cannot have Associated Domains")
        elif "com.apple.developer.associated-domains" not in p.get("Entitlements", {}):
            problems.append("no Associated Domains capability")
    device = opts["device"]
    if device:
        devices = [str(d).upper() for d in p.get("ProvisionedDevices", []) or []]
        if not p.get("ProvisionsAllDevices") and device.upper() not in devices:
            name = opts.get("device_name")
            problems.append(f"does not list this device{f' ({name})' if name else ''}")
    team = opts["team"]
    if team and team_of(p) != team:
        problems.append(f"of the team {team_of(p)}, not {team} (RF_IOS_TEAM)")
    sha = ""
    if opts["identities"] is not None:
        mine = [s for s in cert_shas(p) if s in opts["identities"]]
        if mine:
            sha = mine[0]
        else:
            problems.append("its certificate is not in the keychain")
    return score, problems, sha


def label(path, p):
    """'net.rizos.litty development profile cff380d9 "Name"'."""
    uuid = str(p.get("UUID") or os.path.splitext(os.path.basename(path))[0])
    kind = "development profile" if kind_of(p) == "development" else "profile"
    name = p.get("Name", "")
    return f"{app_id(p) or '?'} {kind} {uuid[:8].lower()}{f' ({name})' if name else ''}"


def profile_files(folders, extra):
    files = []
    for f in folders:
        files += sorted(glob.glob(os.path.join(f, "*.mobileprovision")))
    files += [e for e in extra if os.path.isfile(e)]
    seen = set()
    out = []
    for f in files:
        real = os.path.realpath(f)
        if real not in seen:
            seen.add(real)
            out.append(f)
    return out


def read_identities(path):
    if not path:
        return None
    try:
        with open(path) as f:
            return {line.strip().upper() for line in f if line.strip()}
    except OSError:
        return set()


def cmd_find(argv):
    a, folders = args_of(argv, multi=("extra",), flags=("any-cert",))
    opts = {
        "bundle_id": a.get("bundle-id") or fail("signing.py find: --bundle-id is missing"),
        "device": a.get("device", ""),
        "device_name": a.get("device-name", ""),
        "domains": a.get("domains", "").split(),
        "team": a.get("team", ""),
        "identities": None if a.get("any-cert") else read_identities(a.get("identities", "")) or set(),
    }
    want = []
    if opts["device"]:
        want.append(f"the device {opts['device_name'] or opts['device']}")
    if opts["domains"]:
        want.append("the Associated Domains capability")

    if a.get("only"):
        path = a["only"]
        p = read_profile(path)
        if p is None:
            fail(f"RF_IOS_PROFILE: {path} is not a provisioning profile")
        score, problems, sha = judge(path, p, opts)
        if score == 0:
            problems.insert(0, f"for the app id {app_id(p)}, not {opts['bundle_id']}")
        for prob in problems:
            print(f"build_ios: warning: {label(path, p)}: {prob}", file=sys.stderr)
        if any("Associated Domains" in x for x in problems):
            fail(f"the profile {p.get('Name', path)} has no Associated Domains capability, so iOS would refuse "
                 "to install the app signed with --associated-domain. Leave out RF_IOS_PROFILE (automatic "
                 "signing makes a profile with the capability), or leave out --associated-domain")
        if opts["identities"] is not None and not sha:
            fail("no certificate of the profile is in the keychain: set RF_IOS_SIGN")
        print(f"{path}\t{sha}")
        return 0

    files = profile_files(folders, a["extra"])
    fits = []
    near = []
    others = 0
    for path in files:
        p = read_profile(path)
        if p is None:
            continue
        score, problems, sha = judge(path, p, opts)
        if score == 0:
            others += 1
            continue
        created = naive(p.get("CreationDate")) or datetime.datetime.min
        if not problems:
            fits.append((score, created, path, sha))
        else:
            exp = naive(p.get("ExpirationDate")) or datetime.datetime.min
            near.append((len(problems), -score, -exp.timestamp() if exp != datetime.datetime.min else 0, path, p, problems))
    if fits:
        fits.sort(key=lambda t: (t[0], t[1]), reverse=True)
        _, _, path, sha = fits[0]
        print(f"{path}\t{sha}")
        return 0

    need = f" with {' and '.join(want)}" if want else ""
    print(f"build_ios: no development profile fits {opts['bundle_id']}{need}.", file=sys.stderr)
    if near:
        near.sort(key=lambda t: t[:3])
        print("The closest ones, and what each lacks:", file=sys.stderr)
        for _, _, _, path, p, problems in near[:10]:
            print(f"  {label(path, p)}: {'; '.join(problems)}", file=sys.stderr)
        if len(near) > 10:
            print(f"  (and {len(near) - 10} more)", file=sys.stderr)
    elif not files:
        print("There are no provisioning profiles in Xcode's folders.", file=sys.stderr)
    if others:
        print(f"{others} other profile{'s are' if others > 1 else ' is'} for other app ids.", file=sys.stderr)
    return 1


def cmd_entitlements(argv):
    a, _ = args_of(argv)
    p = read_profile(a["profile"]) or fail(f"{a['profile']} is not a provisioning profile")
    ents = dict(p.get("Entitlements", {}))
    team = team_of(p)
    ents["application-identifier"] = f"{team}.{a['bundle-id']}"
    ents.update(extra_entitlements(a.get("domains", "").split()))
    with open(a["out"], "wb") as f:
        plistlib.dump(ents, f)
    return 0


def cmd_info(argv):
    a, _ = args_of(argv)
    p = read_profile(a["profile"]) or fail(f"{a['profile']} is not a provisioning profile")
    print(f"{p.get('Name', '?')}\t{team_of(p)}\t{p.get('UUID', '')}")
    return 0


def cmd_teams(argv):
    _, folders = args_of(argv)
    teams = {}
    for path in profile_files(folders, []):
        p = read_profile(path)
        if p is None:
            continue
        t = team_of(p)
        if t:
            teams.setdefault(t, p.get("TeamName", ""))
    for t in sorted(teams):
        print(f"{t}\t{teams[t]}")
    return 0


# --- devices ------------------------------------------------------------------

def cmd_device(argv):
    a, _ = args_of(argv)
    want = a.get("want", "")
    try:
        with open(a["json"]) as f:
            devices = json.load(f).get("result", {}).get("devices", [])
    except (OSError, ValueError, KeyError):
        devices = []
    found = []
    for d in devices:
        hw = d.get("hardwareProperties", {}) or {}
        props = d.get("deviceProperties", {}) or {}
        conn = d.get("connectionProperties", {}) or {}
        if hw.get("reality", "physical") != "physical":
            continue
        if hw.get("platform", "iOS") not in ("iOS", "iPadOS"):
            continue
        udid = hw.get("udid", "")
        names = {udid.upper(), str(d.get("identifier", "")).upper(), str(props.get("name", "")).upper()}
        entry = (udid, props.get("name", ""), props.get("developerModeStatus", ""))
        # a connected device before one that is only paired
        rank = 0 if conn.get("tunnelState") == "connected" else 1
        if want:
            if want.upper() in names:
                found.append((rank, entry))
        elif conn.get("pairingState", "paired") == "paired":
            found.append((rank, entry))
    if not found:
        return 1
    found.sort(key=lambda t: t[0])
    print("\t".join(found[0][1]))
    return 0


# --- the throwaway Xcode project ------------------------------------------------

def q(s):
    """A string in an old-style (OpenStep) plist."""
    s = str(s)
    if s and all(c.isalnum() or c in "_./" for c in s) and not s[0].isdigit():
        return s
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


PBXPROJ = """// !$*UTF8*$!
{
	archiveVersion = 1;
	classes = {
	};
	objectVersion = 56;
	objects = {

/* Begin PBXBuildFile section */
		RF0000000000000000000001 /* main.m in Sources */ = {isa = PBXBuildFile; fileRef = RF0000000000000000000002 /* main.m */; };
/* End PBXBuildFile section */

/* Begin PBXFileReference section */
		RF0000000000000000000002 /* main.m */ = {isa = PBXFileReference; lastKnownFileType = sourcecode.c.objc; path = main.m; sourceTree = "<group>"; };
		RF0000000000000000000003 /* Info.plist */ = {isa = PBXFileReference; lastKnownFileType = text.plist.xml; path = Info.plist; sourceTree = "<group>"; };
		RF0000000000000000000004 /* Signing.entitlements */ = {isa = PBXFileReference; lastKnownFileType = text.plist.entitlements; path = Signing.entitlements; sourceTree = "<group>"; };
		RF0000000000000000000005 /* Signing.app */ = {isa = PBXFileReference; explicitFileType = wrapper.application; includeInIndex = 0; path = Signing.app; sourceTree = BUILT_PRODUCTS_DIR; };
/* End PBXFileReference section */

/* Begin PBXGroup section */
		RF0000000000000000000006 = {
			isa = PBXGroup;
			children = (
				RF0000000000000000000002 /* main.m */,
				RF0000000000000000000003 /* Info.plist */,
				RF0000000000000000000004 /* Signing.entitlements */,
				RF0000000000000000000007 /* Products */,
			);
			sourceTree = "<group>";
		};
		RF0000000000000000000007 /* Products */ = {
			isa = PBXGroup;
			children = (
				RF0000000000000000000005 /* Signing.app */,
			);
			name = Products;
			sourceTree = "<group>";
		};
/* End PBXGroup section */

/* Begin PBXNativeTarget section */
		RF0000000000000000000008 /* Signing */ = {
			isa = PBXNativeTarget;
			buildConfigurationList = RF000000000000000000000C /* Build configuration list for PBXNativeTarget "Signing" */;
			buildPhases = (
				RF0000000000000000000009 /* Sources */,
			);
			buildRules = (
			);
			dependencies = (
			);
			name = Signing;
			productName = Signing;
			productReference = RF0000000000000000000005 /* Signing.app */;
			productType = "com.apple.product-type.application";
		};
/* End PBXNativeTarget section */

/* Begin PBXProject section */
		RF000000000000000000000A /* Project object */ = {
			isa = PBXProject;
			attributes = {
				BuildIndependentTargetsInParallel = 1;
				LastUpgradeCheck = 1500;
				TargetAttributes = {
					RF0000000000000000000008 = {
						DevelopmentTeam = @TEAM@;
						ProvisioningStyle = Automatic;
					};
				};
			};
			buildConfigurationList = RF000000000000000000000B /* Build configuration list for PBXProject "Signing" */;
			compatibilityVersion = "Xcode 14.0";
			developmentRegion = en;
			hasScannedForEncodings = 0;
			knownRegions = (
				en,
				Base,
			);
			mainGroup = RF0000000000000000000006;
			productRefGroup = RF0000000000000000000007 /* Products */;
			projectDirPath = "";
			projectRoot = "";
			targets = (
				RF0000000000000000000008 /* Signing */,
			);
		};
/* End PBXProject section */

/* Begin PBXSourcesBuildPhase section */
		RF0000000000000000000009 /* Sources */ = {
			isa = PBXSourcesBuildPhase;
			buildActionMask = 2147483647;
			files = (
				RF0000000000000000000001 /* main.m in Sources */,
			);
			runOnlyForDeploymentPostprocessing = 0;
		};
/* End PBXSourcesBuildPhase section */

/* Begin XCBuildConfiguration section */
		RF000000000000000000000D /* Debug */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				ALWAYS_SEARCH_USER_PATHS = NO;
				IPHONEOS_DEPLOYMENT_TARGET = @MIN@;
				ONLY_ACTIVE_ARCH = YES;
				SDKROOT = iphoneos;
			};
			name = Debug;
		};
		RF000000000000000000000E /* Debug */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				CODE_SIGN_ENTITLEMENTS = Signing.entitlements;
				CODE_SIGN_STYLE = Automatic;
				DEVELOPMENT_TEAM = @TEAM@;
				INFOPLIST_FILE = Info.plist;
				IPHONEOS_DEPLOYMENT_TARGET = @MIN@;
				PRODUCT_BUNDLE_IDENTIFIER = @BUNDLE_ID@;
				PRODUCT_NAME = "$(TARGET_NAME)";
				TARGETED_DEVICE_FAMILY = "1,2";
			};
			name = Debug;
		};
/* End XCBuildConfiguration section */

/* Begin XCConfigurationList section */
		RF000000000000000000000B /* Build configuration list for PBXProject "Signing" */ = {
			isa = XCConfigurationList;
			buildConfigurations = (
				RF000000000000000000000D /* Debug */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = Debug;
		};
		RF000000000000000000000C /* Build configuration list for PBXNativeTarget "Signing" */ = {
			isa = XCConfigurationList;
			buildConfigurations = (
				RF000000000000000000000E /* Debug */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = Debug;
		};
/* End XCConfigurationList section */
	};
	rootObject = RF000000000000000000000A /* Project object */;
}
"""

SCHEME = """<?xml version="1.0" encoding="UTF-8"?>
<Scheme
   LastUpgradeVersion = "1500"
   version = "1.7">
   <BuildAction
      parallelizeBuildables = "YES"
      buildImplicitDependencies = "YES">
      <BuildActionEntries>
         <BuildActionEntry
            buildForTesting = "YES"
            buildForRunning = "YES"
            buildForProfiling = "YES"
            buildForArchiving = "YES"
            buildForAnalyzing = "YES">
            <BuildableReference
               BuildableIdentifier = "primary"
               BlueprintIdentifier = "RF0000000000000000000008"
               BuildableName = "Signing.app"
               BlueprintName = "Signing"
               ReferencedContainer = "container:Signing.xcodeproj">
            </BuildableReference>
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
   <LaunchAction
      buildConfiguration = "Debug"
      selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB"
      selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB"
      launchStyle = "0"
      useCustomWorkingDirectory = "NO"
      ignoresPersistentStateOnLaunch = "NO"
      debugDocumentVersioning = "YES"
      debugServiceExtension = "internal"
      allowLocationSimulation = "YES">
   </LaunchAction>
</Scheme>
"""

# the app does nothing: it is built only so that Xcode makes the profile
MAIN_M = "int main(int argc, char *argv[]) { (void)argc; (void)argv; return 0; }\n"

INFO_PLIST = {
    "CFBundleDevelopmentRegion": "en",
    "CFBundleExecutable": "$(EXECUTABLE_NAME)",
    "CFBundleIdentifier": "$(PRODUCT_BUNDLE_IDENTIFIER)",
    "CFBundleInfoDictionaryVersion": "6.0",
    "CFBundleName": "$(PRODUCT_NAME)",
    "CFBundlePackageType": "APPL",
    "CFBundleShortVersionString": "1.0",
    "CFBundleVersion": "1",
    "LSRequiresIPhoneOS": True,
    "UILaunchScreen": {},
}


def cmd_project(argv):
    a, _ = args_of(argv)
    folder = a["dir"]
    for key in ("bundle-id", "team", "min"):
        if not a.get(key):
            fail(f"signing.py project: --{key} is missing")
    proj = os.path.join(folder, "Signing.xcodeproj")
    os.makedirs(os.path.join(proj, "xcshareddata", "xcschemes"), exist_ok=True)
    text = (PBXPROJ.replace("@TEAM@", q(a["team"]))
            .replace("@MIN@", q(a["min"]))
            .replace("@BUNDLE_ID@", q(a["bundle-id"])))
    with open(os.path.join(proj, "project.pbxproj"), "w") as f:
        f.write(text)
    with open(os.path.join(proj, "xcshareddata", "xcschemes", "Signing.xcscheme"), "w") as f:
        f.write(SCHEME)
    with open(os.path.join(folder, "main.m"), "w") as f:
        f.write(MAIN_M)
    with open(os.path.join(folder, "Info.plist"), "wb") as f:
        plistlib.dump(INFO_PLIST, f)
    with open(os.path.join(folder, "Signing.entitlements"), "wb") as f:
        plistlib.dump(extra_entitlements(a.get("domains", "").split()), f)
    print(proj)
    return 0


def main():
    cmds = {
        "device": cmd_device,
        "find": cmd_find,
        "entitlements": cmd_entitlements,
        "info": cmd_info,
        "teams": cmd_teams,
        "project": cmd_project,
    }
    if len(sys.argv) < 2 or sys.argv[1] not in cmds:
        print(__doc__, file=sys.stderr)
        return 2
    return cmds[sys.argv[1]](sys.argv[2:])


if __name__ == "__main__":
    sys.exit(main())
