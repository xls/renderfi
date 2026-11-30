#!/usr/bin/env python3
"""Import a subset of the Web Platform Tests (WPT) as box checks.

    python3 scripts/wpt_import.py              # fetch WPT, then convert
    python3 scripts/wpt_import.py --no-fetch   # convert a checkout that is there

WPT (https://github.com/web-platform-tests/wpt, BSD-3-Clause) has tests
that use check-layout-th.js: the expected boxes are attributes in the
markup (data-expected-width, data-offset-x and so on). This script takes
those tests from a few CSS folders and turns each into a page of
renderfi's HTML preset: the <script> elements go, the <style> elements
and the markup stay. crates/renderfi/tests/wpt.rs loads each page and
compares the boxes with the attributes.

The checkout goes to target/wpt (not in git). It is shallow and sparse:
only the folders below. The pages go to crates/renderfi/tests/wpt/.
Tests that renderfi cannot run are skipped; skipped.txt says why.

Python standard library only.
"""

import argparse
import base64
import html
import html.parser
import os
import re
import shutil
import struct
import subprocess
import sys
import urllib.parse

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REPO = "https://github.com/web-platform-tests/wpt.git"

# The folders to import. (folder, optional list of name parts: when set,
# only the files whose path has one of them.)
DIRS = [
    ("css/css-flexbox", None),
    ("css/css-logical", None),
    ("css/css-sizing", None),
    ("css/css-text/white-space", None),
    ("css/css-box", None),
    ("css/css-position", None),
    ("css/css-align", None),
    ("css/css-display", None),
    ("css/CSS2/normal-flow", None),
    ("css/CSS2/box-display", None),
    ("css/css-backgrounds", ["border-width", "border-snap", "snapping"]),
]

# Attributes of check-layout-th.js that the test reads.
CHECKS = (
    "data-expected-width", "data-expected-height", "data-offset-x", "data-offset-y",
    "data-expected-client-width", "data-expected-client-height",
    "data-expected-scroll-width", "data-expected-scroll-height",
    "data-expected-bounding-client-rect-width", "data-expected-bounding-client-rect-height",
    "data-total-x", "data-total-y", "data-expected-display",
    "data-expected-padding-top", "data-expected-padding-bottom",
    "data-expected-padding-left", "data-expected-padding-right",
    "data-expected-margin-top", "data-expected-margin-bottom",
    "data-expected-margin-left", "data-expected-margin-right",
)

VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}
# Start tags that close an open <p> (HTML's rule, the common ones).
CLOSES_P = {"address", "article", "aside", "blockquote", "details", "div", "dl", "fieldset", "figcaption",
            "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "main",
            "nav", "ol", "p", "pre", "section", "ul"}
DROP = {"html", "head", "title", "meta", "link", "script", "style", "noscript"}

# Words a script may have when all it does is call checkLayout (when the
# page or the fonts are loaded). Any other word means the test needs JS.
JS_OK = {"window", "onload", "function", "document", "fonts", "ready", "then", "done", "setup",
         "addEventListener", "load", "checkLayout", "explicit_done", "true", "false", "async",
         "await", "requestAnimationFrame", "DOMContentLoaded", "e", "event", "body", "offsetTop",
         "offsetLeft", "offsetHeight", "offsetWidth", "var", "let", "const"}


README = """# Web Platform Tests as box checks

These pages come from the Web Platform Tests (WPT),
https://github.com/web-platform-tests/wpt, commit {commit}.
WPT is under the 3-Clause BSD License: see LICENSE.md. `Ahem.ttf` is the
Ahem test font of WPT (`fonts/Ahem.ttf`).

`scripts/wpt_import.py` made every file here except
`expected-failures.txt`. Do not edit them: change the script and run it
again. It takes the WPT tests that use check-layout-th.js (the expected
boxes are `data-expected-*` and `data-offset-*` attributes in the markup)
and keeps their styles and markup without the scripts. An image becomes
an SVG file of the same size in `images/`, and a `<canvas>` an image of
its size.

- {converted} pages are converted. `skipped.txt` lists the {skipped} that
  are not, and why (floats, tables, scripts that change the page, ...).
- `crates/renderfi/tests/wpt.rs` loads each page with the HTML preset in an
  800 x 600 window and compares the attributes with the layout.
- `expected-failures.txt` lists the pages that fail now, with a reason.
  A page that fails more or fewer subtests than the file says fails the
  test. `RF_WPT_WRITE=1` writes the counts new and keeps the reasons.
- Reftests (two pages that must look the same) are not converted. In the
  imported folders there are: {reftests}.

Run:

    cargo test --release -p renderfi --test wpt -- --nocapture
    RF_WPT_ONLY=css-flexbox/gap RF_WPT_VERBOSE=1 RF_WPT_DUMP=1 cargo test --release -p renderfi --test wpt -- --nocapture

Import again (fetches WPT into target/wpt):

    python3 scripts/wpt_import.py
"""


def fetch(wpt):
    sparse = [d for d, _ in DIRS] + ["resources", "fonts"]
    if not os.path.isdir(os.path.join(wpt, ".git")):
        os.makedirs(os.path.dirname(wpt), exist_ok=True)
        subprocess.run(["git", "clone", "--depth", "1", "--filter=blob:none", "--sparse", REPO, wpt], check=True)
    subprocess.run(["git", "-C", wpt, "sparse-checkout", "set"] + sparse, check=True)


def commit_of(wpt):
    try:
        out = subprocess.run(["git", "-C", wpt, "log", "-1", "--format=%H %cs"], check=True, capture_output=True, text=True)
        return out.stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return "unknown"


def image_size(path):
    """(width, height) of a PNG, GIF, JPEG or SVG file or data: URL, or None."""
    if path.startswith("data:"):
        head, _, body = path.partition(",")
        try:
            data = base64.b64decode(body) if head.endswith(";base64") else urllib.parse.unquote(body).encode()
        except ValueError:
            return None
        path = ".svg" if "svg" in head else ""
    else:
        try:
            with open(path, "rb") as f:
                data = f.read()
        except OSError:
            return None
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return struct.unpack(">II", data[16:24])
    if data[:6] in (b"GIF87a", b"GIF89a"):
        return struct.unpack("<HH", data[6:10])
    if data[:2] == b"\xff\xd8":
        i = 2
        while i + 9 < len(data):
            if data[i] != 0xFF:
                i += 1
                continue
            marker = data[i + 1]
            size = struct.unpack(">H", data[i + 2:i + 4])[0]
            if marker in (0xC0, 0xC1, 0xC2):
                h, w = struct.unpack(">HH", data[i + 5:i + 9])
                return (w, h)
            i += 2 + size
    if path.endswith(".svg"):
        text = data.decode("utf-8", "replace")
        m = re.search(r"<svg[^>]*\bwidth=\"(\d+)(?:px)?\"[^>]*\bheight=\"(\d+)(?:px)?\"", text)
        if m:
            return (int(m.group(1)), int(m.group(2)))
    return None


def js_is_check_layout_only(code):
    """True when a script only calls checkLayout (maybe after load)."""
    code = re.sub(r"/\*.*?\*/", " ", code, flags=re.S)
    code = re.sub(r"//[^\n]*", " ", code)
    code = re.sub(r"(['\"`])(?:\\.|(?!\1).)*\1", " ", code)
    words = set(re.findall(r"[A-Za-z_$][A-Za-z0-9_$]*", code))
    return words <= JS_OK


class Page(html.parser.HTMLParser):
    """Reads a test page: the styles, the markup without scripts, the
    selector of checkLayout, and what keeps it from running."""

    def __init__(self, path, wpt):
        super().__init__(convert_charrefs=True)
        self.path, self.wpt = path, wpt
        self.out = []
        self.styles = []
        self.stack = []
        self.in_script = self.in_style = self.in_title = False
        self.script = []
        self.selector = None
        self.reasons = []
        self.doctype = False
        self.body = None
        self.images = []
        self.checks = 0
        self.canvas = False
        self.html = []

    def skip(self, why):
        if why not in self.reasons:
            self.reasons.append(why)

    def handle_decl(self, decl):
        if decl.lower().strip() == "doctype html":
            self.doctype = True

    def local(self, url):
        """The file of a URL in the checkout, or None."""
        url = url.split("#")[0].split("?")[0]
        if re.match(r"^[a-z]+:", url):
            return None
        if url.startswith("/"):
            return os.path.join(self.wpt, url.lstrip("/"))
        return os.path.normpath(os.path.join(os.path.dirname(self.path), url))

    def handle_starttag(self, tag, attrs):
        attrs = [(k, v if v is not None else "") for k, v in attrs]
        a = dict(attrs)
        if tag == "script":
            self.in_script = True
            self.script = []
            src = a.get("src", "")
            if src and not re.search(r"/resources/(testharness|testharnessreport|check-layout-th)\.js$", src):
                self.skip("needs JS: loads " + src)
            return
        if tag == "style":
            self.in_style = True
            self.styles.append("")
            return
        if tag == "title":
            self.in_title = True
            return
        if tag == "link":
            rel = a.get("rel", "").lower()
            if "stylesheet" in rel:
                href = a.get("href", "")
                if href.endswith("/fonts/ahem.css"):
                    return
                f = self.local(href)
                if f and os.path.isfile(f):
                    with open(f, encoding="utf-8", errors="replace") as fh:
                        self.styles.append(fh.read())
                else:
                    self.skip("a style sheet that is not in the checkout: " + href)
            if re.search(r"\bmatch\b|\bmismatch\b", rel):
                self.skip("reftest")
            return
        if tag in ("html", "head", "meta", "noscript"):
            if tag == "html":
                self.html = [(k, v) for k, v in attrs if k in ("style", "class", "dir", "id", "lang")]
            return
        if tag in ("iframe", "object", "embed", "video", "frameset"):
            self.skip("the element <%s>" % tag)
        if tag in ("table", "caption", "thead", "tbody", "tfoot", "tr", "td", "th", "col", "colgroup"):
            self.skip("table layout (<%s>)" % tag)
        if tag == "input" and a.get("type", "").lower() in ("range", "color", "date", "datetime-local", "time", "month", "week", "file"):
            self.skip("an <input type=%s> (a widget of rf-widgets)" % a["type"])
        if tag in ("math", "svg"):
            self.skip("the element <%s> in HTML" % tag)
        for k, v in attrs:
            if k.startswith("on") and k != "onload":
                self.skip("needs JS: an %s handler" % k)
            if k in CHECKS:
                self.checks += 1
        if tag == "body":
            onload = a.get("onload", "")
            if onload:
                m = re.search(r"checkLayout\(\s*(['\"])(.*?)\1", onload)
                if m:
                    self.selector = m.group(2)
                rest = re.sub(r"checkLayout\([^)]*\)", "", onload)
                if not js_is_check_layout_only(rest):
                    self.skip("needs JS: body onload")
            attrs = [(k, v) for k, v in attrs if k != "onload"]
            self.body = attrs
            self.stack.append("body")
            return
        if tag == "canvas":
            # a replaced element with the size of its width and height
            # attributes: an image of that size (the attributes of an
            # <img> would set its CSS size instead)
            def num(k, d):
                return int(a[k]) if a.get(k, "").isdigit() else d
            tag = "img"
            self.canvas = True
            size = (num("width", 300), num("height", 150))
            self.images.append(size)
            attrs = [(k, v) for k, v in attrs if k not in ("width", "height")] + [("src", "images/%dx%d.svg" % size)]
            a = dict(attrs)
        elif tag == "img" or (tag == "input" and a.get("type") == "image"):
            src = a.get("src", "")
            f = (src if src.startswith("data:") else self.local(src)) if src else None
            size = image_size(f) if f else None
            if src and size is None:
                self.skip("an image renderfi does not get: " + src)
            elif size:
                name = "%dx%d.svg" % size
                self.images.append(size)
                attrs = [(k, "images/" + name if k == "src" else v) for k, v in attrs]
        if tag == "p" or tag in CLOSES_P:
            if self.stack and self.stack[-1] == "p":
                self.end("p")
        if tag in ("li", "dt", "dd", "option") and self.stack and self.stack[-1] == tag:
            self.end(tag)
        text = "<" + tag + "".join(' %s="%s"' % (k, html.escape(v, quote=True)) for k, v in attrs)
        if tag in VOID:
            self.out.append(text + "/>")
        else:
            self.out.append(text + ">")
            self.stack.append(tag)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if tag not in VOID and self.stack and self.stack[-1] == tag:
            self.end(tag)

    def end(self, tag):
        self.stack.pop()
        if tag != "body":
            self.out.append("</%s>" % tag)

    def handle_endtag(self, tag):
        if tag == "script":
            self.in_script = False
            code = "".join(self.script)
            m = re.search(r"checkLayout\(\s*(['\"])(.*?)\1", code)
            if m:
                self.selector = m.group(2)
            if code.strip() and not js_is_check_layout_only(re.sub(r"checkLayout\([^)]*\)", "", code)):
                self.skip("needs JS beyond checkLayout")
            return
        if tag == "style":
            self.in_style = False
            return
        if tag == "title":
            self.in_title = False
            return
        if tag in DROP or tag in VOID:
            return
        if tag in self.stack:
            while self.stack and self.stack[-1] != tag:
                self.end(self.stack[-1])
            if tag != "body":
                self.end(tag)

    def handle_data(self, data):
        if self.in_script:
            self.script.append(data)
        elif self.in_style:
            self.styles[-1] += data
        elif not self.in_title:
            self.out.append(html.escape(data, quote=False))

    def handle_comment(self, data):
        pass


def css_reasons(css):
    """Why the CSS of a page keeps it from running (a list)."""
    out = []
    plain = re.sub(r"/\*.*?\*/", " ", css, flags=re.S)
    if re.search(r"\bfloat\s*:\s*(left|right|inline-start|inline-end)", plain):
        out.append("float")
    if re.search(r"\bclear\s*:\s*(left|right|both)", plain):
        out.append("float (clear)")
    if re.search(r"display\s*:\s*(inline-)?table", plain):
        out.append("table layout (display: table)")
    if re.search(r"\b(column-count|column-width|columns)\s*:", plain):
        out.append("multi-column")
    if re.search(r"display\s*:\s*-webkit-box|-webkit-box-", plain):
        out.append("quirks (-webkit-box)")
    if re.search(r"\b(zoom)\s*:", plain):
        out.append("zoom")
    return out


def convert(path, rel, wpt):
    """(page text, None) or (None, the reasons to skip)."""
    with open(path, encoding="utf-8", errors="replace") as f:
        src = f.read()
    p = Page(path, wpt)
    try:
        p.feed(src)
        p.close()
    except Exception as e:  # a page the parser cannot read
        return None, ["the importer cannot read it: %s" % e], []
    while p.stack:
        p.end(p.stack[-1])
    reasons = list(p.reasons)
    if not p.doctype:
        reasons.append("quirks mode (no <!DOCTYPE html>)")
    if p.checks == 0:
        reasons.append("no data-expected attributes in the markup")
    css = "\n".join(p.styles)
    inline = " ".join(re.findall(r'style="([^"]*)"', "".join(p.out)))
    reasons += css_reasons(css + "\n" + html.unescape(inline))
    if reasons:
        return None, reasons, []
    body = "".join(p.out).strip("\n")
    attrs = "".join(' %s="%s"' % (k, html.escape(v, quote=True)) for k, v in (p.body or []))
    css = re.sub(r"@font-face\s*\{[^}]*Ahem[^}]*\}", "", css)
    sel = p.selector or "body"
    if p.canvas:
        # the canvases are images now (see Page.handle_starttag)
        css = re.sub(r"(?<![-\w.#])canvas\b", "img", css)
        sel = re.sub(r"(?<![-\w.#])canvas\b", "img", sel)
    html_attrs = "".join(' %s="%s"' % (k, html.escape(v, quote=True)) for k, v in p.html)
    page = "<!-- wpt: %s; check: %s -->\n<html%s><style>%s</style>\n<body%s>%s</body></html>\n" % (rel, sel.replace("--", "- -"), html_attrs, css, attrs, body)
    return page, None, p.images


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--wpt", default=os.path.join(ROOT, "target", "wpt"), help="the WPT checkout")
    ap.add_argument("--out", default=os.path.join(ROOT, "crates", "renderfi", "tests", "wpt"), help="where the pages go")
    ap.add_argument("--no-fetch", action="store_true", help="use the checkout as it is")
    args = ap.parse_args()
    if not args.no_fetch:
        fetch(args.wpt)
    keep = {"expected-failures.txt"}
    if os.path.isdir(args.out):
        for name in os.listdir(args.out):
            if name not in keep:
                full = os.path.join(args.out, name)
                shutil.rmtree(full) if os.path.isdir(full) else os.remove(full)
    os.makedirs(args.out, exist_ok=True)
    converted, skipped, images = [], [], set()
    reftests = {}
    for d, only in DIRS:
        base = os.path.join(args.wpt, d)
        for dirpath, dirnames, files in os.walk(base):
            dirnames[:] = sorted(x for x in dirnames if x not in ("support", "resources", "reference"))
            for name in sorted(files):
                if not name.endswith((".html", ".htm")) or "-ref." in name or name.endswith("-ref.html"):
                    continue
                path = os.path.join(dirpath, name)
                rel = os.path.relpath(path, os.path.join(args.wpt, "css")).replace(os.sep, "/")
                if only and not any(o in rel for o in only):
                    continue
                with open(path, encoding="utf-8", errors="replace") as f:
                    src = f.read()
                if re.search(r"<link[^>]*rel=[\"']?(mis)?match", src):
                    reftests[d] = reftests.get(d, 0) + 1
                if "check-layout-th.js" not in src:
                    continue
                page, reasons, imgs = convert(path, rel, args.wpt)
                if page is None:
                    skipped.append((rel, reasons))
                    continue
                out = os.path.join(args.out, rel.rsplit(".", 1)[0] + ".html")
                os.makedirs(os.path.dirname(out), exist_ok=True)
                with open(out, "w", encoding="utf-8", newline="\n") as f:
                    f.write(page)
                converted.append(rel)
                images.update(imgs)
    os.makedirs(os.path.join(args.out, "images"), exist_ok=True)
    for (w, h) in sorted(images):
        with open(os.path.join(args.out, "images", "%dx%d.svg" % (w, h)), "w", newline="\n") as f:
            f.write('<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d"><rect width="%d" height="%d" fill="blue"/></svg>\n' % (w, h, w, h))
    shutil.copy(os.path.join(args.wpt, "fonts", "Ahem.ttf"), os.path.join(args.out, "Ahem.ttf"))
    shutil.copy(os.path.join(args.wpt, "LICENSE.md"), os.path.join(args.out, "LICENSE.md"))
    with open(os.path.join(args.out, "skipped.txt"), "w", newline="\n") as f:
        f.write("# WPT tests with check-layout-th.js that are not converted, and why.\n")
        f.write("# Made by scripts/wpt_import.py: do not edit.\n")
        for rel, reasons in skipped:
            f.write("%s\t%s\n" % (rel, "; ".join(reasons)))
    reftext = ", ".join("%s %d" % (d, n) for d, n in sorted(reftests.items()))
    with open(os.path.join(args.out, "README.md"), "w", newline="\n") as f:
        f.write(README.format(commit=commit_of(args.wpt), converted=len(converted), skipped=len(skipped), reftests=reftext))
    print("converted %d, skipped %d (see %s)" % (len(converted), len(skipped), os.path.join(args.out, "skipped.txt")))
    print("reftests (not converted): " + reftext)
    return 0


if __name__ == "__main__":
    sys.exit(main())
