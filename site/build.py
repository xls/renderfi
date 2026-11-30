#!/usr/bin/env python3
"""Build the website (www.renderfi.com) from site/ and the web builds.

    python3 site/build.py list
    python3 site/build.py make <web builds> <site>

scripts/build_pages.sh (and its .ps1 twin) uses it; both scripts read the
list of apps and make the site the same way, so the logic is here once.

`list` prints one line per app of site/apps.txt: "folder package need".

`make` takes the builds of scripts/build_web.sh (a folder with one folder
per app, normally out/web) and writes the site:

    index.html        site/index.html, with its code and tables filled in
    style.css         site/style.css
    CNAME             site/CNAME (the domain of GitHub Pages)
    images/           the pictures of docs/images
    demos/index.html  site/demos.html, with a card per built app
    demos/<folder>/   each app that has an app.wasm

In the pages, a comment `<!-- code: path#region -->` becomes the text of
that region of a file of the repository (the lines between `region: name`
and `endregion`, as in the guide), `<!-- code: path -->` the whole file,
and `<!-- table: README.md#Heading -->` the first table of that section of
the README. So the site shows the code and the numbers that are tested.
"""

import datetime
import gzip
import html
import os
import re
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)


def apps():
    """The apps of apps.txt, as dicts, in the order of the file."""
    out = []
    with open(os.path.join(HERE, "apps.txt"), encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            fields = [x.strip() for x in line.split(" | ")]
            if len(fields) != 6:
                sys.exit(f"site/apps.txt:{n}: an app has six fields: folder | package | need | picture | title | text")
            folder, package, need, picture, title, text = fields
            if need not in ("required", "optional"):
                sys.exit(f"site/apps.txt:{n}: need is 'required' or 'optional', not '{need}'")
            if picture != "-" and not os.path.isfile(os.path.join(ROOT, "docs", "images", picture)):
                sys.exit(f"site/apps.txt:{n}: docs/images/{picture} does not exist")
            out.append({"folder": folder, "package": package, "need": need, "picture": picture, "title": title, "text": text})
    return out


def read(path):
    full = os.path.join(ROOT, path)
    if not os.path.isfile(full):
        sys.exit(f"site: {path} does not exist")
    with open(full, encoding="utf-8") as f:
        return f.read()


def region(path, name):
    """The lines of `region: name` in a file, as the guide's test reads them."""
    lines = read(path).splitlines()
    marker = f"region: {name}"
    for i, line in enumerate(lines):
        s = line.strip()
        if s.startswith(("/", "#")) and s.removesuffix("*/").rstrip().endswith(marker):
            body = []
            for l in lines[i + 1 :]:
                if "endregion" in l:
                    break
                body.append(l)
            return "\n".join(body).rstrip()
    sys.exit(f"site: {path} has no `{marker}`")


def inline(text):
    """Markdown of a table cell to HTML: bold, code, links."""
    text = html.escape(text, quote=False)
    text = re.sub(r"\*\*(.+?)\*\*", r"<b>\1</b>", text)
    text = re.sub(r"`(.+?)`", r"<code>\1</code>", text)
    text = re.sub(r"\[(.+?)\]\((.+?)\)", r"\1", text)
    return text


def table(path, heading):
    """The first table after `## heading` in a Markdown file, as an HTML table."""
    lines = read(path).splitlines()
    try:
        start = lines.index(f"## {heading}")
    except ValueError:
        sys.exit(f"site: {path} has no heading `## {heading}`")
    rows = []
    for line in lines[start + 1 :]:
        if line.startswith("## "):
            break
        if line.startswith("|"):
            rows.append([c.strip() for c in line.strip().strip("|").split("|")])
        elif rows:
            break
    if len(rows) < 3:
        sys.exit(f"site: {path}#{heading} has no table")
    head, body = rows[0], rows[2:]
    out = ["<table>", "<thead><tr>" + "".join(f'<th scope="col">{inline(c)}</th>' for c in head) + "</tr></thead>", "<tbody>"]
    for row in body:
        out.append("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in row) + "</tr>")
    out += ["</tbody>", "</table>"]
    return "\n".join(out)


def fill(page):
    """Put the code and the tables into a page."""

    def code(m):
        spec = m.group(1).strip()
        path, _, name = spec.partition("#")
        text = region(path, name) if name else read(path).rstrip()
        return html.escape(text, quote=False)

    def tab(m):
        path, _, heading = m.group(1).strip().partition("#")
        return table(path, heading)

    page = re.sub(r"<!-- code: (.+?) -->", code, page)
    page = re.sub(r"<!-- table: (.+?) -->", tab, page)
    return page


def megabytes(size):
    return f"{size / 1_000_000:.1f} MB"


def card(app, size):
    e = html.escape
    if app["picture"] != "-":
        top = f'<img src="../images/{e(app["picture"])}" alt="" loading="lazy">'
    else:
        top = f'<div class="blank" aria-hidden="true"><span>{e(app["title"])}</span></div>'
    return f"""            <a class="card" href="{e(app["folder"])}/">
              <div class="pic">{top}</div>
              <div class="body">
                <h2>{e(app["title"])}</h2>
                <p>{e(app["text"])}</p>
                <p class="size">{megabytes(size)} to download (gzip)</p>
              </div>
            </a>"""


def write(path, text):
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


def make(builds, site):
    if os.path.isdir(site):
        shutil.rmtree(site)
    os.makedirs(os.path.join(site, "demos"))
    shutil.copytree(os.path.join(ROOT, "docs", "images"), os.path.join(site, "images"))
    for name in ("style.css", "CNAME"):
        shutil.copyfile(os.path.join(HERE, name), os.path.join(site, name))
    write(os.path.join(site, "index.html"), fill(read("site/index.html")))

    cards = []
    for app in apps():
        src = os.path.join(builds, app["folder"])
        wasm = os.path.join(src, "app.wasm")
        if not os.path.isfile(wasm):
            print(f"site: {app['folder']}: no build, left out of the demos")
            continue
        shutil.copytree(src, os.path.join(site, "demos", app["folder"]))
        with open(wasm, "rb") as f:
            size = len(gzip.compress(f.read(), 9))
        cards.append(card(app, size))
        print(f"site: demos/{app['folder']}: {megabytes(size)} gzipped")
    if not cards:
        sys.exit("site: no app was built")
    commit = os.environ.get("GITHUB_SHA", "")[:8] or "a local build"
    date = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d")
    built = f"Built from {html.escape(commit)} on {date}."
    page = fill(read("site/demos.html")).replace("<!-- cards -->", "\n".join(cards)).replace("<!-- built -->", built)
    write(os.path.join(site, "demos", "index.html"), page)
    print(f"site: {site}: the landing page and {len(cards)} demos")


def main():
    if len(sys.argv) == 2 and sys.argv[1] == "list":
        for app in apps():
            print(app["folder"], app["package"], app["need"])
    elif len(sys.argv) == 4 and sys.argv[1] == "make":
        make(sys.argv[2], sys.argv[3])
    else:
        sys.exit("usage: build.py list | build.py make <web builds> <site>")


if __name__ == "__main__":
    main()
