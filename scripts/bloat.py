#!/usr/bin/env python3
"""Where the bytes of a program go: a small cargo-bloat with `nm`.

Usage:
    scripts/bloat.py BINARY [--top N] [--crate NAME]

BINARY must have its symbols (a build with `strip = "none"`, for example
`CARGO_PROFILE_SLIM_STRIP=none cargo build --profile slim -p slim-builds`).
It prints three tables:

1. bytes per crate (the first part of each function's path; C functions
   of fatmap count as "C");
2. generic functions by their name without the type arguments: how many
   copies the compiler made (one per type) and their bytes together. A
   name with many copies is a place to make a non-generic inner function,
   or to use `dyn` where the code is not hot;
3. the biggest single functions.

With --crate NAME the tables only count functions of that crate.
Only text symbols (code) are counted; data such as fonts is not code.
"""

import re
import subprocess
import sys
from collections import defaultdict


def demangled_symbols(binary):
    out = subprocess.run(["nm", "--size-sort", "-S", "-C", binary], capture_output=True, text=True, check=True).stdout
    for line in out.splitlines():
        parts = line.split(" ", 3)
        if len(parts) != 4:
            continue
        _, size, kind, name = parts
        if kind not in "tTwW":
            continue
        yield int(size, 16), name


HASH = re.compile(r"::h[0-9a-f]{16}$")


def strip_generics(name):
    """`<a::B<T> as c::D<U>>::e::<V>` -> `<a::B<> as c::D<>>::e::<>`: the
    type arguments go, the paths stay. A `<` after a name (or `::`) opens
    type arguments; any other `<` opens a path (`<T as Trait>`)."""
    out, stack, hidden = [], [], 0
    for i, ch in enumerate(name):
        if ch == "<":
            prev = name[i - 1] if i else " "
            args = prev.isalnum() or prev in "_:"
            stack.append(args)
            if hidden == 0:
                out.append("<")
            if args:
                hidden += 1
        elif ch == ">" and stack:
            if stack.pop():
                hidden -= 1
            if hidden == 0:
                out.append(">")
        elif hidden == 0:
            out.append(ch)
    return "".join(out)


def crate_of(name):
    """The crate a function belongs to. `<a::T as b::Tr>::f` is crate a
    (the type's crate: that is where the copies come from)."""
    n = name.lstrip("<&*")
    n = n.removeprefix("mut ").removeprefix("dyn ").lstrip("<&*(")
    m = re.match(r"([A-Za-z_][A-Za-z0-9_]*)::", n)
    if m:
        return m.group(1)
    return "C" if "::" not in name else "other"


def main():
    args = sys.argv[1:]
    if not args or args[0] in ("-h", "--help"):
        print(__doc__)
        return
    binary, top, only = args[0], 25, None
    if "--top" in args:
        top = int(args[args.index("--top") + 1])
    if "--crate" in args:
        only = args[args.index("--crate") + 1]
    crates = defaultdict(int)
    families = defaultdict(lambda: [0, 0])
    single = []
    total = 0
    for size, name in demangled_symbols(binary):
        name = HASH.sub("", name)
        crate = crate_of(name)
        if only and crate != only:
            continue
        total += size
        crates[crate] += size
        if "<" in name:
            f = families[strip_generics(name)]
            f[0] += 1
            f[1] += size
        single.append((size, name))
    print(f"code: {total / 1024:.0f} KiB in {len(single)} functions\n")
    print("== bytes per crate")
    for crate, size in sorted(crates.items(), key=lambda c: -c[1])[:top]:
        print(f"{size / 1024:9.1f} KiB  {crate}")
    print("\n== generic functions: copies and bytes together")
    for name, (n, size) in sorted(families.items(), key=lambda f: -f[1][1])[:top]:
        print(f"{size / 1024:9.1f} KiB {n:5} x  {name[:150]}")
    print("\n== the biggest functions")
    for size, name in sorted(single, reverse=True)[:top]:
        print(f"{size / 1024:9.1f} KiB  {name[:150]}")


if __name__ == "__main__":
    main()
