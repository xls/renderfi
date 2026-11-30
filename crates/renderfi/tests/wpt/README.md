# Web Platform Tests as box checks

These pages come from the Web Platform Tests (WPT),
https://github.com/web-platform-tests/wpt, commit db1f949d93f29c04ae8e7f2c89722c748943cf85 2026-11-30.
WPT is under the 3-Clause BSD License: see LICENSE.md. `Ahem.ttf` is the
Ahem test font of WPT (`fonts/Ahem.ttf`).

`scripts/wpt_import.py` made every file here except
`expected-failures.txt`. Do not edit them: change the script and run it
again. It takes the WPT tests that use check-layout-th.js (the expected
boxes are `data-expected-*` and `data-offset-*` attributes in the markup)
and keeps their styles and markup without the scripts. An image becomes
an SVG file of the same size in `images/`, and a `<canvas>` an image of
its size.

- 255 pages are converted. `skipped.txt` lists the 216 that
  are not, and why (floats, tables, scripts that change the page, ...).
- `crates/renderfi/tests/wpt.rs` loads each page with the HTML preset in an
  800 x 600 window and compares the attributes with the layout.
- `expected-failures.txt` lists the pages that fail now, with a reason.
  A page that fails more or fewer subtests than the file says fails the
  test. `RF_WPT_WRITE=1` writes the counts new and keeps the reasons.
- Reftests (two pages that must look the same) are not converted. In the
  imported folders there are: css/CSS2/box-display 30, css/CSS2/normal-flow 46, css/css-align 69, css/css-box 42, css/css-display 92, css/css-flexbox 930, css/css-logical 6, css/css-position 258, css/css-sizing 603, css/css-text/white-space 452.

Run:

    cargo test --release -p renderfi --test wpt -- --nocapture
    RF_WPT_ONLY=css-flexbox/gap RF_WPT_VERBOSE=1 RF_WPT_DUMP=1 cargo test --release -p renderfi --test wpt -- --nocapture

Import again (fetches WPT into target/wpt):

    python3 scripts/wpt_import.py
