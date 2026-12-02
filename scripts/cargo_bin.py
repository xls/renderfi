#!/usr/bin/env python3
"""Find the Cargo package and binary of a name, as `cargo run` does.

    python3 cargo_bin.py <name> [<bin>]
    python3 cargo_bin.py --dir <package>

<name> is a package, a binary or the folder of a package (`web-3d`,
`web_3d`, `examples/web_3d`); `_` and `-` count as the same. <bin> picks a
binary of the package. Prints "<package> <bin> <target folder>", or says
what the names could be and ends with 1.

--dir prints the folder of a package the project uses (a path or a git
dependency too): rf-platform's, for its Android activity.

Runs cargo in the current folder: the renderfi workspace, or an app's own
project. Used by build_ios.sh and build_android.sh.
"""
import json
import os
import subprocess
import sys


def norm(s):
    return s.replace("_", "-").lower()


def main():
    if len(sys.argv) < 2 or not sys.argv[1]:
        print("cargo_bin: give a package or a binary", file=sys.stderr)
        return 2
    if sys.argv[1] == "--dir":
        meta = json.loads(subprocess.run(
            ["cargo", "metadata", "--format-version", "1"],
            check=True, capture_output=True, text=True).stdout)
        for p in meta["packages"]:
            if p["name"] == sys.argv[2]:
                print(os.path.dirname(p["manifest_path"]))
                return 0
        print(f"cargo_bin: the project does not use {sys.argv[2]}", file=sys.stderr)
        return 1
    name = norm(os.path.basename(sys.argv[1].rstrip("/")))
    want_bin = norm(sys.argv[2]) if len(sys.argv) > 2 and sys.argv[2] else None
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        check=True, capture_output=True, text=True).stdout)
    target_dir = meta["target_directory"]
    # (package, binaries, folder)
    packages = []
    for p in meta["packages"]:
        bins = [t["name"] for t in p["targets"] if "bin" in t["kind"]]
        folder = os.path.basename(os.path.dirname(p["manifest_path"]))
        packages.append((p["name"], bins, folder))

    def pick(pkg, bins):
        if want_bin:
            match = [b for b in bins if norm(b) == want_bin]
            if not match:
                print(f"cargo_bin: {pkg} has no binary {sys.argv[2]} (it has: {', '.join(bins) or 'none'})", file=sys.stderr)
                return 1
            print(pkg, match[0], target_dir)
            return 0
        if not bins:
            print(f"cargo_bin: {pkg} has no binary", file=sys.stderr)
            return 1
        # the binary named after the package, else the only one
        same = [b for b in bins if norm(b) == norm(pkg)]
        if same or len(bins) == 1:
            print(pkg, (same or bins)[0], target_dir)
            return 0
        print(f"cargo_bin: {pkg} has several binaries: give one with --bin ({', '.join(bins)})", file=sys.stderr)
        return 1

    # a package, by its name or its folder
    for pkg, bins, folder in packages:
        if norm(pkg) == name or norm(folder) == name:
            return pick(pkg, bins)
    # a binary of some package
    owners = [(pkg, b) for pkg, bins, _ in packages for b in bins if norm(b) == name]
    if len(owners) == 1:
        print(*owners[0], target_dir)
        return 0
    if len(owners) > 1:
        print(f"cargo_bin: several packages have a binary {sys.argv[1]}: {', '.join(p for p, _ in owners)}", file=sys.stderr)
        return 1
    near = sorted({pkg for pkg, bins, folder in packages if name in norm(pkg) or name in norm(folder) or any(name in norm(b) for b in bins)})
    hint = f" (did you mean: {', '.join(near)}?)" if near else ""
    print(f"cargo_bin: no package or binary {sys.argv[1]}{hint}", file=sys.stderr)
    return 1


sys.exit(main())
