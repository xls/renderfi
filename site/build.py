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
    images/           the pictures of docs/images that the pages show
    demos/index.html  site/demos.html, with a card per built app
    demos/<folder>/   each app that has an app.wasm

In the pages, a comment `<!-- code: path#region -->` becomes the text of
that region of a file of the repository (the lines between `region: name`
and `endregion`, as in the guide), `<!-- code: path -->` the whole file,
`<!-- table: README.md#Heading -->` the first table of that section of
the README, `<!-- gallery: README.md#Gallery -->` the pictures, alt texts
and captions of the README's gallery table, and `<!-- picture: name -->`
the picture docs/images/<name> with the alt text the README gives it. So
the site shows the code, the numbers and the pictures of the README, and
the two cannot drift apart.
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
    """Markdown of a table cell to HTML: bold, code, links. A link to the web
    stays a link; a link into the repository becomes its text."""
    text = html.escape(text, quote=False)
    text = re.sub(r"\*\*(.+?)\*\*", r"<b>\1</b>", text)
    text = re.sub(r"`(.+?)`", r"<code>\1</code>", text)
    text = re.sub(r"\[(.+?)\]\((https?://.+?)\)", r'<a href="\2">\1</a>', text)
    text = re.sub(r"\[(.+?)\]\(([^)]+?)\)", r"\1", text)
    return text


def section(path, heading):
    """The lines of `## heading` in a Markdown file, up to the next `## `."""
    lines = read(path).splitlines()
    try:
        start = lines.index(f"## {heading}")
    except ValueError:
        sys.exit(f"site: {path} has no heading `## {heading}`")
    out = []
    for line in lines[start + 1 :]:
        if line.startswith("## "):
            break
        out.append(line)
    return out


def webp_size(path):
    """(width, height) of a WebP file, from its header."""
    with open(os.path.join(ROOT, path), "rb") as f:
        head = f.read(30)
    kind = head[12:16]
    if kind == b"VP8 ":
        return int.from_bytes(head[26:28], "little") & 0x3FFF, int.from_bytes(head[28:30], "little") & 0x3FFF
    if kind == b"VP8L":
        bits = int.from_bytes(head[21:25], "little")
        return (bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1
    if kind == b"VP8X":
        return int.from_bytes(head[24:27], "little") + 1, int.from_bytes(head[27:30], "little") + 1
    sys.exit(f"site: {path} is not a WebP file")


def picture(name, alt, lazy=True):
    """An <img> of docs/images/<name>, served from images/, with its size."""
    width, height = webp_size(f"docs/images/{name}")
    load = ' loading="lazy"' if lazy else ""
    return f'<img src="images/{html.escape(name)}" width="{width}" height="{height}"{load} alt="{html.escape(alt)}" />'


IMAGE = re.compile(r"!\[([^\]]*)\]\(docs/images/([^)\s]+)\)")


def readme_alt(name):
    """The alt text that README.md gives docs/images/<name> (Markdown or <img>)."""
    text = read("README.md")
    for alt, found in IMAGE.findall(text):
        if found == name:
            return alt
    m = re.search(r'<img src="docs/images/' + re.escape(name) + r'" alt="([^"]*)"', text)
    if m:
        return html.unescape(m.group(1))
    sys.exit(f"site: README.md shows no docs/images/{name}")


def gallery(path, heading):
    """The gallery table of the README as figures: a row of pictures, then a
    row of their captions, in the same columns."""
    rows = [[c.strip() for c in l.strip().strip("|").split("|")] for l in section(path, heading) if l.startswith("|")]
    out = []
    for i, row in enumerate(rows):
        captions = rows[i + 1] if i + 1 < len(rows) else []
        for col, cell in enumerate(row):
            m = IMAGE.search(cell)
            if not m:
                continue
            caption = captions[col] if col < len(captions) and not IMAGE.search(captions[col]) else ""
            out.append(f"""            <figure>
              {picture(m.group(2), m.group(1))}
              <figcaption>{inline(caption)}</figcaption>
            </figure>""")
    if not out:
        sys.exit(f"site: {path}#{heading} has no pictures")
    return "\n".join(out)


def table(path, heading):
    """The first table after `## heading` in a Markdown file, as an HTML table."""
    rows = []
    for line in section(path, heading):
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

    def gal(m):
        path, _, heading = m.group(1).strip().partition("#")
        return gallery(path, heading)

    page = re.sub(r"<!-- code: (.+?) -->", code, page)
    page = re.sub(r"<!-- table: (.+?) -->", tab, page)
    page = re.sub(r"<!-- gallery: (.+?) -->", gal, page)
    page = re.sub(r"<!-- picture: (.+?) -->", lambda m: picture(m.group(1).strip(), readme_alt(m.group(1).strip()), lazy=False), page)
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

    # only the pictures that the pages show
    os.makedirs(os.path.join(site, "images"))
    used = set()
    for page in ("index.html", os.path.join("demos", "index.html")):
        with open(os.path.join(site, page), encoding="utf-8") as f:
            used |= set(re.findall(r'images/([\w.-]+\.webp)', f.read()))
    for name in sorted(used):
        shutil.copyfile(os.path.join(ROOT, "docs", "images", name), os.path.join(site, "images", name))
    print(f"site: images/: {len(used)} pictures")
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
