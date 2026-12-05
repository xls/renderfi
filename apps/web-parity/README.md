# Web parity

A small app whose whole UI is one plain HTML page and its CSS file:
`page/index.html` and `page/style.css`. renderfi loads the page with the
HTML preset. A browser opens the same two files, so you can put the app and
Chrome side by side and compare.

The showcase is written in renderfi markup, where every box is a containing
block. The cases of this page need a whole page in the HTML preset, so they
are here and not in the showcase.

## Run it

```sh
cargo run --release -p web-parity
```

Make the window narrow to see the phone layout. In a browser, open
`apps/web-parity/page/index.html`. The program has the page inside it;
`RF_ASSETS_DIR=apps/web-parity/page` reads the files from disk instead, so
an edit needs no new build.

For the web build:

```sh
scripts/build_web.sh web-parity
python3 scripts/serve_web.py out/web/web-parity
```

The site lists it at www.renderfi.com/demos/web-parity/ (`site/apps.txt`).

## What the page shows

Each section has a title, one sentence, the live example and a note with
the gap number of the port that found the difference:

| section | what renderfi does as Chrome does |
|---|---|
| Clips | an absolute box whose containing block is above a box with `overflow: hidden` is not clipped by it (gap 560) |
| Containing blocks | a filter, `container-type` and `will-change: transform` hold absolute boxes; a `:has()` rule that changes `position` moves them at once (gap 590) |
| box-sizing | HTML elements and text inputs are content boxes, a button is a border box |
| Strut | a button is as wide as its content whatever its `display`; a line of small text is as high as its block's line (gap 591) |
| Wrapping | a line breaks before and after an inline-block with no space between; boxes with no words make a line (gap 602) |
| Percent heights | white space next to a block makes no line, so `height: 100%` fills the box; a hidden element takes no room (gaps 607, 608) |
| Inputs | a page's `input` rules reach the date, time, number, list and range inputs (gap 604); a date field takes the page's font and focus (gap 592); `::placeholder`, `accent-color`, `:autofill` |
| details | a closed `details` shows only its `summary` |
| Scroll size | `scrollWidth` counts a box where its transform draws it, and the end padding only after the content in the flow (gap 531) |
| SVG filters | `filter: url(#id)` and `backdrop-filter: url(#id)`: goo, a duotone, a drop shadow and a lens |
| Widget parts | `:not([part])` keeps a broad rule away from the inner parts of a widget |
| Keyboard | on a phone the focused field scrolls above the keyboard, also the last field of the page |

## What differs from the browser's file

Nothing in the files is only for renderfi. Two things to know when you
change them:

- A brace in the text of the page is text, as in the browser (the HTML
  preset reads braces as bindings only after `<link rel="preset"
  href="html" bindings>`). The page still writes `&#123;` and `&#125;` in
  places; both forms show `{` and `}`.
- The app turns the preset on in code (`ui.use_html_preset()`), so the page
  needs no `<link rel="preset" href="html">`.

## The test

`tests/page.rs` loads the page headless and checks that it gives no
warnings, that no page rule reaches a widget's parts (the part report),
that it fits phones 360 to 412 px wide, and the key boxes of each section
against the numbers Chromium gives renderfi's web probes
(`crates/renderfi/tests/web_probes`). The examples keep the sizes of the
probes, so the numbers hold.

```sh
cargo test --release -p web-parity
RF_PAGE_PNG=page.png cargo test --release -p web-parity picture   # the picture, for a look
```
