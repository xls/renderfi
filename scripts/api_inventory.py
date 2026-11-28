#!/usr/bin/env python3
"""List and count the public API of renderfi.

Reads only source text, builds nothing. Run from the repository root:

    python3 scripts/api_inventory.py            # the counts
    python3 scripts/api_inventory.py c          # every C function: verb, thread, shape
    python3 scripts/api_inventory.py rust Ui    # every public method of one Rust type
    python3 scripts/api_inventory.py families   # method name families of the Rust types
    python3 scripts/api_inventory.py markup     # markup types, properties, events
    python3 scripts/api_inventory.py env        # RF_* environment variables and where they are read
    python3 scripts/api_inventory.py css        # the variables the widget stylesheets read

The numbers in docs/reviews/2026-11-28-api-review.md come from this script.
The Rust part is a line scanner, not a parser: it counts `pub fn` lines at
indent 4 inside an inherent `impl` block. That is exact for rustfmt code.
"""
import collections
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SPEC = os.path.join(ROOT, "spec", "renderfi.rfspec")
SKIP_DIRS = ("target", ".git", "third_party", "node_modules", "reviews")


def walk(sub, exts):
    for base, dirs, files in os.walk(os.path.join(ROOT, sub)):
        dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
        for f in files:
            if f.endswith(exts):
                yield os.path.join(base, f)


# ---------------------------------------------------------------- C spec

def spec_functions():
    """[(name, return type, thread, read, [(dir, ctype, name)])]"""
    out, cur = [], None
    for line in open(SPEC, encoding="utf-8"):
        s = line.strip()
        m = re.match(r"fn (\w+) -> (.+?) thread=(\w+)( read)?", s)
        if m:
            cur = [m.group(1), m.group(2), m.group(3), bool(m.group(4)), []]
            continue
        if cur is not None:
            if s == "end":
                out.append(tuple(cur))
                cur = None
                continue
            s = re.sub(r'\s*".*"$', "", s)
            s = re.sub(r"\s+(len=\w+|optional)", "", s)
            m = re.match(r"(in|out|inout) (.+) (\w+)$", s)
            if m:
                cur[4].append((m.group(1), m.group(2), m.group(3)))
    return out


def spec_blocks(kind):
    """{name: [lines]} for `type`, `struct`, `enum`, `flags`, `callback` blocks."""
    out, cur = collections.OrderedDict(), None
    for line in open(SPEC, encoding="utf-8"):
        s = line.strip()
        m = re.match(kind + r" ([\w-]+)", s)
        if m and not line.startswith(" "):
            cur = out.setdefault(m.group(1), [])
            continue
        if cur is not None:
            if s == "end":
                cur = None
            else:
                cur.append(s)
    return out


def camel_words(name):
    return re.findall(r"[A-Z][a-z0-9]*|[a-z0-9]+", name)


OBJECT_WORDS = ("Data", "Tree", "Dock", "Code", "Property", "Undo", "Widget", "Painter", "Text",
                "Children", "Access", "Inspect", "Lsp", "Window", "App", "Kit")


def takes_struct(params):
    return any(d == "in" and re.match(r"const Rf\w+\*$", t) and not re.match(r"const Rf(Node|Value|Atom)\*", t)
               for d, t, _ in params)


def cmd_c(verbose=True):
    fns = spec_functions()
    first = collections.Counter()
    with_struct, setters, other_ret = 0, [], []
    for name, ret, thread, read, params in fns:
        w = camel_words(name[2:])
        first[w[0]] += 1
        st = takes_struct(params)
        with_struct += st
        if w[0] == "Set":
            setters.append(name)
        if ret != "RfResult":
            other_ret.append(f"{name} -> {ret}")
        if verbose:
            print(f"{name:38} {w[0]:10} {thread:6} {'read' if read else '    '} "
                  f"{'struct' if st else '      '} {len(params)} params -> {ret}")
    if verbose:
        print()
    print(f"C functions: {len(fns)}")
    print(f"take an input struct (const Rf...*, RfRect and arrays too): {with_struct}")
    info = sum(any(d == "in" and re.match(r"const Rf\w+Info\*$", t) for d, t, _ in p) for *_, p in fns)
    print(f"take an info struct (const Rf...Info*): {info}")
    longest = sorted(fns, key=lambda f: -len(f[4]))[:8]
    print("most parameters: " + ", ".join(f"{n} {len(p)}" for n, _, _, _, p in longest))
    print(f"first word counts: {dict(first.most_common())}")
    print(f"rfSet* functions: {len(setters)}")
    print(f"do not return RfResult ({len(other_ret)}): {', '.join(other_ret)}")
    obj_first = [n for n, *_ in fns if camel_words(n[2:])[0] in OBJECT_WORDS]
    print(f"object-first names, rf<Object><Verb> ({len(obj_first)})")
    threads = collections.Counter(t for _, _, t, _, _ in fns)
    print(f"thread marks: {dict(threads)}")
    return fns


# ---------------------------------------------------------------- Rust

IMPL_RE = re.compile(r"^impl(?:<[^>]*>)?\s+(?:([\w:]+)(?:<[^>]*>)?\s+for\s+)?(\w+)")
FN_RE = re.compile(r"^(\s*)pub\s+(?:const\s+)?(?:unsafe\s+)?(?:async\s+)?fn\s+(\w+)")


def rust_methods(crate_dir):
    """{type: [(method, file, line)]} for inherent `pub fn`s; free functions under ''."""
    out = collections.defaultdict(list)
    for path in walk(os.path.join(crate_dir, "src"), (".rs",)):
        if path.endswith("tests.rs") or os.sep + "tests" + os.sep in path:
            continue
        cur = None
        for i, line in enumerate(open(path, encoding="utf-8"), 1):
            if line.startswith("#[cfg(test)]") or line.startswith("mod tests"):
                break                       # test modules come last in this code base
            m = IMPL_RE.match(line)
            if m:
                cur = "<trait>" if m.group(1) else m.group(2)
                continue
            if line.startswith("}"):
                cur = None
                continue
            m = FN_RE.match(line)
            if not m:
                continue
            indent = len(m.group(1))
            if indent == 4 and cur and cur != "<trait>":
                out[cur].append((m.group(2), os.path.relpath(path, ROOT), i))
            elif indent == 0:
                out[""].append((m.group(2), os.path.relpath(path, ROOT), i))
    return out


def families(methods, min_size=3):
    names = sorted({m for m, *_ in methods})
    first, last = collections.defaultdict(list), collections.defaultdict(list)
    for n in names:
        parts = n.split("_")
        first[parts[0]].append(n)
        if len(parts) > 1:
            last[parts[-1]].append(n)
    return ({k: v for k, v in first.items() if len(v) >= min_size},
            {k: v for k, v in last.items() if len(v) >= min_size})


CRATES = ["crates/renderfi", "crates/rf-widgets", "crates/rf-app", "crates/rf-platform",
          "crates/rf-image", "crates/rf-audio", "crates/rf-testkit", "crates/rf-app-kit"]
MAIN_TYPES = [("crates/renderfi", "Ui"), ("crates/rf-widgets", "Widgets"),
              ("crates/rf-app", "AppWindow"), ("crates/rf-app", "Renderer"),
              ("crates/rf-app", "FrameClock"), ("crates/rf-app", "ToolHost"),
              ("crates/rf-platform", "Platform"), ("crates/rf-platform", "Window"),
              ("crates/rf-testkit", "Robot"), ("crates/rf-testkit", "Harness")]


def cmd_rust(type_name=None):
    for crate in CRATES:
        if not os.path.isdir(os.path.join(ROOT, crate)):
            continue
        ms = rust_methods(crate)
        if type_name:
            if type_name in ms:
                for m, f, l in sorted(ms[type_name], key=lambda x: (x[1], x[2])):
                    sig = open(os.path.join(ROOT, f), encoding="utf-8").read().split("\n")[l - 1]
                    sig = re.sub(r"^\s*pub (?:const )?(?:unsafe )?fn ", "", sig).rstrip(" {")
                    print(f"{os.path.basename(f)}:{l}: {sig}")
                print(f"\n{type_name}: {len(ms[type_name])} public methods ({crate})")
            continue
        total = sum(len(v) for v in ms.values())
        top = sorted(((len(v), k or "<free functions>") for k, v in ms.items()), reverse=True)[:8]
        print(f"{crate}: {total} pub fn; largest: " + ", ".join(f"{k} {n}" for n, k in top))


def cmd_families():
    for crate, t in MAIN_TYPES:
        ms = rust_methods(crate).get(t)
        if not ms:
            continue
        first, last = families(ms)
        print(f"\n== {t} ({len(ms)} methods)")
        for k, v in sorted(first.items(), key=lambda kv: -len(kv[1])):
            print(f"  {k}_* ({len(v)}): {', '.join(v)}")
        for k, v in sorted(last.items(), key=lambda kv: -len(kv[1])):
            print(f"  *_{k} ({len(v)}): {', '.join(v)}")


# ---------------------------------------------------------------- markup, env, css

def cmd_markup():
    types = spec_blocks("type")
    props = events = 0
    for name, lines in types.items():
        p = [l.split()[1] for l in lines if l.startswith("prop ")]
        e = [l.split()[1] for l in lines if l.startswith("event ")]
        props += len(p)
        events += len(e)
        print(f"{name}: props {', '.join(p)}" + (f" | events {', '.join(e)}" if e else ""))
    print(f"\nspec types: {len(types)}, properties: {props}, events: {events}")


def grep(pattern, subs, exts):
    """{match: set of crate or app names}"""
    rx = re.compile(pattern)
    hits = collections.defaultdict(set)
    for sub in subs:
        for path in walk(sub, exts):
            try:
                text = open(path, encoding="utf-8").read()
            except (UnicodeDecodeError, OSError):
                continue
            parts = os.path.relpath(path, ROOT).split(os.sep)
            where = parts[1] if len(parts) > 2 else parts[0]
            for m in rx.finditer(text):
                hits[m.group(1)].add(where)
    return hits


def cmd_env():
    code = grep(r"\"(RF_[A-Z0-9_]+)\"", ["crates", "apps", "examples", "tools", "bench"], (".rs",))
    read = grep(r"(?:var|var_os|env|flag|env_flag|env_var|env_u\w+|env_f\w+)\(\s*\"(RF_[A-Z0-9_]+)\"",
                ["crates", "apps", "examples", "tools", "bench"], (".rs",))
    docs = grep(r"\b(RF_[A-Z0-9_]+)\b", ["docs", "README.md"], (".md",))
    # enum values and flag bits of the spec are not environment variables
    spec = set(re.findall(r"^\s+(RF_[A-Z0-9_]+) -?\d+ ", open(SPEC, encoding="utf-8").read(), re.M))
    names = sorted(n for n in code if n not in spec and not n.endswith("_") and (n in read or n in docs))
    for n in names:
        print(f"{n:34} in: {', '.join(sorted(code[n])):60} documented: {'yes' if n in docs else 'NO'}")
    print(f"\nRF_* environment variables: {len(names)}; not in any .md under docs/: "
          f"{sum(1 for n in names if n not in docs)}")
    prefixes = collections.Counter(n.split("_")[1] for n in names)
    print(f"second word counts: {dict(prefixes.most_common())}")


def cmd_css():
    """Custom properties (variables) that the widget stylesheets read, and the prefixed names."""
    uses = collections.Counter()
    for path in walk("crates", (".css",)):
        uses.update(re.findall(r"var\((--[a-z0-9-]+)", open(path, encoding="utf-8").read()))
    print(f"variables read by the stylesheets under crates/ ({len(uses)}):")
    print(", ".join(f"{k} {v}" for k, v in uses.most_common()))
    props = grep(r"\"(-rf-[a-z0-9-]+)\"", ["crates"], (".rs",))
    prefixed = [k for k in uses if k.startswith("--rf-")]
    print(f"\nwith the --rf- prefix: {len(prefixed)}; -rf-* properties in Rust code: {len(props)}")


def cmd_counts():
    cmd_c(verbose=False)
    print()
    cmd_rust()
    print()
    for crate, t in MAIN_TYPES:
        ms = rust_methods(crate).get(t)
        if ms:
            print(f"{t}: {len(ms)} public methods")
    print(f"\nspec markup types: {len(spec_blocks('type'))}; structs: {len(spec_blocks('struct'))}; "
          f"enums: {len(spec_blocks('enum'))}; flags: {len(spec_blocks('flags'))}; "
          f"callbacks: {len(spec_blocks('callback'))}")


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else "counts"
    if cmd == "c":
        cmd_c()
    elif cmd == "rust":
        cmd_rust(sys.argv[2] if len(sys.argv) > 2 else None)
    elif cmd == "families":
        cmd_families()
    elif cmd == "markup":
        cmd_markup()
    elif cmd == "env":
        cmd_env()
    elif cmd == "css":
        cmd_css()
    else:
        cmd_counts()
